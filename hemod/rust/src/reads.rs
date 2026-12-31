//! What a compile read, apart from the files in its PCH, as one checksum. A record has it
//! for each compile that was compared, and hemocc++ works it out again after each compile
//! with a PCH. Both must use this code, never a copy of it.

use crate::sha256::Sha256;
use crate::sys;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

/// The work directory in a file's contents. No source has this by itself.
const MARK: &[u8] = b"\0WORK\0";

/// Seconds and nanoseconds, as the kernel gives them.
pub type Time = (i64, i64);

/// The package's work directory. It is called WORK in names and in the contents of the
/// package's own files, because a package is compared in another place than it is
/// installed from.
#[derive(Clone, Copy)]
pub struct Work<'a> {
    /// As hemod-plan got it.
    pub given: &'a [u8],
    /// With links resolved.
    pub real: &'a [u8],
}

/// What is left of `path` inside `dir`, starting with a slash.
fn inside<'a>(path: &'a [u8], dir: &[u8]) -> Option<&'a [u8]> {
    path.strip_prefix(dir).filter(|rest| rest.first() == Some(&b'/'))
}

impl Work<'_> {
    pub fn inside<'a>(&self, path: &'a [u8]) -> Option<&'a [u8]> {
        inside(path, self.given).or(inside(path, self.real))
    }

    /// The checksum of a file of the package, and when it changed for the last time.
    fn sum_own(&self, path: &[u8]) -> Option<(String, Time)> {
        load(path).map(|(data, changed)| (self.sum(&data), changed))
    }

    /// The checksum of these contents, with the work directory replaced.
    pub fn sum(&self, data: &[u8]) -> String {
        // One name can be the end of the other, so the longer one is tried first.
        let (a, b) = if self.given.len() > self.real.len() { (self.given, self.real) } else { (self.real, self.given) };
        let mut s = Sha256::new();
        let (mut from, mut at) = (0, 0);
        while let Some(slash) = sys::find_byte(data, at, b'/') {
            at = slash;
            match [a, b].iter().find(|name| !name.is_empty() && data[at..].starts_with(name)) {
                Some(name) => {
                    s.add(&data[from..at]);
                    s.add(MARK);
                    at += name.len();
                    from = at;
                }
                None => at += 1,
            }
        }
        s.add(&data[from..]);
        s.hex()
    }
}

fn load(path: &[u8]) -> Option<(Vec<u8>, Time)> {
    const O_NONBLOCK: i32 = 0o4000; // a pipe must not stop it
    let mut f = File::options().read(true).custom_flags(O_NONBLOCK).open(sys::path(path)).ok()?;
    let m = f.metadata().ok()?;
    if !m.is_file() {
        return None;
    }
    let mut data = Vec::with_capacity(m.size() as usize + 1);
    f.read_to_end(&mut data).ok()?;
    (data.len() as u64 == m.size()).then_some((data, (m.ctime(), m.ctime_nsec())))
}

/// Removes "." and "..", and slashes that say nothing.
pub fn normalize(path: &[u8]) -> Vec<u8> {
    let root = path.first() == Some(&b'/');
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in path.split(|&c| c == b'/') {
        match part {
            b"" | b"." => {}
            b".." if parts.last().is_some_and(|p| *p != b"..") => {
                parts.pop();
            }
            b".." if root => {}
            _ => parts.push(part),
        }
    }
    let mut out = if root { b"/".to_vec() } else { Vec::new() };
    out.extend(parts.join(&b'/'));
    if out.is_empty() {
        out.push(b'.');
    }
    out
}

fn join(dir: &[u8], path: &[u8]) -> Vec<u8> {
    if path.first() == Some(&b'/') {
        path.to_vec()
    } else {
        [dir, b"/", path].concat()
    }
}

/// If LINK is a link to a directory, LINK/../FILE isn't the FILE next to LINK, which
/// `normalize` makes of it. Ninja shortens names in the same way, so the record has the
/// wrong file too, and nobody has compared the right one. ".." at the start is fine,
/// because `cwd` has no links in it.
fn same_file(cwd: &[u8], word: &[u8], normal: &[u8]) -> bool {
    let mut rest = word;
    while let Some(after) = rest.strip_prefix(b"../").or(rest.strip_prefix(b"./")) {
        rest = after;
        while let Some(after) = rest.strip_prefix(b"/") {
            rest = after;
        }
    }
    if sys::find(rest, 0, b"/../").is_none() {
        return true;
    }
    let id = |p: &[u8]| std::fs::metadata(sys::path(p)).ok().map(|m| (m.dev(), m.ino()));
    id(&join(cwd, word)).is_some_and(|full| id(normal) == Some(full))
}

/// Files by their absolute path, without "." and "..".
pub type Files = Vec<Vec<u8>>;

/// Adds a file, given relative to the directory `cwd` or not.
pub fn add(files: &mut Files, cwd: &[u8], path: &[u8]) {
    files.push(normalize(&join(cwd, path)));
}

/// The words of the first rule in a dependency list that Clang wrote for make, without its
/// target. A list is "TARGET: FILE FILE", with a backslash before each line break in it.
/// More rules can follow, from -MP, but only the first one has files. `None` if there is no
/// target.
pub fn words(text: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut found = Vec::new();
    let mut target = false;
    let mut i = 0;
    let at = |i: usize| text.get(i).copied();
    loop {
        let mut word = Vec::new();
        let end = loop {
            match (at(i), at(i + 1)) {
                (None, _) | (Some(b'\n'), _) => break true,
                (Some(b' '), _) => {
                    i += 1;
                    break false;
                }
                (Some(b'\\'), Some(b'\n')) => {
                    i += 2;
                    break false;
                }
                (Some(b'\\'), Some(c @ (b' ' | b'#'))) | (Some(b'$'), Some(c @ b'$')) => {
                    word.push(c);
                    i += 2;
                }
                (Some(c), _) => {
                    word.push(c);
                    i += 1;
                }
            }
        };
        if !word.is_empty() {
            if target {
                found.push(word);
            } else {
                target = word.ends_with(b":");
            }
        }
        if end {
            return target.then_some(found);
        }
    }
}

/// Adds the files in such a list. Fails if it can't be sure which file a name means, see
/// `same_file`.
#[must_use]
pub fn add_list(files: &mut Files, cwd: &[u8], list: &[u8]) -> bool {
    let Some(words) = load(list).filter(|(text, _)| !text.contains(&0)).and_then(|(text, _)| words(&text)) else { return false };
    words.iter().all(|word| {
        add(files, cwd, word);
        files.last().is_some_and(|normal| same_file(cwd, word, normal))
    })
}

pub enum Failed {
    /// This file can't be read.
    Unreadable(Vec<u8>),
    /// A file has changed since the start, so the compile may have read it before that.
    Changed,
}

/// The checksum of these lines, and the lines, sorted and without repeats, each with a
/// line break:
///   "SHA-256 WORK/PATH" for a file in the work directory
///   "- PATH" for any other. The planner has checked its contents already.
/// Files in `pch` are left out. `now` is where the work directory's files are now, if that
/// is somewhere else. `start` is when the compile started, if that matters.
pub fn digest(read: &Files, pch: &Files, w: &Work, now: Option<&[u8]>, start: Option<Time>) -> Result<(String, Vec<u8>), Failed> {
    let pch: HashSet<&[u8]> = pch.iter().map(Vec::as_slice).collect();
    let mut lines: Vec<Vec<u8>> = Vec::new();
    for path in read.iter().filter(|p| !pch.contains(p.as_slice())) {
        let Some(rest) = w.inside(path) else {
            lines.push([b"- ", path.as_slice(), b"\n"].concat());
            continue;
        };
        let place = now.map(|now| [now, rest].concat());
        let (sum, changed) = w.sum_own(place.as_deref().unwrap_or(path)).ok_or_else(|| Failed::Unreadable(path.clone()))?;
        if start.is_some_and(|start| changed >= start) {
            return Err(Failed::Changed);
        }
        lines.push([sum.as_bytes(), b" WORK", rest, b"\n"].concat());
    }
    lines.sort();
    lines.dedup();
    let all = lines.concat();
    Ok((crate::sha256::hex_of(&all), all))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        for (path, normal) in [
            ("/", "/"), ("", "."), (".", "."), ("..", ".."), ("/..", "/"), ("/a/../..", "/"), ("a/./b", "a/b"), ("//a", "/a"),
            ("///a//b/", "/a/b"), ("a/..", "."), ("../a", "../a"), ("a/../../b", "../b"), ("/a/b/..", "/a"), ("/a/.", "/a"), ("../../a/..", "../.."),
        ] {
            assert_eq!(normalize(path.as_bytes()), normal.as_bytes(), "{path}");
        }
    }

    #[test]
    fn lists() {
        let of = |text: &str| words(text.as_bytes()).map(|w| w.iter().map(|x| String::from_utf8_lossy(x).into_owned()).collect::<Vec<_>>());
        assert_eq!(of("a\\ b.o c.o: x\\ y.h ../z.h \\\n  /q\\#t$$.h\n\nx\\ y.h:\n").unwrap(), ["x y.h", "../z.h", "/q#t$.h"]);
        assert_eq!(of("a.o:").unwrap(), [""; 0]);
        assert_eq!(of("a.o: b").unwrap(), ["b"]);
        assert_eq!(of("a.o: b\\c\\").unwrap(), ["b\\c\\"]);
        assert_eq!(of("a.o"), None);
        assert_eq!(of("\n"), None);
    }

    #[test]
    fn work_directory_in_contents() {
        let sum = |given: &str, real: &str| Work { given: given.as_bytes(), real: real.as_bytes() }.sum(b"x /w/y /r/w /r /w");
        assert_eq!(sum("/w", "/r/w"), crate::sha256::hex_of(b"x \0WORK\0/y \0WORK\0 /r \0WORK\0"));
        assert_eq!(sum("/r/w", "/w"), sum("/w", "/r/w"));
        assert_eq!(sum("/n", "/n"), crate::sha256::hex_of(b"x /w/y /r/w /r /w"));
    }
}
