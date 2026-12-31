//! lockjaw: all packages that are being built share one pool of job slots, and no more jobs
//! start than there is memory for.
//!
//!     lockjaw join --dir DIR --jobs N --watch PID [--expect BYTES] [--report FILE] [--owner UID:GID]
//!     lockjaw leave PID
//!
//! `join` starts a helper in the background, and prints its number and the path of the pool.
//! The helper ends by itself when the process PID does. There is one for each package that is
//! being compiled. All of them keep the pool open, and one of them, whoever has the lock on
//! `leader`, looks after it. When it ends, the next one takes over. The last one to leave
//! removes the directory. So nothing runs or stays when nothing is being built.

mod governor;
mod jobs;
mod memory;
mod sys;

use governor::{Governor, Seen, RECENT};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use sys::Lock;

fn fail(text: impl Into<String>) -> Error {
    Error::other(text.into())
}

/// For root: whom the pool belongs to. Portage builds a few packages as root, and they share
/// it with those it builds as its own user.
static OWNER: OnceLock<(u32, u32)> = OnceLock::new();

fn give(path: &Path) -> Result<()> {
    match OWNER.get() {
        Some((user, group)) => std::os::unix::fs::lchown(path, Some(*user), Some(*group)),
        None => Ok(()),
    }
}

fn open(path: &Path) -> Result<File> {
    const NOFOLLOW: i32 = 0o400000;
    const NONBLOCK: i32 = 0o4000;
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o660).custom_flags(NOFOLLOW | NONBLOCK).open(path)?;
    give(path)?;
    Ok(file)
}

/// Is the open file still the one with this name?
fn same(file: &File, path: &Path) -> bool {
    matches!((file.metadata(), fs::symlink_metadata(path)), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

/// Takes the lock under which helpers come and go. The directory is made if needed.
fn door(dir: &Path) -> Result<File> {
    let path = dir.join("door");
    for _ in 0..100 {
        match fs::DirBuilder::new().mode(0o770).create(dir) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
            Err(_) => (),
            Ok(()) => give(dir)?,
        }
        let meta = fs::symlink_metadata(dir)?;
        let me = fs::metadata("/proc/self")?.uid();
        // Portage builds as its own user, and some packages as root. Nobody else belongs here.
        if !meta.is_dir() || meta.mode() & 0o002 != 0 || (meta.uid() != me && me != 0 && meta.uid() != 0) {
            return Err(fail(format!("{} belongs to someone else", dir.display())));
        }
        let Ok(file) = open(&path) else { continue }; // just removed by the last helper
        if sys::lock(&file, Lock::Exclusive, true) && same(&file, &path) {
            return Ok(file);
        }
    }
    Err(fail(format!("can't get a lock in {}", dir.display())))
}

struct Pool {
    dir: PathBuf,
    size: usize,
    slots: File,
    members: File,
    state: File,
}

impl Pool {
    fn join(dir: &Path, jobs: usize) -> Result<Pool> {
        let _door = door(dir)?;
        let members = open(&dir.join("members"))?;
        let fifo = dir.join("slots");
        let first = sys::lock(&members, Lock::Exclusive, false);
        if first {
            // Whatever is here is from builds that were killed.
            for entry in fs::read_dir(dir)?.flatten() {
                if !["door", "members"].iter().any(|n| entry.file_name() == *n) {
                    fs::remove_file(entry.path())?;
                }
            }
            sys::make_fifo(&fifo)?;
        }
        let mut slots = open(&fifo)?;
        let state = open(&dir.join("state"))?;
        let mut pool = if first {
            // A build tool has one slot of its own without asking, and takes the others here.
            // So one build alone runs N jobs, and each further one adds at most one.
            slots.write_all(&vec![b'+'; jobs - 1])?;
            Pool { dir: dir.into(), size: jobs - 1, slots, members, state }
        } else {
            Pool { dir: dir.into(), size: 0, slots, members, state }
        };
        if first {
            pool.save(0)?;
        } else {
            pool.size = pool.load().0;
        }
        if !sys::lock(&pool.members, Lock::Shared, true) {
            return Err(fail("can't lock the list of helpers"));
        }
        Ok(pool)
    }

    /// The size of the pool, and how many slots are kept back. In a file, so that the next
    /// leader knows.
    fn save(&mut self, held: usize) -> Result<()> {
        use std::os::unix::fs::FileExt;
        self.state.write_all_at(format!("{:6} {:6}\n", self.size, held).as_bytes(), 0)
    }

    fn load(&self) -> (usize, usize) {
        use std::os::unix::fs::FileExt;
        let mut text = [0; 14];
        let _ = self.state.read_exact_at(&mut text, 0);
        let mut numbers = std::str::from_utf8(&text).unwrap_or("").split_whitespace().map(|n| n.parse().unwrap_or(0));
        (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0))
    }

    fn leave(self) {
        let Ok(_door) = door(&self.dir) else { return };
        sys::lock(&self.members, Lock::None, true);
        if sys::lock(&self.members, Lock::Exclusive, false) {
            for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
                let _ = fs::remove_file(entry.path());
            }
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

/// What one helper tells the leader about its own build. With Portage's pid-sandbox, no
/// other process can see that build's compilers.
#[derive(Default, Debug, PartialEq)]
struct Note {
    time: u64,
    jobs: Vec<(u64, u32)>,
    peaks: Vec<u64>,
}

impl Note {
    fn text(&self) -> String {
        let jobs: Vec<String> = self.jobs.iter().map(|j| format!("{}:{}", j.0, j.1)).collect();
        let peaks: Vec<String> = self.peaks.iter().map(u64::to_string).collect();
        format!("{}\n{}\n{}\n", self.time, jobs.join(" "), peaks.join(" "))
    }

    fn parse(text: &str) -> Option<Note> {
        let mut lines = text.lines();
        Some(Note {
            time: lines.next()?.parse().ok()?,
            jobs: lines.next()?.split(' ').filter_map(|j| j.split_once(':')).filter_map(|(m, t)| Some((m.parse().ok()?, t.parse().ok()?))).collect(),
            peaks: lines.next()?.split(' ').filter_map(|p| p.parse().ok()).collect(),
        })
    }
}

/// Milliseconds since the computer started: the same for every process.
fn now_ms() -> u64 {
    let up = fs::read_to_string("/proc/uptime").unwrap_or_default();
    (up.split(' ').next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) * 1000.0) as u64
}

#[derive(Default)]
struct Report {
    most_jobs: usize,
    largest: u64,
    held_most: usize,
    held_ms: u64,
    paused: usize,
    replaced: usize,
    need: u64,
}

fn member(args: &Args) -> Result<()> {
    sys::catch_term();
    if let Some(owner) = args.owner {
        let _ = OWNER.set(owner);
    }
    let watched = sys::process(args.watch)?;
    let mut pool = Pool::join(&args.dir, args.jobs)?;
    let note = pool.dir.join(format!("note-{}", fs::metadata(pool.dir.join("door"))?.ino() ^ now_ms() << 20 ^ std::process::id() as u64));
    let leader = open(&pool.dir.join("leader"))?;
    let mut memory = memory::Memory::new();
    let mut governor = Governor::default();
    governor.before = args.expect;
    let (mut running, mut peaks): (HashMap<(i32, u64), u64>, Vec<u64>) = Default::default();
    let mut every: Vec<u64> = Vec::new();
    let mut paused: Vec<jobs::Job> = Vec::new();
    let mut last_pause = Instant::now();
    let (mut leads, mut report, mut before) = (false, Report::default(), Instant::now());
    let (mut wait, mut ready) = (Duration::ZERO, false);
    while !sys::ended(&watched, wait) && !sys::ending() {
        let Some(room) = memory.room() else { return Err(fail("can't read how much memory is free")) };
        // Look often only if it matters.
        wait = Duration::from_millis(if room.free < room.total / 2 { 100 } else { 300 });
        let mine = jobs::below(args.watch, &jobs::processes());
        let still: HashMap<(i32, u64), u64> = mine.iter().map(|j| ((j.pid, j.start), j.memory.max(*running.get(&(j.pid, j.start)).unwrap_or(&0)))).collect();
        for (_, peak) in running.iter().filter(|(k, _)| !still.contains_key(k)) {
            every.push(*peak);
            peaks.push(*peak);
        }
        running = still;
        peaks.drain(..peaks.len().saturating_sub(RECENT));
        report.most_jobs = report.most_jobs.max(mine.len());
        report.largest = report.largest.max(mine.iter().map(|j| j.memory).max().unwrap_or(0));

        let own = Note { time: now_ms(), jobs: mine.iter().map(|j| (j.memory, j.threads)).collect(), peaks: peaks.clone() };
        leads = leads || sys::lock(&leader, Lock::Exclusive, false);
        let (_, mut held) = pool.load();
        if leads {
            let (mut all_jobs, mut all_peaks) = (own.jobs.clone(), own.peaks.clone());
            for entry in fs::read_dir(&pool.dir)?.flatten() {
                if !entry.file_name().as_encoded_bytes().starts_with(b"note-") || entry.path() == note {
                    continue;
                }
                // One that wasn't written for a while is from a helper that was killed.
                if let Some(n) = fs::read_to_string(entry.path()).ok().and_then(|t| Note::parse(&t)).filter(|n| own.time.saturating_sub(n.time) < 3000) {
                    all_jobs.extend(n.jobs);
                    all_peaks.extend(n.peaks);
                }
            }
            let free = sys::waiting(&pool.slots);
            let orders = governor.decide(&Seen { free, held, size: pool.size, jobs: &all_jobs, peaks: &all_peaks, room, pressure: memory.pressure(), now_ms: own.time });
            if orders.hold > 0 {
                let mut taken = vec![0; orders.hold];
                held += pool.slots.read(&mut taken).unwrap_or(0); // others may have been faster
            }
            let back = orders.release + orders.replace;
            if back > 0 {
                pool.slots.write_all(&vec![b'+'; back])?;
                held -= orders.release;
                report.replaced += orders.replace;
            }
            pool.save(held)?;
        }
        if held > 0 {
            report.held_most = report.held_most.max(held);
            report.held_ms += before.elapsed().as_millis() as u64;
        }
        before = Instant::now();
        write_note(&note, &own)?;
        if !ready {
            // Only now, because make takes all slots it can get in its first moments.
            ready = true;
            let mut out = std::io::stdout();
            writeln!(out, "{} {}", std::process::id(), pool.dir.join("slots").display())?;
            out.flush()?;
        }

        // The last resort. Jobs that already run can still grow too much, so pause the newest.
        // The others then finish, and free what they used.
        let short = governor::reserve(room) / 2;
        paused.retain(|p| mine.iter().any(|j| j.pid == p.pid && j.start == p.start));
        let awake: Vec<&jobs::Job> = mine.iter().filter(|j| !paused.iter().any(|p| p.pid == j.pid)).collect();
        if room.free < short && awake.len() > 1 && last_pause.elapsed() > Duration::from_millis(300) {
            let newest = (*awake.last().unwrap()).clone();
            for p in &newest.all {
                sys::send(*p, sys::STOP);
            }
            paused.push(newest);
            report.paused += 1;
            last_pause = Instant::now();
        } else if !paused.is_empty() && (awake.is_empty() || room.free > short * 3 && last_pause.elapsed() > Duration::from_millis(500)) {
            resume(&paused.remove(0));
            last_pause = Instant::now();
        }
    }
    paused.iter().for_each(resume);
    let _ = fs::remove_file(&note);
    every.extend(running.values());
    report.need = governor::need(None, &every, &[]);
    if leads {
        sys::lock(&leader, Lock::None, true);
    }
    pool.leave();
    match &args.report {
        Some(file) if !every.is_empty() => write_report(file, &report, every.len()),
        _ => Ok(()),
    }
}

fn resume(job: &jobs::Job) {
    // The oldest first: a shell that waits for its compiler could miss the news otherwise.
    for p in &job.all {
        sys::send(*p, sys::CONT);
    }
}

fn write_note(path: &Path, note: &Note) -> Result<()> {
    let new = path.with_extension("new");
    fs::write(&new, note.text())?;
    fs::rename(&new, path)
}

fn write_report(path: &Path, r: &Report, count: usize) -> Result<()> {
    let mib = |b: u64| b >> 20;
    let mut text = format!("{count} jobs seen, up to {} at once, the largest used {} MiB", r.most_jobs, mib(r.largest));
    if r.held_most > 0 {
        text += &format!("; kept back up to {} job slots to save memory, for {}.{} s", r.held_most, r.held_ms / 1000, r.held_ms / 100 % 10);
    }
    if r.paused > 0 {
        text += &format!("; paused a compiler {} times", r.paused);
    }
    if r.replaced > 0 {
        text += &format!("; replaced {} lost job slots", r.replaced);
    }
    fs::write(path, format!("{}\n{text}\n", r.need))
}

#[derive(Default)]
struct Args {
    dir: PathBuf,
    jobs: usize,
    watch: i32,
    expect: Option<u64>,
    report: Option<PathBuf>,
    owner: Option<(u32, u32)>,
}

fn args(list: &[OsString]) -> Option<Args> {
    let mut a = Args::default();
    let mut list = list.iter();
    while let Some(name) = list.next() {
        let value = list.next()?;
        let number = || value.to_str()?.parse::<u64>().ok();
        match name.to_str()? {
            "--dir" => a.dir = value.into(),
            "--jobs" => a.jobs = number()? as usize,
            "--watch" => a.watch = number()?.try_into().ok()?,
            "--expect" => a.expect = Some(number()?),
            "--report" => a.report = Some(value.into()),
            "--owner" => {
                let (user, group) = value.to_str()?.split_once(':')?;
                a.owner = Some((user.parse().ok()?, group.parse().ok()?));
            }
            _ => return None,
        }
    }
    // A pipe holds 64 KiB. Far fewer jobs than that make sense.
    (a.dir.is_absolute() && (1..=4096).contains(&a.jobs) && a.watch > 0).then_some(a)
}

/// Starts the helper, and waits until it has joined. It isn't a child of the caller, because
/// a `wait` in a package's own script would wait for it.
fn join(list: &[OsString]) -> Result<()> {
    let mut command = Command::new("/proc/self/exe");
    command.arg0("lockjaw").arg("member").args(list).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).current_dir("/");
    let mut child = command.spawn()?;
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line)?;
    if line.is_empty() {
        let mut why = String::new();
        child.stderr.take().unwrap().read_to_string(&mut why)?;
        return Err(fail(why.trim().trim_start_matches("lockjaw: ").to_string()));
    }
    print!("{line}");
    Ok(())
}

fn leave(pid: &OsString) -> Result<()> {
    let pid = pid.to_str().and_then(|p| p.parse().ok()).ok_or_else(|| fail("not a process number"))?;
    let name = fs::read_to_string(format!("/proc/{pid}/comm"));
    if name.is_ok_and(|n| n.trim() == "lockjaw" || n.trim() == "exe") {
        let process = sys::process(pid)?;
        sys::send(pid, sys::TERM);
        sys::ended(&process, Duration::from_secs(5));
    }
    Ok(())
}

fn main() -> ExitCode {
    let all: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match all.split_first() {
        Some((c, rest)) if c == "join" && args(rest).is_some() => join(rest),
        Some((c, rest)) if c == "member" && args(rest).is_some() => {
            sys::own_session();
            member(&args(rest).unwrap())
        }
        Some((c, [pid])) if c == "leave" => leave(pid),
        _ => {
            eprintln!("usage: lockjaw join --dir DIR --jobs N --watch PID [--expect BYTES] [--report FILE] [--owner UID:GID]\n       lockjaw leave PID");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lockjaw: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_survives_the_trip() {
        let n = Note { time: 5, jobs: vec![(7, 1), (9, 2)], peaks: vec![3, 4] };
        assert_eq!(Note::parse(&n.text()), Some(n));
        assert_eq!(Note::parse(&Note::default().text()), Some(Note::default()));
        assert_eq!(Note::parse(""), None);
    }

    #[test]
    fn checks_its_options() {
        let a = |t: &str| args(&t.split(' ').map(OsString::from).collect::<Vec<_>>());
        assert!(a("--dir /x --jobs 4 --watch 9").is_some());
        for bad in ["--dir x --jobs 4 --watch 9", "--dir /x --jobs 0 --watch 9", "--dir /x --jobs 4 --watch 0", "--dir /x --jobs", "--what 1"] {
            assert!(a(bad).is_none(), "{bad}");
        }
    }
}
