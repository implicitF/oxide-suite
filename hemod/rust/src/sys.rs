//! What Rust's own library doesn't have. All `unsafe` code is here, in `sha256.rs` and in
//! `bin/hemocc.rs`.

use std::ffi::{c_char, c_int, c_uint, c_void, CStr, OsStr};
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

extern "C" {
    fn memchr(s: *const c_void, c: c_int, n: usize) -> *const c_void;
    fn memmem(s: *const c_void, n: usize, what: *const c_void, len: usize) -> *const c_void;
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    fn syscall(number: std::ffi::c_long, ...) -> std::ffi::c_long;
    fn poll(fds: *mut PollFd, n: std::ffi::c_ulong, ms: c_int) -> c_int;
    fn kill(pid: c_int, signal: c_int) -> c_int;
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

pub fn path(p: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(p))
}

/// Where the byte is, at `from` or after it.
pub fn find_byte(b: &[u8], from: usize, c: u8) -> Option<usize> {
    let rest = b.get(from..)?;
    // SAFETY: it reads only inside `rest`, and returns NULL or a place in it.
    let at = unsafe { memchr(rest.as_ptr().cast(), c.into(), rest.len()) };
    (!at.is_null()).then(|| at as usize - b.as_ptr() as usize)
}

/// Where these bytes start, at `from` or after it.
pub fn find(b: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    let rest = b.get(from..)?;
    // SAFETY: as above.
    let at = unsafe { memmem(rest.as_ptr().cast(), rest.len(), what.as_ptr().cast(), what.len()) };
    (!at.is_null()).then(|| at as usize - b.as_ptr() as usize)
}

/// A file that is only in memory. Programs that this one starts don't inherit it.
pub fn memory_file(name: &CStr) -> std::io::Result<File> {
    const MFD_CLOEXEC: c_uint = 1;
    // SAFETY: the name ends with a NUL, and the new descriptor belongs to no one else.
    unsafe {
        match memfd_create(name.as_ptr(), MFD_CLOEXEC) {
            -1 => Err(std::io::Error::last_os_error()),
            fd => Ok(File::from_raw_fd(fd)),
        }
    }
}

/// Waits until this child process has ended, or the time is over. `None` if the kernel is
/// too old to tell.
pub fn wait_for(pid: u32, limit: Duration) -> Option<()> {
    const PIDFD_OPEN: std::ffi::c_long = 434; // the same on all processors
    const POLLIN: i16 = 1;
    // SAFETY: the process is our child and wasn't waited for, so the number is still its own.
    let fd = unsafe {
        match syscall(PIDFD_OPEN, pid as c_int, 0 as c_uint) {
            -1 => return None,
            fd => OwnedFd::from_raw_fd(fd as c_int),
        }
    };
    let end = std::time::Instant::now() + limit;
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now()).as_millis().min(1 << 30) as c_int;
        let mut p = PollFd { fd: fd.as_raw_fd(), events: POLLIN, revents: 0 };
        // SAFETY: one entry, which lives until the call returns.
        if unsafe { poll(&mut p, 1, left) } >= 0 || left == 0 {
            return Some(());
        }
    }
}

/// Ends all processes in the group that this child process leads.
pub fn kill_group(leader: u32) {
    const SIGKILL: c_int = 9;
    // SAFETY: it only sends a signal. The child wasn't waited for, so the number is still its own.
    unsafe { kill(-(leader as c_int), SIGKILL) };
}

/// The error in words, as `strerror` gives it.
pub fn describe(e: &std::io::Error) -> String {
    let text = e.to_string();
    match text.rfind(" (os error ") {
        Some(at) => text[..at].to_string(),
        None => text,
    }
}
