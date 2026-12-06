// SPDX-License-Identifier: GPL-3.0-or-later
pub mod about;
pub mod appearance;
pub mod brand;
pub mod commands;
pub mod desktop;
pub mod diagnostics;
pub mod error;
pub mod ingest;
pub mod net;
pub mod rag;
pub mod security;
pub mod shortcuts;
pub mod sponsor;
pub mod storage;
pub mod update;

use std::sync::Arc;

use tauri::{AppHandle, Emitter, Listener, Manager, Runtime};
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// Shared by `run()` and the tests so both see the same handlers and setup.
fn builder<R: Runtime>(b: tauri::Builder<R>) -> tauri::Builder<R> {
    b.invoke_handler(tauri::generate_handler![
        commands::search,
        commands::ask,
        commands::cancel_ask,
        commands::open_source,
        commands::preview_copy,
        commands::commit_copy,
        commands::expand_context,
        commands::parse_filter,
        commands::suggest_filters,
        commands::changes_since,
        commands::compare,
        commands::list_snapshots,
        commands::mark_snapshot,
        commands::run_palette_command,
        commands::get_air_gap,
        commands::hide_window,
        commands::list_folders,
        commands::add_watched_folder,
        commands::remove_watched_folder,
        commands::set_folder_enabled,
        commands::list_failed_documents,
        commands::retry_document,
        commands::set_exclude_patterns,
        commands::get_index_status,
        commands::get_schedule,
        commands::set_schedule,
        commands::get_settings,
        commands::set_air_gap,
        commands::set_onboarding,
        commands::open_airgap_guide,
        commands::set_shortcut,
        commands::set_theme,
        commands::set_pii_warning,
        commands::set_accent,
        commands::set_text_size,
        commands::get_appearance,
        commands::dismiss_sponsor_banner,
        commands::open_sponsor,
        commands::list_models,
        commands::download_model,
        commands::cancel_model_download,
        commands::set_embedding_model,
        commands::set_reranker,
        commands::import_model_file,
        commands::pack_preview,
        commands::export_locitepack,
        commands::export_pack_markdown,
        commands::open_locitepack,
        commands::unlock_locitepack,
        commands::check_for_update,
        commands::install_update,
        commands::export_diagnostics,
        commands::delete_all_indexes,
        commands::get_about,
        commands::read_legal_text,
        commands::open_settings,
        commands::set_menu_context,
    ])
    // Size and position of main and settings; quick search places itself at the cursor.
    // Visibility is not restored: `desktop::setup` decides what opens at launch.
    .plugin(
        tauri_plugin_window_state::Builder::new()
            .with_denylist(&["quick-search"])
            .with_state_flags(
                tauri_plugin_window_state::StateFlags::all()
                    - tauri_plugin_window_state::StateFlags::VISIBLE,
            )
            .build(),
    )
    // No window is granted a dialog permission. Only `add_watched_folder` opens the picker.
    .plugin(tauri_plugin_dialog::init())
    // No window is granted an updater permission either. `update.rs` fetches through `net::Client`.
    .plugin(tauri_plugin_updater::Builder::new().build())
    .manage(update::Pending::default())
    .manage(commands::OpenedPack::default())
    .on_window_event(desktop::on_window_event)
    .setup(|app| {
        let log_dir = app.path().app_log_dir()?;
        init_tracing(&log_dir)?;
        diagnostics::install_panic_hook(log_dir.join(diagnostics::CRASH_DIR));
        let labels: Vec<String> = app.webview_windows().into_keys().collect();
        tracing::info!(?labels, "app started");
        let db = open_storage(&app.path().app_data_dir()?)
            .inspect_err(|e| tracing::error!(error = %e, "storage open failed"))?;
        let db = Arc::new(db);
        let guard = Arc::new(security::airgap::AirGapGuard::load(&db)?);
        let air_gap = guard.is_enabled();
        app.manage(net::Client::new(guard)?);
        app.manage(db.clone());
        desktop::setup(app.handle(), &db, air_gap)?;
        appearance::watch_system(app.handle().clone());
        app.manage(rag::models::ModelManager::new(
            app.path().app_data_dir()?.join("models"),
        ));
        app.manage(commands::Asks::default());
        load_model(app.handle());
        tracing::info!("app ready");
        Ok(())
    })
}

/// Loads the first installed embedding model off the main thread, then starts search and
/// indexing. While it loads, `search` waits for it; with no model, or if loading fails, `search`
/// returns `model_missing` and nothing is indexed. Called at startup and after a model install;
/// only the first successful call loads.
pub(crate) fn load_model<R: Runtime>(app: &AppHandle<R>) {
    // Claimed here, before the thread starts, so no search in between mistakes the load for no model.
    match app.try_state::<rag::models::ModelManager>() {
        Some(models) if models.claim_embedder_load() => {}
        _ => return,
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(models) = app.try_state::<rag::models::ModelManager>() else {
            return;
        };
        let Some(db) = app.try_state::<Arc<storage::db::Db>>() else {
            models.release_embedder_load();
            return;
        };
        let Some(spec) = active_embedding(&models, &db) else {
            models.release_embedder_load();
            tracing::info!("no embedding model installed; search is off");
            return;
        };
        // A panic in candle must release the claim too, or every search would wait out MODEL_LOAD_WAIT.
        let loaded =
            std::panic::catch_unwind(|| rag::embedder::CandleEmbedder::load(models.dir(), spec.id));
        match loaded {
            Ok(Ok(e)) => {
                let e = Arc::new(e);
                app.manage(rag::hybrid::SearchService::new(
                    e.clone(),
                    Box::new(rag::hybrid::NoopReranker),
                ));
                start_indexing(&app, db.inner().clone(), e);
                // Search answers in fused order until the reranker is in; a failure keeps that order.
                if let Err(e) = load_reranker(&app) {
                    tracing::warn!(error = %e, "reranker not loaded; results keep the fused order");
                }
            }
            Ok(Err(e)) => {
                models.release_embedder_load();
                // RagError messages carry no paths.
                tracing::warn!(error = %e, "embedding model not loaded; search is off");
            }
            Err(_) => {
                models.release_embedder_load();
                // The panic hook already saved a crash report without the message.
                tracing::warn!("embedding model load panicked; search is off");
            }
        }
    });
}

/// The reranker the user picked in Settings › Models, or `off`; saved by `set_reranker`.
pub(crate) const RERANKER_SETTING: &str = "reranker_choice";
pub(crate) const RERANKER_OFF: &str = "off";

/// The installed reranker search uses: the chosen one, else the first installed, unless the
/// user turned reranking off.
pub(crate) fn active_reranker(
    models: &rag::models::ModelManager,
    db: &storage::db::Db,
) -> Option<&'static str> {
    let chosen = db.setting(RERANKER_SETTING).ok().flatten();
    if chosen.as_deref() == Some(RERANKER_OFF) {
        return None;
    }
    let installed = || {
        rag::reranker::RERANKERS
            .iter()
            .copied()
            .filter(|id| models.is_installed(id))
    };
    installed()
        .find(|id| Some(*id) == chosen.as_deref())
        .or_else(|| installed().next())
}

/// Puts the active reranker, or none, into search. Blocks while the model loads; does nothing
/// before search exists, since `load_model` calls it once search does.
pub(crate) fn load_reranker<R: Runtime>(app: &AppHandle<R>) -> Result<(), rag::error::RagError> {
    let (Some(models), Some(db), Some(search)) = (
        app.try_state::<rag::models::ModelManager>(),
        app.try_state::<Arc<storage::db::Db>>(),
        app.try_state::<rag::hybrid::SearchService>(),
    ) else {
        return Ok(());
    };
    let Some(id) = active_reranker(&models, &db) else {
        search.set_reranker(Box::new(rag::hybrid::NoopReranker));
        return Ok(());
    };
    // A panic in candle must not take down the thread that loads it.
    let loaded =
        std::panic::catch_unwind(|| rag::reranker::CrossEncoderReranker::load(models.dir(), id))
            .map_err(|_| rag::error::RagError::LoadPanicked)?;
    search.set_reranker(Box::new(loaded?));
    tracing::info!("reranker loaded");
    Ok(())
}

/// The model the user picked in Settings › Models, saved by `set_embedding_model`.
pub(crate) const EMBEDDING_CHOICE_SETTING: &str = "embedding_model_choice";

/// The embedding model to load: the user's pick while it is installed, otherwise the first
/// installed model in ADR-013 order.
pub(crate) fn active_embedding(
    models: &rag::models::ModelManager,
    db: &storage::db::Db,
) -> Option<&'static rag::embedder::ModelSpec> {
    let chosen = db.setting(EMBEDDING_CHOICE_SETTING).ok().flatten();
    let installed = || {
        rag::embedder::MODELS
            .iter()
            .filter(|s| models.is_installed(s.id))
    };
    installed()
        .find(|s| Some(s.id) == chosen.as_deref())
        .or_else(|| installed().next())
}

/// Starts the index queue and the folder watcher, which rescans every present folder.
/// Runs on a blocking thread.
fn start_indexing<R: Runtime>(
    app: &AppHandle<R>,
    db: Arc<storage::db::Db>,
    embedder: Arc<rag::embedder::CandleEmbedder>,
) {
    use ingest::queue::{IndexQueue, QueueConfig, Services, PROGRESS_EVENT};
    use rag::embedder::Embedder;
    // A changed model clears every hash first, so the scan below reindexes everything.
    if let Err(e) = db.sync_embedding_model(embedder.model_id()) {
        tracing::warn!(error = %e, "embedding model check failed; indexing is off");
        return;
    }
    // A changed layout algorithm clears the hashes of documents with tables the same way.
    if let Err(e) = db.sync_layout_version(ingest::layout::LAYOUT_VERSION) {
        tracing::warn!(error = %e, "layout version check failed; indexing is off");
        return;
    }
    let svc = Services {
        db: db.clone(),
        registry: ingest::parser::ParserRegistry::full(&pdfium_path()),
        chunker: ingest::chunker::ChunkerConfig::default(),
        counter: embedder.clone(),
        embedder,
    };
    let emitter = app.clone();
    let queue = match IndexQueue::start(
        svc,
        QueueConfig::default(),
        tokio_util::sync::CancellationToken::new(),
        move |p| {
            desktop::set_tray_index(&emitter, Some(p));
            let _ = emitter.emit(PROGRESS_EVENT, p);
        },
    ) {
        Ok(q) => q,
        Err(e) => {
            tracing::warn!(error = %e, "index queue did not start");
            return;
        }
    };
    let queue = Arc::new(queue);
    use ingest::scheduler::{self, Scheduler, SCHEDULE_EVENT};
    let (q, emitter) = (queue.clone(), app.clone());
    let scheduler = match Scheduler::start(
        scheduler::load(&db),
        scheduler::system_sources(),
        queue.budget().max(),
        move |current| {
            scheduler::apply(&q, current.plan);
            desktop::set_tray_schedule(&emitter, Some(current));
            let _ = emitter.emit(SCHEDULE_EVENT, current);
        },
    ) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            tracing::warn!(error = %e, "index scheduler did not start; indexing is off");
            return;
        }
    };
    let s = scheduler.clone();
    app.listen_any(desktop::FOCUS_EVENT, move |e| {
        s.set_searching(e.payload() == "true");
    });
    app.manage(scheduler);
    match ingest::watcher::FolderWatcher::start(db, queue.clone()) {
        Ok(w) => {
            app.manage(w);
        }
        // WatchError messages carry no paths.
        Err(e) => tracing::warn!(error = %e, "folder watcher did not start"),
    }
    // Windows that asked get_index_status before this point still show "not indexing".
    let _ = app.emit(PROGRESS_EVENT, queue.progress());
    desktop::set_tray_index(app, Some(queue.progress()));
    app.manage(queue);
}

/// The bundled PDFium: `Contents/Frameworks`, beside `Contents/MacOS/<exe>`. A debug build run
/// from `target/` falls back to the copy `scripts/fetch-pdfium.sh` put in `vendor/`.
fn pdfium_path() -> std::path::PathBuf {
    const LIB: &str = "libpdfium.dylib";
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.parent()?.join("Frameworks").join(LIB)))
        .unwrap_or_default();
    #[cfg(debug_assertions)]
    if !bundled.exists() {
        return std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("vendor/pdfium/lib")
            .join(LIB);
    }
    bundled
}

fn open_storage(dir: &std::path::Path) -> Result<storage::db::Db, storage::error::StorageError> {
    std::fs::create_dir_all(dir)?;
    storage::db::open_or_create(
        &storage::db::db_path(dir),
        &storage::keychain::KeychainKeyProvider,
    )
}

/// Daily log files in `dir`, seven kept. Public for the privacy audit test.
pub fn init_tracing(dir: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    // Create it first. The appender prunes old files when built and prints an error if the
    // dir is missing.
    std::fs::create_dir_all(dir)?;
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(brand::APP_SLUG)
        .filename_suffix("log")
        .max_log_files(7)
        .build(dir)?;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // try_init, because a subscriber may already be set (tests build the app more than once).
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(appender)
        .try_init();
    Ok(())
}

pub fn run() {
    let Ok(app) = builder(tauri::Builder::default()).build(tauri::generate_context!()) else {
        // No error details, because they can carry paths.
        eprintln!("startup failed");
        std::process::exit(1);
    };
    app.run(|_app, _event| {
        // With no Dock icon, opening the app again from Finder or Spotlight shows the main window.
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = _event {
            desktop::show_main(_app);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{get_ipc_response, mock_builder, MockRuntime, INVOKE_KEY};
    use tauri::webview::InvokeRequest;
    use tauri::{WebviewUrl, WebviewWindow, WebviewWindowBuilder};

    fn window(app: &tauri::App<MockRuntime>, label: &str) -> WebviewWindow<MockRuntime> {
        app.get_webview_window(label).unwrap_or_else(|| {
            WebviewWindowBuilder::new(app, label, WebviewUrl::default())
                .build()
                .unwrap()
        })
    }

    fn invoke(
        w: &WebviewWindow<MockRuntime>,
        cmd: &str,
    ) -> Result<tauri::ipc::InvokeResponseBody, serde_json::Value> {
        invoke_with(w, cmd, tauri::ipc::InvokeBody::default())
    }

    fn invoke_with(
        w: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: tauri::ipc::InvokeBody,
    ) -> Result<tauri::ipc::InvokeResponseBody, serde_json::Value> {
        get_ipc_response(
            w,
            InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                // Must be the app's local origin, or the request is matched as a remote URL.
                url: "tauri://localhost".parse().unwrap(),
                body,
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
    }

    fn assert_acl_denied(res: Result<tauri::ipc::InvokeResponseBody, serde_json::Value>) {
        let err = res.expect_err("expected ACL rejection");
        let msg = err.as_str().expect("ACL rejection is a plain string");
        assert!(msg.contains("not allowed"), "unexpected rejection: {msg}");
    }

    #[test]
    fn acl_separates_windows() {
        // Real config and capabilities; `test = true` only skips the macOS Info.plist symbol,
        // which would otherwise be defined twice next to run()'s generate_context!().
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let main = window(&app, "main");
        let quick = window(&app, "quick-search");

        assert_acl_denied(invoke(&quick, "get_settings"));
        let query = || tauri::ipc::InvokeBody::Json(serde_json::json!({ "query": "x" }));
        let err = invoke_with(&quick, "search", query()).expect_err("no search service");
        assert_eq!(err["code"], "model_missing", "got {err}");
        assert!(invoke(&quick, "hide_window").is_ok());

        let settings = window(&app, "settings");
        // Main searches now; only the Db-free part of the call is checked here.
        let err = invoke_with(&main, "search", query()).expect_err("no search service");
        assert_eq!(err["code"], "model_missing", "got {err}");
        assert_acl_denied(invoke_with(&settings, "search", query()));
        // Main shows and cites, but cannot change what Settings owns.
        for cmd in [
            "remove_watched_folder",
            "set_exclude_patterns",
            "set_schedule",
            "set_air_gap",
            "set_shortcut",
            "set_theme",
            "set_pii_warning",
            "set_accent",
            "set_text_size",
            "open_sponsor",
            "list_models",
            "download_model",
            "cancel_model_download",
            "set_embedding_model",
            "set_reranker",
            "import_model_file",
            "check_for_update",
            "install_update",
            "export_diagnostics",
            "delete_all_indexes",
            "get_about",
            "read_legal_text",
        ] {
            assert_acl_denied(invoke(&main, cmd));
        }
        for cmd in [
            "open_source",
            "preview_copy",
            "commit_copy",
            "pack_preview",
            "export_locitepack",
            "export_pack_markdown",
            "open_locitepack",
            "unlock_locitepack",
            "dismiss_sponsor_banner",
            "set_menu_context",
            "open_settings",
        ] {
            assert_acl_denied(invoke(&settings, cmd));
        }
        assert_acl_denied(invoke(&quick, "set_menu_context"));
        // Chips and "/" commands belong to quick search alone.
        for cmd in ["parse_filter", "suggest_filters", "run_palette_command"] {
            assert_acl_denied(invoke(&main, cmd));
            assert_acl_denied(invoke(&settings, cmd));
        }
        let token = tauri::ipc::InvokeBody::Json(serde_json::json!({ "token": "Ext:.PDF" }));
        let chip = invoke_with(&quick, "parse_filter", token).unwrap();
        assert_eq!(
            chip.deserialize::<serde_json::Value>().unwrap(),
            serde_json::json!({ "filter": { "key": "ext", "value": "pdf" }, "text": "ext:pdf" })
        );
        assert_acl_denied(invoke(&main, "get_air_gap"));
        assert_acl_denied(invoke(&settings, "expand_context"));
        for cmd in [
            "set_air_gap",
            "set_shortcut",
            "list_folders",
            "add_watched_folder",
            "remove_watched_folder",
            "set_folder_enabled",
            "list_failed_documents",
            "retry_document",
            "set_exclude_patterns",
            "get_schedule",
            "set_schedule",
            "set_theme",
            "set_pii_warning",
            "set_accent",
            "set_text_size",
            "dismiss_sponsor_banner",
            "open_sponsor",
            "export_diagnostics",
            "delete_all_indexes",
            "get_about",
            "read_legal_text",
        ] {
            assert_acl_denied(invoke(&quick, cmd));
        }
        assert!(invoke(&quick, "get_index_status").is_ok());
        // Allowed: it fails only on the Db state this test does not manage.
        let err = invoke(&quick, "get_appearance").expect_err("no Db state");
        assert!(!err.to_string().contains("not allowed"), "got {err}");
        assert_acl_denied(invoke(&quick, "reveal_source"));
        // The dialog plugin is registered, but no window may call it directly.
        assert_acl_denied(invoke(&main, "plugin:dialog|open"));
        assert_acl_denied(invoke(&settings, "plugin:dialog|open"));
        // Nor the window-state plugin: only Rust saves and restores geometry.
        assert_acl_denied(invoke(&main, "plugin:window-state|save_window_state"));
        assert_acl_denied(invoke(&quick, "plugin:dialog|open"));
        // Nor the updater plugin, whose own HTTP client would bypass `net::Client`.
        for cmd in ["check", "download", "install", "download_and_install"] {
            assert_acl_denied(invoke(&main, &format!("plugin:updater|{cmd}")));
            assert_acl_denied(invoke(&quick, &format!("plugin:updater|{cmd}")));
        }
        for cmd in [
            "list_models",
            "download_model",
            "cancel_model_download",
            "set_embedding_model",
            "set_reranker",
            "import_model_file",
            "check_for_update",
            "install_update",
        ] {
            assert_acl_denied(invoke(&quick, cmd));
        }
        // Packs are exported from the library alone. These fail before any Db or save panel.
        let short = tauri::ipc::InvokeBody::Json(serde_json::json!({
            "request": { "chunkIds": [1], "title": "", "note": "", "maskPii": true,
                         "includeFileNames": false },
            "passphrase": "short",
        }));
        let err = invoke_with(&main, "export_locitepack", short).expect_err("short passphrase");
        assert_eq!(err["code"], "pack_passphrase_too_short", "got {err}");
        let empty = tauri::ipc::InvokeBody::Json(serde_json::json!({
            "request": { "chunkIds": [], "title": "", "note": "", "maskPii": true,
                         "includeFileNames": false },
        }));
        let err = invoke_with(&main, "export_pack_markdown", empty).expect_err("no items");
        assert_eq!(err["code"], "pack_request_invalid", "got {err}");
        // Allowed: a short passphrase is refused, then nothing is open to unlock.
        let unlock = |p: &str| tauri::ipc::InvokeBody::Json(serde_json::json!({ "passphrase": p }));
        let err = invoke_with(&main, "unlock_locitepack", unlock("short")).expect_err("short");
        assert_eq!(err["code"], "pack_passphrase_too_short", "got {err}");
        let err = invoke_with(&main, "unlock_locitepack", unlock("zq-long-enough-7731"))
            .expect_err("nothing open");
        assert_eq!(err["code"], "internal", "got {err}");
        for cmd in [
            "pack_preview",
            "export_locitepack",
            "export_pack_markdown",
            "open_locitepack",
            "unlock_locitepack",
        ] {
            assert_acl_denied(invoke(&quick, cmd));
        }

        // Onboarding adds a folder, gets the model, sets the shortcut, and searches; nothing else.
        let onboarding = window(&app, "onboarding");
        for cmd in [
            "set_air_gap",
            "remove_watched_folder",
            "list_folders",
            "set_exclude_patterns",
            "set_schedule",
            "delete_all_indexes",
            "export_diagnostics",
            "open_source",
            "preview_copy",
            "commit_copy",
            "pack_preview",
            "export_locitepack",
            "export_pack_markdown",
            "open_locitepack",
            "unlock_locitepack",
            "set_pii_warning",
            "expand_context",
            "check_for_update",
            "install_update",
            "set_embedding_model",
            "set_reranker",
            "open_sponsor",
            "open_settings",
            "get_air_gap",
            "parse_filter",
            "suggest_filters",
            "run_palette_command",
            "plugin:dialog|open",
        ] {
            assert_acl_denied(invoke(&onboarding, cmd));
        }
        let err = invoke_with(&onboarding, "search", query()).expect_err("no search service");
        assert_eq!(err["code"], "model_missing", "got {err}");
        assert!(invoke(&onboarding, "get_index_status").is_ok());
        // Allowed: it fails only on the Db state this test does not manage yet.
        let step = tauri::ipc::InvokeBody::Json(serde_json::json!({ "step": "folder" }));
        let err = invoke_with(&onboarding, "set_onboarding", step).expect_err("no Db state");
        assert!(!err.to_string().contains("not allowed"), "got {err}");
        for w in [&main, &settings, &quick] {
            assert_acl_denied(invoke(w, "set_onboarding"));
            assert_acl_denied(invoke(w, "open_airgap_guide"));
        }
        // The change history, its snapshots, and Compare belong to the library window alone.
        for cmd in [
            "changes_since",
            "list_snapshots",
            "mark_snapshot",
            "compare",
        ] {
            for w in [&settings, &quick, &onboarding] {
                assert_acl_denied(invoke(w, cmd));
            }
        }

        let (_dir, db) = storage::db::tests::temp_db();
        app.manage(Arc::new(db));
        let folders = invoke(&main, "list_folders").unwrap();
        assert!(invoke(&main, "list_snapshots").is_ok());
        let unnamed = tauri::ipc::InvokeBody::Json(serde_json::json!({ "name": " \"x\" " }));
        let err = invoke_with(&main, "mark_snapshot", unnamed).expect_err("quotes");
        assert_eq!(err["code"], "snapshot_name_invalid", "got {err}");
        assert_eq!(
            folders.deserialize::<serde_json::Value>().unwrap(),
            serde_json::json!([])
        );
        let id = || tauri::ipc::InvokeBody::Json(serde_json::json!({ "id": 7 }));
        let err =
            invoke_with(&settings, "remove_watched_folder", id()).expect_err("unknown folder");
        assert_eq!(err["code"], "folder_not_found", "got {err}");
        let status = invoke(&main, "get_index_status").unwrap();
        let status = status.deserialize::<serde_json::Value>().unwrap();
        assert_eq!(status["indexing"], false);
        assert_eq!(status["progress"]["queued"], 0);

        let models_dir = tempfile::tempdir().unwrap();
        app.manage(rag::models::ModelManager::new(models_dir.path().into()));
        let guard =
            security::airgap::AirGapGuard::load(&app.state::<Arc<storage::db::Db>>()).unwrap();
        app.manage(net::Client::new(Arc::new(guard)).unwrap());
        let air_gap = invoke(&quick, "get_air_gap").unwrap();
        assert!(air_gap.deserialize::<bool>().unwrap());
        let chunk = || {
            tauri::ipc::InvokeBody::Json(
                serde_json::json!({ "chunkId": 1, "before": 1, "after": 1 }),
            )
        };
        let source = |cmd: &str| {
            let mut args = serde_json::json!({
                "source": { "kind": "citation", "chunkId": 1, "before": 0, "after": 0 }
            });
            if cmd == "commit_copy" {
                args["masked"] = true.into();
                args["keep"] = serde_json::json!([]);
            }
            tauri::ipc::InvokeBody::Json(args)
        };
        let preview = tauri::ipc::InvokeBody::Json(
            serde_json::json!({ "chunkIds": [1], "maskPii": true, "includeFileNames": false }),
        );
        let err = invoke_with(&main, "pack_preview", preview).expect_err("no chunk 1");
        assert_eq!(err["code"], "source_not_found", "got {err}");
        for window in [&quick, &main] {
            let err = invoke_with(window, "expand_context", chunk()).expect_err("no chunk 1");
            assert_eq!(err["code"], "source_not_found", "got {err}");
            for cmd in ["preview_copy", "commit_copy"] {
                let err = invoke_with(window, cmd, source(cmd)).expect_err("no chunk 1");
                assert_eq!(err["code"], "source_not_found", "{cmd}: got {err}");
            }
        }
        let list = invoke(&settings, "list_models").unwrap();
        let list = list.deserialize::<serde_json::Value>().unwrap();
        assert_eq!(list[0]["id"], rag::embedder::MODELS[0].id);
        assert_eq!(list[0]["installed"], false);
        // Each of these lifts Air-Gap for the click; none reaches the network here, because the
        // id is unknown and nothing was checked.
        let unknown = tauri::ipc::InvokeBody::Json(serde_json::json!({ "id": "nope" }));
        let err = invoke_with(&settings, "download_model", unknown).expect_err("unknown id");
        assert_eq!(err["code"], "not_in_catalog", "got {err}");
        let err = invoke(&settings, "install_update").expect_err("nothing checked");
        assert_eq!(err["code"], "update_failed", "got {err}");
        assert!(app.state::<net::Client>().guard().is_enabled());
        assert_eq!(app.state::<net::Client>().sent_count(), 0);
    }

    #[test]
    fn the_picked_embedding_model_loads_while_it_is_installed() {
        let (_dir, db) = storage::db::tests::temp_db();
        let models_dir = tempfile::tempdir().unwrap();
        let models = rag::models::ModelManager::new(models_dir.path().into());
        let active = || active_embedding(&models, &db).map(|s| s.id);
        assert_eq!(active(), None);
        // Files of the catalog size count as installed; sparse files keep this cheap.
        let install = |id: &str| {
            let m = rag::models::find(id).unwrap();
            for f in &m.files {
                let path = models_dir.path().join(id).join(&f.name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::File::create(path)
                    .unwrap()
                    .set_len(f.size)
                    .unwrap();
            }
        };
        let [first, second] = [rag::embedder::MODELS[0].id, rag::embedder::MODELS[1].id];
        install(second);
        assert_eq!(active(), Some(second));
        install(first);
        assert_eq!(active(), Some(first), "no pick: ADR-013 order");
        db.set_setting(EMBEDDING_CHOICE_SETTING, second).unwrap();
        assert_eq!(active(), Some(second));
        std::fs::remove_dir_all(models_dir.path().join(second)).unwrap();
        assert_eq!(active(), Some(first), "a removed pick falls back");
    }

    #[test]
    fn an_installed_reranker_is_on_until_turned_off() {
        let (_dir, db) = storage::db::tests::temp_db();
        let models_dir = tempfile::tempdir().unwrap();
        let models = rag::models::ModelManager::new(models_dir.path().into());
        let active = || active_reranker(&models, &db);
        assert_eq!(active(), None);
        let install = |id: &str| {
            for f in &rag::models::find(id).unwrap().files {
                let path = models_dir.path().join(id).join(&f.name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::File::create(path)
                    .unwrap()
                    .set_len(f.size)
                    .unwrap();
            }
        };
        let [first, second] = [rag::reranker::RERANKERS[0], rag::reranker::RERANKERS[1]];
        install(second);
        assert_eq!(active(), Some(second));
        install(first);
        assert_eq!(active(), Some(first), "no pick: ADR-040 order");
        db.set_setting(RERANKER_SETTING, second).unwrap();
        assert_eq!(active(), Some(second));
        db.set_setting(RERANKER_SETTING, RERANKER_OFF).unwrap();
        assert_eq!(active(), None);
    }

    #[test]
    fn the_app_registry_indexes_pdfs_and_images() {
        // v0.1.0 indexed only txt, md, and docx, because the app never registered these parsers.
        let reg = ingest::parser::ParserRegistry::full(&pdfium_path());
        for ext in ["pdf", "png", "jpg", "jpeg", "txt", "md", "docx"] {
            assert!(reg.supports(ext), "{ext}");
        }
    }

    #[test]
    fn quick_search_searches_an_indexed_folder() {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (_db_dir, db) = storage::db::tests::temp_db();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/plan.txt"), "The launch date moved to March.").unwrap();
        let report = ingest::pipeline::index_folder_once(
            &db,
            &ingest::parser::ParserRegistry::new(),
            &root,
            &ingest::chunker::ChunkerConfig::default(),
            &ingest::chunker::CharApprox,
            &rag::embedder::FakeEmbedder,
        )
        .unwrap();
        assert_eq!(report.new, 1);
        app.manage(Arc::new(db));
        app.manage(rag::hybrid::SearchService::new(
            Arc::new(rag::embedder::FakeEmbedder),
            Box::new(rag::hybrid::NoopReranker),
        ));
        let quick = window(&app, "quick-search");
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "query": "launch date" }));
        let res = invoke_with(&quick, "search", body)
            .unwrap()
            .deserialize::<serde_json::Value>()
            .unwrap();
        let hit = &res["hits"][0];
        assert_eq!(hit["relPath"], "sub/plan.txt");
        assert_eq!(hit["fileName"], "plan.txt");
        assert_eq!(hit["matchKind"], "both");
        assert!(res["topScore"].as_f64().unwrap() > 0.0);

        let search = |q: &str| {
            let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "query": q }));
            invoke_with(&quick, "search", body)
                .unwrap()
                .deserialize::<serde_json::Value>()
                .unwrap()
        };
        let res = search("\"launch date\" folder:notes ext:txt after:2000");
        assert_eq!(res["hits"][0]["fileName"], "plan.txt");
        assert_eq!(
            res["filters"],
            serde_json::json!([
                {"key": "folder", "value": "notes"},
                {"key": "ext", "value": "txt"},
                {"key": "after", "value": "2000"},
            ])
        );
        for q in [
            "launch folder:elsewhere",
            "launch type:pdf",
            "\"date launch\"",
        ] {
            assert_eq!(search(q)["hits"], serde_json::json!([]), "{q}");
        }
        search("ext:txt");
        let db = app.state::<Arc<storage::db::Db>>();
        let count: i64 = db
            .read(|c| {
                c.query_row(
                    "SELECT value FROM counters WHERE key = 'search_count'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        // Five searches with text; the operator-only one is not counted.
        assert_eq!(count, 5);
    }

    #[test]
    fn index_search_and_copy_make_no_network_call_with_air_gap_on() {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (_db_dir, db) = storage::db::tests::temp_db();
        let guard = security::airgap::AirGapGuard::load(&db).unwrap();
        assert!(guard.is_enabled(), "Air-Gap is ON by default");
        app.manage(net::Client::new(Arc::new(guard)).unwrap());
        app.manage(rag::hybrid::SearchService::new(
            Arc::new(rag::embedder::FakeEmbedder),
            Box::new(rag::hybrid::NoopReranker),
        ));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("plan.txt"),
            "The launch date moved to March.",
        )
        .unwrap();
        ingest::pipeline::index_folder_once(
            &db,
            &ingest::parser::ParserRegistry::new(),
            dir.path(),
            &ingest::chunker::ChunkerConfig::default(),
            &ingest::chunker::CharApprox,
            &rag::embedder::FakeEmbedder,
        )
        .unwrap();
        app.manage(Arc::new(db));

        let quick = window(&app, "quick-search");
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "query": "launch date" }));
        let res = invoke_with(&quick, "search", body)
            .unwrap()
            .deserialize::<serde_json::Value>()
            .unwrap();
        let chunk_id = res["hits"][0]["chunkId"].as_i64().expect("a hit");
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({
            "source": { "kind": "citation", "chunkId": chunk_id, "before": 0, "after": 0 },
            "masked": false,
            "keep": [],
        }));
        invoke_with(&quick, "commit_copy", body).unwrap();
        let clip = std::process::Command::new("/usr/bin/pbpaste")
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&clip.stdout).contains("plan.txt"));

        assert_eq!(app.state::<net::Client>().call_count(), 0);
    }

    /// Quick search's window with `text` indexed as `plan.txt`, and the chunk id of its hit.
    fn app_with_plan(text: &str) -> (tauri::App<MockRuntime>, tempfile::TempDir, i64) {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (db_dir, db) = storage::db::tests::temp_db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("plan.txt"), text).unwrap();
        ingest::pipeline::index_folder_once(
            &db,
            &ingest::parser::ParserRegistry::new(),
            dir.path(),
            &ingest::chunker::ChunkerConfig::default(),
            &ingest::chunker::CharApprox,
            &rag::embedder::FakeEmbedder,
        )
        .unwrap();
        let chunk_id: i64 = db
            .read(|c| c.query_row("SELECT id FROM chunks", [], |r| r.get(0)))
            .unwrap();
        app.manage(Arc::new(db));
        (app, db_dir, chunk_id)
    }

    #[test]
    fn preview_copy_finds_an_email_in_utf16_offsets() {
        let (app, _db_dir, chunk_id) = app_with_plan("일정 😀 jane.doe@example.com 확인");
        let quick = window(&app, "quick-search");
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({
            "source": { "kind": "citation", "chunkId": chunk_id, "before": 0, "after": 0 }
        }));
        let p = invoke_with(&quick, "preview_copy", body)
            .unwrap()
            .deserialize::<serde_json::Value>()
            .unwrap();
        let text = p["text"].as_str().unwrap();
        assert_eq!(text, "[plan.txt] \"일정 😀 jane.doe@example.com 확인\"");
        assert_eq!(p["warn"], true);
        assert_eq!(p["matches"].as_array().unwrap().len(), 1);
        let m = &p["matches"][0];
        assert_eq!(m["kind"], "email");
        let units: Vec<u16> = text.encode_utf16().collect();
        let (a, b) = (m["start"].as_u64().unwrap(), m["end"].as_u64().unwrap());
        assert_eq!(
            String::from_utf16(&units[a as usize..b as usize]).unwrap(),
            "jane.doe@example.com"
        );
    }

    fn preview(
        app: &tauri::App<MockRuntime>,
        source: serde_json::Value,
    ) -> Result<serde_json::Value, serde_json::Value> {
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "source": source }));
        invoke_with(&window(app, "quick-search"), "preview_copy", body)
            .map(|r| r.deserialize::<serde_json::Value>().unwrap())
    }

    #[test]
    fn an_answer_copy_whose_sentence_lost_its_citations_is_refused() {
        let (app, _db_dir, chunk_id) = app_with_plan("The launch date moved to March.");
        let answer = |citations: serde_json::Value| {
            serde_json::json!({
                "kind": "answer",
                "sentences": [
                    { "text": "Launch moved.", "citations": [chunk_id] },
                    { "text": "It is in March.", "citations": citations },
                ]
            })
        };
        let ok = preview(&app, answer(serde_json::json!([chunk_id]))).unwrap();
        assert_eq!(
            ok["text"],
            "Launch moved. [plan.txt] It is in March. [plan.txt]"
        );
        // A chunk reindexed away since the answer, and a sentence sent with no citation at all.
        for citations in [serde_json::json!([chunk_id + 1000]), serde_json::json!([])] {
            let err = preview(&app, answer(citations)).expect_err("uncited sentence");
            assert_eq!(err["code"], "source_not_found", "got {err}");
        }
    }

    #[test]
    fn a_copy_never_reads_a_disabled_folder() {
        let (app, _db_dir, chunk_id) = app_with_plan("The launch date moved to March.");
        sql(&app, "UPDATE folders SET enabled = 0");
        for source in [
            serde_json::json!({ "kind": "citation", "chunkId": chunk_id, "before": 0, "after": 0 }),
            serde_json::json!({
                "kind": "answer",
                "sentences": [{ "text": "Launch moved.", "citations": [chunk_id] }]
            }),
        ] {
            let err = preview(&app, source).expect_err("disabled folder");
            assert_eq!(err["code"], "source_not_found", "got {err}");
        }
    }

    #[test]
    fn quick_search_can_turn_air_gap_on_but_never_off() {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (_dir, db) = storage::db::tests::temp_db();
        let guard = Arc::new(security::airgap::AirGapGuard::load(&db).unwrap());
        guard.set_enabled(&db, false).unwrap();
        app.manage(net::Client::new(guard.clone()).unwrap());
        app.manage(Arc::new(db));
        let quick = window(&app, "quick-search");
        let run = |command: serde_json::Value| {
            invoke_with(
                &quick,
                "run_palette_command",
                tauri::ipc::InvokeBody::Json(serde_json::json!({ "command": command })),
            )
        };
        run(serde_json::json!({ "kind": "air_gap_on" })).unwrap();
        assert!(guard.is_enabled());
        // Turning it off from the popup that renders document text is not a command at all.
        run(serde_json::json!({ "kind": "air_gap", "on": false })).expect_err("no such command");
        run(serde_json::json!({ "kind": "air_gap_settings" })).unwrap();
        assert!(guard.is_enabled());
        let db = app.state::<Arc<storage::db::Db>>();
        assert!(security::airgap::AirGapGuard::saved_on(&db));
    }

    #[test]
    fn a_link_shows_its_qr_code_while_a_download_lifts_air_gap() {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (_dir, db) = storage::db::tests::temp_db();
        let guard = Arc::new(security::airgap::AirGapGuard::load(&db).unwrap());
        app.manage(net::Client::new(guard.clone()).unwrap());
        app.manage(Arc::new(db));
        let db = app.state::<Arc<storage::db::Db>>();
        let _lift = guard.lift(&db);
        assert!(!guard.is_enabled(), "the download may go out");
        let link = |w: &str, cmd: &str, args: serde_json::Value| {
            invoke_with(&window(&app, w), cmd, tauri::ipc::InvokeBody::Json(args))
                .unwrap()
                .deserialize::<serde_json::Value>()
                .unwrap()
        };
        // Air-Gap is saved ON, so neither link may open the browser.
        let guide = link("onboarding", "open_airgap_guide", serde_json::json!({}));
        assert_eq!(guide["kind"], "qr", "got {guide}");
        let sponsor = link(
            "settings",
            "open_sponsor",
            serde_json::json!({ "channel": 0 }),
        );
        assert_eq!(sponsor["kind"], "qr", "got {sponsor}");
    }

    #[test]
    fn context_counts_from_the_webview_cannot_overflow() {
        let (app, _db_dir, chunk_id) = app_with_plan("The launch date moved to March.");
        let p = preview(
            &app,
            serde_json::json!({
                "kind": "citation", "chunkId": chunk_id, "before": u32::MAX, "after": 1
            }),
        )
        .unwrap();
        assert_eq!(p["text"], "[plan.txt] \"The launch date moved to March.\"");
    }

    /// Overwrites the clipboard, so it runs only on request.
    #[test]
    #[ignore]
    fn commit_copy_masks_what_reaches_the_clipboard() {
        let (app, _db_dir, chunk_id) = app_with_plan("Send it to jane.doe@example.com today.");
        let quick = window(&app, "quick-search");
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({
            "source": { "kind": "citation", "chunkId": chunk_id, "before": 0, "after": 0 },
            "masked": true,
            "keep": [],
        }));
        let n = invoke_with(&quick, "commit_copy", body)
            .unwrap()
            .deserialize::<u32>()
            .unwrap();
        assert_eq!(n, 1);
        let clip = std::process::Command::new("/usr/bin/pbpaste")
            .env("LANG", "en_US.UTF-8")
            .output()
            .unwrap();
        let clip = String::from_utf8(clip.stdout).unwrap();
        assert!(!clip.contains("jane.doe@example.com"), "got {clip}");
        assert!(clip.contains("[REDACTED:"), "got {clip}");
        assert!(clip.starts_with("[plan.txt"), "got {clip}");
    }

    /// An indexed `<tmp>/Notes/plan.txt` next to `<tmp>/outside/secret.txt`, in a mock app.
    fn indexed_app() -> (
        tauri::App<MockRuntime>,
        tempfile::TempDir,
        tempfile::TempDir,
        std::path::PathBuf,
    ) {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (db_dir, db) = storage::db::tests::temp_db();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(dir.path().join("outside")).unwrap();
        std::fs::write(root.join("plan.txt"), "The launch date moved to March.").unwrap();
        std::fs::write(dir.path().join("outside/secret.txt"), "secret").unwrap();
        ingest::pipeline::index_folder_once(
            &db,
            &ingest::parser::ParserRegistry::new(),
            &root,
            &ingest::chunker::ChunkerConfig::default(),
            &ingest::chunker::CharApprox,
            &rag::embedder::FakeEmbedder,
        )
        .unwrap();
        app.manage(Arc::new(db));
        let root = root.canonicalize().unwrap();
        (app, db_dir, dir, root)
    }

    fn sql(app: &tauri::App<MockRuntime>, stmt: &str) {
        app.state::<Arc<storage::db::Db>>()
            .write(|c| c.execute(stmt, []))
            .unwrap();
    }

    #[test]
    fn open_source_rejects_a_row_that_points_outside_its_folder() {
        let (app, _db_dir, _dir, root) = indexed_app();
        std::os::unix::fs::symlink(root.join("../outside/secret.txt"), root.join("link.txt"))
            .unwrap();
        let quick = window(&app, "quick-search");
        let chunk: i64 = app
            .state::<Arc<storage::db::Db>>()
            .read(|c| c.query_row("SELECT id FROM chunks", [], |r| r.get(0)))
            .unwrap();
        let outside = root.join("../outside/secret.txt").canonicalize().unwrap();
        // Each tampered row names a file that exists, so only the scope check stops it.
        for rel in [
            "../outside/secret.txt".to_owned(),
            outside.to_str().unwrap().to_owned(),
            "link.txt".to_owned(),
        ] {
            sql(&app, &format!("UPDATE documents SET rel_path = '{rel}'"));
            for mode in ["open", "reveal"] {
                let body = tauri::ipc::InvokeBody::Json(
                    serde_json::json!({ "chunkId": chunk, "mode": mode }),
                );
                let err = invoke_with(&quick, "open_source", body).expect_err("tampered row");
                assert_eq!(err["code"], "source_not_found", "{rel} {mode}: {err}");
            }
        }
        // A tampered folder root is outside too, because the document's path no longer resolves.
        sql(&app, "UPDATE documents SET rel_path = 'plan.txt'");
        sql(&app, "UPDATE folders SET path = '/nonexistent-root'");
        let body =
            tauri::ipc::InvokeBody::Json(serde_json::json!({ "chunkId": chunk, "mode": "open" }));
        let err = invoke_with(&quick, "open_source", body).expect_err("missing root");
        assert_eq!(err["code"], "source_not_found", "got {err}");
    }

    #[test]
    fn folder_panel_commands() {
        let (app, _db_dir, _dir, _root) = indexed_app();
        app.manage(
            net::Client::new(Arc::new(
                security::airgap::AirGapGuard::load(&app.state::<Arc<storage::db::Db>>()).unwrap(),
            ))
            .unwrap(),
        );
        app.manage(rag::hybrid::SearchService::new(
            Arc::new(rag::embedder::FakeEmbedder),
            Box::new(rag::hybrid::NoopReranker),
        ));
        let (main, settings, quick) = (
            window(&app, "main"),
            window(&app, "settings"),
            window(&app, "quick-search"),
        );
        let json = |v: serde_json::Value| tauri::ipc::InvokeBody::Json(v);
        let call = |w: &WebviewWindow<MockRuntime>, cmd: &str, v: serde_json::Value| {
            invoke_with(w, cmd, json(v))
                .unwrap()
                .deserialize::<serde_json::Value>()
                .unwrap()
        };
        let hits = || {
            call(&quick, "search", serde_json::json!({ "query": "launch" }))["hits"]
                .as_array()
                .unwrap()
                .len()
        };
        let folder = call(&main, "list_folders", serde_json::json!({}))[0].clone();
        assert_eq!(folder["enabled"], true);
        assert_eq!(hits(), 1);

        // Disabled: kept, but out of search; enabled again: back.
        for (on, expected) in [(false, 0), (true, 1)] {
            call(
                &main,
                "set_folder_enabled",
                serde_json::json!({ "id": folder["id"], "enabled": on }),
            );
            assert_eq!(
                call(&main, "list_folders", serde_json::json!({}))[0]["enabled"],
                on
            );
            assert_eq!(hits(), expected);
        }

        sql(
            &app,
            "UPDATE documents SET status = 'error', error_code = 'encrypted'",
        );
        let failed = call(
            &main,
            "list_failed_documents",
            serde_json::json!({ "folderId": folder["id"] }),
        );
        assert_eq!(failed[0]["relPath"], "plan.txt");
        assert_eq!(failed[0]["reason"], "encrypted");
        // Without the model there is no queue to retry with.
        let doc = failed[0]["docId"].clone();
        let err = invoke_with(
            &main,
            "retry_document",
            json(serde_json::json!({ "docId": doc })),
        )
        .expect_err("no queue");
        assert_eq!(err["code"], "model_missing", "got {err}");

        let saved = call(
            &settings,
            "set_exclude_patterns",
            serde_json::json!({ "patterns": "drafts/\n*.tmp" }),
        );
        assert_eq!(saved["excludePatterns"], "drafts/\n*.tmp");
        assert_eq!(
            call(&main, "get_settings", serde_json::json!({}))["excludePatterns"],
            "drafts/\n*.tmp"
        );

        // No queue yet: the schedule is saved and read back, with no current state.
        let night = serde_json::json!({
            "mode": "paused",
            "allowedHours": { "startMinute": 1320, "endMinute": 420 },
            "lowPower": "one_worker",
        });
        let status = call(
            &settings,
            "set_schedule",
            serde_json::json!({ "settings": night }),
        );
        assert_eq!(status["settings"], night);
        assert!(status["current"].is_null());
        assert_eq!(
            call(&main, "get_schedule", serde_json::json!({}))["settings"],
            night
        );
        let mut empty = night.clone();
        empty["allowedHours"]["endMinute"] = 1320.into();
        let err = invoke_with(
            &settings,
            "set_schedule",
            json(serde_json::json!({ "settings": empty })),
        )
        .expect_err("empty range");
        assert_eq!(err["code"], "schedule_invalid", "got {err}");
        assert_eq!(
            call(&main, "get_schedule", serde_json::json!({}))["settings"],
            night
        );
    }

    #[test]
    fn set_air_gap_persists_and_get_settings_reads_it() {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (_dir, db) = storage::db::tests::temp_db();
        let guard = Arc::new(security::airgap::AirGapGuard::load(&db).unwrap());
        app.manage(net::Client::new(guard).unwrap());
        app.manage(Arc::new(db));
        let settings = window(&app, "settings");
        let net = app.state::<net::Client>();
        let db = app.state::<Arc<storage::db::Db>>();
        assert!(net.guard().is_enabled());

        for on in [false, true] {
            let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "enabled": on }));
            assert!(invoke_with(&settings, "set_air_gap", body).is_ok());
            assert_eq!(net.guard().is_enabled(), on);
            let reloaded = security::airgap::AirGapGuard::load(&db).unwrap();
            assert_eq!(reloaded.is_enabled(), on);
            let settings = invoke(&settings, "get_settings").unwrap();
            let settings = settings.deserialize::<serde_json::Value>().unwrap();
            assert_eq!(settings["airGap"], on);
            // No plugin in the mock app, so nothing is registered.
            assert_eq!(settings["shortcut"], desktop::DEFAULT_SHORTCUT);
            assert_eq!(settings["shortcutRegistered"], false);
        }
    }

    #[test]
    fn sponsor_banner_shows_once_and_air_gap_on_gives_only_a_qr() {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (_dir, db) = storage::db::tests::temp_db();
        let guard = Arc::new(security::airgap::AirGapGuard::load(&db).unwrap());
        app.manage(net::Client::new(guard).unwrap());
        app.manage(Arc::new(db));
        let (main, settings) = (window(&app, "main"), window(&app, "settings"));
        let call = |cmd: &str, args: serde_json::Value| {
            invoke_with(
                if cmd == "dismiss_sponsor_banner" {
                    &main
                } else {
                    &settings
                },
                cmd,
                tauri::ipc::InvokeBody::Json(args),
            )
            .unwrap()
            .deserialize::<serde_json::Value>()
            .unwrap()
        };
        let banner = || call("get_settings", serde_json::json!({}))["sponsorBanner"].clone();
        let db = app.state::<Arc<storage::db::Db>>();
        let net = app.state::<net::Client>();

        for _ in 0..99 {
            db.increment_search_count().unwrap();
        }
        assert_eq!(banner(), false);
        db.increment_search_count().unwrap();
        assert_eq!(banner(), true);
        assert_eq!(banner(), true, "stays until dismissed");
        let after = call("dismiss_sponsor_banner", serde_json::json!({}));
        assert_eq!(after["sponsorBanner"], false);
        for _ in 0..200 {
            db.increment_search_count().unwrap();
        }
        assert_eq!(banner(), false, "never shows again");

        // Air-Gap is on by default: a QR comes back, and no request is made.
        assert!(net.guard().is_enabled());
        for channel in 0..brand::SPONSOR_URLS.len() {
            let link = call("open_sponsor", serde_json::json!({ "channel": channel }));
            assert_eq!(link["kind"], "qr", "got {link}");
            assert_eq!(link["url"], brand::SPONSOR_URLS[channel]);
        }
        assert_eq!(net.call_count(), 0);

        assert_eq!(
            call("get_settings", serde_json::json!({}))["piiWarning"],
            true
        );
        let s = call("set_pii_warning", serde_json::json!({ "on": false }));
        assert_eq!(s["piiWarning"], false);
        let s = call("set_pii_warning", serde_json::json!({ "on": true }));
        assert_eq!(s["piiWarning"], true);

        // Every theme is open to everyone.
        let s = call("set_theme", serde_json::json!({ "theme": "terminal" }));
        assert_eq!(s["theme"], "terminal");

        let s = call("set_accent", serde_json::json!({ "accent": "brand" }));
        assert_eq!(s["accent"], "brand");
        let a = call("get_appearance", serde_json::json!({}));
        assert_eq!(
            (a["theme"].as_str(), a["accent"].as_str()),
            (Some("terminal"), Some("brand"))
        );
        assert_eq!(a["textSize"], "default");
        let s = call("set_text_size", serde_json::json!({ "size": "large" }));
        assert_eq!(s["textSize"], "large");
        let a = call("get_appearance", serde_json::json!({}));
        assert_eq!(a["textSize"], "large");
        assert!(a["reduceTransparency"].is_boolean(), "got {a}");
    }

    #[test]
    fn a_hundred_documents_show_the_milestone_banner_until_dismissed() {
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (_dir, db) = storage::db::tests::temp_db();
        let guard = Arc::new(security::airgap::AirGapGuard::load(&db).unwrap());
        app.manage(net::Client::new(guard).unwrap());
        app.manage(Arc::new(db));
        let main = window(&app, "main");
        let banner = |cmd: &str, args: serde_json::Value| {
            invoke_with(&main, cmd, tauri::ipc::InvokeBody::Json(args))
                .unwrap()
                .deserialize::<serde_json::Value>()
                .unwrap()["sponsorBanner"]
                .clone()
        };
        sql(
            &app,
            "INSERT INTO folders(id, path, added_at, status) VALUES (1, '/f', 0, 'ready')",
        );
        for i in 0..100 {
            sql(&app, &format!("INSERT INTO documents(folder_id, rel_path, ext, status) VALUES (1, 'd{i}', 'txt', 'indexed')"));
        }
        assert_eq!(banner("get_settings", serde_json::json!({})), true);
        assert_eq!(
            banner("dismiss_sponsor_banner", serde_json::json!({})),
            false
        );
        assert_eq!(banner("get_settings", serde_json::json!({})), false);
    }
}
