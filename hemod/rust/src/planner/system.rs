//! The files and programs that the planner uses. Everything it does to the system goes
//! through here, so the tests can put a small world of their own in its place, where any
//! step can fail.

use super::{at, IoError};
use crate::sys;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// One command. The environment is ours, plus `env` and without HEMOD_DIR: hemocc++ would
/// look for the index there, and wait for this planner to end. CCACHE_NODISABLE is left out
/// too, because it wins over CCACHE_DISABLE.
#[derive(Default, Debug)]
pub struct Request {
    pub argv: Vec<String>,
    pub cwd: String,
    pub env: &'static [(&'static str, &'static str)],
    pub stdin: Vec<u8>,
}

#[derive(Default)]
pub struct Answer {
    /// It ended by itself, with status 0.
    pub ok: bool,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
}

pub struct Stat {
    pub is_dir: bool,
    pub len: u64,
}

pub trait System: Sync {
    fn run(&self, r: &Request) -> Result<Answer, IoError>;
    fn read(&self, path: &str) -> Result<Vec<u8>, IoError>;
    /// Writes a file that is either complete or not there.
    fn write(&self, path: &str, data: &[u8], mode: u32) -> Result<(), IoError>;
    /// Removes a file that nothing depends on.
    fn remove(&self, path: &str);
    /// `None` if there is no such file.
    fn stat(&self, path: &str) -> Result<Option<Stat>, IoError>;
    /// The names in a directory. Empty if it can't be read.
    fn list(&self, dir: &str) -> Vec<String>;
    /// The path with its links resolved. The same path if that doesn't work.
    fn resolve(&self, path: &str) -> String;

    /// At most `jobs` at once. The answers are in the same order.
    fn run_all(&self, all: &[Request], jobs: usize) -> Result<Vec<Answer>, IoError> {
        in_parallel(all, jobs, |r| self.run(r)).into_iter().collect()
    }
}

/// `f` of each item, with at most `jobs` threads, in the same order.
pub fn in_parallel<T: Sync, R: Send>(items: &[T], jobs: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some((i, item)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, items.get(i)?))) {
            done.push((i, f(item)));
        }
        done
    };
    let mut all: Vec<(usize, R)> = std::thread::scope(|s| {
        let helpers: Vec<_> = (1..jobs.min(items.len())).map(|_| s.spawn(work)).collect();
        let mut all = work();
        all.extend(helpers.into_iter().flat_map(|h| h.join().expect("a panic ends the program")));
        all
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

/// Waits until this program has ended, or the time is over, on a kernel that can't tell when it does.
fn look_until(child: &mut Child, end: Instant) -> std::io::Result<()> {
    while child.try_wait()?.is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// The real system.
pub struct Host {
    /// The longest a program may run. The build waits for the planner, but not forever.
    pub limit: Duration,
}

impl Default for Host {
    fn default() -> Host {
        Host { limit: Duration::from_secs(60) }
    }
}

impl System for Host {
    fn read(&self, path: &str) -> Result<Vec<u8>, IoError> {
        at(path, std::fs::read(path))
    }

    fn write(&self, path: &str, data: &[u8], mode: u32) -> Result<(), IoError> {
        let part = format!("{path}.{}.part", std::process::id());
        let done = (|| {
            let mut f = File::options().write(true).create_new(true).mode(mode).open(&part)?;
            f.write_all(data)?;
            std::fs::rename(&part, path)
        })();
        if done.is_err() {
            self.remove(&part);
        }
        at(path, done)
    }

    fn remove(&self, path: &str) {
        let _ = std::fs::remove_file(path);
    }

    fn stat(&self, path: &str) -> Result<Option<Stat>, IoError> {
        use std::io::ErrorKind::{NotADirectory, NotFound};
        match std::fs::metadata(path) {
            Ok(m) => Ok(Some(Stat { is_dir: m.is_dir(), len: m.len() })),
            Err(e) if matches!(e.kind(), NotFound | NotADirectory) => Ok(None),
            Err(e) => at(path, Err(e)),
        }
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries.filter_map(|e| e.file_name().into_string().ok()).collect()
    }

    fn resolve(&self, path: &str) -> String {
        std::fs::canonicalize(path).ok().and_then(|p| p.into_os_string().into_string().ok()).unwrap_or_else(|| path.to_string())
    }

    /// Input and output are files in memory, so nobody has to feed or empty a pipe.
    fn run(&self, r: &Request) -> Result<Answer, IoError> {
        let name = &r.argv[0];
        let (mut out, mut err) = (at(name, sys::memory_file(c"out"))?, at(name, sys::memory_file(c"err"))?);
        let input = || -> std::io::Result<Stdio> {
            if r.stdin.is_empty() {
                return Ok(Stdio::null());
            }
            let mut f = sys::memory_file(c"in")?;
            f.write_all(&r.stdin)?;
            f.rewind()?;
            Ok(f.into())
        };
        let mut command = Command::new(name);
        command.args(&r.argv[1..]).current_dir(&r.cwd).env_remove("HEMOD_DIR").env_remove("CCACHE_NODISABLE").envs(r.env.iter().copied());
        command.stdin(at(name, input())?).stdout(at(name, out.try_clone())?).stderr(at(name, err.try_clone())?);
        // Is it the program that is missing, or the directory?
        let failed = |e| at(&r.cwd, std::fs::metadata(format!("{}/.", r.cwd))).err().unwrap_or(IoError::new(name, sys::describe(&e)));
        let mut child = command.process_group(0).spawn().map_err(failed)?;
        let end = Instant::now() + self.limit;
        if sys::wait_for(child.id(), self.limit).is_none() {
            at(name, look_until(&mut child, end))?;
        }
        if at(name, child.try_wait())?.is_none() {
            sys::kill_group(child.id()); // it took too long
        }
        let status = at(name, child.wait())?;
        let mut answer = Answer { ok: status.success(), ..Answer::default() };
        for (f, data) in [(&mut out, &mut answer.out), (&mut err, &mut answer.err)] {
            at(name, f.rewind().and_then(|()| f.read_to_end(data)))?;
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str, stdin: &[u8]) -> Request {
        Request { argv: ["sh", "-c", script].map(String::from).to_vec(), cwd: "/".into(), env: &[("HEMOD_X", "y")], stdin: stdin.to_vec() }
    }

    #[test]
    fn output_input_and_status() {
        let a = Host::default().run(&sh("cat; pwd; echo $HEMOD_X >&2", b"in\n")).unwrap();
        assert!(a.ok && a.out == b"in\n/\n" && a.err == b"y\n");
        assert!(!Host::default().run(&sh("exit 3", b"")).unwrap().ok);
        assert!(!Host::default().run(&sh("kill -9 $$", b"")).unwrap().ok);
        let missing = Request { argv: vec!["hemod-no-such-program".into()], cwd: "/".into(), ..Request::default() };
        assert_eq!(Host::default().run(&missing).err().unwrap(), IoError::new("hemod-no-such-program", "No such file or directory"));
        let nowhere = Request { cwd: "/no/dir".into(), ..sh("", b"") };
        assert_eq!(Host::default().run(&nowhere).err().unwrap(), IoError::new("/no/dir", "No such file or directory"));
    }

    #[test]
    fn much_output_and_a_process_that_stays() {
        let start = Instant::now();
        let a = Host::default().run(&sh("head -c 3000000 /dev/zero; sleep 9 & exit 0", b"")).unwrap();
        assert!(a.ok && a.out.len() == 3_000_000 && start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn one_that_never_ends_is_stopped() {
        let start = Instant::now();
        let slow = Host { limit: Duration::from_millis(200) };
        assert!(!slow.run(&sh("exec sleep 20", b"")).unwrap().ok);
        assert!(slow.run_all(&[sh("exec sleep 20", b""), sh("exit 0", b"")], 2).unwrap().iter().map(|a| a.ok).eq([false, true]));
        // Also what it has started itself.
        let a = slow.run(&sh("sleep 20 & echo $!; wait", b"")).unwrap();
        let left = format!("/proc/{}/stat", String::from_utf8_lossy(&a.out).trim());
        while std::fs::read_to_string(&left).is_ok_and(|s| !s.contains(") Z ")) {
            assert!(start.elapsed() < Duration::from_secs(10));
        }
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn looking_now_and_then() {
        let start = Instant::now();
        let mut child = Command::new("sleep").arg("20").spawn().unwrap();
        look_until(&mut child, start + Duration::from_millis(50)).unwrap();
        assert!(child.try_wait().unwrap().is_none() && start.elapsed() >= Duration::from_millis(50));
        child.kill().unwrap();
        look_until(&mut child, start + Duration::from_secs(20)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn files() {
        let dir = std::env::temp_dir().join(format!("hemod-files-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (d, f) = (dir.to_str().unwrap(), format!("{}/a", dir.display()));
        let host = Host::default();
        assert!(host.stat(&f).unwrap().is_none() && host.read(&f).unwrap_err().why == "No such file or directory");
        host.write(&f, b"1", 0o444).unwrap();
        host.write(&f, b"22", 0o444).unwrap(); // also over a file that nobody may write to
        assert!(host.read(&f).unwrap() == b"22" && host.list(d) == ["a"] && host.stat(&f).unwrap().unwrap().len == 2);
        assert!(host.stat(&format!("{f}/b")).unwrap().is_none() && host.stat(d).unwrap().unwrap().is_dir);
        assert!(host.write(&format!("{d}/no/b"), b"", 0o644).is_err() && host.write(d, b"", 0o644).is_err() && host.list(d) == ["a"]);
        std::os::unix::fs::symlink(&f, dir.join("l")).unwrap();
        assert!(host.resolve(&format!("{d}/l")) == host.resolve(&f) && host.resolve("/no/../no/x") == "/no/../no/x");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn many_at_once_in_order() {
        let all: Vec<Request> = (0..20).map(|i| sh(&format!("sleep 0.0{}; echo {i}", 9 - i % 10), b"")).collect();
        for jobs in [0, 1, 8, 100] {
            let out: Vec<String> = Host::default().run_all(&all[..if jobs < 2 { 3 } else { 20 }], jobs).unwrap().iter().map(|a| String::from_utf8_lossy(&a.out).trim().into()).collect();
            assert!(out.iter().enumerate().all(|(i, o)| *o == i.to_string()));
        }
    }
}
