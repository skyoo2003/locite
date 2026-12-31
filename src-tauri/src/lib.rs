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
use tracing_subscriber::EnvFilter;

/// Shared by `run()` and the tests so both see the same handlers and setup.
fn builder<R: Runtime>(b: tauri::Builder<R>) -> tauri::Builder<R> {
    b.invoke_handler(tauri::generate_handler![
        commands::search,
        commands::cancel_rerank,
        commands::ask,
        commands::cancel_ask,
        commands::end_ask_session,
        commands::open_source,
        commands::source_view,
        commands::read_source_bytes,
        commands::preview_copy,
        commands::commit_copy,
        commands::expand_context,
        commands::related_docs,
        commands::recent_docs,
        commands::suggested_docs,
        commands::opened_before,
        commands::favorites,
        commands::set_favorite,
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
        commands::folder_skips,
        commands::folder_skipped_files,
        commands::set_folder_index_datasets,
        commands::retry_document,
        commands::retry_scans,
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
        commands::set_open_history,
        commands::set_query_history,
        commands::clear_history,
        commands::set_open_method,
        commands::get_open_method,
        commands::set_accent,
        commands::set_text_size,
        commands::get_appearance,
        commands::dismiss_sponsor_banner,
        commands::open_sponsor,
        commands::list_models,
        commands::download_model,
        commands::cancel_model_download,
        commands::set_model,
        commands::import_model_file,
        commands::pack_preview,
        commands::export_pack_markdown,
        commands::check_for_update,
        commands::install_update,
        commands::export_diagnostics,
        commands::delete_all_indexes,
        commands::get_about,
        commands::read_legal_text,
        commands::open_settings,
        commands::set_menu_context,
    ])
    // No window is granted a dialog permission. Only `add_watched_folder` opens the picker.
    .plugin(tauri_plugin_dialog::init())
    // No window is granted an updater permission either. `update.rs` fetches through `net::Client`.
    .plugin(tauri_plugin_updater::Builder::new().build())
    .manage(update::Pending::default())
    .on_window_event(desktop::on_window_event)
    .setup(|app| {
        let log_dir = app.path().app_log_dir()?;
        init_tracing(&log_dir)?;
        diagnostics::install_panic_hook(log_dir.join(diagnostics::CRASH_DIR));
        let labels: Vec<String> = app.webview_windows().into_keys().collect();
        tracing::info!(?labels, "app started");
        let db = open_storage(&app.path().app_data_dir()?)
            .unwrap_or_else(|e| desktop::exit_storage_failed(&e));
        let db = Arc::new(db);
        let guard = Arc::new(
            security::airgap::AirGapGuard::load(&db)
                .unwrap_or_else(|e| desktop::exit_storage_failed(&e)),
        );
        let air_gap = guard.is_enabled();
        app.manage(net::Client::new(guard)?);
        app.manage(db.clone());
        // Before `desktop::setup` shows a window, so none paints in the system's appearance first.
        commands::get_appearance(app.state())
            .theme
            .apply_native(app.handle());
        desktop::setup(app.handle(), &db, air_gap)?;
        appearance::watch_system(app.handle().clone());
        app.manage(rag::models::ModelManager::new(
            app.path().app_data_dir()?.join("models"),
        ));
        app.manage(commands::Asks::default());
        app.manage(rag::conversation::Sessions::default());
        desktop::watch_lock(app.handle().clone());
        load_model(app.handle());
        tracing::info!("app ready");
        Ok(())
    })
}

/// Loads the first installed embedding model off the main thread, then starts search and
/// indexing. While it loads, `search` waits for it. With no model, or if loading fails, both start
/// without one: search is by keyword only, and indexing leaves the vectors for later (ADR-092).
/// Called at startup and after a model install, which puts the model into the running services;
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
        let spec = active_embedding(&models, &db);
        let model = spec.and_then(|spec| load_embedder(&models, &db, spec));
        let loaded = model.is_some();
        if !loaded {
            tracing::info!("no embedding model in use; search is by keyword only");
            if let Err(e) = db.start_without_model() {
                tracing::warn!(error = %e, "library not marked as having no vectors");
            }
        }
        start_services(&app, &db, model);
        if !loaded {
            models.release_embedder_load();
            // An install that finished meanwhile found the load claimed and left it to this one.
            if spec.is_none() && active_embedding(&models, &db).is_some() {
                load_model(&app);
            }
        }
    });
}

/// The model, with the stored vectors checked against it. None when it does not load.
fn load_embedder(
    models: &rag::models::ModelManager,
    db: &storage::db::Db,
    spec: &rag::embedder::ModelSpec,
) -> Option<rag::embedder::CandleEmbedder> {
    use rag::embedder::Embedder;
    // A panic in candle must release the claim too, or every search would wait out MODEL_LOAD_WAIT.
    let loaded =
        std::panic::catch_unwind(|| rag::embedder::CandleEmbedder::load(models.dir(), spec.id));
    let e = match loaded {
        Ok(Ok(e)) => e,
        Ok(Err(e)) => {
            // RagError messages carry no paths.
            tracing::warn!(error = %e, "embedding model not loaded");
            return None;
        }
        Err(_) => {
            // The panic hook already saved a crash report without the message.
            tracing::warn!("embedding model load panicked");
            return None;
        }
    };
    // Before search has it, so no query meets a table of another width. A changed model clears
    // every hash, so the next scan reindexes everything.
    if let Err(err) = db.sync_embedding_model(e.model_id(), e.dim()) {
        tracing::warn!(error = %err, "embedding model check failed");
        return None;
    }
    Some(e)
}

/// Starts search and indexing, or puts a model just installed into the ones that run without.
fn start_services<R: Runtime>(
    app: &AppHandle<R>,
    db: &Arc<storage::db::Db>,
    model: Option<rag::embedder::CandleEmbedder>,
) {
    if let Some(slot) = app.try_state::<Arc<rag::embedder::EmbedderSlot>>() {
        let Some(model) = model else { return };
        slot.set(model);
        if let Some(queue) = app.try_state::<Arc<ingest::queue::IndexQueue>>() {
            queue.embedder_ready();
        }
        // Reads again what another model had indexed before it was removed; else finds no change.
        let watcher = app.try_state::<ingest::watcher::FolderWatcher>();
        for folder in db.folders().unwrap_or_default() {
            if let Err(e) = ingest::watcher::rescan_folder(db, watcher.as_deref(), folder.id) {
                tracing::warn!(error = %e, "folder not scanned for the new model");
            }
        }
        tracing::info!("embedding model in use; search is by keyword and meaning");
        return;
    }
    let slot = Arc::new(rag::embedder::EmbedderSlot::default());
    if let Some(model) = model {
        slot.set(model);
    }
    app.manage(slot.clone());
    app.manage(rag::hybrid::SearchService::new(
        slot.clone(),
        Box::new(rag::hybrid::NoopReranker),
    ));
    start_indexing(app, db.clone(), slot);
    // Search answers in fused order until the reranker is in; a failure keeps that order.
    if let Err(e) = load_reranker(app) {
        tracing::warn!(error = %e, "reranker not loaded; results keep the fused order");
    }
}

/// Where `set_model` saves the user's pick for each role (ADR-079).
pub(crate) fn choice_setting(kind: rag::models::ModelKind) -> &'static str {
    use rag::models::ModelKind;
    match kind {
        ModelKind::Embedding => "embedding_model_choice",
        ModelKind::Reranker => "reranker_choice",
        ModelKind::Llm => "llm_choice",
        ModelKind::Vision => "vision_choice",
    }
}

/// The saved reranker choice that turns reranking off.
pub(crate) const RERANKER_OFF: &str = "off";
/// The saved vision choice that keeps the system OCR.
pub(crate) const VISION_SYSTEM: &str = "system";

/// The model of a role to load: the user's pick while it is installed, otherwise the first
/// installed one of that kind in catalog order.
fn active_of(
    models: &rag::models::ModelManager,
    db: &storage::db::Db,
    kind: rag::models::ModelKind,
) -> Option<&'static str> {
    let chosen = db.setting(choice_setting(kind)).ok().flatten();
    let mut installed = rag::models::ids(kind).filter(|id| models.is_installed(id));
    installed
        .clone()
        .find(|id| Some(*id) == chosen.as_deref())
        .or_else(|| installed.next())
}

/// The installed reranker search uses: the chosen one, else the first installed, unless the
/// user turned reranking off.
pub(crate) fn active_reranker(
    models: &rag::models::ModelManager,
    db: &storage::db::Db,
) -> Option<&'static str> {
    use rag::models::ModelKind;
    let off = db
        .setting(choice_setting(ModelKind::Reranker))
        .ok()
        .flatten();
    if off.as_deref() == Some(RERANKER_OFF) {
        return None;
    }
    active_of(models, db, ModelKind::Reranker)
}

/// The answer model questions and Compare use: any catalog `llm` entry loads (ADR-079).
pub(crate) fn active_llm(
    models: &rag::models::ModelManager,
    db: &storage::db::Db,
) -> Option<&'static str> {
    use rag::models::ModelKind;
    active_of(models, db, ModelKind::Llm)
}

/// The vision model that reads page images, only when the user picked it and it is installed.
/// Unlike the other roles there is no fallback: downloading one never replaces the system OCR.
pub(crate) fn active_vision(
    models: &rag::models::ModelManager,
    db: &storage::db::Db,
) -> Option<&'static str> {
    let chosen = db
        .setting(choice_setting(rag::models::ModelKind::Vision))
        .ok()
        .flatten()?;
    rag::models::ids(rag::models::ModelKind::Vision)
        .find(|id| *id == chosen && models.is_installed(id))
}

/// The picked vision model, which reads pages in the app. `None` leaves them to the system
/// OCR in the parse helpers.
fn page_reader<R: Runtime>(
    app: &AppHandle<R>,
    db: &storage::db::Db,
) -> Option<Arc<dyn ingest::ocr::OcrEngine>> {
    let picked = app
        .try_state::<rag::models::ModelManager>()
        .and_then(|m| active_vision(&m, db).map(|id| (m.dir().to_owned(), id)));
    if let Some((dir, id)) = picked {
        match rag::vision::VisionReader::new(&dir, id) {
            Ok(r) => return Some(Arc::new(r)),
            Err(e) => tracing::warn!(error = %e, "vision model not usable; using the system OCR"),
        }
    }
    None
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

/// The embedding model to load: the user's pick while it is installed, otherwise the first
/// installed model in ADR-013 order.
pub(crate) fn active_embedding(
    models: &rag::models::ModelManager,
    db: &storage::db::Db,
) -> Option<&'static rag::embedder::ModelSpec> {
    let id = active_of(models, db, rag::models::ModelKind::Embedding)?;
    rag::embedder::MODELS.iter().find(|s| s.id == id)
}

/// Starts the index queue and the folder watcher, which rescans every present folder.
/// Runs on a blocking thread.
fn start_indexing<R: Runtime>(
    app: &AppHandle<R>,
    db: Arc<storage::db::Db>,
    embedder: Arc<rag::embedder::EmbedderSlot>,
) {
    use ingest::queue::{IndexQueue, QueueConfig, Services, PROGRESS_EVENT};
    // A changed layout algorithm clears the hashes of documents with tables the same way.
    if let Err(e) = db.sync_layout_version(ingest::layout::LAYOUT_VERSION) {
        tracing::warn!(error = %e, "layout version check failed; indexing is off");
        return;
    }
    let vision = page_reader(app, &db);
    let reader = app
        .try_state::<rag::models::ModelManager>()
        .and_then(|m| active_vision(&m, &db))
        .unwrap_or(ingest::ocr::system_reader());
    // Another page reader means every PDF and image is read again (ADR-082).
    if let Err(e) = db.sync_page_reader(reader) {
        tracing::warn!(error = %e, "page reader check failed; indexing is off");
        return;
    }
    let svc = Services {
        db: db.clone(),
        registry: ingest::parser::ParserRegistry::full(
            &pdfium_path(),
            ingest::isolate::HelperCommand::app(&pdfium_path()),
            vision,
        ),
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
    let (bg_db, bg_queue) = (db.clone(), queue.clone());
    // Writes the related-documents profiles (ADR-055), reference edges, and keyword bigrams that
    // indexing did not, a few at a time.
    let backfill = std::thread::Builder::new()
        .name("doc-terms".into())
        .spawn(move || loop {
            let idle = std::time::Duration::from_secs(30);
            if bg_queue.progress().paused {
                std::thread::sleep(idle);
                continue;
            }
            let terms = bg_db.refresh_stale_doc_terms(16).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "document profile backfill failed");
                0
            });
            let refs = bg_db.refresh_stale_refs(16).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "reference backfill failed");
                0
            });
            // Bigrams for a library indexed before ADR-091. Small batches keep the writer lock short.
            let grams = bg_db.backfill_grams(64).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "bigram backfill failed");
                0
            });
            if terms + refs + grams == 0 {
                std::thread::sleep(idle);
            }
        });
    if let Err(e) = backfill {
        tracing::warn!(error = %e, "document profile backfill did not start");
    }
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

/// Logs to daily files in `dir`. Public for the privacy audit test.
pub fn init_tracing(dir: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let log = diagnostics::DailyLog::open(dir)?;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // try_init, because a subscriber may already be set (tests build the app more than once).
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(log))
        .try_init();
    Ok(())
}

pub fn run() {
    let mut context = tauri::generate_context!();
    // The data, log, and config folders all come from this identifier.
    context.config_mut().identifier = brand::RUN_BUNDLE_ID.into();
    let Ok(app) = builder(tauri::Builder::default()).build(context) else {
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
        if let tauri::RunEvent::Exit = _event {
            if let Some(s) = _app.try_state::<rag::conversation::Sessions>() {
                s.clear();
            }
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

    #[cfg(debug_assertions)]
    #[test]
    fn debug_builds_never_share_the_release_library_or_key() {
        assert_eq!(brand::RUN_BUNDLE_ID, brand::DEV_BUNDLE_ID);
        assert_eq!(brand::RUN_KEYCHAIN_SERVICE, brand::DEV_KEYCHAIN_SERVICE);
        assert_ne!(brand::DEV_BUNDLE_ID, brand::BUNDLE_ID);
        assert_ne!(brand::DEV_KEYCHAIN_SERVICE, brand::KEYCHAIN_SERVICE);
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
            "folder_skips",
            "folder_skipped_files",
            "set_folder_index_datasets",
            "set_exclude_patterns",
            "set_schedule",
            "set_air_gap",
            "set_shortcut",
            "set_theme",
            "set_pii_warning",
            "set_open_history",
            "set_query_history",
            "clear_history",
            "set_open_method",
            "get_open_method",
            "set_accent",
            "set_text_size",
            "open_sponsor",
            "list_models",
            "download_model",
            "cancel_model_download",
            "set_model",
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
            "source_view",
            "read_source_bytes",
            "related_docs",
            "recent_docs",
            "suggested_docs",
            "opened_before",
            "favorites",
            "set_favorite",
            "get_open_method",
            "preview_copy",
            "commit_copy",
            "pack_preview",
            "export_pack_markdown",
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
            "folder_skips",
            "folder_skipped_files",
            "set_folder_index_datasets",
            "retry_document",
            "retry_scans",
            "set_exclude_patterns",
            "get_schedule",
            "set_schedule",
            "set_theme",
            "set_pii_warning",
            "set_open_history",
            "set_query_history",
            "clear_history",
            "set_open_method",
            "source_view",
            "read_source_bytes",
            "related_docs",
            "recent_docs",
            "suggested_docs",
            "opened_before",
            "favorites",
            "set_favorite",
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
            "set_model",
            "import_model_file",
            "check_for_update",
            "install_update",
        ] {
            assert_acl_denied(invoke(&quick, cmd));
        }
        // Packs are exported from the library alone. This fails before any Db or save panel.
        let empty = tauri::ipc::InvokeBody::Json(serde_json::json!({
            "request": { "chunkIds": [], "title": "", "note": "", "maskPii": true,
                         "includeFileNames": false },
        }));
        let err = invoke_with(&main, "export_pack_markdown", empty).expect_err("no items");
        assert_eq!(err["code"], "pack_request_invalid", "got {err}");
        for cmd in ["pack_preview", "export_pack_markdown"] {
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
            "export_pack_markdown",
            "set_pii_warning",
            "set_open_history",
            "set_query_history",
            "clear_history",
            "set_open_method",
            "get_open_method",
            "source_view",
            "read_source_bytes",
            "related_docs",
            "recent_docs",
            "suggested_docs",
            "opened_before",
            "favorites",
            "set_favorite",
            "expand_context",
            "check_for_update",
            "install_update",
            "set_model",
            "open_sponsor",
            "open_settings",
            "get_air_gap",
            "parse_filter",
            "suggest_filters",
            "run_palette_command",
            "cancel_rerank",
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
        // Questions come from quick search and the library's Ask page; only Ask has sessions.
        for cmd in ["ask", "cancel_ask", "end_ask_session"] {
            for w in [&settings, &onboarding] {
                assert_acl_denied(invoke(w, cmd));
            }
        }
        assert_acl_denied(invoke(&quick, "end_ask_session"));
        let session = || tauri::ipc::InvokeBody::Json(serde_json::json!({ "sessionId": "s" }));
        if let Err(e) = invoke_with(&main, "end_ask_session", session()) {
            assert!(!e.to_string().contains("not allowed"), "got {e}");
        }
        let cancel = tauri::ipc::InvokeBody::Json(serde_json::json!({ "askId": 1 }));
        if let Err(e) = invoke_with(&main, "cancel_ask", cancel) {
            assert!(!e.to_string().contains("not allowed"), "got {e}");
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
        let method = invoke(&quick, "get_open_method").unwrap();
        assert_eq!(method.deserialize::<String>().unwrap(), "viewer");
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
        let doc = tauri::ipc::InvokeBody::Json(serde_json::json!({ "docId": 1 }));
        let err = invoke_with(&main, "related_docs", doc).expect_err("no document 1");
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
        db.set_setting(choice_setting(rag::models::ModelKind::Embedding), second)
            .unwrap();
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
        db.set_setting(choice_setting(rag::models::ModelKind::Reranker), second)
            .unwrap();
        assert_eq!(active(), Some(second));
        db.set_setting(
            choice_setting(rag::models::ModelKind::Reranker),
            RERANKER_OFF,
        )
        .unwrap();
        assert_eq!(active(), None);
    }

    #[test]
    fn only_a_picked_and_installed_vision_model_replaces_the_system_ocr() {
        let (_dir, db) = storage::db::tests::temp_db();
        let models_dir = tempfile::tempdir().unwrap();
        let models = rag::models::ModelManager::new(models_dir.path().into());
        let id = rag::models::ids(rag::models::ModelKind::Vision)
            .next()
            .unwrap();
        for f in &rag::models::find(id).unwrap().files {
            let path = models_dir.path().join(id).join(&f.name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::File::create(path)
                .unwrap()
                .set_len(f.size)
                .unwrap();
        }
        assert_eq!(active_vision(&models, &db), None, "installed is not picked");
        db.set_setting(choice_setting(rag::models::ModelKind::Vision), id)
            .unwrap();
        assert_eq!(active_vision(&models, &db), Some(id));
        db.set_setting(
            choice_setting(rag::models::ModelKind::Vision),
            VISION_SYSTEM,
        )
        .unwrap();
        assert_eq!(active_vision(&models, &db), None);
        db.set_setting(choice_setting(rag::models::ModelKind::Vision), id)
            .unwrap();
        std::fs::remove_dir_all(models_dir.path().join(id)).unwrap();
        assert_eq!(
            active_vision(&models, &db),
            None,
            "a removed pick is the system OCR"
        );
    }

    #[test]
    fn the_picked_answer_model_answers_while_it_is_installed() {
        let (_dir, db) = storage::db::tests::temp_db();
        let models_dir = tempfile::tempdir().unwrap();
        let models = rag::models::ModelManager::new(models_dir.path().into());
        let active = || active_llm(&models, &db);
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
        let llms: Vec<_> = rag::models::ids(rag::models::ModelKind::Llm).collect();
        let [first, second, ..] = llms[..] else {
            panic!("the catalog offers one answer model");
        };
        install(second);
        assert_eq!(active(), Some(second));
        install(first);
        assert_eq!(active(), Some(first), "no pick: catalog order");
        db.set_setting(choice_setting(rag::models::ModelKind::Llm), second)
            .unwrap();
        assert_eq!(active(), Some(second));
        std::fs::remove_dir_all(models_dir.path().join(second)).unwrap();
        assert_eq!(active(), Some(first), "a removed pick falls back");
    }

    #[test]
    fn the_app_registry_indexes_pdfs_and_images() {
        // v0.1.0 indexed only txt, md, and docx, because the app never registered these parsers.
        let pdfium = pdfium_path();
        let reg = ingest::parser::ParserRegistry::full(
            &pdfium,
            ingest::isolate::HelperCommand::app(&pdfium),
            None,
        );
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
    fn a_deeper_order_goes_only_to_the_window_that_typed_and_names_its_search() {
        use rag::hybrid::{Candidate, Reranker, SearchService, RERANKED_EVENT};
        /// Marks the top n as scored, which is all `refine` looks at.
        struct Scores;
        impl Reranker for Scores {
            fn rerank(
                &self,
                _: &str,
                c: &mut Vec<Candidate>,
                n: usize,
                _: &dyn Fn() -> bool,
            ) -> Result<(), rag::error::RagError> {
                c.iter_mut().take(n).for_each(|c| c.reranked = true);
                Ok(())
            }
        }
        let app = builder(mock_builder())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let (_db_dir, db) = storage::db::tests::temp_db();
        let folder = db.upsert_folder("/f", "f").unwrap();
        for i in 0..7 {
            rag::hybrid::tests::add_doc(
                &db,
                folder,
                &format!("{i}.txt"),
                &[&format!("launch date {i}")],
                &rag::embedder::FakeEmbedder,
            );
        }
        app.manage(Arc::new(db));
        app.manage(SearchService::new(
            Arc::new(rag::embedder::FakeEmbedder),
            Box::new(Scores),
        ));
        let quick = window(&app, "quick-search");
        let main = window(&app, "main");
        let (tx, events) = std::sync::mpsc::channel();
        for w in [&quick, &main] {
            let (tx, label) = (tx.clone(), w.label().to_string());
            w.listen(RERANKED_EVENT, move |e| {
                let v: serde_json::Value = serde_json::from_str(e.payload()).unwrap();
                tx.send((label.clone(), v)).unwrap();
            });
        }
        let search = |body: serde_json::Value| {
            invoke_with(&quick, "search", tauri::ipc::InvokeBody::Json(body)).unwrap();
        };
        // No number, no deeper pass: onboarding searches this way.
        search(serde_json::json!({ "query": "launch" }));
        search(serde_json::json!({ "query": "launch date", "searchId": 7 }));
        let (label, payload) = events
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(label, "quick-search");
        assert_eq!(payload["searchId"], 7);
        assert_eq!(payload["hits"].as_array().unwrap().len(), 7);
        assert!(events
            .recv_timeout(std::time::Duration::from_millis(200))
            .is_err());
    }

    #[test]
    fn stop_a_newer_compare_and_closing_the_window_each_stop_a_running_compare() {
        use std::sync::mpsc::{channel, Receiver, Sender};
        use std::sync::Mutex;
        /// Holds the first query until the test lets it go, so the compare is still searching.
        struct Held(Sender<()>, Mutex<Option<Receiver<()>>>);
        impl rag::embedder::Embedder for Held {
            fn dim(&self) -> usize {
                rag::embedder::FakeEmbedder.dim()
            }
            fn model_id(&self) -> &str {
                "held"
            }
            fn embed_passages(&self, t: &[&str]) -> Result<Vec<Vec<f32>>, rag::error::RagError> {
                rag::embedder::FakeEmbedder.embed_passages(t)
            }
            fn embed_query(&self, t: &str) -> Result<Vec<f32>, rag::error::RagError> {
                let held = self.1.lock().unwrap().take();
                if let Some(go) = held {
                    self.0.send(()).unwrap();
                    go.recv().unwrap();
                }
                rag::embedder::FakeEmbedder.embed_query(t)
            }
        }
        fn compare(
            w: &WebviewWindow<MockRuntime>,
            ask_id: u32,
        ) -> Result<tauri::ipc::InvokeResponseBody, serde_json::Value> {
            let body = serde_json::json!({
                "askId": ask_id, "query": "launch date", "summarizeAnyway": false,
            });
            invoke_with(w, "compare", tauri::ipc::InvokeBody::Json(body))
        }
        type Stop = fn(&WebviewWindow<MockRuntime>);
        let stops: [(&str, Stop); 3] = [
            ("Stop", |w| {
                let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "askId": 1 }));
                let running = invoke_with(w, "cancel_ask", body).unwrap();
                assert!(running.deserialize::<bool>().unwrap(), "was running");
            }),
            ("a newer compare", |w| {
                compare(w, 2).unwrap();
            }),
            ("closing", |w| desktop::close_windows(w.app_handle())),
        ];
        for (name, stop) in stops {
            let app = builder(mock_builder())
                .build(tauri::generate_context!(test = true))
                .unwrap();
            let (_db_dir, db) = storage::db::tests::temp_db();
            let folder = db.upsert_folder("/f", "f").unwrap();
            for f in ["a.txt", "b.txt"] {
                let text = [f, "launch date"].join(" ");
                rag::hybrid::tests::add_doc(&db, folder, f, &[&text], &rag::embedder::FakeEmbedder);
            }
            let ((entered, searching), (go, gate)) = (channel(), channel());
            app.manage(Arc::new(db));
            app.manage(commands::Asks::default());
            app.manage(rag::hybrid::SearchService::new(
                Arc::new(Held(entered, Mutex::new(Some(gate)))),
                Box::new(rag::hybrid::NoopReranker),
            ));
            let main = window(&app, "main");
            let first = main.clone();
            let running = std::thread::spawn(move || compare(&first, 1));
            searching.recv().unwrap();
            stop(&main);
            go.send(()).unwrap();
            let err = running.join().unwrap().expect_err(name);
            assert_eq!(err["code"], "answer_cancelled", "{name}: got {err}");
            // Nothing is left running, whatever its number.
            assert!(compare(&main, 0).is_ok(), "{name}: the next one runs");
        }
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
        indexed_app_with(
            &ingest::parser::ParserRegistry::new(),
            &[("plan.txt", b"The launch date moved to March.")],
        )
    }

    /// `files` indexed with `registry` in `<tmp>/Notes`, next to `<tmp>/outside/secret.txt`.
    fn indexed_app_with(
        registry: &ingest::parser::ParserRegistry,
        files: &[(&str, &[u8])],
    ) -> (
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
        for (name, bytes) in files {
            std::fs::write(root.join(name), bytes).unwrap();
        }
        std::fs::write(dir.path().join("outside/secret.txt"), "secret").unwrap();
        ingest::pipeline::index_folder_once(
            &db,
            registry,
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

    fn view(
        w: &WebviewWindow<MockRuntime>,
        chunk: i64,
    ) -> Result<serde_json::Value, serde_json::Value> {
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "chunkId": chunk }));
        invoke_with(w, "source_view", body).map(|r| r.deserialize().unwrap())
    }

    fn source_bytes(
        w: &WebviewWindow<MockRuntime>,
        chunk: i64,
    ) -> Result<Vec<u8>, serde_json::Value> {
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "chunkId": chunk }));
        invoke_with(w, "read_source_bytes", body).map(|r| match r {
            tauri::ipc::InvokeResponseBody::Raw(bytes) => bytes,
            tauri::ipc::InvokeResponseBody::Json(_) => panic!("expected raw bytes"),
        })
    }

    /// `(id, text)` of each chunk whose text holds every one of `needles`, in order.
    fn chunks_with(app: &tauri::App<MockRuntime>, needles: &[&str]) -> Vec<(i64, String)> {
        let all: Vec<(i64, String)> = app
            .state::<Arc<storage::db::Db>>()
            .read(|c| {
                c.prepare("SELECT id, text FROM chunks ORDER BY id")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect()
            })
            .unwrap();
        all.into_iter()
            .filter(|(_, t)| needles.iter().all(|n| t.contains(n)))
            .collect()
    }

    fn sha_hex(bytes: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// A file just over the viewer's cap, sparse so it takes no disk.
    fn too_large(path: &std::path::Path) {
        let f = std::fs::File::create(path).unwrap();
        f.set_len(ingest::parser::MAX_FILE_BYTES + 1).unwrap();
    }

    #[test]
    fn text_view_marks_the_chunk_until_the_file_changes() {
        let md = "# 머리말\n\n소개 문단 😀 입니다. Nothing here yet.\n\n## Launch\n\nThe launch 🚀 date moved to 3월, after the 가나다 review.\n";
        let (app, _db_dir, _dir, root) = indexed_app_with(
            &ingest::parser::ParserRegistry::new(),
            &[("plan.md", md.as_bytes())],
        );
        let main = window(&app, "main");
        let [(chunk, chunk_text)] = chunks_with(&app, &["launch"]).try_into().unwrap();

        let v = view(&main, chunk).unwrap();
        assert_eq!(
            (&v["kind"], &v["fileName"], &v["stale"]),
            (&"text".into(), &"plan.md".into(), &false.into())
        );
        let block = |body: serde_json::Value| serde_json::json!({ "quote": 0, "indent": 0, "marker": null, "body": body });
        let run = |text: &str, cited: bool| {
            serde_json::json!({
                "text": text, "bold": false, "italic": false, "code": false, "cited": cited
            })
        };
        let heading = |level: u8, text: &str| {
            block(serde_json::json!({
                "kind": "heading", "level": level, "runs": [run(text, false)]
            }))
        };
        let paragraph = |text: &str, cited: bool| {
            block(serde_json::json!({ "kind": "paragraph", "runs": [run(text, cited)] }))
        };
        let launch = "The launch 🚀 date moved to 3월, after the 가나다 review.";
        assert_eq!(chunk_text, launch);
        let intro = "소개 문단 😀 입니다. Nothing here yet.";
        assert_eq!(
            v["blocks"],
            serde_json::json!([
                heading(1, "머리말"),
                paragraph(intro, false),
                heading(2, "Launch"),
                paragraph(launch, true),
            ])
        );
        assert_eq!(v["scrollTo"], serde_json::Value::Null);
        // A text file has no bytes to draw.
        let err = source_bytes(&main, chunk).expect_err("text");
        assert_eq!(err["code"], "internal", "got {err}");

        std::fs::write(root.join("plan.md"), format!("Added on top.\n\n{md}")).unwrap();
        let v = view(&main, chunk).unwrap();
        assert_eq!((&v["stale"], &v["scrollTo"]), (&true.into(), &3.into()));
        assert_eq!(
            v["blocks"],
            serde_json::json!([
                paragraph("Added on top.", false),
                heading(1, "머리말"),
                paragraph(intro, false),
                heading(2, "Launch"),
                paragraph(launch, false),
            ])
        );

        too_large(&root.join("plan.md"));
        let err = view(&main, chunk).expect_err("over the cap");
        assert_eq!(err["code"], "source_too_large", "got {err}");
    }

    #[test]
    fn related_docs_profiles_an_older_document_and_lists_its_neighbour() {
        let (app, _db_dir, _dir, _root) = indexed_app_with(
            &ingest::parser::ParserRegistry::new(),
            &[
                ("a.txt", b"The indemnity schedule covers the vendor."),
                ("b.txt", b"An indemnity schedule for the landlord."),
            ],
        );
        let main = window(&app, "main");
        // As if indexed before profiles existed: the subject's row is written on the call.
        sql(&app, "DELETE FROM doc_terms");
        let doc: i64 = app
            .state::<Arc<storage::db::Db>>()
            .read(|c| {
                c.query_row(
                    "SELECT id FROM documents WHERE rel_path = 'a.txt'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        let ask = |doc: i64| {
            let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "docId": doc, "k": 0 }));
            invoke_with(&main, "related_docs", body)
        };
        // b.txt has no row yet, so nothing is related so far.
        let got = ask(doc)
            .unwrap()
            .deserialize::<serde_json::Value>()
            .unwrap();
        assert_eq!(got, serde_json::json!([]));
        app.state::<Arc<storage::db::Db>>()
            .refresh_stale_doc_terms(16)
            .unwrap();
        let got = ask(doc)
            .unwrap()
            .deserialize::<serde_json::Value>()
            .unwrap();
        assert_eq!(got.as_array().unwrap().len(), 1, "k is at least 1: {got}");
        assert_eq!(got[0]["fileName"], "b.txt");
        assert_eq!(got[0]["sameFolder"], true);
        assert_eq!(
            got[0]["sharedTerms"],
            serde_json::json!(["indemnity", "schedule"])
        );
        sql(&app, "UPDATE folders SET enabled = 0");
        assert_eq!(
            ask(doc).expect_err("folder off")["code"],
            "source_not_found"
        );
    }

    #[test]
    fn every_window_hears_when_a_folder_is_turned_off_or_removed() {
        let (app, _db_dir, _dir, _root) = indexed_app();
        let settings = window(&app, "settings");
        let (tx, rx) = std::sync::mpsc::channel();
        app.listen_any("folders://changed", move |_| {
            let _ = tx.send(());
        });
        let heard = || rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok();
        let folders = invoke(&settings, "list_folders")
            .unwrap()
            .deserialize::<serde_json::Value>()
            .unwrap();
        let id = folders[0]["id"].clone();
        let off = serde_json::json!({ "id": id, "enabled": false });
        invoke_with(
            &settings,
            "set_folder_enabled",
            tauri::ipc::InvokeBody::Json(off),
        )
        .unwrap();
        assert!(heard(), "turned off");
        let gone = serde_json::json!({ "id": id });
        invoke_with(
            &settings,
            "remove_watched_folder",
            tauri::ipc::InvokeBody::Json(gone),
        )
        .unwrap();
        assert!(heard(), "removed");
    }

    #[test]
    fn open_source_in_app_sends_the_chunk_and_terms_to_the_library() {
        let (app, _db_dir, _dir, _root) = indexed_app();
        let quick = window(&app, "quick-search");
        let [(chunk, _)] = chunks_with(&app, &["launch"]).try_into().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        app.listen_any("viewer://open", move |e| {
            tx.send(e.payload().to_owned()).unwrap();
        });
        let body = tauri::ipc::InvokeBody::Json(
            serde_json::json!({ "chunkId": chunk, "mode": "in_app", "terms": ["launch"] }),
        );
        invoke_with(&quick, "open_source", body).unwrap();
        let payload: serde_json::Value =
            serde_json::from_str(&rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap())
                .unwrap();
        assert_eq!(
            payload,
            serde_json::json!({ "chunkId": chunk, "terms": ["launch"] })
        );
    }

    #[test]
    fn an_opened_document_is_listed_until_the_history_is_cleared_or_turned_off() {
        let (app, _db_dir, _dir, root) = indexed_app();
        app.manage(
            net::Client::new(Arc::new(
                security::airgap::AirGapGuard::load(&app.state::<Arc<storage::db::Db>>()).unwrap(),
            ))
            .unwrap(),
        );
        let (main, settings) = (window(&app, "main"), window(&app, "settings"));
        let [(chunk, _)] = chunks_with(&app, &["launch"]).try_into().unwrap();
        let call = |w: &WebviewWindow<MockRuntime>, cmd: &str, args: serde_json::Value| {
            invoke_with(w, cmd, tauri::ipc::InvokeBody::Json(args))
                .map(|r| r.deserialize::<serde_json::Value>().unwrap())
        };
        let open = || {
            let args = serde_json::json!({ "chunkId": chunk, "mode": "in_app" });
            call(&main, "open_source", args)
        };
        let recent = || call(&main, "recent_docs", serde_json::json!({})).unwrap();
        let none = serde_json::json!([]);
        assert_eq!(recent(), none);
        open().unwrap();
        assert_eq!(recent()[0]["fileName"], "plan.txt");
        assert_eq!(recent()[0]["chunkId"], chunk);
        assert_eq!(recent()[0]["changedSince"], false);
        call(&settings, "clear_history", serde_json::json!({})).unwrap();
        assert_eq!(recent(), none);

        open().unwrap();
        let on = || {
            call(&settings, "get_settings", serde_json::json!({})).unwrap()["openHistory"].clone()
        };
        assert_eq!(on(), true);
        let off = serde_json::json!({ "on": false });
        let s = call(&settings, "set_open_history", off).unwrap();
        assert_eq!(s["openHistory"], false);
        assert_eq!(recent(), none);
        open().unwrap();
        assert_eq!(recent(), none);

        let s = call(
            &settings,
            "set_open_history",
            serde_json::json!({ "on": true }),
        )
        .unwrap();
        assert_eq!(s["openHistory"], true);
        std::fs::remove_file(root.join("plan.txt")).unwrap();
        open().expect_err("the file is gone");
        assert_eq!(recent(), none);
    }

    #[test]
    fn a_repeated_search_lists_what_was_opened_from_it_only_while_search_history_is_on() {
        let (app, _db_dir, _dir, root) = indexed_app();
        app.manage(
            net::Client::new(Arc::new(
                security::airgap::AirGapGuard::load(&app.state::<Arc<storage::db::Db>>()).unwrap(),
            ))
            .unwrap(),
        );
        let (main, settings) = (window(&app, "main"), window(&app, "settings"));
        let quick = window(&app, "quick-search");
        let [(chunk, _)] = chunks_with(&app, &["launch"]).try_into().unwrap();
        let call = |w: &WebviewWindow<MockRuntime>, cmd: &str, args: serde_json::Value| {
            invoke_with(w, cmd, tauri::ipc::InvokeBody::Json(args))
                .map(|r| r.deserialize::<serde_json::Value>().unwrap())
        };
        let open = |w, query: Option<&str>| {
            let args = serde_json::json!({ "chunkId": chunk, "mode": "in_app", "query": query });
            call(w, "open_source", args)
        };
        let before = |query: &str| {
            let docs = call(
                &main,
                "opened_before",
                serde_json::json!({ "query": query }),
            )
            .unwrap();
            let names = docs.as_array().unwrap().iter();
            names
                .map(|d| d["fileName"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let switch = |on: bool| {
            let args = serde_json::json!({ "on": on });
            call(&settings, "set_query_history", args).unwrap()["queryHistory"].clone()
        };
        let s = call(&settings, "get_settings", serde_json::json!({})).unwrap();
        assert_eq!(s["queryHistory"], false, "off by default");
        open(&main, Some("launch date")).unwrap();
        assert_eq!(switch(true), true);
        assert!(before("launch date").is_empty(), "nothing from before");

        open(&main, None).unwrap();
        open(&quick, Some("Launch  Date")).unwrap();
        assert_eq!(before(" launch date"), ["plan.txt"]);
        assert!(before("launch").is_empty());
        call(&settings, "clear_history", serde_json::json!({})).unwrap();
        assert!(before("launch date").is_empty());

        open(&main, Some("launch date")).unwrap();
        assert_eq!(switch(false), false);
        assert_eq!(switch(true), true);
        assert!(
            before("launch date").is_empty(),
            "turning it off deleted it"
        );

        std::fs::remove_file(root.join("plan.txt")).unwrap();
        open(&main, Some("launch date")).expect_err("the file is gone");
        let kept: i64 = app
            .state::<Arc<storage::db::Db>>()
            .read(|c| c.query_row("SELECT count(*) FROM query_opens", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(kept, 0, "an open that failed is not kept");
    }

    #[test]
    fn a_favorite_suggests_a_similar_document_and_says_which_it_is_similar_to() {
        let (app, _db_dir, _dir, _root) = indexed_app_with(
            &ingest::parser::ParserRegistry::new(),
            &[
                ("plan.txt", b"The launch date moved to March."),
                ("notes.txt", b"Launch party notes for March."),
            ],
        );
        let main = window(&app, "main");
        let list = || {
            let none = tauri::ipc::InvokeBody::Json(serde_json::json!({}));
            invoke_with(&main, "suggested_docs", none)
                .unwrap()
                .deserialize::<serde_json::Value>()
                .unwrap()
        };
        assert_eq!(list(), serde_json::json!([]));
        let [(chunk, _)] = chunks_with(&app, &["moved"]).try_into().unwrap();
        let doc = view(&main, chunk).unwrap()["docId"].as_i64().unwrap();
        let db = app.state::<Arc<storage::db::Db>>();
        db.set_favorite(storage::db::DocId(doc), true, 1).unwrap();
        db.refresh_stale_doc_terms(10).unwrap();
        let got = list();
        assert_eq!(got.as_array().unwrap().len(), 1);
        assert_eq!(got[0]["fileName"], "notes.txt");
        assert_eq!(
            got[0]["sharedTerms"],
            serde_json::json!(["launch", "march"])
        );
        assert_eq!(got[0]["seedName"], "plan.txt");
        assert_eq!(got[0]["seedIsFavorite"], true);
    }

    #[test]
    fn a_favorite_is_listed_until_it_is_unmarked_and_survives_clear_history() {
        let (app, _db_dir, _dir, _root) = indexed_app();
        let (main, settings) = (window(&app, "main"), window(&app, "settings"));
        let [(chunk, _)] = chunks_with(&app, &["launch"]).try_into().unwrap();
        let doc = view(&main, chunk).unwrap()["docId"].clone();
        let call = |w: &WebviewWindow<MockRuntime>, cmd: &str, args: serde_json::Value| {
            invoke_with(w, cmd, tauri::ipc::InvokeBody::Json(args))
                .map(|r| r.deserialize::<serde_json::Value>().unwrap())
        };
        let set = |doc: &serde_json::Value, on: bool| {
            let args = serde_json::json!({ "docId": doc, "on": on });
            call(&main, "set_favorite", args)
        };
        let list = || call(&main, "favorites", serde_json::json!({})).unwrap();
        let none = serde_json::json!([]);
        assert_eq!(list(), none);
        set(&doc, true).unwrap();
        call(&settings, "clear_history", serde_json::json!({})).unwrap();
        assert_eq!(list()[0]["docId"], doc);
        assert_eq!(list()[0]["chunkId"], chunk);
        assert_eq!(list()[0]["fileName"], "plan.txt");
        set(&doc, false).unwrap();
        assert_eq!(list(), none);
        let err = set(&serde_json::json!(999), true).expect_err("no such document");
        assert_eq!(err["code"], "source_not_found", "got {err}");
    }

    #[test]
    fn pdf_view_carries_the_indexed_hash_so_an_edit_shows() {
        use ingest::pdf::tests::{build, parser, text};
        let bytes = build(&[&|d, p| {
            text(
                d,
                p,
                72.0,
                760.0,
                "Page one. The quick brown fox jumps over the lazy dog",
                12.0,
            )
        }]);
        let registry = ingest::parser::ParserRegistry::new().with_parser(
            Some(ingest::pdf::PDF_MAGIC),
            parser(Arc::new(ingest::ocr::NoopOcr)),
        );
        let (app, _db_dir, _dir, root) = indexed_app_with(&registry, &[("doc.pdf", &bytes)]);
        let main = window(&app, "main");
        let [(chunk, _)] = chunks_with(&app, &["quick brown"]).try_into().unwrap();

        let v = view(&main, chunk).unwrap();
        assert_eq!((&v["kind"], &v["page"]), (&"pdf".into(), &1.into()));
        assert_eq!(v["sha256"], sha_hex(&bytes));
        let rects: Vec<[f32; 4]> = serde_json::from_value(v["rects"].clone()).unwrap();
        assert!(!rects.is_empty() && rects[0][1] < 0.15, "{rects:?}");
        assert_eq!(source_bytes(&main, chunk).unwrap(), bytes);

        // Edited after indexing: the indexed hash stays, so the bytes no longer match it.
        let mut edited = bytes.clone();
        edited.extend_from_slice(b"\n%edited\n");
        std::fs::write(root.join("doc.pdf"), &edited).unwrap();
        let v = view(&main, chunk).unwrap();
        let now = source_bytes(&main, chunk).unwrap();
        assert_eq!(now, edited);
        assert_eq!(v["sha256"], sha_hex(&bytes));
        assert_ne!(v["sha256"], sha_hex(&now));

        too_large(&root.join("doc.pdf"));
        let err = source_bytes(&main, chunk).expect_err("over the cap");
        assert_eq!(err["code"], "source_too_large", "got {err}");
    }

    /// The DoD: a scanned contract indexed through OCR highlights a clause where the scan
    /// shows it, on an upright page and on a page stored with /Rotate 90. With
    /// `LOCITE_VIEWER_FIXTURE=1` it also writes the PDF and its views for the UI harness.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_scanned_contract_highlights_the_clause_where_it_was_drawn() {
        use ingest::pdf::tests::{parser, scanned_contract, CONTRACT_PAGE_1, CONTRACT_PAGE_2};
        const TOL: f32 = 0.01;
        let (bytes, drawn) = scanned_contract();
        let registry = ingest::parser::ParserRegistry::new().with_parser(
            Some(ingest::pdf::PDF_MAGIC),
            parser(Arc::new(ingest::ocr::VisionOcr)),
        );
        let (app, _db_dir, _dir, _root) = indexed_app_with(&registry, &[("contract.pdf", &bytes)]);
        let main = window(&app, "main");
        let head = |line: &str| line.chars().take(24).collect::<String>();
        let mut views = Vec::new();
        for (page, paras, clause, elsewhere) in [
            (1, CONTRACT_PAGE_1, 7, Some(1)),
            (2, CONTRACT_PAGE_2, 2, None),
        ] {
            let lines: Vec<String> = paras[clause].iter().map(|l| head(l)).collect();
            let needles: Vec<&str> = lines.iter().map(String::as_str).collect();
            let found = chunks_with(&app, &needles);
            let (chunk, _) = found
                .first()
                .unwrap_or_else(|| panic!("page {page}: no chunk"));
            let v = view(&main, *chunk).unwrap();
            assert_eq!((&v["kind"], &v["page"]), (&"pdf".into(), &page.into()));
            let rects: Vec<[f32; 4]> = serde_json::from_value(v["rects"].clone()).unwrap();
            let line_box = |text: &str| {
                drawn[page - 1]
                    .iter()
                    .find(|l| l.text.starts_with(&head(text)))
                    .unwrap_or_else(|| panic!("{text:?} not drawn"))
                    .bbox
            };
            for line in paras[clause] {
                let l = line_box(line);
                assert!(
                    rects.iter().any(|r| r[0] <= l[0] + TOL
                        && r[1] <= l[1] + TOL
                        && r[2] >= l[2] - TOL
                        && r[3] >= l[3] - TOL),
                    "page {page}: {line:?} drawn at {l:?}, rects {rects:?}"
                );
            }
            // No box floats off the text: each starts on a drawn line's top and ends on one's bottom.
            let on = |v: f32, edge: usize| {
                drawn[page - 1]
                    .iter()
                    .any(|l| (l.bbox[edge] - v).abs() < TOL)
            };
            for r in &rects {
                assert!(
                    on(r[1], 1) && on(r[3], 3),
                    "page {page}: {r:?} is off the lines"
                );
            }
            if let Some(other) = elsewhere {
                for line in paras[other] {
                    let l = line_box(line);
                    let (cx, cy) = ((l[0] + l[2]) / 2.0, (l[1] + l[3]) / 2.0);
                    assert!(
                        !rects
                            .iter()
                            .any(|r| r[0] <= cx && cx <= r[2] && r[1] <= cy && cy <= r[3]),
                        "page {page}: clause {other} is not in the chunk, yet lit: {rects:?}"
                    );
                }
            }
            views.push(v);
        }
        if std::env::var_os("LOCITE_VIEWER_FIXTURE").is_some() {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/dev/fixtures");
            std::fs::write(dir.join("scanned-contract.pdf"), &bytes).unwrap();
            let json = serde_json::to_string_pretty(&views).unwrap();
            std::fs::write(dir.join("scanned-contract.json"), json + "\n").unwrap();
        }
    }

    #[test]
    fn open_source_rejects_a_row_that_points_outside_its_folder() {
        let (app, _db_dir, _dir, root) = indexed_app();
        std::os::unix::fs::symlink(root.join("../outside/secret.txt"), root.join("link.txt"))
            .unwrap();
        let quick = window(&app, "quick-search");
        let main = window(&app, "main");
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
            for mode in ["open", "reveal", "in_app"] {
                let body = tauri::ipc::InvokeBody::Json(
                    serde_json::json!({ "chunkId": chunk, "mode": mode }),
                );
                let err = invoke_with(&quick, "open_source", body).expect_err("tampered row");
                assert_eq!(err["code"], "source_not_found", "{rel} {mode}: {err}");
            }
            for cmd in ["source_view", "read_source_bytes"] {
                let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "chunkId": chunk }));
                let err = invoke_with(&main, cmd, body).expect_err("tampered row");
                assert_eq!(err["code"], "source_not_found", "{rel} {cmd}: {err}");
            }
        }
        // A tampered folder root is outside too, because the document's path no longer resolves.
        sql(&app, "UPDATE documents SET rel_path = 'plan.txt'");
        sql(&app, "UPDATE folders SET path = '/nonexistent-root'");
        let body =
            tauri::ipc::InvokeBody::Json(serde_json::json!({ "chunkId": chunk, "mode": "open" }));
        let err = invoke_with(&quick, "open_source", body).expect_err("missing root");
        assert_eq!(err["code"], "source_not_found", "got {err}");
        let recorded: i64 = app
            .state::<Arc<storage::db::Db>>()
            .read(|c| c.query_row("SELECT count(*) FROM doc_opens", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(recorded, 0, "an open that failed is not kept");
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
        let bad = json(serde_json::json!({ "patterns": "drafts/\n{invalid" }));
        let err = invoke_with(&settings, "set_exclude_patterns", bad).expect_err("bad line");
        assert_eq!(err["code"], "exclude_pattern_invalid", "got {err}");
        assert_eq!(err["message"], "line 2 is not a gitignore pattern");
        assert_eq!(
            call(&main, "get_settings", serde_json::json!({}))["excludePatterns"],
            "drafts/\n*.tmp"
        );
        let cleared = call(
            &settings,
            "set_exclude_patterns",
            serde_json::json!({ "patterns": "" }),
        );
        assert_eq!(cleared["excludePatterns"], "");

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
        assert_eq!(
            call("get_settings", serde_json::json!({}))["openMethod"],
            "viewer"
        );
        let s = call("set_open_method", serde_json::json!({ "method": "app" }));
        assert_eq!(s["openMethod"], "app");
        assert_eq!(
            call("get_settings", serde_json::json!({}))["openMethod"],
            "app"
        );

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
