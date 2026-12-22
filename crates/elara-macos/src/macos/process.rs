//! Finding the process behind a running application.
//!
//! `NSRunningApplication.processIdentifier` is -1 for some applications that are plainly
//! running. Seen with Discord at the end of 2026: its launcher in `/Applications` starts the
//! real application from a copy under `~/Library/Application Support`, and the system lists
//! that one, Dock icon and all, with no process. Every Accessibility call needs the process,
//! so such an application would go unmanaged. Its process is found instead by looking for the
//! one running the application's executable, through `libproc`, which is public API.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_int, c_void, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use tracing::debug;

/// `PROC_PIDPATHINFO_MAXSIZE` in `<sys/proc_info.h>`.
const PATH_MAX_SIZE: usize = 4 * 1024;

unsafe extern "C" {
    /// Fills `buffer` with the ids of every process; returns how many, or how many there
    /// are if `buffer` is null.
    fn proc_listallpids(buffer: *mut c_void, buffersize: c_int) -> c_int;
    /// Writes the path of the process's executable to `buffer`; returns its length, or 0.
    fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
}

thread_local! {
    /// Processes found before, by executable, so that the list of every process is gone
    /// through only once per application. Checked on every use: a process id outlives its
    /// process and can be reused.
    static FOUND: RefCell<HashMap<PathBuf, i32>> = RefCell::new(HashMap::new());
}

/// The process of a running application: the one the system gives, or else the one running
/// its executable. `None` if there is none.
pub(super) fn pid_of(app: &NSRunningApplication) -> Option<i32> {
    let pid = app.processIdentifier();
    if pid > 0 {
        return Some(pid);
    }
    let path = PathBuf::from(app.executableURL()?.path()?.to_string());
    FOUND.with_borrow_mut(|found| {
        if let Some(&pid) = found.get(&path) {
            if executable_of(pid).is_some_and(|exe| same_file(&exe, &path)) {
                return Some(pid);
            }
            found.remove(&path);
        }
        let pid = pid_running(&path)?;
        // No path: it names the user's home folder.
        debug!(
            bundle_id = ?app.bundleIdentifier().map(|id| id.to_string()),
            pid,
            "the system gives this application no process; found it by its executable"
        );
        found.insert(path, pid);
        Some(pid)
    })
}

/// The running application of a process, also when the system lists it with no process.
pub(super) fn running_application(pid: i32) -> Option<Retained<NSRunningApplication>> {
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        return Some(app);
    }
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .into_iter()
        .find(|app| app.processIdentifier() <= 0 && pid_of(app) == Some(pid))
}

/// The process running the executable at `path`, the earliest started if there are several.
pub(super) fn pid_running(path: &Path) -> Option<i32> {
    all_pids()
        .into_iter()
        .filter(|&pid| executable_of(pid).is_some_and(|exe| same_file(&exe, path)))
        .min()
}

/// The path of a process's executable, if it can be read.
pub(super) fn executable_of(pid: i32) -> Option<PathBuf> {
    let mut buffer = vec![0u8; PATH_MAX_SIZE];
    // SAFETY: the buffer is valid for the size given.
    let len = unsafe { proc_pidpath(pid, buffer.as_mut_ptr().cast(), PATH_MAX_SIZE as u32) };
    let len = usize::try_from(len).ok().filter(|&len| len > 0)?;
    Some(PathBuf::from(OsStr::from_bytes(&buffer[..len])))
}

fn all_pids() -> Vec<i32> {
    // SAFETY: a null buffer asks only for the count.
    let count = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for processes started since.
    let mut pids = vec![0 as c_int; count + 64];
    let size = c_int::try_from(pids.len() * size_of::<c_int>()).unwrap_or(c_int::MAX);
    // SAFETY: the buffer is valid for the size given, in bytes.
    let count = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(usize::try_from(count).unwrap_or(0));
    pids.retain(|&pid| pid > 0);
    pids
}

/// Whether two paths name one file. The system and `libproc` can spell a path differently,
/// for instance through a symbolic link.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (a.canonicalize(), b.canonicalize()),
            (Ok(a), Ok(b)) if a == b
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_has_its_executable_read() {
        let exe = std::env::current_exe().unwrap();
        let pid = std::process::id() as i32;
        assert!(same_file(&executable_of(pid).unwrap(), &exe));
    }

    #[test]
    fn a_process_is_found_by_its_executable() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(pid_running(&exe), Some(std::process::id() as i32));
    }

    #[test]
    fn an_executable_nothing_runs_has_no_process() {
        let path = std::env::temp_dir().join("elara-no-such-executable");
        assert_eq!(pid_running(&path), None);
    }

    #[test]
    fn a_process_that_does_not_exist_has_no_executable() {
        assert_eq!(executable_of(-1), None);
        assert_eq!(executable_of(0), None);
    }

    #[test]
    fn a_link_names_the_file_it_points_to() {
        let dir = std::env::temp_dir().join(format!("elara-process-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file");
        let link = dir.join("link");
        std::fs::write(&file, b"").unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(same_file(&file, &link));
        assert!(!same_file(&file, &dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
