//! Compares what C++ files mean, alone and as one group.
//!
//! Clang can print a file's code as it is before any optimization. All that the source says
//! is in there: which function each call means, every constant, every attribute. So if a
//! group defines exactly what its files define alone, compiling them together changed
//! nothing, and the optimizer starts from the same program.
//!
//! The text can't be compared as it is, because Clang numbers many things in the order in
//! which it meets them: strings, attributes, types, lambdas. Those numbers are replaced by a
//! checksum of what they stand for.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// What a definition is to the linker and to other files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// Only one file may have it.
    Strong,
    /// Several files may have it, and the linker keeps one: inline functions and templates.
    Merged,
    /// Private to its file, and can't change: copies of it are as good as one.
    Fixed,
    /// Private to its file, and can change: each file must keep its own.
    Variable,
    /// Not known how to compare it.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Def {
    pub name: String,
    pub kind: Kind,
    pub sum: u128,
}

/// What a file runs before `main`, in this order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Start {
    pub priority: u32,
    pub what: String,
    /// It belongs to something that several files may have, and only one copy runs.
    pub shared: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Meaning {
    pub defs: BTreeSet<Def>,
    /// How much code each of them has, by name. It tells how long the optimizer will take.
    pub sizes: HashMap<String, u32>,
    pub declared: HashSet<Def>,
    pub starts: Vec<Start>,
}

fn sum_of(data: &[u8]) -> u128 {
    let one = |seed: u8| {
        let mut h = DefaultHasher::new();
        seed.hash(&mut h);
        data.hash(&mut h);
        h.finish() as u128
    };
    one(1) << 64 | one(2)
}

fn is_name(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'.' | b'-')
}

/// The name at the start of `text`, without quotes, and how long it is with them.
fn name_at(text: &[u8]) -> (&[u8], usize) {
    if text.first() == Some(&b'"') {
        let end = text[1..].iter().position(|c| *c == b'"').map_or(text.len(), |e| e + 1);
        return (&text[1..end], (end + 1).min(text.len()));
    }
    let end = text.iter().position(|c| !is_name(*c)).unwrap_or(text.len());
    (&text[..end], end)
}

/// Lambdas and types without a name are called $_0, $_1 and so on, in the order in which
/// Clang meets them, with the length of that name before it.
fn unnumber(name: &[u8]) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let (mut at, mut found) = (0, false);
    while at < name.len() {
        if name[at..].starts_with(b"$_") && name.get(at + 2).is_some_and(u8::is_ascii_digit) {
            while out.last().is_some_and(u8::is_ascii_digit) {
                out.pop();
            }
            out.extend(b"$_");
            at += 2;
            while name.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            found = true;
        } else {
            out.push(name[at]);
            at += 1;
        }
    }
    found.then_some(out)
}

/// Without the number that LLVM adds to a name that is taken.
fn without_number(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|c| *c == b'.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() && name[dot + 1..].iter().all(u8::is_ascii_digit) => &name[..dot],
        _ => name,
    }
}

struct Symbol<'a> {
    linkage: &'a [u8],
    function: bool,
    constant: bool,
    text: &'a [u8],
}

struct Module<'a> {
    symbols: HashMap<&'a [u8], Symbol<'a>>,
    order: Vec<&'a [u8]>,
    types: HashMap<&'a [u8], &'a [u8]>,
    attributes: HashMap<&'a [u8], u128>,
    notes: HashMap<&'a [u8], &'a [u8]>,
    declarations: Vec<&'a [u8]>,
    /// Assembler text outside of functions, line by line, and the processor it is meant for.
    assembly: Vec<&'a [u8]>,
    assembly_for: Vec<&'a [u8]>,
    /// What is said about the file as a whole: `!llvm.module.flags` and the like.
    named: Vec<&'a [u8]>,
    comdats: Vec<&'a [u8]>,
    /// Lines of a kind that isn't known here.
    unknown: Vec<&'a [u8]>,
    /// The labels found so far. `None` while one is being worked out.
    labels: RefCell<HashMap<(u8, &'a [u8]), Option<Vec<u8>>>>,
}

const LINKAGES: [&[u8]; 11] =
    [b"private", b"internal", b"available_externally", b"linkonce", b"linkonce_odr", b"weak", b"weak_odr", b"common", b"appending", b"extern_weak", b"external"];

fn linkage(words: &[u8]) -> &[u8] {
    words.split(|c| *c == b' ').take(3).find(|w| LINKAGES.contains(w)).unwrap_or(b"")
}

impl<'a> Module<'a> {
    fn parse(text: &'a [u8]) -> Module<'a> {
        let mut m = Module {
            symbols: HashMap::new(),
            order: Vec::new(),
            types: HashMap::new(),
            attributes: HashMap::new(),
            notes: HashMap::new(),
            declarations: Vec::new(),
            assembly: Vec::new(),
            assembly_for: Vec::new(),
            named: Vec::new(),
            comdats: Vec::new(),
            unknown: Vec::new(),
            labels: RefCell::default(),
        };
        let mut at = 0;
        while at < text.len() {
            let end = text[at..].iter().position(|c| *c == b'\n').map_or(text.len(), |e| at + e);
            let line = &text[at..end];
            let from = at;
            at = end + 1;
            match line.first() {
                Some(b'%') => {
                    let (name, n) = name_at(&line[1..]);
                    m.types.insert(name, &line[1 + n..]);
                }
                Some(b'@') => {
                    let (name, n) = name_at(&line[1..]);
                    let rest = line[1 + n..].strip_prefix(b" = ").unwrap_or(b"");
                    let linkage = linkage(rest);
                    if linkage == b"external" {
                        m.declarations.push(line);
                        continue;
                    }
                    let constant = rest.split(|c| *c == b' ').take(8).any(|w| w == b"constant");
                    m.symbols.insert(name, Symbol { linkage, function: false, constant, text: line });
                    m.order.push(name);
                }
                Some(b'd') if line.starts_with(b"define ") => {
                    // Up to the line with only a bracket.
                    let mut stop = end;
                    while stop < text.len() && !text[stop..].starts_with(b"\n}\n") {
                        stop = text[stop + 1..].iter().position(|c| *c == b'\n').map_or(text.len(), |e| stop + 1 + e);
                    }
                    at = (stop + 3).min(text.len());
                    let sign = line.iter().position(|c| *c == b'@').unwrap_or(line.len() - 1);
                    let (name, _) = name_at(&line[sign + 1..]);
                    m.symbols.insert(name, Symbol { linkage: linkage(&line[7..]), function: true, constant: true, text: &text[from..stop] });
                    m.order.push(name);
                }
                Some(b'd') if line.starts_with(b"declare ") => m.declarations.push(line),
                Some(b'a') if line.starts_with(b"attributes #") => {
                    if let Some(space) = line[12..].iter().position(|c| *c == b' ') {
                        m.attributes.insert(&line[12..12 + space], sum_of(&line[12 + space..]));
                    }
                }
                Some(b'!') if line.get(1).is_some_and(u8::is_ascii_digit) => {
                    if let Some(space) = line.iter().position(|c| *c == b' ') {
                        m.notes.insert(&line[1..space], &line[space..]);
                    }
                }
                Some(b'!') => m.named.push(line),
                Some(b'$') => m.comdats.push(line),
                Some(b'm') if line.starts_with(b"module asm") => {
                    // Up to LLVM 22: module asm "TEXT", for each line of it. Since LLVM 23:
                    // module asm(PROCESSOR), and then the text, on lines that are indented.
                    let rest = line[10..].trim_ascii();
                    if rest.starts_with(b"\"") {
                        m.assembly.push(rest);
                    } else {
                        m.assembly_for.push(rest);
                        while text[at.min(text.len())..].starts_with(b" ") {
                            let end = text[at..].iter().position(|c| *c == b'\n').map_or(text.len(), |e| at + e);
                            m.assembly.push(text[at..end].trim_ascii());
                            at = end + 1;
                        }
                    }
                }
                // The file's name, and what the options say about the processor.
                None | Some(b';') => {}
                Some(_) if line.starts_with(b"source_filename = ") || line.starts_with(b"target ") => {}
                Some(_) => m.unknown.push(line),
            }
        }
        m
    }

    /// What stands for something whose name is only a number: its kind and its contents.
    fn label(&self, class: u8, key: &'a [u8], base: &[u8], text: &'a [u8]) -> Vec<u8> {
        if let Some(known) = self.labels.borrow().get(&(class, key)) {
            return known.clone().unwrap_or_else(|| [base, b"#itself"].concat());
        }
        self.labels.borrow_mut().insert((class, key), None);
        let sum = sum_of(&self.plain(text, Some(key)));
        let label = [base, format!("#{sum:032x}").as_bytes()].concat();
        self.labels.borrow_mut().insert((class, key), Some(label.clone()));
        label
    }

    fn symbol(&self, name: &'a [u8]) -> Vec<u8> {
        let plain = unnumber(name);
        match self.symbols.get(name) {
            Some(s) if s.linkage == b"private" => self.label(b'@', name, b"private", s.text),
            Some(s) if s.linkage == b"internal" && name.starts_with(b"__cxx_global_") => self.label(b'@', name, without_number(name), s.text),
            Some(s) if plain.is_some() => self.label(b'@', name, &plain.unwrap(), s.text),
            _ => plain.unwrap_or_else(|| name.to_vec()),
        }
    }

    /// `text` with everything that is only a number replaced. The name `own` becomes a mark.
    fn plain(&self, text: &'a [u8], own: Option<&[u8]>) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() * 2);
        let mut at = 0;
        while at < text.len() {
            let c = text[at];
            let rest = &text[at + 1..];
            match c {
                b'"' => {
                    let end = rest.iter().position(|c| *c == b'"').map_or(text.len(), |e| at + e + 2);
                    match unnumber(&text[at..end]) {
                        Some(s) => out.extend(s),
                        None => out.extend(&text[at..end]),
                    }
                    at = end;
                }
                b'@' => {
                    let (name, n) = name_at(rest);
                    out.push(b'@');
                    if own == Some(name) { out.extend(b"itself") } else { out.extend(self.symbol(name)) }
                    at += 1 + n;
                }
                b'$' if text[..at].ends_with(b"comdat(") => {
                    let (name, n) = name_at(rest);
                    out.push(b'$');
                    if own == Some(name) { out.extend(b"itself") } else { out.extend(self.symbol(name)) }
                    at += 1 + n;
                }
                b'%' => {
                    let (name, n) = name_at(rest);
                    match self.types.get(name) {
                        Some(def) => {
                            let base = without_number(name);
                            let base = unnumber(base).unwrap_or_else(|| base.to_vec());
                            out.extend(self.label(b'%', name, &base, def));
                        }
                        None => out.extend(&text[at..at + 1 + n]),
                    }
                    at += 1 + n;
                }
                b'#' if rest.first().is_some_and(u8::is_ascii_digit) => {
                    let n = rest.iter().position(|c| !c.is_ascii_digit()).unwrap_or(rest.len());
                    out.extend(format!("#{:032x}", self.attributes.get(&rest[..n]).copied().unwrap_or(0)).as_bytes());
                    at += 1 + n;
                }
                b'!' if rest.starts_with(b"srcloc !") => {
                    // Where in the file it is, for messages only.
                    at += 9;
                    while text.get(at).is_some_and(u8::is_ascii_digit) {
                        at += 1;
                    }
                }
                b'!' if rest.first().is_some_and(u8::is_ascii_digit) => {
                    let n = rest.iter().position(|c| !c.is_ascii_digit()).unwrap_or(rest.len());
                    out.push(b'!');
                    out.extend(match self.notes.get(&rest[..n]) {
                        Some(note) => self.label(b'!', &rest[..n], b"", note),
                        None => b"none".to_vec(),
                    });
                    at += 1 + n;
                }
                // A comment. Strings can't be mistaken for one, because they were skipped.
                b';' => at += rest.iter().position(|c| *c == b'\n').map_or(text.len() - at, |e| e + 1),
                _ => {
                    // Everything else as it is, up to the next thing that could be one of these.
                    let n = 1 + rest.iter().position(|c| matches!(c, b'"' | b'@' | b'$' | b'%' | b'#' | b'!' | b';')).unwrap_or(rest.len());
                    out.extend(&text[at..at + n]);
                    at += n;
                }
            }
        }
        out
    }

    /// The functions that a list such as llvm.global_ctors names.
    fn starts(&self, list: &'a [u8]) -> Vec<Start> {
        let mut found = Vec::new();
        let text = list.split(|c| *c == b'[').next_back().unwrap_or(b"");
        for entry in text.split(|c| *c == b'}').filter_map(|e| e.windows(7).position(|w| w == b"{ i32 6" || w.starts_with(b"{ i32 ") && w[6].is_ascii_digit()).map(|p| &e[p + 6..])) {
            let priority = std::str::from_utf8(entry.split(|c| *c == b',').next().unwrap_or(b"")).ok().and_then(|p| p.parse().ok()).unwrap_or(0);
            let mut names = entry.iter().enumerate().filter(|(_, c)| **c == b'@').map(|(at, _)| name_at(&entry[at + 1..]).0);
            let Some(function) = names.next() else { continue };
            let shared = names.next().map(|n| String::from_utf8_lossy(&self.symbol(n)).into_owned());
            match self.symbols.get(function) {
                // Clang puts the file's own ones into one function with the name of the file.
                Some(s) if function.starts_with(b"_GLOBAL__") => {
                    for line in s.text.split(|c| *c == b'\n').filter(|l| l.starts_with(b"  call ")) {
                        let what = line.iter().position(|c| *c == b'@').map(|at| self.symbol(name_at(&line[at + 1..]).0));
                        found.push(Start { priority, what: String::from_utf8_lossy(&what.unwrap_or_default()).into_owned(), shared: shared.clone() });
                    }
                }
                _ => found.push(Start { priority, what: String::from_utf8_lossy(&self.symbol(function)).into_owned(), shared }),
            }
        }
        found
    }
}

/// The text that is compared for one name, to see why it differs.
pub fn show(text: &[u8], name: &str) -> Vec<String> {
    let m = Module::parse(text);
    let named = m.order.iter().filter(|n| m.symbol(n) == name.as_bytes());
    let mut all: Vec<String> = named.map(|n| String::from_utf8_lossy(&m.plain(m.symbols[n].text, Some(n))).into_owned()).collect();
    for line in &m.declarations {
        let sign = line.iter().position(|c| *c == b'@').unwrap_or(line.len() - 1);
        if m.symbol(name_at(&line[sign + 1..]).0) == name.as_bytes() {
            all.push(String::from_utf8_lossy(&m.plain(line, None)).into_owned());
        }
    }
    all
}

pub fn read(text: &[u8]) -> Meaning {
    let m = Module::parse(text);
    let mut out = Meaning::default();
    let words = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    for name in &m.order {
        let s = &m.symbols[name];
        if name.starts_with(b"llvm.") {
            match *name {
                b"llvm.global_ctors" => out.starts = m.starts(s.text),
                _ => {
                    for (at, _) in s.text.iter().enumerate().skip(1).filter(|(_, c)| **c == b'@') {
                        out.defs.insert(Def { name: format!("{} {}", words(name.to_vec()), words(m.symbol(name_at(&s.text[at + 1..]).0))), kind: Kind::Merged, sum: 0 });
                    }
                }
            }
            continue;
        }
        let kind = match s.linkage {
            // Not part of this file: only there so that the optimizer can use it.
            b"available_externally" => continue,
            // What refers to it has its contents.
            b"private" => continue,
            b"internal" if name.starts_with(b"_GLOBAL__") || name.starts_with(b"__cxx_global_") => continue,
            b"internal" if s.function || s.constant => Kind::Fixed,
            b"internal" => Kind::Variable,
            b"" => Kind::Strong,
            _ => Kind::Merged,
        };
        let def = Def { name: words(m.symbol(name)), kind, sum: sum_of(&m.plain(s.text, Some(name))) };
        if s.function {
            *out.sizes.entry(def.name.clone()).or_default() += s.text.len() as u32;
        }
        out.defs.insert(def);
    }
    for line in &m.declarations {
        let sign = line.iter().position(|c| *c == b'@').unwrap_or(line.len() - 1);
        out.declared.insert(Def { name: words(m.symbol(name_at(&line[sign + 1..]).0)), kind: Kind::Merged, sum: sum_of(&m.plain(line, None)) });
    }
    // <iostream> has a line with .globl. That can stand there more than once, and anywhere.
    let (global, other): (Vec<&[u8]>, Vec<&[u8]>) = m.assembly.iter().partition(|l| l.starts_with(b"\".globl ") && !l.contains(&b';') && !l.contains(&b'\\'));
    for line in global.iter().chain(&m.assembly_for) {
        out.defs.insert(Def { name: format!("module asm {}", words(line.to_vec())), kind: Kind::Merged, sum: 0 });
    }
    if !other.is_empty() {
        out.defs.insert(Def { name: "module asm".into(), kind: Kind::Strong, sum: sum_of(&other.join(&b'\n')) });
    }
    for line in &m.named {
        let (name, rest) = line.split_at(line.iter().position(|c| *c == b' ').unwrap_or(line.len()));
        out.defs.insert(Def { name: words(name.to_vec()), kind: Kind::Merged, sum: sum_of(&m.plain(rest, None)) });
    }
    for line in &m.comdats {
        let (name, n) = name_at(&line[1..]);
        out.defs.insert(Def { name: format!("comdat {}", words(m.symbol(name))), kind: Kind::Merged, sum: sum_of(&line[1 + n..]) });
    }
    // Nothing is passed over in silence. No group may have such a file.
    for line in &m.unknown {
        out.defs.insert(Def { name: format!("unknown line {}", words(line.to_vec())), kind: Kind::Unknown, sum: 0 });
    }
    out
}

/// One thing that isn't the same, and the files it comes from, as places in the list.
#[derive(Debug, PartialEq)]
pub struct Difference {
    pub what: String,
    pub files: Vec<usize>,
}

/// Compares the files, in the group's order, with the group. Empty if they mean the same.
pub fn compare(files: &[&Meaning], group: &Meaning) -> Vec<Difference> {
    let mut found = Vec::new();
    let with = |name: &str| -> Vec<usize> { (0..files.len()).filter(|i| files[*i].defs.iter().any(|d| d.name == name)).collect() };
    let mut alone: BTreeSet<&Def> = BTreeSet::new();
    for (i, f) in files.iter().enumerate() {
        for d in &f.defs {
            let new = alone.insert(d);
            if !new && matches!(d.kind, Kind::Variable | Kind::Strong) {
                found.push(Difference { what: format!("{}: several files have their own", d.name), files: vec![i] });
            }
            if d.kind == Kind::Unknown {
                found.push(Difference { what: format!("{}: can't be compared", d.name), files: vec![i] });
            }
        }
    }
    let grouped: BTreeSet<&Def> = group.defs.iter().collect();
    let mut names = HashSet::new();
    for d in alone.symmetric_difference(&grouped) {
        if names.insert(&d.name) {
            let both = alone.iter().any(|x| x.name == d.name) && grouped.iter().any(|x| x.name == d.name);
            let how = if both { "differs" } else if grouped.contains(d) { "only in the group" } else { "not in the group" };
            found.push(Difference { what: format!("{}: {how}", d.name), files: with(&d.name) });
        }
    }
    for d in &group.declared {
        if !files.iter().any(|f| f.declared.contains(d)) {
            found.push(Difference { what: format!("{}: declared in another way", d.name), files: (0..files.len()).filter(|i| files[*i].declared.iter().any(|x| x.name == d.name)).collect() });
        }
    }
    let mut seen = HashSet::new();
    let mut expected: Vec<&Start> = files.iter().flat_map(|f| &f.starts).filter(|s| s.shared.as_ref().is_none_or(|k| seen.insert(k))).collect();
    let mut got: Vec<&Start> = group.starts.iter().collect();
    // Those that are shared have no fixed order, not even within one file.
    let rest = |list: &mut Vec<&Start>| {
        let mut shared: Vec<String> = list.iter().filter(|s| s.shared.is_some()).map(|s| format!("{s:?}")).collect();
        list.retain(|s| s.shared.is_none());
        shared.sort();
        shared
    };
    if rest(&mut expected) != rest(&mut got) || expected != got {
        found.push(Difference { what: "what runs before main".into(), files: (0..files.len()).filter(|i| !files[*i].starts.is_empty()).collect() });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(text: &str) -> Meaning {
        read(text.as_bytes())
    }

    const A: &str = "\
@.str = private constant [2 x i8] c\"a\\00\"
define i32 @fa() #0 {
  %1 = call i32 @other(ptr @.str), !tbaa !3
  ret i32 %1
}
declare i32 @other(ptr) #1
attributes #0 = { \"x\" }
attributes #1 = { nounwind }
!3 = !{!4, !4}
!4 = !{!\"int\"}
";
    const B: &str = "\
@.str = private constant [2 x i8] c\"b\\00\"
define linkonce_odr i32 @shared() comdat {
  ret i32 7
}
define i32 @fb() #0 {
  %1 = call i32 @fa(ptr @.str)
  ret i32 %1
}
declare i32 @fa(ptr) #1
attributes #0 = { \"y\" }
attributes #1 = { nounwind }
";
    const AB: &str = "\
@.str = private constant [2 x i8] c\"a\\00\"
@.str.1 = private constant [2 x i8] c\"b\\00\"
define i32 @fa() #0 {
  %1 = call i32 @other(ptr @.str), !tbaa !9
  ret i32 %1
}
define linkonce_odr i32 @shared() comdat {
  ret i32 7
}
define i32 @fb() #2 {
  %1 = call i32 @fa(ptr @.str.1)
  ret i32 %1
}
declare i32 @other(ptr) #5
attributes #0 = { \"x\" }
attributes #2 = { \"y\" }
attributes #5 = { nounwind }
!9 = !{!10, !10}
!10 = !{!\"int\"}
";

    #[test]
    fn numbers_do_not_matter() {
        assert_eq!(compare(&[&unit(A), &unit(B)], &unit(AB)), []);
    }

    #[test]
    fn everything_else_does() {
        for (from, to, name) in [
            ("ptr @.str.1", "ptr @.str", "fb"),             // another string
            ("@fa(ptr @.str.1)", "@fc(ptr @.str.1)", "fb"), // another function
            ("ret i32 7", "ret i32 8", "shared"),           // an inline function that differs
            ("{ \"y\" }", "{ \"z\" }", "fb"),               // an attribute
            ("!\"int\"", "!\"long\"", "fa"),                // a type, for the optimizer
            ("define i32 @fb", "define internal i32 @fb", "fb"),
            ("#5 = { nounwind }", "#5 = { }", "other"),
        ] {
            assert!(AB.contains(from));
            let d = compare(&[&unit(A), &unit(B)], &unit(&AB.replace(from, to)));
            assert!(d.iter().any(|d| d.what.starts_with(&format!("{name}: "))), "{from}: {d:?}");
        }
        assert!(!compare(&[&unit(A)], &unit(AB)).is_empty());
        assert!(!compare(&[&unit(A), &unit(B)], &unit(A)).is_empty());
    }

    #[test]
    fn lambdas_get_other_numbers() {
        let one = |n: u32, v: u32| format!("define i32 @f{v}() {{\n  %1 = call i32 @\"_ZZ1fvENK{}$_{n}clEv\"()\n}}\ndefine internal i32 @\"_ZZ1fvENK{}$_{n}clEv\"() {{\n  ret i32 {v}\n}}\n", 2 + n.to_string().len(), 2 + n.to_string().len());
        let (a, b) = (unit(&one(0, 1)), unit(&one(0, 2)));
        assert_eq!(compare(&[&a, &b], &unit(&(one(0, 1) + &one(11, 2)))), []);
        assert_ne!(compare(&[&a, &b], &unit(&(one(0, 1) + &one(11, 3)))), []);
    }

    #[test]
    fn a_variable_of_a_header_stays_one_per_file() {
        let text = |f: &str, how: &str| format!("@_ZL1n = internal {how} i32 0\ndefine ptr @{f}() {{\n  ret ptr @_ZL1n\n}}\n");
        let both = |how: &str| format!("{}define ptr @b() {{\n  ret ptr @_ZL1n\n}}\n", text("a", how));
        assert_eq!(compare(&[&unit(&text("a", "constant")), &unit(&text("b", "constant"))], &unit(&both("constant"))), []);
        let d = compare(&[&unit(&text("a", "global")), &unit(&text("b", "global"))], &unit(&both("global")));
        assert_eq!(d, [Difference { what: "_ZL1n: several files have their own".into(), files: vec![1] }]);
    }

    fn start(file: &str, values: &[u32]) -> String {
        let mut t = format!("@llvm.global_ctors = appending global [1 x {{ i32, ptr, ptr }}] [{{ i32, ptr, ptr }} {{ i32 65535, ptr @_GLOBAL__sub_I_{file}, ptr null }}]\n");
        for (i, v) in values.iter().enumerate() {
            let n = if i == 0 { String::new() } else { format!(".{i}") };
            t += &format!("@v{v} = global i32 0\ndefine internal void @__cxx_global_var_init{n}() {{\n  store i32 {v}, ptr @v{v}\n}}\n");
        }
        t += &format!("define internal void @_GLOBAL__sub_I_{file}() {{\n");
        for i in 0..values.len() {
            t += &format!("  call void @__cxx_global_var_init{}()\n", if i == 0 { String::new() } else { format!(".{i}") });
        }
        t + "}\n"
    }

    #[test]
    fn what_runs_first_stays_first() {
        let (a, b) = (unit(&start("a", &[1, 2])), unit(&start("b", &[3])));
        assert_eq!(a.starts.len(), 2);
        assert_eq!(compare(&[&a, &b], &unit(&start("u", &[1, 2, 3]))), []);
        assert_eq!(compare(&[&a, &b], &unit(&start("u", &[2, 1, 3]))).len(), 1);
        assert_eq!(compare(&[&b, &a], &unit(&start("u", &[1, 2, 3]))).len(), 1);
    }

    #[test]
    fn reads_names() {
        assert_eq!(name_at(b"abc.1(x"), (&b"abc.1"[..], 5));
        assert_eq!(name_at(b"\"a b\" = "), (&b"a b"[..], 5));
        assert_eq!(unnumber(b"_ZZ1fvENK4$_10clEv").as_deref(), Some(&b"_ZZ1fvENK$_clEv"[..]));
        assert_eq!(unnumber(b"_Z3foov"), None);
        assert_eq!(without_number(b"class.anon.12"), b"class.anon");
        assert_eq!(without_number(b".str"), b".str");
    }

    #[test]
    fn reads_assembler_text_of_both_kinds() {
        let old = |lines: &[&str]| unit(&lines.iter().map(|l| format!("module asm \"{l}\"\n")).collect::<String>());
        let new = |lines: &[&str]| unit(&format!("module asm(target_cpu: \"x\")\n{}\n", lines.iter().map(|l| format!("    \"{l}\"\n")).collect::<String>()));
        for asm in [&old as &dyn Fn(&[&str]) -> Meaning, &new] {
            // Each file can ask for the same symbol.
            assert_eq!(compare(&[&asm(&[".globl a"]), &asm(&[".globl a"])], &asm(&[".globl a"])), []);
            assert_eq!(compare(&[&asm(&[".globl a", "nop"]), &asm(&[".globl b"])], &asm(&[".globl a", "nop", ".globl b"])), []);
            // Anything else counts as often as it is there, and as it is.
            assert_eq!(compare(&[&asm(&["nop"]), &asm(&["nop"])], &asm(&["nop"])).len(), 1);
            assert_eq!(compare(&[&asm(&[".globl a", "nop"])], &asm(&[".globl a", "hlt"])).len(), 1);
            assert_eq!(compare(&[&asm(&[".globl a"])], &asm(&[".globl b"])).len(), 2);
            assert_eq!(compare(&[&asm(&[".globl a; nop"]), &asm(&[".globl a; nop"])], &asm(&[".globl a; nop"])).len(), 1);
        }
    }

    #[test]
    fn passes_over_nothing() {
        let (a, b) = (unit("!llvm.x = !{!0}\n!0 = !{i32 1}\n$c = comdat any\n"), unit("!llvm.x = !{!0}\n!0 = !{i32 2}\n$c = comdat largest\n"));
        assert_eq!(compare(&[&a], &a), []);
        assert_eq!(compare(&[&a], &b).len(), 2);
        let odd = unit("something new\n");
        assert_eq!(compare(&[&odd], &odd).len(), 1);
        assert_eq!(compare(&[&unit("source_filename = \"a\"\ntarget triple = \"b\"\n; c\n\n")], &unit("source_filename = \"d\"\n")), []);
    }
}
