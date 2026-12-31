//! hemocc / hemocc++: run the real compiler with exactly the arguments given.
//!
//! If HEMOD_DIR has an index that lists this compile, hemocc++ adds the PCH that was built
//! for its key. If the compile then fails, it runs again without the PCH, so a problem with
//! a PCH can never break a build. The same if it read anything else than when the package
//! was compared.
//!
//! The real compiler comes from HEMOD_REAL_CC or HEMOD_REAL_CXX, by default "clang" or
//! "clang++". A plain name is looked up in PATH, which is how Portage puts ccache in front
//! of the compiler, so ccache keeps working. Only compiles with a PCH go past it.
//!
//! There is no Rust `main`, because the code that runs before it changes how signals are
//! handled, and the compiler would inherit that.
#![no_main]

use hemod::key::{self, Key};
use hemod::reads::{self, Failed, Files, Time, Work};
use hemod::sys::{self, path};
use std::ffi::{c_char, c_int, c_long, c_uint, CStr, CString, OsString};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};

extern "C" {
    fn _exit(status: c_int) -> !;
    fn access(path: *const c_char, mode: c_int) -> c_int;
    fn alarm(seconds: c_uint) -> c_uint;
    fn clock_gettime(clock: c_int, time: *mut Timespec) -> c_int;
    fn dup2(from: c_int, to: c_int) -> c_int;
    fn execv(path: *const c_char, args: *const *const c_char) -> c_int;
    fn flock(fd: c_int, how: c_int) -> c_int;
    fn fork() -> c_int;
    fn raise(signal: c_int) -> c_int;
    fn setenv(name: *const c_char, value: *const c_char, replace: c_int) -> c_int;
    fn sigaction(signal: c_int, new: *const Sigaction, old: *mut Sigaction) -> c_int;
    fn signal(signal: c_int, handler: usize) -> usize;
    fn unsetenv(name: *const c_char) -> c_int;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
}

#[repr(C)]
#[derive(Default)]
struct Timespec {
    seconds: i64,
    nanoseconds: c_long,
}

/// As in the C library for x86-64 and other 64 bit processors, but not for MIPS.
#[repr(C)]
struct Sigaction {
    handler: usize,
    mask: [u64; 16],
    flags: c_int,
    restorer: usize,
}

/// What runs if there is no PCH: the real compiler, with the arguments as they came. The
/// strings live as long as the process.
struct Compiler {
    file: CString,
    args: Vec<*const c_char>,
}

// SAFETY: nothing writes to them, and there is only one thread.
unsafe impl Send for Compiler {}
unsafe impl Sync for Compiler {}

impl Compiler {
    /// Becomes this program. Returns only if that doesn't work.
    fn run(&self) {
        // SAFETY: the list ends with a null pointer, and each string with a NUL.
        unsafe { execv(self.file.as_ptr(), self.args.as_ptr()) };
    }
}

fn env(name: &str) -> Option<Vec<u8>> {
    std::env::var_os(name).map(OsString::into_vec)
}

fn show(text: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(text)
}

/// `eprintln!` stops the program if stderr is closed.
fn say(text: String) {
    let _ = std::io::stderr().write_all((text + "\n").as_bytes());
}

fn is_program(file: &[u8]) -> bool {
    const X_OK: c_int = 1;
    let Ok(name) = CString::new(file) else { return false };
    // SAFETY: the name ends with a NUL.
    std::fs::metadata(path(file)).is_ok_and(|m| m.is_file()) && unsafe { access(name.as_ptr(), X_OK) } == 0
}

/// True if this is this program, under any name. Running it would loop forever.
fn is_self(file: &[u8]) -> bool {
    let id = |p| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    id(path(b"/proc/self/exe")).is_some_and(|me| id(path(file)) == Some(me))
}

/// Like the shell's lookup, but skips this program and empty PATH entries.
fn find_in_path(name: &[u8]) -> Option<Vec<u8>> {
    let dirs = env("PATH")?;
    let mut files = dirs.split(|&c| c == b':').filter(|d| !d.is_empty()).map(|d| [d, b"/", name].concat());
    files.find(|f| is_program(f) && !is_self(f))
}

/// The real compiler, or what is wrong with it.
fn find_compiler(me: &str, var: &str, default: &str) -> Result<Vec<u8>, String> {
    let real = env(var).filter(|v| !v.is_empty()).unwrap_or_else(|| default.into());
    if !real.contains(&b'/') {
        return find_in_path(&real).ok_or_else(|| format!("{me}: can't find the real compiler \"{}\" in PATH; set {var}", show(&real)));
    }
    if !is_program(&real) {
        return Err(format!("{me}: {var} is set to {}, which isn't a program", show(&real)));
    }
    if is_self(&real) {
        return Err(format!("{me}: {var} points back to {me} itself"));
    }
    Ok(real)
}

/// What the index says about this compile.
struct Entry {
    /// The work directory.
    given: Vec<u8>,
    real: Vec<u8>,
    /// See reads.rs, or "-" if the planner had no record.
    reads: Vec<u8>,
    pch: Vec<u8>,
}

/// The index has two header lines, "hemod-index-2" and "work<TAB>GIVEN<TAB>REAL", and then
/// "KEY<TAB>SOURCE<TAB>READS" lines. It is complete from the moment it exists, and never
/// changes. It only goes away, see `note_change`.
fn look_up(dir: &[u8], k: &Key) -> Option<Entry> {
    let index = std::fs::read(path(&[dir, b"/index"].concat())).ok()?;
    let line = |from: usize| Some(&index[from..sys::find_byte(&index, from, b'\n')?]);
    let header = index.strip_prefix(b"hemod-index-2\nwork\t")?;
    let work = line(index.len() - header.len())?;
    let tab = sys::find_byte(work, 0, b'\t')?;
    let start = [b"\n", k.key.as_bytes(), b"\t", k.source, b"\t"].concat();
    let reads = line(sys::find(&index, 0, &start)? + start.len())?;
    let (given, real) = (&work[..tab], &work[tab + 1..]);
    if given.is_empty() || real.is_empty() || reads.is_empty() {
        return None;
    }
    let pch = [dir, b"/", k.key.as_bytes(), b".pch"].concat();
    Some(Entry { given: given.into(), real: real.into(), reads: reads.into(), pch })
}

/// The planner runs next to the first build steps and holds a lock on "planning". Wait for
/// it, so which compiles use a PCH doesn't depend on timing. The kernel frees the lock
/// however the planner ends. The alarm is only there so that nothing can hold up a build
/// for good.
fn wait_for_plan(dir: &[u8]) {
    const LONGEST_WAIT: c_uint = 120; // seconds
    const O_DIRECTORY: c_int = if cfg!(target_arch = "aarch64") { 0o40000 } else { 0o200000 };
    const LOCK_SH: c_int = 1;
    const LOCK_NB: c_int = 4;
    const SIGALRM: c_int = 14;
    extern "C" fn stop_waiting(_: c_int) {}

    let Ok(lock) = File::options().read(true).custom_flags(O_DIRECTORY).open(path(&[dir, b"/planning"].concat())) else { return };
    let limit = env("HEMOD_LONGEST_WAIT").and_then(|v| std::str::from_utf8(&v).ok()?.parse().ok()); // for the tests
    // SAFETY: the descriptor is open, the handler does nothing, and both structures are complete.
    unsafe {
        if flock(lock.as_raw_fd(), LOCK_SH | LOCK_NB) == 0 {
            return;
        }
        // No SA_RESTART, so that the alarm ends the wait.
        let wake = Sigaction { handler: stop_waiting as extern "C" fn(c_int) as usize, mask: [0; 16], flags: 0, restorer: 0 };
        let mut before = Sigaction { handler: 0, mask: [0; 16], flags: 0, restorer: 0 };
        sigaction(SIGALRM, &wake, &mut before);
        alarm(limit.unwrap_or(LONGEST_WAIT));
        if flock(lock.as_raw_fd(), LOCK_SH) != 0 {
            say("hemocc++: hemod-plan takes too long, going on without a PCH".into());
        }
        alarm(0);
        sigaction(SIGALRM, &before, std::ptr::null_mut());
    }
}

/// Can the list of what this compile reads be read again afterwards?
fn keeps_list(file: &[u8]) -> bool {
    file != b"-" && std::fs::metadata(path(file)).map_or(true, |m| m.is_file())
}

/// One line per failed PCH compile, for the build's summary.
fn note_failure(dir: &[u8], source: &[u8], errors: &File) {
    let mut text = vec![0; 4095];
    let n = errors.read_at(&mut text, 0).unwrap_or(0);
    let error = sys::find(&text[..n], 0, b"error: ").map_or(&b""[..], |at| text[at..n].split(|&c| c == b'\n').next().unwrap_or(b""));
    let line = [source, b"\t", &error[..error.len().min(500)], b"\n"].concat();
    if let Ok(mut f) = File::options().append(true).create(true).mode(0o600).open(path(&[dir, b"/failed"].concat())) {
        if let Err(e) = f.write_all(&line) {
            say(format!("hemocc++: note_failure: {}", sys::describe(&e)));
        }
    }
}

/// The compile read something else than when the package was compared. Its result may still
/// be right, but nobody has checked that. The rest of the build probably has the same
/// difference, so remove the index, and no other compile starts with a PCH. The first one
/// leaves what it read in "changed", for the build's summary.
fn note_change(dir: &[u8], source: &[u8], lines: &[u8]) {
    if let Ok(mut f) = File::options().write(true).create_new(true).mode(0o600).open(path(&[dir, b"/changed"].concat())) {
        if let Err(e) = f.write_all(&[source, b"\n", lines].concat()) {
            say(format!("hemocc++: note_change: {}", sys::describe(&e)));
        }
    }
    let _ = std::fs::remove_file(path(&[dir, b"/index"].concat()));
}

/// Did this compile read the same files, with the same contents, as the one that was
/// compared? Clang's own list has every file, also one that only __has_include found, or
/// that a build step made without telling Ninja. Another file in the PCH is the planner's
/// business: it has compared Clang's list for that before.
///
/// If a file changed during the compile, nobody can say what the compile read. That has
/// nothing to do with the record, so other compiles can still use their PCH.
fn read_the_same(e: &Entry, k: &Key, cwd: &[u8], dir: &[u8], start: Time) -> bool {
    if e.reads == b"-" {
        return true; // hemod's own tests can plan without a record
    }
    let (mut read, mut in_pch) = (Files::new(), Files::new());
    let lists = reads::add_list(&mut in_pch, cwd, &[&e.pch, &b".d"[..]].concat()) && reads::add_list(&mut read, cwd, k.deps);
    let lines = match lists.then(|| reads::digest(&read, &in_pch, &Work { given: &e.given, real: &e.real }, None, Some(start))) {
        Some(Ok((sum, _))) if sum.as_bytes() == e.reads => return true,
        Some(Ok((_, lines))) => lines,
        Some(Err(Failed::Changed)) => return false,
        Some(Err(Failed::Unreadable(_))) | None => Vec::new(),
    };
    note_change(dir, k.source, &lines);
    false
}

/// The earliest time that the kernel gives to a file that changes from now on, later than
/// that of any file that was finished before. Otherwise a header made just before the
/// compile would look as if it had changed during it. Most files get the time of a clock
/// that only moves on every few milliseconds, and is always a little behind. But since
/// Linux 6.13, one that somebody looked at since its last change gets the exact time. So
/// this waits until the slow clock has passed what the exact one shows at first.
fn next_tick() -> Time {
    const CLOCK_REALTIME: c_int = 0;
    const CLOCK_REALTIME_COARSE: c_int = 5;
    let clock = |which| {
        let mut t = Timespec::default();
        // SAFETY: the structure is complete, as for any 64 bit processor.
        unsafe { clock_gettime(which, &mut t) };
        (t.seconds, t.nanoseconds)
    };
    let first = clock(CLOCK_REALTIME);
    loop {
        let now = clock(CLOCK_REALTIME_COARSE);
        // If somebody sets the clock back, don't wait until it gets there again.
        if now > first || clock(CLOCK_REALTIME) < first {
            return now;
        }
        std::thread::sleep(std::time::Duration::from_micros(100));
    }
}

/// Runs the compile with the PCH. Returns only if it has to be done again without it.
fn compile_with_pch(real: &Compiler, dir: &[u8], cwd: &[u8], k: &Key, e: &Entry) {
    const EINTR: i32 = 4;
    let (Ok(mut errors), Ok(pch)) = (sys::memory_file(c"hemocc-errors"), CString::new(&*e.pch)) else { return };
    let mut args = real.args.clone();
    args.pop(); // the null pointer
    args.extend([c"-include-pch".as_ptr(), pch.as_ptr(), std::ptr::null()]);
    let start = next_tick();
    // SAFETY: there is only this thread, so the child can use the C library. All strings end
    // with a NUL, and the list with a null pointer.
    let pid = unsafe { fork() };
    if pid < 0 {
        return;
    }
    if pid == 0 {
        unsafe {
            // A PCH differs in a few bytes each time it is built, so ccache could never reuse
            // the result and would only fill up. All other compiles, also the repeat without
            // the PCH, keep using it.
            setenv(c"CCACHE_DISABLE".as_ptr(), c"1".as_ptr(), 1);
            unsetenv(c"CCACHE_NODISABLE".as_ptr()); // would win over CCACHE_DISABLE
            setenv(c"CCACHE_PREFIX".as_ptr(), c"".as_ptr(), 1); // it would still run that, and distcc can't use a PCH
            if dup2(errors.as_raw_fd(), 2) >= 0 {
                execv(real.file.as_ptr(), args.as_ptr());
            }
            _exit(127);
        }
    }
    let mut status = 0;
    // SAFETY: the number is that of our child.
    while unsafe { waitpid(pid, &mut status, 0) } < 0 {
        if std::io::Error::last_os_error().raw_os_error() != Some(EINTR) {
            return;
        }
    }
    let killed_by = status & 0x7f;
    if killed_by == 0 && status >> 8 & 0xff != 0 {
        // The second run prints the same errors if they aren't about the PCH.
        note_failure(dir, k.source, &errors);
        return;
    }
    if killed_by == 0 && !read_the_same(e, k, cwd, dir, start) {
        return;
    }
    let mut text = Vec::new();
    let _ = errors.rewind().and_then(|()| errors.read_to_end(&mut text));
    let _ = std::io::stderr().write_all(&text);
    // SAFETY: only ends this process, if killed the same way, for example when out of memory.
    unsafe {
        if killed_by != 0 {
            signal(killed_by, 0);
            raise(killed_by);
        }
        _exit((killed_by != 0).into())
    }
}

/// # Safety
/// The C library calls this once, with `argc` strings in `argv` and a null pointer after them.
#[no_mangle]
pub unsafe extern "C" fn main(argc: c_int, argv: *const *const c_char) -> c_int {
    // SAFETY: see above. The strings live as long as the process, and nothing changes them.
    let given: &'static [*const c_char] = unsafe { std::slice::from_raw_parts(argv, usize::try_from(argc).unwrap_or(0)) };
    // SAFETY: the same.
    let args: Vec<&'static [u8]> = given.iter().map(|a| unsafe { CStr::from_ptr(*a) }.to_bytes()).collect();
    let name = args.first().map_or(&b"hemocc"[..], |a| key::base(a));
    let (me, var, default) = match name {
        b"hemocc" => ("hemocc", "HEMOD_REAL_CC", "clang"),
        b"hemocc++" => ("hemocc++", "HEMOD_REAL_CXX", "clang++"),
        _ => {
            say(format!("hemocc: called as \"{}\", but it only works as hemocc or hemocc++", show(name)));
            return 1;
        }
    };
    let real = match find_compiler(me, var, default) {
        Ok(real) => real,
        Err(why) => {
            say(why);
            return 1;
        }
    };
    // Same argv[0] as a shell would pass: clang and ccache both read it.
    let shown = env(var).filter(|v| !v.is_empty()).unwrap_or_else(|| default.into());
    let (Ok(file), Ok(shown)) = (CString::new(real), CString::new(shown)) else { return 1 };
    let mut list = vec![CString::into_raw(shown).cast_const()];
    list.extend(given.iter().skip(1));
    list.push(std::ptr::null());
    let real: &'static Compiler = Box::leak(Box::new(Compiler { file, args: list }));

    if me == "hemocc++" {
        // A mistake in the code below must not fail a build that works without it.
        std::panic::set_hook(Box::new(|_| real.run()));
        if let (Some(dir), Ok(cwd)) = (env("HEMOD_DIR").filter(|d| !d.is_empty()), std::env::current_dir()) {
            let cwd = cwd.as_os_str().as_bytes();
            if let Ok(k) = key::key(&args, cwd) {
                if keeps_list(k.deps) {
                    wait_for_plan(&dir);
                    if let Some(e) = look_up(&dir, &k) {
                        compile_with_pch(real, &dir, cwd, &k, &e);
                    }
                }
            }
        }
    }
    real.run();
    let why = std::io::Error::last_os_error();
    say(format!("{me}: can't run {}: {}", real.file.to_string_lossy(), sys::describe(&why)));
    1
}
