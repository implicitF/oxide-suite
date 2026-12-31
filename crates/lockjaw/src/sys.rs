//! What Rust's own library doesn't have. All `unsafe` code of this program is here.

use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, CString};
use std::fs::File;
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

extern "C" {
    fn mkfifo(path: *const c_char, mode: c_uint) -> c_int;
    fn flock(fd: c_int, how: c_int) -> c_int;
    fn ioctl(fd: c_int, what: c_ulong, ...) -> c_int;
    fn kill(pid: c_int, signal: c_int) -> c_int;
    fn signal(signal: c_int, handler: usize) -> usize;
    fn setsid() -> c_int;
    fn syscall(number: c_long, ...) -> c_long;
    fn poll(fds: *mut PollFd, n: c_ulong, ms: c_int) -> c_int;
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

pub const TERM: c_int = 15;
pub const CONT: c_int = 18;
pub const STOP: c_int = 19;

fn check(result: c_int) -> Result<c_int> {
    if result == -1 { Err(Error::last_os_error()) } else { Ok(result) }
}

pub fn make_fifo(path: &Path) -> Result<()> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: the path ends with a NUL and lives until the call returns.
    check(unsafe { mkfifo(path.as_ptr(), 0o660) }).map(drop)
}

#[derive(Clone, Copy)]
pub enum Lock {
    Shared = 1,
    Exclusive = 2,
    None = 8,
}

/// Locks a file, and waits for that if `wait`. False if another process has it.
pub fn lock(file: &File, how: Lock, wait: bool) -> bool {
    const NOW: c_int = 4;
    loop {
        // SAFETY: the descriptor is open.
        match check(unsafe { flock(file.as_raw_fd(), how as c_int | if wait { 0 } else { NOW }) }) {
            Ok(_) => return true,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
}

/// How many bytes wait in a pipe.
pub fn waiting(pipe: &File) -> usize {
    const FIONREAD: c_ulong = 0x541b;
    let mut n: c_int = 0;
    // SAFETY: this request writes one int.
    let result = unsafe { ioctl(pipe.as_raw_fd(), FIONREAD, &mut n as *mut c_int) };
    if result == -1 { 0 } else { n.max(0) as usize }
}

pub fn send(pid: i32, signal: c_int) -> bool {
    // SAFETY: it only sends a signal. A pid of 0 or less would mean a group.
    pid > 0 && unsafe { kill(pid, signal) } == 0
}

static ENDING: AtomicBool = AtomicBool::new(false);

extern "C" fn note_end(_: c_int) {
    ENDING.store(true, Ordering::Relaxed);
}

/// Makes SIGTERM only set what `ending` returns. The signals of a terminal are ignored:
/// the build gets them too, and its end is what counts.
pub fn catch_term() {
    const IGNORE: usize = 1;
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        signal(TERM, note_end as extern "C" fn(c_int) as usize);
        for s in [1, 2, 3, 13] {
            signal(s, IGNORE);
        }
    }
}

pub fn ending() -> bool {
    ENDING.load(Ordering::Relaxed)
}

pub fn own_session() {
    // SAFETY: no arguments. It fails only for a leader of a group, which changes nothing.
    unsafe { setsid() };
}

/// A handle for a process. It stays that process even if the number is used again.
pub fn process(pid: i32) -> Result<OwnedFd> {
    const PIDFD_OPEN: c_long = 434; // the same on all processors
    // SAFETY: the new descriptor belongs to no one else.
    match unsafe { syscall(PIDFD_OPEN, pid, 0 as c_uint) } {
        -1 => Err(Error::last_os_error()),
        fd => Ok(unsafe { OwnedFd::from_raw_fd(fd as c_int) }),
    }
}

/// Waits until the process has ended or the time is over. True if it has ended.
pub fn ended(process: &OwnedFd, limit: Duration) -> bool {
    const POLLIN: i16 = 1;
    let mut p = PollFd { fd: process.as_raw_fd(), events: POLLIN, revents: 0 };
    // SAFETY: one entry, which lives until the call returns.
    unsafe { poll(&mut p, 1, limit.as_millis().min(1 << 30) as c_int) > 0 }
}
