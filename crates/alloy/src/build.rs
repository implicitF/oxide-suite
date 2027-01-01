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

/// The build.ninja of a directory, with what it includes: the rules, if CMake wrote it.
pub fn ninja_file(dir: &str) -> Result<String, String> {
    fn add(dir: &str, name: &str, depth: usize, out: &mut String) -> Result<(), String> {
        let path = crate::learn::join(dir, name);
        for line in whole_lines(&std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?).lines() {
            match line.split_once(' ') {
                // The names in such a file are its own. CMake and Meson don't write this.
                Some(("subninja", _)) => return Err(format!("{path} has a build of its own in another file, which alloy can't read")),
                Some(("include", _)) if depth == 9 || line.contains('$') => return Err(format!("{path}: alloy can't follow {line}")),
                Some(("include", file)) => add(dir, file.trim(), depth + 1, out)?,
                // A record only notices when build.ninja itself changes.
                Some(("build", _)) if depth > 0 => return Err(format!("{path} has steps, which alloy only reads in build.ninja")),
                _ => {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        Ok(())
    }
    let mut out = String::new();
    add(dir, "build.ninja", 0, &mut out)?;
    Ok(out)
}

/// A dollar sign at the end of a line continues it, without the spaces that the next one starts
/// with. In a comment it means nothing, so comments are left out.
fn whole_lines(text: &str) -> String {
    let (mut out, mut chars) = (String::with_capacity(text.len()), text.chars().peekable());
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('#', _) if out.rsplit('\n').next().is_some_and(|l| l.trim().is_empty()) => {
                while chars.next_if(|c| *c != '\n').is_some() {}
            }
            ('$', Some('\n')) => {
                chars.next();
                while chars.next_if_eq(&' ').is_some() {}
            }
            ('$', Some(_)) => out.extend([c].into_iter().chain(chars.next())),
            _ => out.push(c),
        }
    }
    out
}

/// The variables of a step, and those of the file up to there.
type Names<'a> = [&'a HashMap<String, String>; 2];

/// Adds what a dollar sign stands for: a variable, or the character behind it.
fn dollar(chars: &mut std::iter::Peekable<std::str::Chars>, names: Names, out: &mut String) {
    let simple = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let mut name = String::new();
    if chars.next_if_eq(&'{').is_some() {
        name.extend(chars.by_ref().take_while(|c| *c != '}'));
    } else if chars.peek().is_some_and(simple) {
        while let Some(c) = chars.next_if(simple) {
            name.push(c);
        }
    } else {
        return out.extend(chars.next());
    }
    out.push_str(names.iter().find_map(|n| n.get(&name)).map_or("", String::as_str));
}

fn value(text: &str, names: Names) -> String {
    let (mut out, mut chars) = (String::new(), text.chars().peekable());
    while let Some(c) = chars.next() {
        if c == '$' { dollar(&mut chars, names, &mut out) } else { out.push(c) }
    }
    out
}

/// The words of a line in build.ninja. The signs between the lists of files are words of their
/// own: `:`, `|`, `||` and `|@`.
fn words(line: &str, names: Names) -> Vec<String> {
    let (mut all, mut word, mut chars) = (Vec::new(), String::new(), line.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '$' => dollar(&mut chars, names, &mut word),
            ' ' | ':' | '|' => {
                if !word.is_empty() {
                    all.push(std::mem::take(&mut word));
                }
                match (c, chars.peek()) {
                    ('|', Some(next @ ('|' | '@'))) => {
                        all.push(format!("|{next}"));
                        chars.next();
                    }
                    (' ', _) => {}
                    _ => all.push(c.into()),
                }
            }
            _ => word.push(c),
        }
    }
    all.extend(Some(word).filter(|w| !w.is_empty()));
    all
}

/// The name by which Ninja knows a file. It doesn't look at where a whole path leads to, so
/// `/b/x` and `x` are different files for it, even in `/b`.
fn known_as(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => drop(parts.pop()),
            _ => parts.push(p),
        }
    }
    format!("{}{}", if path.starts_with('/') { "/" } else { "" }, parts.join("/"))
}

/// Where the objects of a build go, and what their compiles wait for.
#[derive(Debug, Default)]
pub struct Uses {
    /// For each object, the steps that read it, and its place among what each reads.
    pub of: HashMap<String, Vec<(usize, usize)>>,
    /// The steps that make a static library. The linker takes only those objects out of it
    /// that a program needs.
    pub archives: HashSet<usize>,
    /// The steps that do nothing, and only give a name to others.
    pub names: HashSet<usize>,
    /// For each object, which of the sets below has all steps that end before its compile starts.
    waits: HashMap<String, usize>,
    sets: Vec<Vec<u64>>,
}

impl Uses {
    /// Does the compile of `one` only start when everything is there that `other` waits for?
    pub fn waits_as_long(&self, one: &str, other: &str) -> bool {
        match (self.waits.get(one), self.waits.get(other)) {
            (Some(a), Some(b)) => a == b || self.sets[*a].iter().zip(&self.sets[*b]).all(|(a, b)| b & !a == 0),
            _ => false,
        }
    }
}

/// One step: what it makes, and what must be there before it starts.
struct Step {
    makes: Vec<String>,
    needs: Vec<String>,
    name: bool,
}

/// For each step, the set of all steps that end before it starts, without mere names.
fn before(steps: &[Step]) -> Vec<Vec<u64>> {
    let maker: HashMap<&str, usize> = steps.iter().enumerate().flat_map(|(n, s)| s.makes.iter().map(move |m| (m.as_str(), n))).collect();
    let needs: Vec<Vec<usize>> = steps.iter().map(|s| s.needs.iter().filter_map(|f| maker.get(f.as_str()).copied()).collect()).collect();
    let mut sets = vec![Vec::new(); steps.len()];
    let (mut seen, mut done) = (vec![false; steps.len()], vec![false; steps.len()]);
    let mut stack: Vec<usize> = (0..steps.len()).collect();
    while let Some(&s) = stack.last() {
        if !seen[s] {
            seen[s] = true;
            stack.extend(needs[s].iter().filter(|n| !seen[**n]));
            continue;
        }
        stack.pop();
        if !std::mem::replace(&mut done[s], true) {
            let mut set = vec![0u64; steps.len().div_ceil(64)];
            for &n in &needs[s] {
                set.iter_mut().zip(&sets[n]).for_each(|(a, b): (&mut u64, &u64)| *a |= b);
                if !steps[n].name {
                    set[n / 64] |= 1 << (n % 64);
                }
            }
            sets[s] = set;
        }
    }
    sets
}

/// Takes a build.ninja whose lines are whole, as from `ninja_file`.
pub fn uses(ninja: &str) -> Uses {
    let (mut found, mut steps) = (Uses::default(), Vec::new());
    // Steps, or kinds of steps, that only learn from a file during the build what they wait for.
    let (mut unsure, mut unsure_rules) = (HashSet::new(), HashSet::new());
    let mut file: HashMap<String, String> = HashMap::new();
    let mut lines = ninja.lines().filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty()).peekable();
    while let Some(line) = lines.next() {
        let mut own: HashMap<String, String> = HashMap::new();
        let pair = |l: &str| l.split_once('=').map(|(n, v)| (n.trim().to_string(), v.trim_start().to_string()));
        while let Some(l) = lines.next_if(|l| l.starts_with(' ')) {
            if let Some((name, v)) = pair(l) {
                own.insert(name, value(&v, [&file, &file]));
            }
        }
        if let Some(rule) = line.strip_prefix("rule ") {
            if own.contains_key("dyndep") {
                unsure_rules.insert(rule.trim().to_string());
            }
            continue;
        }
        if !line.starts_with("build ") {
            if let Some((name, v)) = pair(line).filter(|(n, _)| !n.contains(' ')) {
                let v = value(&v, [&file, &file]);
                file.insert(name, v);
            }
            continue;
        }
        let step = steps.len();
        let words = words(line, [&own, &file]);
        let colon = words.iter().position(|w| w == ":").unwrap_or(words.len());
        for (place, w) in words.iter().enumerate().skip(colon + 2).filter(|(_, w)| w.ends_with(".o")) {
            found.of.entry(w.clone()).or_default().push((step, place));
        }
        if words[..colon].iter().any(|w| w.ends_with(".a")) {
            found.archives.insert(step);
        }
        let rule = words.get(colon + 1).map_or("", String::as_str);
        if rule == "phony" {
            found.names.insert(step);
        }
        // CMake does this for modules. A file that uses none gets nothing from there, and
        // whether it does is in the other file that CMake names here.
        if own.contains_key("dyndep") && !own.contains_key("DYNDEP_MODULE_MAP_FILE") || unsure_rules.contains(rule) {
            unsure.insert(step);
        }
        // After `|@` are checks that a step doesn't wait for.
        let files = |w: &[String]| w.iter().take_while(|w| *w != "|@").filter(|w| !w.starts_with('|')).map(|w| known_as(w)).collect();
        steps.push(Step { makes: files(&words[1..colon]), needs: files(words.get(colon + 2..).unwrap_or_default()), name: rule == "phony" });
    }
    let sets = before(&steps);
    let mut known: HashMap<&[u64], usize> = HashMap::new();
    let makers: HashMap<&str, usize> = steps.iter().enumerate().flat_map(|(n, s)| s.makes.iter().map(move |m| (m.as_str(), n))).collect();
    for out in found.of.keys() {
        if let Some(step) = makers.get(known_as(out).as_str()).filter(|s| !unsure.contains(s)) {
            let n = known.len();
            found.waits.insert(out.clone(), *known.entry(&sets[*step]).or_insert(n));
        }
    }
    found.sets = vec![Vec::new(); known.len()];
    known.into_iter().for_each(|(set, n)| found.sets[n] = set.to_vec());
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
        let text = "build a.o: CXX /s/a.cpp || x\n  F = 1\nbuild d$ e.o: CXX /s/d.cpp\nbuild lib.so: LINK a.o d$ e.o | x.a\nbuild all: phony lib.so a.o\nbuild x.a: AR f.o\n";
        let u = uses(text);
        assert_eq!(u.of["a.o"], [(2, 4), (3, 5)]);
        assert_eq!(u.of["d e.o"], [(2, 5)]);
        assert_eq!(u.of.len(), 3);
        assert_eq!(u.archives, HashSet::from([4]));
        assert_eq!(u.names, HashSet::from([3]));
    }

    #[test]
    fn knows_what_a_compile_waits_for() {
        let u = uses("build made.h | also.h: GEN list\nbuild made.cpp: GEN list\nbuild tool: LINK tool.o\nbuild far.h: RUN tool | x.y\n\
                      build all.h: phony made.h ./far.h\nbuild tool.o: CXX /s/tool.cpp\n\
                      build none.o: CXX /s/none.cpp\nbuild head.o: CXX /s/head.cpp | also.h\nbuild source.o: CXX made.cpp\nbuild order.o: CXX /s/o.cpp || all.h\n\
                      build both.o: CXX made.cpp || all.h\nbuild check.o: CXX /s/c.cpp |@ made.cpp\nbuild abs.o: CXX /s/a.cpp || /b/made.h\n\
                      build lib.so: LINK none.o head.o source.o order.o both.o check.o abs.o\n");
        let can_lead = |l: &str| ["none", "head", "source", "order", "both"].into_iter().filter(|m| u.waits_as_long(&format!("{l}.o"), &format!("{m}.o"))).collect::<Vec<_>>();
        assert_eq!(can_lead("none"), ["none"]);
        assert_eq!(can_lead("head"), ["none", "head"]);
        assert_eq!(can_lead("source"), ["none", "source"]);
        assert_eq!(can_lead("order"), ["none", "head", "order"]);
        assert_eq!(can_lead("both"), ["none", "head", "source", "order", "both"]);
        assert_eq!(can_lead("check"), ["none"]); // it doesn't wait for checks
        assert_eq!(can_lead("abs"), ["none"]); // for Ninja, this is another file
        assert!(!u.waits_as_long("both.o", "unknown.o") && !u.waits_as_long("unknown.o", "none.o"));
    }

    #[test]
    fn splits_a_line_as_ninja_does() {
        let (own, file) = (HashMap::from([("x".to_string(), "1".to_string())]), HashMap::from([("x".to_string(), "2".to_string()), ("w.d".to_string(), "/a b/".to_string())]));
        assert_eq!(words("build a$ b|c: R d||e |@ f$:g$$", [&own, &file]), ["build", "a b", "|", "c", ":", "R", "d", "||", "e", "|@", "f:g$"]);
        assert_eq!(words("${w.d}c$x.h $none$x/${x}y ${none}", [&own, &file]), ["/a b/c1.h", "1/1y"]);
        assert_eq!(whole_lines("a $\n   b$\n  c$$\nd\n"), "a bc$$\nd\n");
        assert_eq!(whole_lines("# a $\nb #c$\n d\n  # e $\nf"), "\nb #cd\n  \nf");
        assert_eq!(["./a//b", "a/../b", "../a", "../../x/../y", "/a/./b"].map(known_as), ["a/b", "b", "../a", "../../y", "/a/b"]);
    }

    #[test]
    fn knows_variables_and_included_files() {
        let text = "x = no\nwd = /abs/$x/\nbuild late.h | ${wd}late.h: GEN\nwd = /else/\nrule D\n  dyndep = $out.dd\nbuild p.o: CXX p.cpp || $wd/../no/late.h ${w}late.h\n  w = /abs/no/\n\
                    build o.o: CXX o.cpp\n  w = late.h\nbuild q.o: CXX q.cpp || $w\n  # no comment\n  w = late.h\nbuild d.o: D d.cpp\nbuild e.o: CXX e.cpp\n  dyndep = e.dd\n\
                    build m.o: CXX m.cpp\n  dyndep = m.dd\n  DYNDEP_MODULE_MAP_FILE = m.o.modmap\nbuild l.so: LINK p.o o.o q.o d.o e.o m.o\n";
        let u = uses(text);
        assert!(!u.waits_as_long("o.o", "p.o") && !u.waits_as_long("o.o", "q.o") && u.waits_as_long("p.o", "q.o") && u.waits_as_long("q.o", "p.o"));
        assert!(u.waits_as_long("m.o", "o.o") && !u.waits_as_long("p.o", "d.o") && !u.waits_as_long("p.o", "e.o"));
        let dir = std::env::temp_dir().join(format!("alloy-ninja-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("more")).unwrap();
        let (d, write) = (dir.to_string_lossy().into_owned(), |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap());
        write("build.ninja", "a = 1\ninclude more/rules.ninja\nbuild x: R $\n  y\n");
        write("more/rules.ninja", "rule R\n  command = x\n");
        assert_eq!(ninja_file(&d).unwrap(), "a = 1\nrule R\n  command = x\nbuild x: R y\n");
        write("more/steps.ninja", "build z: R\n");
        for bad in ["include build.ninja\n", "subninja more/rules.ninja\n", "include $a\n", "include gone\n", "include more/steps.ninja\n"] {
            write("build.ninja", bad);
            assert!(ninja_file(&d).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn survives_a_circle() {
        assert!(uses("build a.o: CXX b\nbuild b: GEN a.o\nbuild c: LINK a.o\n").waits_as_long("a.o", "a.o"));
    }
}
