// SPDX-License-Identifier: GPL-3.0-or-later
//! Walks a folder and compares it with the DB by stat to decide what to index, reindex, and
//! delete.
//! Reads only directory entries and metadata, never file content.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::WalkBuilder;

use super::dataset;
use super::error::PipelineError;
use super::hash;
use super::parser::{ParserRegistry, MAX_FILE_BYTES};
use crate::storage::db::Db;
use crate::storage::documents::SkipReason;

/// Where the walk collects the excluded files it does not enter.
type Excluded = Option<Arc<Mutex<Vec<PathBuf>>>>;

/// Always excluded, in gitignore syntax. A trailing `/` matches directories only.
pub const DEFAULT_EXCLUDES: &[&str] = &[
    "*.tmp",
    "~$*",
    ".DS_Store",
    "*.part",
    "node_modules/",
    ".git/",
    "target/",
    "build/",
    "dist/",
    "*.app/",
];

/// Settings key for the user's exclude patterns: gitignore lines, one per line.
pub const EXCLUDES_SETTING: &str = "exclude_patterns";

const MAX_DEPTH: usize = 32;

/// Relative paths under the folder root, ready to become index jobs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScanPlan {
    /// Not in the DB, or never indexed (pending, error, or cleared by a model change).
    pub new: Vec<String>,
    /// Indexed, but the stat changed. The hash decides whether it really reindexes.
    pub reindex: Vec<String>,
    /// In the DB but not seen, or now skipped. Empty unless `complete`.
    pub delete: Vec<String>,
    /// Includes indexed files that are now cloud-only: their chunks stay as they are.
    pub unchanged: usize,
    /// Files not read, and why. Files inside an excluded directory are not walked, so they
    /// are not listed.
    pub skipped: Vec<(String, SkipReason)>,
    /// Entries the walk could not read.
    pub failed: usize,
    /// No read errors, so every unseen document is really gone.
    pub complete: bool,
}

/// Walks `root` (canonical) without following symlinks, skipping hidden entries, then diffs
/// the files against `folder_id`'s documents and stores the ones it will not read, with their
/// reason. Reads only metadata, so a cloud-only file is never downloaded. Documents are only
/// listed for deletion after a walk with no read errors, so an unreadable subfolder never
/// wipes its documents.
pub fn scan(
    db: &Db,
    registry: &ParserRegistry,
    folder_id: i64,
    root: &Path,
) -> Result<ScanPlan, PipelineError> {
    scan_with(db, registry, folder_id, root, &|_, md| is_cloud_only(md))
}

/// Whether a file's bytes are only in the cloud, so that reading it would download it, such
/// as an iCloud Drive or OneDrive file after "Remove Download". Metadata only: `md` must come
/// from a stat, which never downloads.
pub fn is_cloud_only(md: &std::fs::Metadata) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        dataless_flags(md.st_flags())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        cloud_only_attributes(md.file_attributes())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = md;
        false
    }
}

/// macOS `st_flags`: `SF_DATALESS` marks a file whose bytes a file provider fetches on read.
pub fn dataless_flags(st_flags: u32) -> bool {
    const SF_DATALESS: u32 = 0x4000_0000;
    st_flags & SF_DATALESS != 0
}

/// Windows file attributes: a cloud-files placeholder recalls its data on read or open, and an
/// offline file is on remote storage.
pub fn cloud_only_attributes(attributes: u32) -> bool {
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    attributes
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

/// A walked regular file, not yet sorted.
struct Seen {
    rel: String,
    md: std::fs::Metadata,
}

/// `scan` with `cloud_only` in place of `is_cloud_only`, so tests can mark files as cloud-only,
/// which no script can make.
pub fn scan_with(
    db: &Db,
    registry: &ParserRegistry,
    folder_id: i64,
    root: &Path,
    cloud_only: &dyn Fn(&Path, &std::fs::Metadata) -> bool,
) -> Result<ScanPlan, PipelineError> {
    let excludes = filter(db, root)?.excludes;
    let index_datasets = db.folder(folder_id)?.is_some_and(|f| f.index_datasets);
    let mut known: HashMap<String, Option<hash::FileStat>> = db
        .folder_documents(folder_id)?
        .into_iter()
        .map(|(_, rel, stat)| (rel, stat))
        .collect();
    let mut plan = ScanPlan {
        complete: true,
        ..ScanPlan::default()
    };
    let excluded = Arc::new(Mutex::new(Vec::new()));
    let mut files = Vec::new();
    for entry in walk(root, excludes, Some(excluded.clone())) {
        let Ok(entry) = entry else {
            plan.failed += 1;
            continue;
        };
        // Symlinks are not followed, so a link is never `is_file` here.
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(root)
            .ok()
            .and_then(|r| r.to_str());
        match (rel, entry.metadata()) {
            (Some(rel), Ok(md)) => files.push(Seen {
                rel: rel.to_owned(),
                md,
            }),
            _ => plan.failed += 1,
        }
    }
    plan.complete = plan.failed == 0;
    let datasets = if index_datasets {
        HashSet::new()
    } else {
        dataset_dirs(&files)
    };
    for Seen { rel, md } in files {
        let path = root.join(&rel);
        let skip = match skip_reason(registry, &path, &md, datasets.contains(parent(&rel))) {
            Some(reason) => Some(reason),
            None if cloud_only(&path, &md) => {
                // Indexed before it was evicted: its chunks stay, whatever its stat says now.
                if let Some(Some(_)) = known.remove(&rel) {
                    plan.unchanged += 1;
                    continue;
                }
                Some(SkipReason::CloudOnly)
            }
            None => None,
        };
        if let Some(reason) = skip {
            plan.skipped.push((rel, reason));
            continue;
        }
        let Ok(stat) = hash::stat_of(&md) else {
            plan.failed += 1;
            plan.complete = false;
            continue;
        };
        let queued = match known.remove(&rel) {
            None | Some(None) => &mut plan.new,
            Some(Some(prev)) if prev == stat => {
                plan.unchanged += 1;
                continue;
            }
            Some(Some(_)) => &mut plan.reindex,
        };
        queued.push(rel);
    }
    if plan.complete {
        plan.delete = known.into_keys().collect();
    }
    let excluded = std::mem::take(&mut *excluded.lock().unwrap_or_else(|e| e.into_inner()));
    plan.skipped.extend(excluded.into_iter().filter_map(|p| {
        Some((
            p.strip_prefix(root).ok()?.to_str()?.to_owned(),
            SkipReason::Excluded,
        ))
    }));
    db.record_skipped(folder_id, &plan.skipped, plan.complete)?;
    Ok(plan)
}

/// Why `scan` skips a listed file before its cloud-only check, or `None` to index it. The one
/// rule `scan` and the watcher share.
fn skip_reason(
    registry: &ParserRegistry,
    path: &Path,
    md: &std::fs::Metadata,
    in_dataset: bool,
) -> Option<SkipReason> {
    if !supported(registry, path) {
        Some(SkipReason::Unsupported)
    } else if in_dataset {
        Some(SkipReason::MachineNamedSet)
    } else if md.len() > MAX_FILE_BYTES {
        Some(SkipReason::TooLarge)
    } else {
        None
    }
}

/// The directory part of a relative path, `""` at the root.
fn parent(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Directories whose own files `dataset::is_machine_named_set` calls a dataset.
fn dataset_dirs(files: &[Seen]) -> HashSet<String> {
    let mut by_dir: HashMap<&str, Vec<&str>> = HashMap::new();
    for f in files {
        let name = f.rel.rsplit('/').next().unwrap_or(&f.rel);
        let stem = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(name);
        by_dir.entry(parent(&f.rel)).or_default().push(stem);
    }
    by_dir
        .into_iter()
        .filter(|(_, stems)| dataset::is_machine_named_set(stems))
        .map(|(dir, _)| dir.to_owned())
        .collect()
}

/// Directory listings, read once each, to tell whether a file has exactly a stored name. A stat
/// also finds it under another letter case or Unicode form on some volumes, and `canonicalize`
/// repeats the name it was asked for on exFAT and FAT.
#[derive(Default)]
pub struct Listings(HashMap<PathBuf, Option<HashSet<OsString>>>);

impl Listings {
    /// Whether every part of `rel` is listed under `root` as spelled. True when a directory on
    /// the way cannot be read or is a symlink, so a failed read never drops a document.
    pub fn has(&mut self, root: &Path, rel: &str) -> bool {
        let mut dir = root.to_path_buf();
        for name in Path::new(rel) {
            let names = self.0.entry(dir.clone()).or_insert_with(|| names_in(&dir));
            match names {
                Some(names) if !names.contains(name) => return false,
                Some(_) => dir.push(name),
                None => return true,
            }
        }
        true
    }
}

/// The names in `dir`, or `None` when it cannot be fully read or is a symlink.
fn names_in(dir: &Path) -> Option<HashSet<OsString>> {
    if dir.symlink_metadata().ok()?.is_symlink() {
        return None;
    }
    std::fs::read_dir(dir)
        .ok()?
        .map(|e| Some(e.ok()?.file_name()))
        .collect()
}

/// Files a first scan of `root` (canonical, not yet registered) would index, counted by the
/// same walk, up to `cap`. `indexed` says whether a lowercase extension has a parser.
pub fn count(
    db: &Db,
    root: &Path,
    indexed: impl Fn(&str) -> bool,
    cap: u32,
) -> Result<u32, PipelineError> {
    let excludes = filter(db, root)?.excludes;
    let mut n = 0;
    for entry in walk(root, excludes, None).flatten() {
        let is_file = entry.file_type().is_some_and(|t| t.is_file());
        let ext = entry.path().extension().and_then(|e| e.to_str());
        if is_file && ext.is_some_and(|e| indexed(&e.to_ascii_lowercase())) {
            n += 1;
            if n == cap {
                break;
            }
        }
    }
    Ok(n)
}

/// No symlinks, no hidden entries, nothing excluded; `excluded_files` collects excluded files.
fn walk(root: &Path, excludes: Gitignore, excluded_files: Excluded) -> ignore::Walk {
    WalkBuilder::new(root)
        .standard_filters(false)
        .hidden(true)
        .follow_links(false)
        .max_depth(Some(MAX_DEPTH))
        .filter_entry(move |e| {
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            let excluded = excludes.matched(e.path(), is_dir).is_ignore();
            if excluded && e.file_type().is_some_and(|t| t.is_file()) {
                if let Some(files) = &excluded_files {
                    files
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(e.path().to_path_buf());
                }
            }
            !excluded
        })
        .build()
}

/// What `scan` does with one regular file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    /// Hidden, or inside an excluded directory: the walk never sees it.
    Unlisted,
    Skip(SkipReason),
    /// Queued, unless the pipeline finds it cloud-only.
    Index,
}

/// The rules `scan` applies to one path, for callers that see single paths (the watcher).
pub struct Filter {
    excludes: Gitignore,
}

/// Reads the user's exclude patterns for `root` (canonical).
pub fn filter(db: &Db, root: &Path) -> Result<Filter, PipelineError> {
    Ok(Filter {
        excludes: excludes(root, &db.setting(EXCLUDES_SETTING)?.unwrap_or_default())?,
    })
}

impl Filter {
    /// What `scan` would do with `path`, a regular file under `root` with metadata `md`.
    /// `in_dataset` says whether the last scan called its directory a machine-named set: that
    /// rule needs the whole directory, so only a scan finds a new set.
    pub fn file(
        &self,
        registry: &ParserRegistry,
        root: &Path,
        path: &Path,
        md: &std::fs::Metadata,
        in_dataset: bool,
    ) -> Listing {
        // The walk drops hidden entries before it applies the excludes.
        let dir_excluded = path
            .parent()
            .filter(|d| *d != root)
            .is_some_and(|d| !self.visible(root, d, true));
        if hidden(root, path) || dir_excluded {
            return Listing::Unlisted;
        }
        if self.excludes.matched(path, false).is_ignore() {
            return Listing::Skip(SkipReason::Excluded);
        }
        skip_reason(registry, path, md, in_dataset).map_or(Listing::Index, Listing::Skip)
    }

    /// Whether `scan` would walk into `path`, a directory under `root`.
    pub fn admits_dir(&self, root: &Path, path: &Path) -> bool {
        self.visible(root, path, true)
    }

    fn visible(&self, root: &Path, path: &Path, is_dir: bool) -> bool {
        !hidden(root, path)
            && !self
                .excludes
                .matched_path_or_any_parents(path, is_dir)
                .is_ignore()
    }
}

/// Outside `root`, or with a hidden component under it.
fn hidden(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root).map_or(true, |rel| {
        rel.components()
            .any(|c| c.as_os_str().as_encoded_bytes().starts_with(b"."))
    })
}

fn supported(registry: &ParserRegistry, path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| registry.supports(&e.to_ascii_lowercase()))
}

/// The 1-based number of the first line in `user` that is not a gitignore pattern.
pub fn invalid_exclude_line(user: &str) -> Option<usize> {
    let mut b = GitignoreBuilder::new("/");
    user.lines()
        .position(|line| b.add_line(None, line).is_err())
        .map(|i| i + 1)
}

/// Default excludes plus the user's lines. A user line that is not a valid glob is skipped,
/// so one typo never disables the defaults.
fn excludes(root: &Path, user: &str) -> Result<Gitignore, PipelineError> {
    let mut b = GitignoreBuilder::new(root);
    for line in DEFAULT_EXCLUDES {
        b.add_line(None, line).map_err(PipelineError::Exclude)?;
    }
    for line in user.lines() {
        let _ = b.add_line(None, line);
    }
    b.build().map_err(PipelineError::Exclude)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ingest::chunker::{CharApprox, ChunkerConfig};
    use crate::ingest::pipeline::{process_file, register_folder};
    use crate::rag::embedder::FakeEmbedder;
    use crate::storage::db::tests::temp_db;
    use std::os::unix::fs::symlink;

    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    /// Every regular file under `root`, relative, with nothing filtered.
    fn walkdir_files(root: &Path) -> Vec<String> {
        WalkBuilder::new(root)
            .standard_filters(false)
            .build()
            .flatten()
            .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
            .map(|e| {
                e.path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }

    /// Whether `dir`'s volume finds a file under another letter case. Prints when it does not,
    /// because the tests that need it then return early.
    pub(crate) fn ignores_case(dir: &Path) -> bool {
        let probe = tempfile::Builder::new()
            .prefix("probe")
            .tempfile_in(dir)
            .unwrap();
        let name = probe.path().file_name().unwrap().to_str().unwrap();
        let ignores = dir.join(name.replacen("probe", "PROBE", 1)).exists();
        if !ignores {
            println!("this volume tells letter case apart");
        }
        ignores
    }

    #[test]
    fn invalid_exclude_line_finds_the_first_bad_line() {
        assert_eq!(invalid_exclude_line(""), None);
        assert_eq!(
            invalid_exclude_line("drafts/\n*.tmp\n\n# note\n!keep.md"),
            None
        );
        assert_eq!(invalid_exclude_line("drafts/\n[ok\n{bad"), Some(3));
    }

    #[test]
    fn symlinks_are_never_followed() {
        let (_db_dir, db) = temp_db();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "secret").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/doc.txt"), "x").unwrap();
        // A cycle back to an ancestor, a link out of the folder, and a file link out of it.
        symlink(&root, root.join("a/b/loop")).unwrap();
        symlink(outside.path(), root.join("out")).unwrap();
        symlink(outside.path().join("secret.txt"), root.join("s.txt")).unwrap();
        let (folder, root) = register_folder(&db, &root).unwrap();

        let plan = scan(&db, &ParserRegistry::new(), folder, &root).unwrap();
        assert_eq!(plan.new, ["a/b/doc.txt"]);
        assert!(plan.complete);
    }

    #[test]
    fn default_and_user_excludes() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        for d in [
            "node_modules",
            "build",
            "sub/target",
            "My.app",
            "keep",
            "drafts",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in [
            "a.txt",
            "x.tmp",
            "~$lock.docx",
            "dl.txt.part",
            ".hidden.txt",
            ".DS_Store",
            "node_modules/n.txt",
            "build/b.txt",
            "sub/target/t.txt",
            "My.app/m.txt",
            "keep/k.md",
            "drafts/d.txt",
            "keep/secret.md",
            "notes.bin",
        ] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        let (folder, root) = register_folder(&db, &root).unwrap();
        db.set_setting(EXCLUDES_SETTING, "drafts/\nsecret.*\n{invalid")
            .unwrap();

        let reg = ParserRegistry::new();
        let plan = scan(&db, &reg, folder, &root).unwrap();
        assert_eq!(sorted(plan.new), ["a.txt", "keep/k.md"]);
        // Hidden files and files inside excluded directories are not listed.
        let mut skipped = plan.skipped;
        skipped.sort();
        use SkipReason::{Excluded, Unsupported};
        assert_eq!(
            skipped,
            [
                ("dl.txt.part".to_owned(), Excluded),
                ("keep/secret.md".to_owned(), Excluded),
                ("notes.bin".to_owned(), Unsupported),
                ("x.tmp".to_owned(), Excluded),
                ("~$lock.docx".to_owned(), Excluded),
            ]
        );
        assert_eq!(db.folder(folder).unwrap().unwrap().skipped, 5);
        // The watcher's filter agrees with the walk on every file.
        let filter = filter(&db, &root).unwrap();
        let (mut index, mut skip) = (Vec::new(), Vec::new());
        for rel in walkdir_files(&root) {
            let path = root.join(&rel);
            let md = std::fs::metadata(&path).unwrap();
            match filter.file(&reg, &root, &path, &md, false) {
                Listing::Index => index.push(rel),
                Listing::Skip(reason) => skip.push((rel, reason)),
                Listing::Unlisted => {}
            }
        }
        skip.sort();
        assert_eq!(sorted(index), ["a.txt", "keep/k.md"]);
        assert_eq!(skip, skipped);
        assert!(filter.admits_dir(&root, &root.join("keep")));
        for d in ["drafts", "sub/target", "My.app", ".git"] {
            assert!(!filter.admits_dir(&root, &root.join(d)), "{d}");
        }
    }

    #[test]
    fn plan_diffs_against_the_db() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        for f in ["same.txt", "edit.txt", "gone.txt"] {
            std::fs::write(dir.path().join(f), "one two").unwrap();
        }
        let (folder, root) = register_folder(&db, dir.path()).unwrap();
        let reg = ParserRegistry::new();
        for f in ["same.txt", "edit.txt", "gone.txt"] {
            let cfg = ChunkerConfig::default();
            process_file(
                &db,
                &reg,
                folder,
                &root,
                f,
                &cfg,
                &CharApprox,
                &FakeEmbedder,
            )
            .unwrap();
        }
        std::fs::write(root.join("edit.txt"), "one two three").unwrap();
        std::fs::remove_file(root.join("gone.txt")).unwrap();
        std::fs::write(root.join("fresh.txt"), "x").unwrap();

        let plan = scan(&db, &reg, folder, &root).unwrap();
        assert_eq!(
            plan,
            ScanPlan {
                new: vec!["fresh.txt".into()],
                reindex: vec!["edit.txt".into()],
                delete: vec!["gone.txt".into()],
                unchanged: 1,
                skipped: Vec::new(),
                failed: 0,
                complete: true,
            }
        );
    }

    #[test]
    fn cloud_only_flags_and_attributes() {
        assert!(dataless_flags(0x4000_0000));
        // UF_HIDDEN | UF_COMPRESSED: other flags never count.
        assert!(!dataless_flags(0x8000 | 0x20));
        assert!(!dataless_flags(0));
        for attrs in [0x0040_0000, 0x0004_0000, 0x0000_1000, 0x0040_0020] {
            assert!(cloud_only_attributes(attrs), "{attrs:#x}");
        }
        // FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_PINNED | FILE_ATTRIBUTE_UNPINNED's neighbours.
        for attrs in [0, 0x20, 0x0008_0000, 0x0010_0000 | 0x80] {
            assert!(!cloud_only_attributes(attrs), "{attrs:#x}");
        }
        // A file written here has its bytes on disk.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("here.txt"), "x").unwrap();
        assert!(!is_cloud_only(
            &std::fs::metadata(dir.path().join("here.txt")).unwrap()
        ));
    }

    #[test]
    fn cloud_only_files_are_never_queued_and_indexed_ones_stay() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        for f in ["here.txt", "cloud.txt", "evicted.txt"] {
            std::fs::write(dir.path().join(f), "one two").unwrap();
        }
        let (folder, root) = register_folder(&db, dir.path()).unwrap();
        let reg = ParserRegistry::new();
        let cfg = ChunkerConfig::default();
        process_file(
            &db,
            &reg,
            folder,
            &root,
            "evicted.txt",
            &cfg,
            &CharApprox,
            &FakeEmbedder,
        )
        .unwrap();
        // Eviction can change the stat; the indexed copy is still what the file holds.
        std::fs::write(root.join("evicted.txt"), "one two three").unwrap();
        let cloud = |p: &Path, _: &std::fs::Metadata| !p.ends_with("here.txt");
        let plan = scan_with(&db, &reg, folder, &root, &cloud).unwrap();
        assert_eq!(plan.new, ["here.txt"]);
        assert!(plan.reindex.is_empty() && plan.delete.is_empty());
        assert_eq!(plan.unchanged, 1);
        assert_eq!(
            plan.skipped,
            [("cloud.txt".to_owned(), SkipReason::CloudOnly)]
        );
        assert_eq!(
            db.skipped_files(folder, SkipReason::CloudOnly).unwrap(),
            ["cloud.txt"]
        );
        // Downloaded later: the next scan queues it, and indexing clears its row.
        let plan = scan(&db, &reg, folder, &root).unwrap();
        assert!(plan.skipped.is_empty());
        process_file(
            &db,
            &reg,
            folder,
            &root,
            "cloud.txt",
            &cfg,
            &CharApprox,
            &FakeEmbedder,
        )
        .unwrap();
        assert_eq!(db.folder(folder).unwrap().unwrap().skipped, 0);
    }

    #[test]
    fn too_large_and_dataset_files_are_skipped_by_stat_and_name() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(root.join("frames")).unwrap();
        std::fs::write(root.join("a.txt"), "x").unwrap();
        // Sparse, so the test writes no 200 MB.
        std::fs::File::create(root.join("huge.txt"))
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        for i in 0..dataset::MIN_FILES {
            std::fs::write(root.join(format!("frames/frame_{i:05}.txt")), "x").unwrap();
        }
        let (folder, root) = register_folder(&db, &root).unwrap();
        let reg = ParserRegistry::new();

        let plan = scan(&db, &reg, folder, &root).unwrap();
        assert_eq!(plan.new, ["a.txt"]);
        let counts = |plan: &ScanPlan, r| plan.skipped.iter().filter(|s| s.1 == r).count();
        assert_eq!(counts(&plan, SkipReason::TooLarge), 1);
        assert_eq!(
            counts(&plan, SkipReason::MachineNamedSet),
            dataset::MIN_FILES
        );
        assert_eq!(db.dataset_dirs(folder).unwrap(), ["frames"]);

        // Opting out indexes the set.
        db.set_folder_index_datasets(folder, true).unwrap();
        let plan = scan(&db, &reg, folder, &root).unwrap();
        assert_eq!(plan.new.len(), 1 + dataset::MIN_FILES);
        assert_eq!(
            plan.skipped,
            [("huge.txt".to_owned(), SkipReason::TooLarge)]
        );
        assert!(db.dataset_dirs(folder).unwrap().is_empty());
    }

    #[test]
    fn count_sees_what_a_first_scan_would_index() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(root.join("node_modules")).unwrap();
        for f in [
            "a.txt",
            "B.MD",
            "c.xlsx",
            ".hidden.txt",
            "node_modules/x.txt",
            "sub/d.docx",
        ] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        let reg = ParserRegistry::new();
        let indexed = |e: &str| reg.supports(e);
        assert_eq!(count(&db, &root, indexed, 100).unwrap(), 3);
        assert_eq!(count(&db, &root, indexed, 2).unwrap(), 2);

        let (folder, root) = register_folder(&db, &root).unwrap();
        assert_eq!(scan(&db, &reg, folder, &root).unwrap().new.len(), 3);
    }
}
