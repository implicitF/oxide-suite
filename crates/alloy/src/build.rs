//! Reads a build that CMake or Meson wrote for Ninja: its C++ compiles, and what each object
//! goes into.

use oxide_core::{json, split};
use std::collections::{HashMap, HashSet};
use std::process::Command;

/// One C++ compile.
#[derive(Debug, Clone, PartialEq)]
pub struct Compile {
    pub dir: String,
    pub out: String,
    pub source: String,
    /// The compiler and its options, without the names of the source and the results.
    pub flags: Vec<String>,
    /// CMake adds a file with more options if the project could use C++ modules.
    pub modules: bool,
}

/// The file with those options is empty, or only names the language, if the source uses none.
pub fn no_modules(options: &[u8]) -> bool {
    let words: Vec<&[u8]> = options.split(u8::is_ascii_whitespace).filter(|w| !w.is_empty()).collect();
    words.is_empty() || words == [&b"-x"[..], b"c++"]
}

/// Splits a compile into its flags, its source and its object. `None` if it isn't a plain
/// compile of one C++ file.
pub fn read(dir: &str, argv: &[String]) -> Option<Compile> {
    let (mut flags, mut source, mut out, mut more, mut compiles) = (Vec::new(), None, None, Vec::new(), false);
    let mut words = argv.iter();
    flags.push(words.next()?.clone());
    while let Some(w) = words.next() {
        match w.as_str() {
            "-c" => compiles = true,
            "-o" => out = Some(words.next()?.clone()),
            "-MD" | "-MMD" | "-MP" => {}
            "-MF" | "-MT" | "-MQ" => drop(words.next()?),
            // These take a value. It could look like a source.
            "-I" | "-D" | "-U" | "-isystem" | "-iquote" | "-idirafter" | "-include" | "-imacros" | "-Xclang" | "-target" | "-arch" | "-Xpreprocessor" | "--param" => {
                flags.push(w.clone());
                flags.push(words.next()?.clone());
            }
            "-x" | "-E" | "-S" | "-" => return None,
            _ if w.starts_with('@') => more.push(w),
            _ if w.starts_with('-') => flags.push(w.clone()),
            _ if source.is_none() => source = Some(w.clone()),
            _ => return None,
        }
    }
    let (source, out): (String, String) = (source?, out?);
    let modules = !more.is_empty();
    if modules && more != [&format!("@{out}.modmap")] {
        return None;
    }
    let cpp = [".cpp", ".cc", ".cxx", ".C", ".c++"].iter().any(|e| source.ends_with(e));
    // Precompiled headers must come first in a file, and with -flto an object isn't one yet.
    let special = flags.iter().any(|f| f == "-include-pch" || f.starts_with("-fmodule") || f.starts_with("-flto") || f.starts_with("-save-temps") || f.starts_with("--coverage"));
    (compiles && cpp && !special).then_some(Compile { dir: dir.into(), out, source, flags, modules })
}

/// All plain C++ compiles of a build directory, and how many others there are.
pub fn compiles(dir: &str) -> Result<(Vec<Compile>, usize), String> {
    let list = Command::new("ninja").args(["-t", "compdb"]).current_dir(dir).output().map_err(|e| format!("can't run ninja: {e}"))?;
    let (mut found, mut others) = (Vec::new(), 0);
    json::entries(&list.stdout, |e| {
        let argv = split(&e.command);
        match argv.as_deref().and_then(|a| read(&e.directory, a)) {
            Some(c) if !c.modules || std::fs::read(format!("{}/{}.modmap", c.dir, c.out)).is_ok_and(|o| no_modules(&o)) => found.push(c),
            Some(_) => others += 1,
            None => others += argv.is_some_and(|a| a.iter().any(|w| w == "-c") && a[0].contains("++")) as usize,
        }
    })
    .ok_or_else(|| format!("{dir}: can't read the list from ninja"))?;
    Ok((found, others))
}

/// The words of a line in build.ninja. A dollar sign escapes a space, a colon or itself.
fn words(line: &str) -> Vec<String> {
    let (mut all, mut word, mut chars) = (Vec::new(), String::new(), line.chars());
    while let Some(c) = chars.next() {
        match c {
            '$' => word.extend(chars.next()),
            ' ' => {
                if !word.is_empty() {
                    all.push(std::mem::take(&mut word));
                }
            }
            ':' => {
                if !word.is_empty() {
                    all.push(std::mem::take(&mut word));
                }
                all.push(":".into());
            }
            _ => word.push(c),
        }
    }
    all.extend(Some(word).filter(|w| !w.is_empty()));
    all
}

/// Where the objects of a build go.
#[derive(Debug, Default)]
pub struct Uses {
    /// For each object, the steps that read it, and its place among what each reads.
    pub of: HashMap<String, Vec<(usize, usize)>>,
    /// The steps that make a static library. The linker takes only those objects out of it
    /// that a program needs.
    pub archives: HashSet<usize>,
}

pub fn uses(ninja: &str) -> Uses {
    let mut found = Uses::default();
    let joined = ninja.replace("$\n", " ");
    for (step, line) in joined.lines().filter(|l| l.starts_with("build ")).enumerate() {
        let words = words(line);
        let colon = words.iter().position(|w| w == ":").unwrap_or(words.len());
        for (place, w) in words.iter().enumerate().skip(colon + 2).filter(|(_, w)| w.ends_with(".o")) {
            found.of.entry(w.clone()).or_default().push((step, place));
        }
        if words[..colon].iter().any(|w| w.ends_with(".a")) {
            found.archives.insert(step);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(t: &str) -> Vec<String> {
        t.split(' ').map(String::from).collect()
    }

    #[test]
    fn takes_a_compile_apart() {
        let c = read("/b", &argv("/usr/bin/clang++ -DX -I /inc -isystem /q.cpp -O2 -MD -MT a.o -MF a.o.d -o a.o -c /s/a.cpp")).unwrap();
        assert_eq!((c.out.as_str(), c.source.as_str()), ("a.o", "/s/a.cpp"));
        assert_eq!(c.flags, argv("/usr/bin/clang++ -DX -I /inc -isystem /q.cpp -O2"));
        for other in ["clang -O2 -o a.o -c a.c", "clang++ a.o -o a", "clang++ -c a.cpp b.cpp -o x.o", "clang++ -Xclang -include-pch -Xclang x -flto -c a.cpp -o a.o", "clang++ @args -c a.cpp -o a.o", "clang++ -c a.cpp"] {
            assert_eq!(read("/b", &argv(other)), None, "{other}");
        }
    }

    #[test]
    fn knows_when_there_are_no_modules() {
        assert!(read("/b", &argv("clang++ @a.o.modmap -c a.cpp -o a.o")).unwrap().modules);
        assert_eq!(read("/b", &argv("clang++ @b.o.modmap -c a.cpp -o a.o")), None);
        assert!(no_modules(b"") && no_modules(b"-x c++\n") && !no_modules(b"-x c++-module\n") && !no_modules(b"-x c++ -fmodule-file=a=b\n"));
    }

    #[test]
    fn finds_what_uses_an_object() {
        let text = "build a.o: CXX /s/a.cpp || x\n  F = 1\nbuild d$ e.o: CXX /s/d.cpp\nbuild lib.so: LINK a.o $\n d$ e.o | x.a\nbuild all: phony lib.so a.o\nbuild x.a: AR f.o\n";
        let u = uses(text);
        assert_eq!(u.of["a.o"], [(2, 4), (3, 5)]);
        assert_eq!(u.of["d e.o"], [(2, 5)]);
        assert_eq!(u.of.len(), 3);
        assert_eq!(u.archives, HashSet::from([4]));
    }
}
