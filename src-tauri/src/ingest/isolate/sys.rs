// SPDX-License-Identifier: GPL-3.0-or-later
//! What the parse helper needs from the OS: a parent-death watch, lower priority, a network
//! block, and, in the parent, a helper's resident memory and the machine's physical memory.

/// The parent's pid, which the helper compares with `getppid()`.
pub const PARENT_ENV: &str = "LOCITE_HELPER_PARENT";

/// Ends the helper when the parent exits, even while a parser holds the main thread. Stdin EOF
/// ends it too, but only between requests.
pub fn die_with_parent() {
    #[cfg(unix)]
    {
        let Some(parent) = std::env::var(PARENT_ENV)
            .ok()
            .and_then(|p| p.parse::<libc::pid_t>().ok())
        else {
            return;
        };
        watch_parent(parent);
        // SAFETY: getppid and _exit have no preconditions. Checked after the watch is in place,
        // in case the parent died before it was.
        unsafe {
            if libc::getppid() != parent {
                libc::_exit(0);
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn watch_parent(parent: libc::pid_t) {
    // SAFETY: kqueue/kevent get a valid changelist of one initialized kevent and a valid
    // eventlist of one; _exit has no preconditions.
    unsafe {
        let kq = libc::kqueue();
        if kq < 0 {
            return;
        }
        let change = libc::kevent {
            ident: parent as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // ESRCH: the parent is already gone.
        if libc::kevent(kq, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) < 0 {
            libc::_exit(0);
        }
        std::thread::spawn(move || {
            let mut event: libc::kevent = std::mem::zeroed();
            libc::kevent(kq, std::ptr::null(), 0, &mut event, 1, std::ptr::null());
            // _exit, not exit: a parser may hold locks that atexit handlers would wait on.
            libc::_exit(0);
        });
    }
}

#[cfg(target_os = "linux")]
fn watch_parent(_parent: libc::pid_t) {
    // SAFETY: prctl with PR_SET_PDEATHSIG takes a signal number and no pointers.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn watch_parent(_parent: libc::pid_t) {}

/// nice(10) on Unix. On Windows the parent starts the helper with `BELOW_NORMAL_PRIORITY_CLASS`.
pub fn lower_priority() {
    #[cfg(unix)]
    // SAFETY: nice takes an increment and no pointers.
    unsafe {
        libc::nice(10);
    }
}

/// Denies the helper every network operation and every file write but Core ML's compiled-model
/// cache, or returns false. macOS only: elsewhere the helper has no network or file code to
/// call, which is the only block until E05.
#[cfg(target_os = "macos")]
pub fn deny_network() -> bool {
    extern "C" {
        fn sandbox_init(
            profile: *const libc::c_char,
            flags: u64,
            errorbuf: *mut *mut libc::c_char,
        ) -> libc::c_int;
    }
    // shortcut: the cache rule assumes a home under /Users; a home elsewhere gets no OCR text
    // until the rule is built from getpwuid's home.
    // A profile string, not the named `no-network` profile: macOS 27 kills a process that
    // asks for that one. Vision compiles its model into `~/Library/Caches/<app>/
    // com.apple.e5rt.e5bundlecache` on first use; without that write it returns no text.
    const PROFILE: &std::ffi::CStr = c"(version 1)(allow default)(deny network*)(deny file-write*)(allow file-write* (regex #\"^/Users/[^/]+/Library/Caches/[^/]+(/com\\.apple\\.e5rt\\.e5bundlecache(/|$)|$)\"))";
    let mut err = std::ptr::null_mut();
    // SAFETY: a NUL-terminated profile and a valid out pointer. The error string is leaked
    // on failure, and the helper exits right after.
    unsafe { sandbox_init(PROFILE.as_ptr(), 0, &mut err) == 0 }
}

#[cfg(not(target_os = "macos"))]
pub fn deny_network() -> bool {
    true
}

/// A process's resident memory in bytes, or `None` when it is gone or unknown.
pub fn rss(pid: u32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
        // SAFETY: proc_taskinfo is plain data; proc_pidinfo writes at most `size` bytes to it.
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let n = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTASKINFO,
                0,
                (&mut info as *mut libc::proc_taskinfo).cast(),
                size,
            )
        };
        (n == size).then_some(info.pti_resident_size)
    }
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
        let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        // SAFETY: sysconf takes a constant and no pointers.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        Some(pages * u64::try_from(page).ok()?)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

/// Physical memory in bytes.
pub fn physical_memory() -> Option<u64> {
    #[cfg(unix)]
    {
        // SAFETY: sysconf takes a constant and no pointers.
        let (pages, size) = unsafe {
            (
                libc::sysconf(libc::_SC_PHYS_PAGES),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        u64::try_from(pages)
            .ok()?
            .checked_mul(u64::try_from(size).ok()?)
    }
    #[cfg(not(unix))]
    None
}
