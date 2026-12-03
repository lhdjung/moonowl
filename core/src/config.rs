//! Where the app's own files live, and the one way anything writes to them.
//!
//! The config directory follows each platform's own convention, and every
//! write to it goes through `atomic_write`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Write by writing something else and renaming it over the top.
///
/// A plain `fs::write`
/// truncates and then fills, so there is a moment when the file on disk is a
/// settings file with no settings in it — and this directory is watched, and
/// read by anything the reader has open beside the app.
pub fn atomic_write(target: &Path, body: &[u8]) -> Result<(), String> {
    replace(
        target,
        &mut |file| file.write_all(body),
        false,
        true,
        &mut || Ok(()),
    )
}

/// How the refusal of a write that is never over a file ends, after the
/// file's name, so that a caller can tell it from any other failure.
pub const TAKEN: &str = " is already in that folder.";

/// [`atomic_write`], but never over a file: when there is one at `target`
/// by the time the new one is on the disk, it is left as it is and the
/// write is refused.
pub fn atomic_write_new(target: &Path, body: &[u8]) -> Result<(), String> {
    replace(
        target,
        &mut |file| file.write_all(body),
        false,
        false,
        &mut || Ok(()),
    )
}

/// [`atomic_write`], with `write` filling the new file, for a file too large
/// to hold in memory first. With `new`, never over a file, as
/// [`atomic_write_new`].
pub fn atomic_write_with(
    target: &Path,
    new: bool,
    write: &mut dyn FnMut(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    replace(target, write, false, !new, &mut || Ok(()))
}

/// Removes what [`atomic_write`] in the process `process` left beside
/// `target` when that process was ended before it could finish.
pub fn remove_unfinished(target: &Path, process: u32) {
    let real = std::fs::canonicalize(target);
    let target = real.as_deref().unwrap_or(target);
    let Some(dir) = target.parent() else {
        return;
    };
    let stem = stem_of(target);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if staged_by(&entry.file_name(), stem).is_some_and(|(by, _)| by == process) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A read-modify-write of one of the app's own files, held against every
/// other: this process's `mutex`, and — because Windows still runs one
/// process per launch, and two of them could each rewrite `library.toml` from
/// what they had read — a lock on a file beside it that every process shares.
/// Both go when this does.
pub struct Held {
    _mutex: std::sync::MutexGuard<'static, ()>,
    _file: Option<std::fs::File>,
}

pub fn hold(mutex: &'static std::sync::Mutex<()>, target: &Path) -> Held {
    let mutex = mutex.lock().unwrap_or_else(|e| e.into_inner());
    // Best effort: a directory that cannot take the lock file cannot take
    // the write either, and that write says so itself.
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(target.with_extension("lock"))
        .ok()
        .filter(|file| file.lock().is_ok());
    Held {
        _mutex: mutex,
        _file: file,
    }
}

/// The same, over a file that is *somebody's*: the new file takes the old
/// one's permissions and, on macOS, its ACL and extended attributes.
///
/// A rename puts a new inode under the name, and a new inode has none of what
/// the reader hung on the old one — so a plain rename would cost a document
/// its Finder tags, its comment, its "where from" and any permissions it had
/// been given, at the first highlight. None of that matters for a settings file; all of it does for a
/// paper. Hard links are still parted, which is what a rename is.
pub fn atomic_write_keeping(
    target: &Path,
    body: &[u8],
    before_rename: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    replace(
        target,
        &mut |file| file.write_all(body),
        true,
        true,
        before_rename,
    )
}

/// `before_rename` is asked once the new bytes are on the disk and right
/// before they go over the target: the last moment a write can be refused,
/// which is where `markup::write_over` asks whether the document is still the
/// draft the write was meant for. A refusal is returned as it is, with the
/// staging file cleaned up. Without `over`, a file already at `target` is
/// never replaced.
fn replace(
    target: &Path,
    body: &mut dyn FnMut(&mut std::fs::File) -> std::io::Result<()>,
    keeping: bool,
    over: bool,
    before_rename: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    // Through a link to where it points: a rename replaces the link itself,
    // and a `settings.toml` kept in a dotfiles repository stopped being kept.
    let real = std::fs::canonicalize(target);
    let target = real.as_deref().unwrap_or(target);

    let dir = target
        .parent()
        .ok_or("That path has no folder to write into.")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;

    let stem = stem_of(target);
    let ticket = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(staged(stem, std::process::id(), ticket));

    // On the disk before the rename, or a crash a moment later can leave the
    // new name on an empty file — the reader's own document among them.
    // A new file only: a name that is already there, such as a link someone
    // else planted in a shared folder, is refused rather than written
    // through.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let written = body(&mut file).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written {
        // A full disk leaves part of one behind, and it is ours.
        let _ = std::fs::remove_file(&temp);
        return Err(e.to_string());
    }
    if keeping {
        dress(target, &temp);
    }
    if let Err(why) = before_rename() {
        let _ = std::fs::remove_file(&temp);
        return Err(why);
    }
    // A hard link, unlike a rename, fails when the name is taken, so a
    // file that appeared while this one was written is not replaced.
    let put = match over {
        true => std::fs::rename(&temp, target),
        false => match std::fs::hard_link(&temp, target) {
            Ok(()) => {
                let _ = std::fs::remove_file(&temp);
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
            // ponytail: a folder that takes no hard links (FAT, some network
            // shares) is asked once more and then renamed into, which leaves
            // a moment in which a new file there is replaced.
            Err(_) if target.symlink_metadata().is_err() => std::fs::rename(&temp, target),
            Err(e) => Err(e),
        },
    };
    put.map_err(|e| {
        // A failed rename leaves the staging file behind; it is ours and
        // nobody else's, so cleaning it up cannot take anything with it.
        let _ = std::fs::remove_file(&temp);
        match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!(
                "{}{TAKEN}",
                target.file_name().unwrap_or_default().to_string_lossy()
            ),
            _ => e.to_string(),
        }
    })?;
    // The rename is on the disk only once the folder that holds it is.
    #[cfg(unix)]
    let _ = std::fs::File::open(dir).and_then(|folder| folder.sync_all());
    sweep(dir, stem);
    Ok(())
}

/// The part of `target`'s name that its staging files are named after:
/// its file name, or "file" if that is not valid UTF-8.
fn stem_of(target: &Path) -> &str {
    target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
}

/// The name of the staging file that the process `process` writes for the
/// file named `stem`, as its `ticket`th write.
fn staged(stem: &str, process: u32, ticket: u64) -> String {
    format!(".{stem}.{process}.{ticket}.tmp")
}

/// The process and the ticket in `name`, if it is a name that [`staged`]
/// made for `stem`.
fn staged_by(name: &std::ffi::OsStr, stem: &str) -> Option<(u32, u64)> {
    let rest = (name.to_str()?.strip_prefix('.')?.strip_prefix(stem)?)
        .strip_prefix('.')?
        .strip_suffix(".tmp")?;
    let (process, ticket) = rest.split_once('.')?;
    Some((process.parse().ok()?, ticket.parse().ok()?))
}

/// How old a staging file has to be before it counts as left behind. No
/// write takes an hour, so one this old belongs to a process that died
/// between writing it and the rename.
const STALE: std::time::Duration = std::time::Duration::from_secs(3600);

/// Remove the staging files for `stem` that a process which died mid-write
/// left in `dir`. Only names that [`replace`] makes are touched.
fn sweep(dir: &Path, stem: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = staged_by(&entry.file_name(), stem).is_some();
        let stale = entry
            .metadata()
            .and_then(|data| data.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > STALE);
        if ours && stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The mark a browser leaves on a downloaded file, carried from the document
/// onto a file saved out of it, as an archive tool carries it onto what it
/// unpacks. A program attached to a downloaded PDF is then checked by the
/// system before it first runs. Best effort: a document with no mark gives
/// none.
pub fn carry_quarantine(from: &Path, to: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{c_char, c_int, c_void, CString};
        use std::os::unix::ffi::OsStrExt;

        extern "C" {
            fn getxattr(
                path: *const c_char,
                name: *const c_char,
                value: *mut c_void,
                size: usize,
                position: u32,
                options: c_int,
            ) -> isize;
            fn setxattr(
                path: *const c_char,
                name: *const c_char,
                value: *const c_void,
                size: usize,
                position: u32,
                options: c_int,
            ) -> c_int;
        }
        let (Ok(from), Ok(to)) = (
            CString::new(from.as_os_str().as_bytes()),
            CString::new(to.as_os_str().as_bytes()),
        ) else {
            return;
        };
        let name = c"com.apple.quarantine";
        let mut value = [0u8; 1024];
        // SAFETY: the strings end in a nul, and the buffer is as long as said.
        let read = unsafe {
            getxattr(
                from.as_ptr(),
                name.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                0,
            )
        };
        if let Ok(read) = usize::try_from(read) {
            // SAFETY: as above, and `read` is at most the buffer's length.
            unsafe {
                setxattr(
                    to.as_ptr(),
                    name.as_ptr(),
                    value.as_ptr().cast(),
                    read,
                    0,
                    0,
                )
            };
        }
    }
    #[cfg(windows)]
    {
        let stream = |path: &Path| {
            let mut path = path.as_os_str().to_owned();
            path.push(":Zone.Identifier");
            PathBuf::from(path)
        };
        if let Ok(zone) = std::fs::read(stream(from)) {
            let _ = std::fs::write(stream(to), zone);
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = (from, to);
}

/// Put what `from` wears onto `to`. Best effort: a document with its tags
/// lost is still better than a highlight refused.
// ponytail: extended attributes are carried on macOS only, where the Finder
// keeps things in them; Linux wants the `xattr` crate if anybody misses theirs.
fn dress(from: &Path, to: &Path) {
    if let Ok(data) = std::fs::metadata(from) {
        let _ = std::fs::set_permissions(to, data.permissions());
    }
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{c_char, c_int, c_void, CString};
        use std::os::unix::ffi::OsStrExt;

        extern "C" {
            fn copyfile(
                from: *const c_char,
                to: *const c_char,
                state: *mut c_void,
                flags: u32,
            ) -> c_int;
        }
        // The ACL and the attributes, and not `COPYFILE_STAT`: that one
        // carries the modification time across, and a document that was just
        // written has to say so.
        const COPYFILE_ACL: u32 = 1 << 0;
        const COPYFILE_XATTR: u32 = 1 << 2;

        let name = |path: &Path| CString::new(path.as_os_str().as_bytes());
        if let (Ok(from), Ok(to)) = (name(from), name(to)) {
            // SAFETY: two NUL-terminated paths that outlive the call, and a
            // null state, which is what copyfile(3) takes for a one-off copy.
            unsafe {
                copyfile(
                    from.as_ptr(),
                    to.as_ptr(),
                    std::ptr::null_mut(),
                    COPYFILE_ACL | COPYFILE_XATTR,
                );
            }
        }
    }
}

/// A document's path the way the rest of the app keys it: absolute, so that
/// `paper.pdf` from a terminal and the same file from the Finder are one
/// document to the library, the watch and the desk. Every door a path comes
/// in by calls this once; nothing downstream does.
///
/// And through its links, where it exists: a paper opened from a symlinked
/// folder and from its real one would be two rows with two places. Not on
/// Windows, where the real path is a `\\?\` one nobody wants to read.
pub fn absolute(path: &str) -> String {
    #[cfg(not(windows))]
    if let Ok(real) = std::fs::canonicalize(path) {
        return real.to_string_lossy().into_owned();
    }
    std::path::absolute(path)
        .map(|whole| whole.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string())
}

/// The directory the settings file and the themes directory live in, named
/// for the bundle identifier.
///
/// `MOONOWL_CONFIG` overrides it, which is what the tests use and what makes
/// a run reproducible.
pub fn config_dir() -> PathBuf {
    match std::env::var_os("MOONOWL_CONFIG") {
        Some(stated) => PathBuf::from(stated),
        None => base().join("app.moonowl"),
    }
}

/// The themes directory inside it, which is what `theme::load_all` reads.
pub fn themes_dir() -> PathBuf {
    config_dir().join("themes")
}

/// The highlight palettes directory beside it.
pub fn palettes_dir() -> PathBuf {
    config_dir().join("palettes")
}

/// Where an application's own files go on this platform. There is no reason
/// to take a dependency to get three answers.
fn base() -> PathBuf {
    let home = || {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
    };
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join("AppData/Roaming"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".config"))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A staging file's name is read back as the process and the ticket it
    /// was made with, and only for the file it was made for.
    #[test]
    fn a_staging_name_is_read_back() {
        let name = staged("report.pdf", 41, 7);
        assert_eq!(staged_by(name.as_ref(), "report.pdf"), Some((41, 7)));
        assert_eq!(staged_by(name.as_ref(), "report"), None);
        assert_eq!(staged_by(".report.pdf.41.tmp".as_ref(), "report.pdf"), None);
    }

    /// What a process ended partway left beside a file is removed, and
    /// what another process is writing there is not.
    #[test]
    fn an_unfinished_write_is_removed() {
        let dir = std::env::temp_dir().join(format!("moonowl-unfinished-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a folder");
        let (left, writing) = (
            dir.join(".copy.pdf.4242.0.tmp"),
            dir.join(".copy.pdf.4243.0.tmp"),
        );
        std::fs::write(&left, b"part").expect("written");
        std::fs::write(&writing, b"part").expect("written");
        remove_unfinished(&dir.join("copy.pdf"), 4242);
        assert!(!left.exists() && writing.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One file by two routes is one path.
    #[test]
    fn a_document_through_a_link_is_the_document() {
        let dir = std::env::temp_dir().join(format!("moonowl-linked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("real")).expect("a folder");
        std::fs::write(dir.join("real/paper.pdf"), b"%PDF-").expect("a document");
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).expect("a link");
        assert_eq!(
            absolute(&dir.join("link/paper.pdf").to_string_lossy()),
            absolute(&dir.join("real/../real/paper.pdf").to_string_lossy()),
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A document written over keeps what its reader hung on it.
    #[test]
    fn a_document_written_over_keeps_what_it_wore() {
        let path = std::env::temp_dir().join(format!("moonowl-keeping-{}.pdf", std::process::id()));
        std::fs::write(&path, b"before").expect("a document");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("a mode");
        #[cfg(target_os = "macos")]
        let tagged = std::process::Command::new("xattr")
            .args(["-w", "com.moonowl.test", "kept"])
            .arg(&path)
            .status()
            .is_ok_and(|status| status.success());

        atomic_write_keeping(&path, b"after", &mut || Ok(())).expect("written");

        assert_eq!(std::fs::read(&path).expect("read"), b"after");
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o640);
        #[cfg(target_os = "macos")]
        if tagged {
            let out = std::process::Command::new("xattr")
                .args(["-p", "com.moonowl.test"])
                .arg(&path)
                .output()
                .expect("xattr");
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "kept");
        }
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod replacing {
    /// The last word is asked after the new bytes are on the disk and before
    /// they go over the target — not at the start, where a write of 100MB
    /// is a window the whole write long.
    #[test]
    fn the_last_word_is_asked_after_the_write_and_before_the_rename() {
        let dir = std::env::temp_dir().join(format!("moonowl-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        let target = dir.join("paper.pdf");
        std::fs::write(&target, b"old").expect("the document");
        let mut staged = false;
        let refused = super::atomic_write_keeping(&target, b"new", &mut || {
            // The new bytes are beside the target, and the target is the old.
            staged = std::fs::read_dir(&dir)
                .expect("the folder")
                .flatten()
                .any(|entry| {
                    entry.path() != target
                        && std::fs::read(entry.path()).ok().as_deref() == Some(b"new")
                });
            Err("not now".to_string())
        })
        .expect_err("refused");
        assert_eq!(refused, "not now");
        assert!(staged, "asked before the new bytes were written");
        assert_eq!(std::fs::read(&target).expect("still there"), b"old");
        assert_eq!(
            std::fs::read_dir(&dir).expect("the folder").count(),
            1,
            "the staging file was left behind"
        );
    }

    /// A file saved out of a downloaded document carries the download's
    /// mark, so the system checks it before it first runs.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_saved_file_carries_the_documents_download_mark() {
        let dir = std::env::temp_dir().join(format!("moonowl-quarantine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        let (from, to) = (dir.join("paper.pdf"), dir.join("tool.command"));
        std::fs::write(&from, b"%PDF").expect("written");
        std::fs::write(&to, b"echo").expect("written");
        let mark = "0083;6740a1b2;Safari;";
        let xattr = |args: &[&std::ffi::OsStr]| {
            std::process::Command::new("xattr")
                .args(args)
                .output()
                .expect("xattr runs")
        };
        let name = std::ffi::OsStr::new("com.apple.quarantine");
        xattr(&["-w".as_ref(), name, mark.as_ref(), from.as_os_str()]);
        super::carry_quarantine(&from, &to);
        let carried = xattr(&["-p".as_ref(), name, to.as_os_str()]).stdout;
        assert_eq!(String::from_utf8_lossy(&carried).trim(), mark);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A new file is written where there is none, and a file that is
    /// already there is left as it was, with nothing left beside it.
    #[test]
    fn a_new_file_is_never_written_over_one() {
        let dir = std::env::temp_dir().join(format!("moonowl-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        let target = dir.join("part.pdf");
        super::atomic_write_new(&target, b"first").expect("written");
        let refused = super::atomic_write_new(&target, b"second").expect_err("refused");
        assert_eq!(refused, "part.pdf is already in that folder.");
        assert_eq!(std::fs::read(&target).expect("still there"), b"first");
        assert_eq!(std::fs::read_dir(&dir).expect("the folder").count(), 1);
    }

    /// **A staging file left by a process that died is swept by the next
    /// write**, once it is an hour old. A newer one may be another process's
    /// write under way, and a file that only looks like one is not touched.
    #[test]
    fn a_write_sweeps_staging_files_left_behind() {
        let dir = std::env::temp_dir().join(format!("moonowl-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        let left = |name: &str, age: u64| {
            let path = dir.join(name);
            let file = std::fs::File::create(&path).expect("a staging file");
            let then = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            file.set_modified(then).expect("dated");
            path
        };
        let dead = left(".paper.pdf.99999.3.tmp", 7200);
        let busy = left(".paper.pdf.99999.4.tmp", 60);
        let other = left(".paper.pdf.notes.tmp", 7200);
        super::atomic_write(&dir.join("paper.pdf"), b"new").expect("written");
        assert!(!dead.exists(), "the old staging file is still there");
        assert!(busy.exists(), "a write that may be under way was swept");
        assert!(other.exists(), "a file that only looks like one was swept");
    }
}
