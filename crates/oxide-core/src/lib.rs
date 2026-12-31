//! What the programs of this suite share. Hashing, reading Ninja's list and splitting
//! commands come from hemod (../../../hemod/rust), where they are tested, too.

pub mod json;
pub mod sha256;

use std::sync::atomic::{AtomicUsize, Ordering};

/// Splits a command into words by the shell's quoting rules. `None` if only a shell can
/// work it out, or if a quote has no end.
pub fn split(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut rest = line.chars();
    while let Some(c) = rest.next() {
        match c {
            ' ' | '\t' => words.extend(word.take()),
            '\'' => {
                let (inside, after) = rest.as_str().split_once('\'')?;
                word.get_or_insert_default().push_str(inside);
                rest = after.chars();
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match rest.next()? {
                        '"' => break,
                        '$' | '`' => return None,
                        // In double quotes, a backslash only escapes these.
                        '\\' => match rest.next()? {
                            '\n' => {}
                            e @ ('$' | '`' | '"' | '\\') => word.push(e),
                            e => word.extend(['\\', e]),
                        },
                        d => word.push(d),
                    }
                }
            }
            '\\' => match rest.next()? {
                '\n' => {}
                e => word.get_or_insert_default().push(e),
            },
            '&' | '|' | ';' | '<' | '>' | '(' | ')' | '$' | '`' | '*' | '?' | '[' | '#' | '~' | '\n' => return None,
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Some(words)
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
