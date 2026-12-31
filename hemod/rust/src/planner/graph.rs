//! Which compiles a build has, and which of them are similar.

use super::{base, from_dir, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// One C++ compile. `out` is the object as Ninja names it. Compiles share equal arguments:
/// a large package has over two million of them, but only a few thousand different ones.
#[derive(Debug)]
pub struct Unit {
    pub dir: String,
    pub argv: Vec<Rc<str>>,
    pub out: String,
}

/// Compiles with the same key. `argv` is one of them, for its flags. `objects` has the
/// source and object of each, because two targets can compile the same source with the same
/// flags.
#[derive(Clone, Debug)]
pub struct Group {
    pub key: String,
    pub dir: String,
    pub argv: Vec<String>,
    pub sources: Vec<String>,
    pub objects: Vec<(String, String)>,
}

/// Why compiles don't get a PCH, and how many.
#[derive(Default)]
pub struct Why(pub BTreeMap<String, usize>);

impl Why {
    pub fn note(&mut self, reason: &str, n: usize) {
        if n > 0 {
            *self.0.entry(reason.to_string()).or_default() += n;
        }
    }
}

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

/// The C++ compiles that go through the wrapper. Links and other commands are left out.
/// `None` if it isn't the output of `ninja -t compdb`.
pub fn units(compdb: &[u8], why: &mut Why) -> Option<Vec<Unit>> {
    let mut found = Vec::new();
    let mut unclear = 0;
    let mut known: HashSet<Rc<str>> = HashSet::new();
    let mut share = |word: String| match known.get(&*word) {
        Some(same) => same.clone(),
        None => {
            let new: Rc<str> = word.into();
            known.insert(new.clone());
            new
        }
    };
    json::entries(compdb, |e| {
        if base(e.command.split(' ').next().unwrap_or("")) != "hemocc++" {
            return;
        }
        match split(&e.command) {
            Some(argv) if argv.iter().any(|a| a == "-c") => found.push(Unit { dir: e.directory, argv: argv.into_iter().map(&mut share).collect(), out: e.output }),
            Some(_) => {}
            None => unclear += 1,
        }
    })?;
    why.note("needs a shell", unclear);
    Some(found)
}

/// Adds what `ninja -t targets all` lists: `PATH: RULE` lines, for everything the build
/// makes. Both the path and the name.
pub fn add_made(targets: &str, dir: &str, made: &mut HashSet<String>) {
    for path in targets.lines().filter_map(|l| l.rfind(':').map(|end| &l[..end])) {
        made.insert(from_dir(dir, path));
        made.insert(base(path).to_string());
    }
}

/// Strings for `hemod-key`, each followed by a NUL byte.
fn push(out: &mut Vec<u8>, s: &str) {
    out.extend(s.as_bytes());
    out.push(0);
}

/// The input for `hemod-key --batch`.
pub fn batch(units: &[Unit]) -> Vec<u8> {
    let mut out = Vec::new();
    for u in units {
        push(&mut out, &u.dir);
        push(&mut out, &u.argv.len().to_string());
        u.argv.iter().for_each(|a| push(&mut out, a));
    }
    out
}

/// What one compile read, for `hemod-key --reads`.
pub struct Compile<'a> {
    pub dir: &'a str,
    /// Clang's list for its PCH.
    pub list: String,
    pub files: &'a [String],
}

/// The input for `hemod-key --reads`.
pub fn lists(compiles: &[Compile]) -> Vec<u8> {
    let mut out = Vec::new();
    for c in compiles {
        push(&mut out, c.dir);
        push(&mut out, &c.list);
        push(&mut out, &c.files.len().to_string());
        c.files.iter().for_each(|f| push(&mut out, f));
    }
    out
}

/// Groups the units by the keys `hemod-key` gave them, one line per unit. `None` if the
/// lines don't match the units.
pub fn group(units: &[Unit], keys: &str, why: &mut Why) -> Option<Vec<Group>> {
    if keys.lines().count() != units.len() {
        return None;
    }
    let mut at: HashMap<&str, usize> = HashMap::new();
    let mut seen = HashSet::new();
    let mut groups: Vec<Group> = Vec::new();
    for (line, unit) in keys.lines().zip(units) {
        let (key, rest) = line.split_once('\t')?;
        if key == "-" {
            why.note(rest, 1);
            continue;
        }
        let g = *at.entry(key).or_insert_with(|| {
            groups.push(Group { key: key.into(), dir: unit.dir.clone(), argv: unit.argv.iter().map(|a| a.to_string()).collect(), sources: vec![], objects: vec![] });
            groups.len() - 1
        });
        groups[g].objects.push((rest.into(), unit.out.clone()));
        if seen.insert(line) {
            groups[g].sources.push(rest.into()); // it can be listed twice
        }
    }
    Some(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting_commands() {
        let ok = |line: &str| split(line).unwrap();
        assert_eq!(ok("a  b\tc "), ["a", "b", "c"]);
        assert_eq!(ok("-DX='a b' \"c d\"e '' \"\""), ["-DX=a b", "c de", "", ""]);
        assert_eq!(ok("-DX=\\\"v\\\" \"a\\\"b\\$c\\d\\\\\""), ["-DX=\"v\"", "a\"b$c\\d\\"]);
        assert_eq!(ok("a\\\nb \"c\\\nd\" \\\n"), ["ab", "cd"]);
        for bad in ["\"$X\"", "\"`x`\"", "'a", "\"a", "a\\", "\"a\\", "~/x"] {
            assert_eq!(split(bad), None, "{bad}");
        }
        for c in ["&", "|", ";", "<", ">", "(", ")", "$", "`", "*", "?", "[", "#", "~", "\n"] {
            assert_eq!(split(&format!("a {c} b")), None, "{c}");
            assert_eq!(ok(&format!("a '{c}' b")), ["a", c, "b"]);
        }
    }

    #[test]
    fn only_compiles_that_go_through_hemocc_count() {
        let entry = |command: &str| format!(r#"{{"directory": "/b", "command": "{command}", "file": "f", "output": "o"}}"#);
        let db = ["/usr/bin/hemocc++ -O2 -o a.o -c /w/a.cpp", "hemocc -c c.c", "hemocc++ a.o -o a", "clang++ -c b.cpp", "", "hemocc++ -c d.cpp && true"].map(entry);
        let mut why = Why::default();
        let found = units(format!("[{}]", db.join(",")).as_bytes(), &mut why).unwrap();
        assert!(found.len() == 1 && found[0].dir == "/b" && found[0].argv.len() == 6 && found[0].out == "o");
        assert_eq!(why.0.into_iter().collect::<Vec<_>>(), [("needs a shell".to_string(), 1)]);
        assert!(units(b"[{", &mut Why::default()).is_none());
    }

    fn unit(source: &str, out: &str) -> Unit {
        Unit { dir: "/b".into(), argv: vec!["hemocc++".into(), source.into()], out: out.into() }
    }

    #[test]
    fn grouping() {
        let units = [unit("a.cpp", "1/a.o"), unit("b.cpp", "b.o"), unit("a.cpp", "2/a.o"), unit("x.cpp", "x.o"), unit("c.cpp", "c.o")];
        let mut why = Why::default();
        let g = group(&units, "K\ta.cpp\nL\tb.cpp\nK\ta.cpp\n-\tno: -x\nK\tc.cpp\n", &mut why).unwrap();
        assert_eq!(g.iter().map(|g| &*g.key).collect::<Vec<_>>(), ["K", "L"]);
        assert_eq!(g[0].sources, ["a.cpp", "c.cpp"]);
        assert_eq!(g[0].objects, [("a.cpp".into(), "1/a.o".into()), ("a.cpp".into(), "2/a.o".into()), ("c.cpp".into(), "c.o".into())]);
        assert_eq!(why.0.into_iter().collect::<Vec<_>>(), [("no: -x".to_string(), 1)]);
        assert!(group(&units, "K\ta.cpp\n", &mut Why::default()).is_none());
        assert!(group(&units[..1], "K a.cpp\n", &mut Why::default()).is_none());
    }

    #[test]
    fn what_the_build_makes() {
        let mut made = HashSet::new();
        add_made("ui_a.h: CUSTOM\nx/moc_b.cpp: C: D\nno colon\n", "/b", &mut made);
        assert!(made.contains("/b/ui_a.h") && made.contains("ui_a.h") && made.contains("/b/x/moc_b.cpp: C") && made.contains("moc_b.cpp: C"));
        assert_eq!(made.len(), 4);
    }

    #[test]
    fn input_for_hemod_key() {
        assert_eq!(batch(&[unit("a", "o")]), b"/b\x002\0hemocc++\0a\0");
        assert_eq!(lists(&[Compile { dir: "/b", list: "l".into(), files: &["f".to_string()] }]), b"/b\0l\x001\0f\0");
    }
}
