// SPDX-License-Identifier: GPL-3.0-or-later
//! What the parse helper needs from the OS: a parent-death watch, lower priority, a network
//! block, and, in the parent, a helper's memory and the machine's physical memory.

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
fn watch_parent(parent: libc::pid_t) {
    // Not PR_SET_PDEATHSIG: it fires when the thread that started the helper ends, not the app.
    // SAFETY: pidfd_open takes a pid and flags; poll gets one initialized pollfd; _exit has no
    // preconditions.
    unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, parent, 0) as libc::c_int;
        // ESRCH: the parent is already gone.
        if fd < 0 {
            libc::_exit(0);
        }
        std::thread::spawn(move || {
            let mut exited = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            while libc::poll(&mut exited, 1, -1) < 0 {}
            libc::_exit(0);
        });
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

/// Keeps a crashed helper's memory, which holds the document, off the disk, or returns false.
/// Linux only: macOS writes no core file unless the user raises the limit.
pub fn deny_core_dump() -> bool {
    #[cfg(target_os = "linux")]
    // Not RLIMIT_CORE: the kernel ignores it when a crash reporter collects the dump.
    // SAFETY: prctl with PR_SET_DUMPABLE takes a number and no pointers.
    return unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0 };
    #[cfg(not(target_os = "linux"))]
    true
}

/// The sandbox profile, or `None` without a home folder. Vision compiles its model into
/// `~/Library/Caches/<app>/com.apple.e5rt.e5bundlecache` on first use, and without that write its
/// requests fail. Core ML names `<app>` after the bundle, or after the executable outside one.
///
/// A profile string, not the named `no-network` profile: macOS 27 kills a process that asks for
/// that one.
#[cfg(target_os = "macos")]
fn profile() -> Option<std::ffi::CString> {
    // The helper's environment has no HOME, so this is getpwuid's home. The sandbox compares
    // resolved paths.
    let home = std::env::home_dir()?.canonicalize().ok()?;
    let caches = home.join("Library/Caches");
    let caches = caches.canonicalize().unwrap_or(caches);
    let exe = std::env::current_exe().ok()?;
    let mut profile = String::from(
        "(version 1)(allow default)(deny network*)(deny file-write*)(allow file-write*",
    );
    for app in [crate::brand::BUNDLE_ID, exe.file_name()?.to_str()?] {
        let dir = caches.join(app);
        let dir = dir.to_str()?.replace('\\', r"\\").replace('"', "\\\"");
        profile += &format!(r#" (literal "{dir}") (subpath "{dir}/com.apple.e5rt.e5bundlecache")"#);
    }
    std::ffi::CString::new(profile + ")").ok()
}

/// Denies the helper every network operation and every file write but Core ML's compiled-model
/// cache, or returns false.
#[cfg(target_os = "macos")]
pub fn deny_network() -> bool {
    extern "C" {
        fn sandbox_init(
            profile: *const libc::c_char,
            flags: u64,
            errorbuf: *mut *mut libc::c_char,
        ) -> libc::c_int;
    }
    let Some(profile) = profile() else {
        return false;
    };
    let mut err = std::ptr::null_mut();
    // SAFETY: a NUL-terminated profile and a valid out pointer. The error string is leaked
    // on failure, and the helper exits right after.
    unsafe { sandbox_init(profile.as_ptr(), 0, &mut err) == 0 }
}

/// Denies every thread of the helper new sockets with a seccomp filter, or returns false. It
/// starts with no socket to use instead. File writes stay allowed.
#[cfg(target_os = "linux")]
pub fn deny_network() -> bool {
    use libc::{BPF_ABS, BPF_JEQ, BPF_JGE, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W};
    // AUDIT_ARCH_X86_64 and AUDIT_ARCH_AARCH64, which libc lacks.
    let arch = match std::env::consts::ARCH {
        "x86_64" => 0xc000_003e,
        "aarch64" => 0xc000_00b7,
        _ => return false,
    };
    // x86-64's second syscall table (x32) numbers the same calls from here.
    const X32: u32 = 0x4000_0000;
    let op = |code: u32, k: u32, jt: u8, jf: u8| libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    let load = |offset: usize| op(BPF_LD | BPF_W | BPF_ABS, offset as u32, 0, 0);
    let is = |nr: libc::c_long, jt: u8| op(BPF_JMP | BPF_JEQ | BPF_K, nr as u32, jt, 0);
    // A jump skips that many of the lines below it.
    let mut filter = [
        load(std::mem::offset_of!(libc::seccomp_data, arch)),
        op(BPF_JMP | BPF_JEQ | BPF_K, arch, 0, 6),
        load(std::mem::offset_of!(libc::seccomp_data, nr)),
        op(BPF_JMP | BPF_JGE | BPF_K, X32, 4, 0),
        is(libc::SYS_socket, 3),
        // A datagram pair can still send to any Unix socket by name.
        is(libc::SYS_socketpair, 2),
        // A ring opens sockets without the socket call.
        is(libc::SYS_io_uring_setup, 1),
        op(BPF_RET | BPF_K, libc::SECCOMP_RET_ALLOW, 0, 0),
        op(
            BPF_RET | BPF_K,
            libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
            0,
            0,
        ),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as libc::c_ushort,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: prctl takes no pointers here; seccomp reads `program` and its filter, which
    // outlive the call. TSYNC covers threads the parsers already started, or fails.
    unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
            && libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                libc::SECCOMP_FILTER_FLAG_TSYNC,
                &program,
            ) == 0
    }
}

/// No block on Windows until E05: the helper only has no network code to call.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn deny_network() -> bool {
    true
}

/// The memory a process uses in bytes, or `None` when it is gone or unknown. On macOS this is the
/// physical footprint: Vision's shared buffers add to the resident size with every page it reads,
/// though the process holds no more memory.
pub fn memory(pid: u32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: rusage_info_v4 is plain data, and proc_pid_rusage fills one for RUSAGE_INFO_V4.
        let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        let r = unsafe {
            libc::proc_pid_rusage(
                pid as libc::c_int,
                libc::RUSAGE_INFO_V4,
                (&mut info as *mut libc::rusage_info_v4).cast(),
            )
        };
        (r == 0).then_some(info.ri_phys_footprint)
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
