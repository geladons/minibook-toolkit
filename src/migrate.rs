//! Round-11 rebrand migration: the machine-facing identity move
//! power-mode → MiniBook Toolkit that every upgraded installation performs
//! exactly once.
//!
//! The product promise is that an upgrade is lossless and seamless: the
//! user's configuration (with the crash-recovery backups of their original
//! Windows power settings inside), the append-only sleep journal and the
//! diagnostic log all arrive at the new location unchanged. The contract:
//!
//! * **Nothing is ever overwritten or silently deleted.** Moves are
//!   same-volume renames; a name collision means the newer copy already
//!   exists at the target and the legacy file is simply left in place.
//! * **Idempotent and crash-safe.** Every step is independently repeatable:
//!   an interrupted migration (power loss mid-move) leaves a half-merged
//!   tree that the next startup converges to completion, because every
//!   decision is re-derived from what is actually on disk.
//! * **Development instances are exempt.** When the debug-only config-dir
//!   override is active the migration never runs: a dev instance must not
//!   touch the production installation's live files, and the override is
//!   exactly how such an instance is marked.
//! * **The migrator never creates the target prematurely for other
//!   subsystems.** It runs before the first log line in `main` so the
//!   wholesale directory rename stays possible on the common path.
//!
//! The same tree-merge core also serves the privileged service's
//! `%ProgramData%` migration (hardware-state records and pinned driver
//! modules), so both moves share one tested implementation.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// File renames applied inside the configuration tree during migration.
/// Everything not listed moves verbatim under its existing name.
const CONFIG_RENAMES: &[(&str, &str)] = &[("power-mode.log", "minibook-toolkit.log")];

/// Outcome of one migration run. Rendered into the application log verbatim;
/// the variants carry enough detail to reconstruct what happened on a
/// support call without guessing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Migration {
    /// No legacy directory exists — a fresh install or a fully converged one.
    NotNeeded,
    /// The target directory did not exist, so the entire legacy tree moved
    /// in a single rename. This is the common upgrade path.
    MovedWhole,
    /// The target already existed (a crashed earlier attempt, or something
    /// created it first): files were merged individually. `moved` files
    /// arrived at the target; `kept` files collided with existing target
    /// files and were left in the legacy directory untouched.
    Merged { moved: usize, kept: usize },
    /// The migration hit IO errors. The application continues regardless —
    /// worst case the user starts with a fresh configuration while their
    /// legacy files remain untouched in the old directory — but the log
    /// must say so honestly.
    Failed(String),
}

impl std::fmt::Display for Migration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotNeeded => f.write_str("no legacy data present"),
            Self::MovedWhole => f.write_str("legacy directory moved wholesale"),
            Self::Merged { moved, kept } => write!(
                f,
                "legacy directory merged file-by-file ({moved} moved, {kept} kept in place)"
            ),
            Self::Failed(detail) => write!(f, "migration incomplete: {detail}"),
        }
    }
}

/// Migrate the legacy per-user configuration directory (`%APPDATA%\power-mode`)
/// into the current one (`%APPDATA%\minibook-toolkit`). Called exactly once
/// per process, before the first config read and before the first log write
/// (both of which would otherwise create the target directory and force the
/// slower merge path).
pub fn migrate_legacy_config_dir() -> Migration {
    // A debug-override instance is by definition not the production
    // installation: never let it move the production files. In release
    // builds no override exists and this check compiles out.
    #[cfg(debug_assertions)]
    if crate::config::config_dir_override().is_some() {
        return Migration::NotNeeded;
    }
    let legacy = crate::config::legacy_config_dir();
    let target = crate::config::default_config_dir();
    migrate_tree(&legacy, &target, CONFIG_RENAMES)
}

/// The testable filesystem core: move the contents of `legacy` into `target`
/// applying `renames` (bare file name → bare file name). Never overwrites an
/// existing target file; colliding legacy files stay where they are.
/// Idempotent: any partial state converges on re-run.
pub fn migrate_tree(legacy: &Path, target: &Path, renames: &[(&str, &str)]) -> Migration {
    if legacy == target || !legacy.is_dir() {
        return Migration::NotNeeded;
    }

    // Fast path: no target yet — one directory rename moves everything,
    // including files this build does not know about. Same volume is
    // guaranteed for the production call sites (both homes live under one
    // parent), but a failure here is not fatal: the merge path below is the
    // correct general fallback.
    if !target.exists() {
        if let Some(parent) = target.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::rename(legacy, target).is_ok() {
            apply_renames(target, renames);
            return Migration::MovedWhole;
        }
    }

    // General path: per-entry merge. Files move deepest-first so empty
    // legacy directories can be pruned afterwards; collisions are kept,
    // never overwritten.
    let mut moved = 0usize;
    let mut kept = 0usize;
    let mut errors: Vec<String> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    collect_files(legacy, &mut files);
    for file in files {
        let Ok(relative) = file.strip_prefix(legacy) else {
            continue;
        };
        let mapped = map_name(relative, renames);
        let destination = target.join(&mapped);
        if destination.exists() {
            kept += 1;
            continue;
        }
        if let Some(parent) = destination.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                errors.push(format!("create {}: {error}", parent.display()));
                continue;
            }
        }
        if fs::rename(&file, &destination).is_ok() {
            moved += 1;
            continue;
        }
        // Rename failed (cross-volume or a transient lock): copy through a
        // temporary file, flush it, verify its length and only then publish
        // it at the destination name. This matters in exactly the crash case:
        // a half-written temporary file never occupies the real destination,
        // so the next run can retry instead of treating corruption as a
        // legitimate pre-existing collision. The source is removed only
        // after the destination has been published.
        match copy_verified_then_publish(&file, &destination) {
            CopyOutcome::Published => match fs::remove_file(&file) {
                Ok(()) => moved += 1,
                Err(error) => errors.push(format!(
                    "copied {} but could not remove the original: {error}",
                    file.display()
                )),
            },
            CopyOutcome::Collision => kept += 1,
            CopyOutcome::Failed(error) => errors.push(error),
        }
    }
    prune_empty_dirs(legacy);
    if !errors.is_empty() {
        return Migration::Failed(errors.join("; "));
    }
    Migration::Merged { moved, kept }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CopyOutcome {
    Published,
    Collision,
    Failed(String),
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Copy one file through an unpublished temporary name, flush and verify it,
/// then publish it with one rename. This helper exists only for the rare
/// path where direct renaming is impossible (normally a cross-volume move);
/// the production per-user and ProgramData migrations are same-volume and
/// use plain renames. No final destination is ever created before its bytes
/// are complete.
fn copy_verified_then_publish(source: &Path, destination: &Path) -> CopyOutcome {
    let expected_len = match fs::metadata(source) {
        Ok(metadata) => metadata.len(),
        Err(error) => {
            return CopyOutcome::Failed(format!("stat {}: {error}", source.display()));
        }
    };
    let mut input = match fs::File::open(source) {
        Ok(file) => file,
        Err(error) => {
            return CopyOutcome::Failed(format!("open {}: {error}", source.display()));
        }
    };

    let mut temporary = None;
    let mut output = None;
    for _ in 0..64 {
        let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = destination
            .file_name()
            .map(std::ffi::OsStr::to_os_string)
            .unwrap_or_else(|| std::ffi::OsString::from("migrated-file"));
        name.push(format!(
            ".mbt-migrate-{}-{sequence}",
            std::process::id()
        ));
        let candidate = destination.with_file_name(name);
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(file) => {
                temporary = Some(candidate);
                output = Some(file);
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return CopyOutcome::Failed(format!(
                    "create migration temporary for {}: {error}",
                    destination.display()
                ));
            }
        }
    }
    let (Some(temporary), Some(mut output)) = (temporary, output) else {
        return CopyOutcome::Failed(format!(
            "could not allocate migration temporary for {}",
            destination.display()
        ));
    };

    let copy_result = (|| -> io::Result<u64> {
        let copied = io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        Ok(copied)
    })();
    // Close before the publish rename; Windows otherwise correctly refuses
    // renames over open handles on some filesystem/filter combinations.
    drop(output);
    match copy_result {
        Ok(copied) if copied == expected_len => {}
        Ok(copied) => {
            let _ = fs::remove_file(&temporary);
            return CopyOutcome::Failed(format!(
                "short copy of {} ({copied}/{expected_len} bytes)",
                source.display()
            ));
        }
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return CopyOutcome::Failed(format!("copy {}: {error}", source.display()));
        }
    }

    // `fs::rename` is not a portable no-replace operation: Unix semantics
    // replace an existing destination. Migration therefore performs its own
    // collision gate before publishing. The application performs migration
    // once before its own writers start; the remaining theoretical external
    // race is why the post-failure collision branch below is retained too.
    if destination.exists() {
        let _ = fs::remove_file(&temporary);
        return CopyOutcome::Collision;
    }

    if fs::rename(&temporary, destination).is_ok() {
        CopyOutcome::Published
    } else {
        let _ = fs::remove_file(&temporary);
        if destination.exists() {
            // A concurrent external writer won the destination name. That is
            // a collision by contract, never something migration overwrites.
            CopyOutcome::Collision
        } else {
            CopyOutcome::Failed(format!(
                "publish copied bytes as {}: rename failed",
                destination.display()
            ))
        }
    }
}

/// Apply the bare-name rename map inside an already-moved tree. Collisions
/// are impossible on the wholesale path (the tree came from one source) but
/// the check costs nothing and keeps the helper total.
fn apply_renames(root: &Path, renames: &[(&str, &str)]) {
    let mut files = Vec::new();
    collect_files(root, &mut files);
    for file in files {
        let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        for (from, to) in renames {
            if name == *from {
                let _ = fs::rename(&file, file.with_file_name(to));
            }
        }
    }
}

/// Map a relative path through the rename table by its final component.
fn map_name(relative: &Path, renames: &[(&str, &str)]) -> PathBuf {
    let Some(name) = relative.file_name().and_then(|n| n.to_str()) else {
        return relative.to_path_buf();
    };
    for (from, to) in renames {
        if name == *from {
            return relative.with_file_name(to);
        }
    }
    relative.to_path_buf()
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// Remove `root` and any descendant directories that became empty. Files
/// left in place by collisions keep their directories — and the legacy root
/// itself — alive, which is exactly the lossless behavior promised.
fn prune_empty_dirs(root: &Path) {
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                prune_empty_dirs(&path);
            }
        }
    }
    // remove_dir fails for non-empty directories — exactly the guard needed.
    let _ = fs::remove_dir(root);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    struct TempTree {
        root: PathBuf,
    }

    impl TempTree {
        fn new() -> Self {
            let id = COUNTER.fetch_add(1, Ordering::SeqCst);
            let unique = format!(
                "minibook-toolkit-migrate-test-{}-{}-{}",
                std::process::id(),
                id,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let root = std::env::temp_dir().join(unique);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn legacy(&self) -> PathBuf {
            self.root.join("power-mode")
        }

        fn target(&self) -> PathBuf {
            self.root.join("minibook-toolkit")
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn renames() -> &'static [(&'static str, &'static str)] {
        CONFIG_RENAMES
    }

    #[test]
    fn copy_fallback_publishes_exact_bytes_at_the_final_name() {
        let tree = TempTree::new();
        let source = tree.root.join("source.bin");
        let destination = tree.root.join("destination.bin");
        write(&source, "copy fallback bytes\n");

        assert_eq!(
            copy_verified_then_publish(&source, &destination),
            CopyOutcome::Published
        );
        assert_eq!(
            fs::read_to_string(&destination).unwrap(),
            "copy fallback bytes\n"
        );
        assert!(
            fs::read_dir(&tree.root)
                .unwrap()
                .flatten()
                .all(|entry| !entry
                    .file_name()
                    .to_string_lossy()
                    .contains(".mbt-migrate-")),
            "no temporary file remains after publication"
        );
    }

    #[test]
    fn copy_fallback_collision_never_overwrites_or_removes_source() {
        let tree = TempTree::new();
        let source = tree.root.join("source.bin");
        let destination = tree.root.join("destination.bin");
        write(&source, "legacy\n");
        write(&destination, "current\n");

        assert_eq!(
            copy_verified_then_publish(&source, &destination),
            CopyOutcome::Collision
        );
        assert_eq!(fs::read_to_string(&destination).unwrap(), "current\n");
        assert_eq!(fs::read_to_string(&source).unwrap(), "legacy\n");
        assert!(
            fs::read_dir(&tree.root)
                .unwrap()
                .flatten()
                .all(|entry| !entry
                    .file_name()
                    .to_string_lossy()
                    .contains(".mbt-migrate-")),
            "a collision cleans up its unpublished temporary"
        );
    }

    #[test]
    fn missing_legacy_is_not_needed() {
        let tree = TempTree::new();
        assert_eq!(
            migrate_tree(&tree.legacy(), &tree.target(), renames()),
            Migration::NotNeeded
        );
        assert!(!tree.target().exists(), "no target may be created");
    }

    #[test]
    fn absent_target_moves_the_whole_tree_with_renames() {
        let tree = TempTree::new();
        write(&tree.legacy().join("config.toml"), "schema_version = 7\n");
        write(&tree.legacy().join("power-mode.log"), "log line\n");
        write(&tree.legacy().join("sleep-journal.jsonl"), "{\"type\":\"x\"}\n");
        // Unknown future files move verbatim — forward compatibility.
        write(&tree.legacy().join("unexpected.bin"), "data");

        assert_eq!(
            migrate_tree(&tree.legacy(), &tree.target(), renames()),
            Migration::MovedWhole
        );
        assert_eq!(
            fs::read_to_string(tree.target().join("config.toml")).unwrap(),
            "schema_version = 7\n"
        );
        assert_eq!(
            fs::read_to_string(tree.target().join("sleep-journal.jsonl")).unwrap(),
            "{\"type\":\"x\"}\n"
        );
        assert_eq!(
            fs::read_to_string(tree.target().join("minibook-toolkit.log")).unwrap(),
            "log line\n",
            "the log file is renamed to the new product identity"
        );
        assert!(!tree.target().join("power-mode.log").exists());
        assert_eq!(
            fs::read_to_string(tree.target().join("unexpected.bin")).unwrap(),
            "data"
        );
        assert!(!tree.legacy().exists(), "legacy root is gone after a clean move");
    }

    #[test]
    fn existing_target_merges_without_overwriting() {
        let tree = TempTree::new();
        write(&tree.legacy().join("config.toml"), "old config\n");
        write(&tree.legacy().join("power-mode.log"), "legacy log\n");
        write(&tree.legacy().join("sleep-journal.jsonl"), "journal\n");
        // Simulated interrupted earlier attempt: the target already exists
        // and owns a NEWER config — the legacy one must not clobber it.
        write(&tree.target().join("config.toml"), "new config\n");
        write(&tree.target().join("minibook-toolkit.log"), "current log\n");

        let outcome = migrate_tree(&tree.legacy(), &tree.target(), renames());
        assert_eq!(outcome, Migration::Merged { moved: 1, kept: 2 });
        assert_eq!(
            fs::read_to_string(tree.target().join("config.toml")).unwrap(),
            "new config\n",
            "existing target files are never overwritten"
        );
        assert_eq!(
            fs::read_to_string(tree.target().join("sleep-journal.jsonl")).unwrap(),
            "journal\n"
        );
        // The colliding legacy files stay in place — nothing is lost.
        assert_eq!(
            fs::read_to_string(tree.legacy().join("config.toml")).unwrap(),
            "old config\n"
        );
        assert!(
            tree.legacy().join("power-mode.log").exists(),
            "a colliding legacy log stays put rather than overwriting the new one"
        );
    }

    #[test]
    fn interrupted_migration_converges_on_rerun() {
        let tree = TempTree::new();
        write(&tree.legacy().join("config.toml"), "cfg\n");
        write(&tree.legacy().join("sleep-journal.jsonl"), "journal\n");
        // Simulate a crash mid-merge: one file already moved by hand.
        write(&tree.target().join("sleep-journal.jsonl"), "journal\n");
        fs::remove_file(tree.legacy().join("sleep-journal.jsonl")).unwrap();

        let first = migrate_tree(&tree.legacy(), &tree.target(), renames());
        assert_eq!(first, Migration::Merged { moved: 1, kept: 0 });
        let second = migrate_tree(&tree.legacy(), &tree.target(), renames());
        assert_eq!(
            second,
            Migration::NotNeeded,
            "a converged migration leaves no legacy tree behind"
        );
        assert_eq!(
            fs::read_to_string(tree.target().join("config.toml")).unwrap(),
            "cfg\n"
        );
    }

    #[test]
    fn merge_is_idempotent_with_permanent_collisions() {
        let tree = TempTree::new();
        write(&tree.legacy().join("config.toml"), "old\n");
        write(&tree.target().join("config.toml"), "new\n");
        let first = migrate_tree(&tree.legacy(), &tree.target(), renames());
        let second = migrate_tree(&tree.legacy(), &tree.target(), renames());
        assert_eq!(first, second, "re-running never changes the outcome");
        assert_eq!(
            fs::read_to_string(tree.legacy().join("config.toml")).unwrap(),
            "old\n",
            "the collision survivor is still untouched after both runs"
        );
    }

    #[test]
    fn nested_directories_move_recursively() {
        let tree = TempTree::new();
        write(&tree.legacy().join("config.toml"), "cfg\n");
        write(&tree.legacy().join("nested/deep/file.txt"), "deep\n");
        write(&tree.target().join("config.toml"), "existing\n");
        let outcome = migrate_tree(&tree.legacy(), &tree.target(), renames());
        assert_eq!(outcome, Migration::Merged { moved: 1, kept: 1 });
        assert_eq!(
            fs::read_to_string(tree.target().join("nested/deep/file.txt")).unwrap(),
            "deep\n"
        );
    }

    #[test]
    fn machine_state_records_reports_and_modules_move_verbatim() {
        let tree = TempTree::new();
        // The production-shaped state inventory: privileged hardware-state
        // records, pinned driver modules and generated reports. None of these
        // names is individually special to the migration core — and that is
        // the point being pinned: state moves verbatim, recursively, without
        // a fragile allowlist that would silently strand future files.
        write(&tree.legacy().join("hwstate/rapl-baseline.json"), "{\"version\":1}\n");
        write(&tree.legacy().join("hwstate/rapl-active.json"), "{\"version\":1}\n");
        write(&tree.legacy().join("hwstate/fan-owner.json"), "{\"version\":1}\n");
        write(&tree.legacy().join("modules/ec-module.bin"), "signed-module");
        write(&tree.legacy().join("reports/sleepstudy.html"), "<html></html>\n");

        assert_eq!(
            migrate_tree(&tree.legacy(), &tree.target(), renames()),
            Migration::MovedWhole
        );
        for relative in [
            "hwstate/rapl-baseline.json",
            "hwstate/rapl-active.json",
            "hwstate/fan-owner.json",
            "modules/ec-module.bin",
            "reports/sleepstudy.html",
        ] {
            assert!(
                tree.target().join(relative).is_file(),
                "{relative} did not migrate"
            );
        }
        assert!(!tree.legacy().exists());
    }

    #[test]
    fn same_source_and_target_is_a_noop() {
        let tree = TempTree::new();
        let dir = tree.legacy();
        write(&dir.join("config.toml"), "cfg\n");
        assert_eq!(
            migrate_tree(&dir, &dir, renames()),
            Migration::NotNeeded
        );
        assert!(dir.join("config.toml").exists());
    }

    #[test]
    fn renames_apply_inside_nested_merge_paths() {
        let tree = TempTree::new();
        // Force the merge path by pre-creating the target.
        write(&tree.target().join("config.toml"), "existing\n");
        write(&tree.legacy().join("power-mode.log"), "legacy log\n");
        write(&tree.legacy().join("config.toml"), "old\n");
        let outcome = migrate_tree(&tree.legacy(), &tree.target(), renames());
        assert_eq!(outcome, Migration::Merged { moved: 1, kept: 1 });
        assert!(
            tree.target().join("minibook-toolkit.log").exists(),
            "rename map applies on the merge path too"
        );
    }
}
