//! hemod-key [--flags] [-C DIR] -- hemocc++ ARGS...
//! hemod-key --batch < COMPILES
//! hemod-key --reads GIVEN REAL NOW < LISTS
//!
//! Prints "KEY<TAB>SOURCE" for a compile that may use a PCH, and "-<TAB>REASON" for any
//! other. This is how the planner gets keys, so it can't disagree with the wrapper. Exits
//! with 0, or with 2 if it couldn't answer at all.
//!
//! --flags prints the arguments that are part of the key instead, each followed by a NUL
//! byte. These are the ones to build the PCH with.
//! --batch reads many compiles, each as DIR, the number of arguments, and the arguments
//! starting with hemocc++, all followed by a NUL byte. It prints one line for each, in the
//! same order.
//! --reads is for writing a record. It gets what each compile read: its DIR, Clang's list
//! for its PCH, the number of files, and the files, all followed by a NUL byte. It prints
//! the checksum that hemocc++ compares, and then the lines it is made of. See reads.rs for
//! these and the three directories.

use hemod::key::{key, Refused};
use hemod::reads::{self, Failed, Files, Work};
use hemod::sys;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::process::ExitCode;

const USAGE: &str = "usage: hemod-key [--flags] [-C DIR] -- hemocc++ ARGS...\n       hemod-key --batch < COMPILES\n       hemod-key --reads GIVEN REAL NOW < LISTS";

type Result<T> = std::result::Result<T, String>;

/// The real path of the directory, after changing to it.
fn enter(dir: Option<&[u8]>) -> Result<Vec<u8>> {
    dir.map_or(Ok(()), |d| std::env::set_current_dir(sys::path(d)))
        .and_then(|()| std::env::current_dir())
        .map(|d| d.into_os_string().into_vec())
        .map_err(|e| format!("{}: {}", String::from_utf8_lossy(dir.unwrap_or(b"getcwd")), sys::describe(&e)))
}

/// All of stdin, which has to end with a NUL byte if there is anything, as strings.
struct Input(Vec<u8>);

impl Input {
    fn read() -> Result<Input> {
        let mut data = Vec::new();
        match std::io::stdin().read_to_end(&mut data) {
            Ok(_) if !data.last().is_some_and(|&c| c != 0) => Ok(Input(data)),
            _ => Err("hemod-key: can't read the list of compiles".into()),
        }
    }

    fn strings(&self) -> impl Iterator<Item = &[u8]> {
        self.0.strip_suffix(b"\0").into_iter().flat_map(|all| all.split(|&c| c == 0))
    }
}

fn number(s: Option<&[u8]>) -> Option<usize> {
    std::str::from_utf8(s?).ok()?.parse().ok()
}

/// One line for a compile.
fn show(args: &[&[u8]], cwd: &[u8]) -> Vec<u8> {
    match key(args, cwd) {
        Ok(k) => [k.key.as_bytes(), b"\t", k.source, b"\n"].concat(),
        Err(Refused(why, option)) => {
            let mut line = [b"-\t", why.as_bytes()].concat();
            if let Some(o) = option {
                line.extend(b": ");
                line.extend(o.iter().map(|&c| if c < b' ' { b'?' } else { c })); // always one line
            }
            line.push(b'\n');
            line
        }
    }
}

fn batch() -> Result<Vec<u8>> {
    let input = Input::read()?;
    let mut all = input.strings();
    let mut out = Vec::new();
    let mut last: Option<(&[u8], Vec<u8>)> = None;
    while let Some(dir) = all.next() {
        let n = number(all.next()).filter(|&n| n > 0).ok_or("hemod-key: the list of compiles is damaged")?;
        let args: Vec<&[u8]> = all.by_ref().take(n).collect();
        if args.len() < n {
            return Err("hemod-key: the list of compiles is cut short".into());
        }
        // Most compiles are in the same directory.
        if !last.as_ref().is_some_and(|(d, _)| *d == dir && dir.starts_with(b"/")) {
            last = Some((dir, enter(Some(dir))?));
        }
        out.extend(show(&args, last.as_ref().map_or(b"", |(_, cwd)| cwd)));
    }
    Ok(out)
}

fn read_lists(given: &[u8], real: &[u8], now: &[u8]) -> Result<Vec<u8>> {
    let input = Input::read()?;
    let mut all = input.strings();
    let mut out = Vec::new();
    while let Some(dir) = all.next() {
        let list = all.next().unwrap_or_default();
        let n = number(all.next()).filter(|_| dir.starts_with(b"/")).ok_or("hemod-key: the list of compiles is damaged")?;
        let (mut read, mut in_pch) = (Files::new(), Files::new());
        for _ in 0..n {
            reads::add(&mut read, dir, all.next().ok_or("hemod-key: the list of compiles is damaged")?);
        }
        let cant = |file: &[u8]| format!("hemod-key: can't read {}", String::from_utf8_lossy(file));
        if !reads::add_list(&mut in_pch, dir, list) {
            return Err(cant(list));
        }
        let (sum, lines) = reads::digest(&read, &in_pch, &Work { given, real }, Some(now), None).map_err(|e| match e {
            Failed::Unreadable(file) => cant(&file),
            Failed::Changed => cant(list), // not without a start
        })?;
        out.extend([sum.as_bytes(), b"\n", &lines].concat());
    }
    Ok(out)
}

fn one(args: &[&[u8]]) -> Result<Vec<u8>> {
    let (want_flags, args) = match args {
        [b"--flags", rest @ ..] => (true, rest),
        _ => (false, args),
    };
    let (dir, args) = match args {
        [b"-C", dir, rest @ ..] => (Some(*dir), rest),
        _ => (None, args),
    };
    let [b"--", args @ ..] = args else { return Err(USAGE.into()) };
    if args.is_empty() {
        return Err(USAGE.into());
    }
    let cwd = enter(dir)?;
    if !want_flags {
        return Ok(show(args, &cwd));
    }
    let k = key(args, &cwd).map_err(|e| format!("hemod-key: {}", e.0))?;
    Ok(k.flags.iter().flat_map(|f| [f, &b"\0"[..]].concat()).collect())
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let args: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
    let answer = match args[..] {
        [b"--batch"] => batch(),
        [b"--reads", given, real, now] => read_lists(given, real, now),
        _ => one(&args),
    };
    let mut stdout = std::io::stdout().lock();
    match answer.map(|out| stdout.write_all(&out).and_then(|()| stdout.flush())) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(_)) => ExitCode::from(2),
        Err(why) => {
            let _ = std::io::stderr().write_all((why + "\n").as_bytes());
            ExitCode::from(2)
        }
    }
}
