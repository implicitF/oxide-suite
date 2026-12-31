//! What the common system headers lead to, and which of them may go in a PCH.

use super::project::Project;
use super::{base, normalize};
use std::collections::{HashMap, HashSet};

/// Which headers include which, from Clang's `-H -fshow-skipped-includes`.
#[derive(Default)]
pub struct Tree {
    pub paths: Vec<String>,
    includes: Vec<Vec<usize>>,
    /// Included by the probe itself, in order.
    pub top: Vec<usize>,
}

/// A header that asks for each candidate, if it exists.
pub fn probe(names: &[String]) -> String {
    names.iter().map(|n| format!("#if __has_include(<{n}>)\n#include <{n}>\n#endif\n")).collect()
}

/// Prints a line for each header the system doesn't have, and one if libstdc++ checks its
/// assertions. Their messages contain function names, and Clang writes those differently
/// after some headers, such as `<chrono>`.
pub fn missing_probe(names: &[String]) -> String {
    let start = "#if __has_include(<cstddef>)\n#include <cstddef>\n#endif\n#if defined _GLIBCXX_ASSERTIONS || defined _GLIBCXX_DEBUG\nhemod_assertions\n#endif\n";
    let names = names.iter().map(|n| format!("#if !__has_include(<{n}>)\nhemod_missing \"{n}\"\n#endif\n"));
    std::iter::once(start.to_string()).chain(names).collect()
}

pub fn has_assertions(output: &str) -> bool {
    output.lines().any(|l| l == "hemod_assertions")
}

pub fn missing(output: &str) -> HashSet<String> {
    output.lines().filter_map(|l| l.strip_prefix("hemod_missing \"")?.strip_suffix('"')).map(String::from).collect()
}

impl Tree {
    /// Reads lines such as `.. /usr/include/x.h`. The number of dots is the depth.
    pub fn parse(text: &str) -> Tree {
        let mut t = Tree::default();
        let mut ids: HashMap<String, usize> = HashMap::new();
        let mut stack: Vec<usize> = Vec::new();
        for line in text.lines() {
            let rest = line.trim_start_matches('.');
            let depth = line.len() - rest.len();
            let Some(path) = rest.strip_prefix(' ').filter(|_| depth > 0 && depth <= stack.len() + 1) else { continue };
            // Keep relative paths as they are: they are never system headers.
            let path = if path.starts_with('/') { normalize(path) } else { path.to_string() };
            let id = *ids.entry(path).or_insert_with_key(|path| {
                t.paths.push(path.clone());
                t.includes.push(Vec::new());
                t.paths.len() - 1
            });
            stack.truncate(depth - 1);
            stack.last().map_or(&mut t.top, |above| &mut t.includes[*above]).push(id);
            stack.push(id);
        }
        t
    }

    /// These headers and everything they include.
    pub fn closure(&self, ids: &[usize]) -> Vec<usize> {
        let mut seen = vec![false; self.paths.len()];
        let mut found: Vec<usize> = Vec::new();
        let mut add = |found: &mut Vec<usize>, ids: &[usize]| found.extend(ids.iter().filter(|id| !std::mem::replace(&mut seen[**id], true)));
        add(&mut found, ids);
        let mut i = 0;
        while i < found.len() {
            let next = found[i];
            add(&mut found, &self.includes[next]);
            i += 1;
        }
        found
    }
}

/// Headers known to change a program just by being included: `qdebug.h` changes what some
/// templates do, and `<iostream>` can add code to every object (rules 4 and 5). The
/// finished PCH is also tested for the second kind.
fn has_side_effects(path: &str) -> bool {
    matches!(base(path), "qdebug.h" | "iostream")
}

#[derive(Default)]
pub struct Chosen {
    pub names: Vec<String>,
    /// Every file behind them, by its number in the tree.
    pub files: Vec<usize>,
    /// Every candidate that exists, by its number in the tree.
    pub tops: HashMap<String, usize>,
    /// Qt's header that adds a reference to Qt's version to every object, if it is one of
    /// the files.
    qt_tag: Option<usize>,
}

/// The candidates that may go in the PCH: system headers that lead to nothing from the
/// project and to no header with side effects. `rare` are headers that only a few sources
/// use. They come after the others in the tree.
pub fn choose(names: &[String], rare: &[String], t: &Tree, p: &Project) -> Chosen {
    let mut c = Chosen::default();
    let bad: Vec<bool> = t.paths.iter().map(|f| p.owns(f) || has_side_effects(f)).collect();
    let mut used = vec![false; t.paths.len()];
    let mut next = 0;
    for (n, may_go_in) in names.iter().map(|n| (n, true)).chain(rare.iter().map(|n| (n, false))) {
        // Both are in the same order, but the probe left out what doesn't exist.
        let is_it = |id: &usize| t.paths[*id].strip_suffix(n.as_str()).is_some_and(|dir| dir.ends_with('/'));
        let Some(at) = t.top[next..].iter().position(is_it).map(|i| next + i) else { continue };
        c.tops.insert(n.clone(), t.top[at]);
        next = at + 1;
        if !may_go_in {
            continue;
        }
        let all = t.closure(&t.top[at..=at]);
        if all.iter().any(|id| bad[*id]) {
            continue;
        }
        for id in all {
            if !std::mem::replace(&mut used[id], true) {
                if base(&t.paths[id]) == "qversiontagging.h" {
                    c.qt_tag = Some(id);
                }
                c.files.push(id);
            }
        }
        c.names.push(n.clone());
    }
    c
}

fn is_qt(name: &str) -> bool {
    let b = base(name).as_bytes();
    name.starts_with("Qt") || matches!(b, [b'Q', b'A'..=b'Z', ..]) || (b.len() > 2 && b[0] == b'q' && b.ends_with(b".h"))
}

pub fn umbrella(names: &[String]) -> String {
    names.iter().map(|n| format!("#include <{n}>\n")).collect()
}

impl Chosen {
    /// Why this source shouldn't use the PCH made of these headers, or `None`. `files` is
    /// everything that the source's own headers lead to.
    pub fn refuses(&self, headers: &HashSet<String>, files: &[usize]) -> Option<&'static str> {
        if !self.names.iter().any(|n| headers.contains(n)) {
            return Some("shares no header with the PCH");
        }
        let tag = self.qt_tag?;
        if !headers.iter().any(|n| is_qt(n)) {
            return Some("doesn't use Qt, but the PCH does");
        }
        // A few of Qt's headers, such as <QtTypes>, don't lead to the tag.
        (!files.contains(&tag)).then_some("doesn't have Qt's version tag, but the PCH does")
    }

    /// A source that shows whether including the PCH alone changes an object. A header may
    /// add code to every file, or use up numbers of `__COUNTER__`.
    pub fn empty_source(&self, t: &Tree) -> String {
        let tag = self.qt_tag.map_or(String::new(), |id| format!("#include \"{}\"\n", t.paths[id]));
        format!("{tag}int hemod_counter = __COUNTER__;\n")
    }

    /// Where these headers are in the tree.
    pub fn tops_of(&self, headers: &HashSet<String>) -> Vec<usize> {
        headers.iter().filter_map(|h| self.tops.get(h).copied()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn set(names: &[&str]) -> HashSet<String> {
        list(names).into_iter().collect()
    }

    fn work() -> Project {
        Project::new("/w", "/real", Default::default())
    }

    fn chosen(names: &[&str], rare: &[&str], tree: &str) -> (Chosen, Tree) {
        let t = Tree::parse(tree);
        (choose(&list(names), &list(rare), &t, &work()), t)
    }

    #[test]
    fn the_probe() {
        assert_eq!(probe(&list(&["a", "b/c.h"])), "#if __has_include(<a>)\n#include <a>\n#endif\n#if __has_include(<b/c.h>)\n#include <b/c.h>\n#endif\n");
        assert_eq!(umbrella(&list(&["a", "b/c.h"])), "#include <a>\n#include <b/c.h>\n");
        assert!(missing_probe(&list(&["a"])).ends_with("#if !__has_include(<a>)\nhemod_missing \"a\"\n#endif\n"));
        assert!(has_assertions("int x;\nhemod_assertions\n") && !has_assertions("hemod_missing \"a\"\n"));
        assert_eq!(missing("\nhemod_missing \"gone.h\"\n# 1 \"x\"\nhemod_missing \"\n"), set(&["gone.h"]));
    }

    #[test]
    fn reading_clangs_list_of_headers() {
        let t = Tree::parse(". /i/a\n.. /i/b\n... /i/c\n.. /i/d\n. /i/x/../e\nwarning: . no\n.. /i/b\n....... /i/too-deep\n.\n..x\n");
        assert!(t.top.len() == 2 && t.paths[t.top[1]] == "/i/e" && t.paths.len() == 5);
        assert_eq!(t.closure(&t.top[..1]).len(), 4);
        assert_eq!(t.closure(&t.top[1..]).len(), 3); // b, and c through the first time b was seen
    }

    #[test]
    fn which_headers_may_be_in_a_pch() {
        for (names, tree, expected) in [
            ("a b c", ". /i/a\n. /i/b\n. /i/c\n", "a b c"),
            ("a b c", ". /i/a\n. /i/c\n", "a c"), // b doesn't exist
            ("a b", ". /i/a\n.. /w/config.h\n. /i/b\n", "b"),
            ("a b", ". /i/a\n.. /real/config.h\n. /i/b\n", "b"),
            ("a b", ". /i/a\n.. ../relative.h\n. /i/b\n", "b"),
            ("a b", ". /i/a\n.. /i/qdebug.h\n. /i/b\n", "b"),
            ("a b", ". /i/a\n.. /i/iostream\n. /i/b\n", "b"),
            // qdebug.h was first seen under a, and b includes it too.
            ("a b c", ". /i/a\n.. /i/h\n... /i/qdebug.h\n. /i/b\n.. /i/h\n. /i/c\n", "c"),
        ] {
            assert_eq!(chosen(&names.split(' ').collect::<Vec<_>>(), &[], tree).0.names.join(" "), expected, "{tree}");
        }
        let (c, _) = chosen(&["a", "b"], &["aa", "c"], ". /i/a\n. /i/b\n. /i/aa\n.. /i/x\n. /i/c\n");
        assert_eq!((c.names.len(), c.files.len(), c.tops.len(), c.tops_of(&set(&["aa", "none"]))), (2, 2, 4, vec![2]));
    }

    #[test]
    fn the_source_that_tests_a_pch() {
        let of = |tree| {
            let (c, t) = chosen(&["a"], &[], tree);
            c.empty_source(&t)
        };
        assert_eq!(of(". /i/a\n"), "int hemod_counter = __COUNTER__;\n");
        assert_eq!(of(". /i/a\n.. /i/qversiontagging.h\n"), "#include \"/i/qversiontagging.h\"\nint hemod_counter = __COUNTER__;\n");
    }

    #[test]
    fn which_sources_gain_from_it() {
        let (have, qt) = (set(&["a"]), set(&["a", "QList"]));
        let (c, _) = chosen(&["a"], &[], ". /i/a\n");
        assert!(c.refuses(&have, &[]).is_none() && c.refuses(&set(&[]), &[]).is_some());
        let (c, _) = chosen(&["a"], &["QtTypes"], ". /i/a\n.. /i/qversiontagging.h\n. /i/QtTypes\n");
        assert!(c.refuses(&have, &[0, 1]).is_some() && c.refuses(&qt, &[0, 1]).is_none());
        assert!(c.refuses(&qt, &[0, 2]).is_some()); // uses Qt, but only a header without the tag
        assert!(["QtCore/QList", "qlist.h", "QList"].iter().all(|n| is_qt(n)) && !["Queue.h", "vector", "Q", "q", ""].iter().any(|n| is_qt(n)));
    }
}
