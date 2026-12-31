//! The package's own files, and what they include.

use super::scan::{scan, words_in, Item, Kind, Words};
use super::system::{in_parallel, System};
use super::{base, from_dir, parent, text_of};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// An include that leads to another file of the project.
struct Edge {
    to: usize,
    plain: bool,
    braced: bool,
    at: usize,
}

/// An include of anything else. `known` is false for `"NAME"` that isn't in the project: a
/// system header, or one the build has yet to make.
struct Outside {
    name: String,
    known: bool,
    plain: bool,
    braced: bool,
    at: usize,
}

/// One file of the project.
#[derive(Default)]
pub struct Node {
    path: String,
    edges: Vec<Edge>,
    outside: Vec<Outside>,
    /// Every macro it sets, its include guard too.
    pub macros: Vec<String>,
    /// Where the first macro is that isn't an include guard.
    first_macro: Option<usize>,
    /// Every macro it tests.
    pub tests: Vec<String>,
    odd: bool,
    /// Has a pragma that can change the code after it.
    pragma: bool,
    /// Uses the time of the build. ccache would keep the first one.
    timed: bool,
    /// Includes a `config*.h`.
    config: bool,
    /// Includes a file that the build makes, so its macros aren't known yet.
    later: bool,
    /// Includes something from outside, itself or through other files.
    reaches: bool,
    /// Does that inside `{ }`.
    nested: bool,
}

/// The project's files, as one group of compiles sees them.
#[derive(Default)]
pub struct Project {
    /// The package's work directory, as given and with links resolved.
    work: String,
    real_work: String,
    /// The group's include directories in the order Clang searches them: for `"NAME"`
    /// only, for both, and after the system's own directories.
    quote_dirs: Vec<String>,
    angle_dirs: Vec<String>,
    after_dirs: Vec<String>,
    /// The cache's numbers for `quote_dirs` and `angle_dirs`.
    quote_ids: Vec<usize>,
    angle_ids: Vec<usize>,
    /// The group's flags without the project's directories.
    pub system_flags: Vec<String>,
    /// Paths and names of everything the build makes.
    made: Rc<HashSet<String>>,
    pub nodes: Vec<Node>,
    pub ids: HashMap<String, usize>,
}

/// What one file has in it.
pub struct Scanned {
    pub items: Vec<Item>,
    timed: bool,
}

/// What was read from disk. Groups share it.
#[derive(Default)]
pub struct Cache {
    files: HashMap<String, bool>,
    /// A number for each include directory.
    dirs: HashMap<String, usize>,
    /// For each name that is included, whether it is in the directory with that number.
    /// A large project has hundreds of directories and looks through them for every include,
    /// and making all those paths took most of the planner's time.
    names: HashMap<String, Vec<Option<bool>>>,
    scans: HashMap<String, Option<Rc<Scanned>>>,
    /// How many files to read at once.
    jobs: usize,
}

impl Cache {
    pub fn new(jobs: usize) -> Cache {
        Cache { jobs, ..Cache::default() }
    }

    fn is_file(&mut self, sys: &dyn System, path: &str) -> bool {
        if let Some(known) = self.files.get(path) {
            return *known;
        }
        let there = sys.stat(path).ok().flatten().is_some_and(|s| !s.is_dir);
        self.files.insert(path.into(), there);
        there
    }

    fn number(&mut self, dir: &str) -> usize {
        let next = self.dirs.len();
        *self.dirs.entry(dir.into()).or_insert(next)
    }

    /// Goes through directories, given with their numbers, and returns the first path that is a file.
    fn first_file<'a>(&mut self, sys: &dyn System, name: &str, dirs: impl Iterator<Item = (usize, &'a String)>) -> Option<String> {
        let mut known = self.names.remove(name).unwrap_or_default();
        known.resize(known.len().max(self.dirs.len()), None);
        let mut found = None;
        for (id, dir) in dirs {
            if known[id] == Some(false) {
                continue;
            }
            let path = from_dir(dir, name);
            let there = self.is_file(sys, &path);
            known[id] = Some(there);
            if there {
                found = Some(path);
                break;
            }
        }
        self.names.insert(name.into(), known);
        found
    }

    /// Reads all of these that it doesn't know yet, several at once.
    pub fn read_ahead<'a>(&mut self, sys: &dyn System, paths: impl Iterator<Item = &'a str>) {
        let new: Vec<&str> = paths.filter(|p| !self.scans.contains_key(*p)).collect();
        let time = time_words();
        let read = |path: &&str| {
            let source = text_of(&sys.read(path).ok()?);
            let timed = words_in(&source, &time).next().is_some();
            Some(Scanned { items: scan(&source), timed })
        };
        // With only a few files, starting threads takes longer than reading.
        let jobs = if new.len() < 16 { 1 } else { self.jobs };
        let all = in_parallel(&new, jobs, read);
        self.scans.extend(new.into_iter().map(String::from).zip(all.into_iter().map(|s| s.map(Rc::new))));
    }

    /// `None` if the file can't be read.
    pub fn scan(&mut self, sys: &dyn System, path: &str) -> Option<Rc<Scanned>> {
        if !self.scans.contains_key(path) {
            self.read_ahead(sys, std::iter::once(path));
        }
        self.scans.get(path)?.clone()
    }
}

pub fn time_words() -> Words {
    ["__DATE__", "__TIME__", "__TIMESTAMP__"].map(String::from).into_iter().collect()
}

pub fn is_inside(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Where an include leads.
enum Place {
    /// To this file of the project.
    Ours(String),
    /// To a file somewhere else.
    Elsewhere,
    /// Not to a file in the group's own directories. Usually a system header.
    Unknown,
    /// To a file of the project, unless the system has one by that name.
    Unsure,
}

/// Moc output, included at the end of a source file. It only includes that file's own headers again.
fn is_moc(name: &str) -> bool {
    name.ends_with(".moc") || (base(name).starts_with("moc_") && name.ends_with(".cpp"))
}

/// Probably made from a .ui file. Those only include Qt headers and set an include guard.
fn is_ui(name: &str) -> bool {
    base(name).starts_with("ui_") && name.ends_with(".h")
}

fn is_config(name: &str) -> bool {
    base(name).starts_with("config") && name.ends_with(".h")
}

impl Project {
    pub fn new(work: &str, real_work: &str, made: Rc<HashSet<String>>) -> Project {
        Project { work: work.into(), real_work: real_work.into(), made, ..Project::default() }
    }

    pub fn owns(&self, path: &str) -> bool {
        !path.starts_with('/') || is_inside(path, &self.work) || is_inside(path, &self.real_work)
    }

    /// Takes the include directories from a group's flags. Which options are allowed is up
    /// to `hemod-key`. This only has to find the directories.
    pub fn add_dirs(&mut self, dir: &str, flags: &[String]) {
        let (mut normal, mut system) = (Vec::new(), Vec::new());
        let mut i = 0;
        while i < flags.len() {
            let first = i;
            let mut ours = false;
            for o in ["-iquote", "-isystem", "-idirafter", "-I"] {
                let Some(mut value) = flags[i].strip_prefix(o) else { continue };
                if value.is_empty() && i + 1 < flags.len() {
                    i += 1;
                    value = &flags[i];
                }
                let path = from_dir(dir, value);
                ours = self.owns(&path);
                match o {
                    "-iquote" => &mut self.quote_dirs,
                    "-I" => &mut normal,
                    "-isystem" => &mut system,
                    _ => &mut self.after_dirs,
                }
                .push(path);
                break;
            }
            i += 1;
            if !ours {
                self.system_flags.extend_from_slice(&flags[first..i]);
            }
        }
        // All -I come first, but one that is also given with -isystem doesn't count.
        self.angle_dirs.extend(normal.into_iter().filter(|d| !system.contains(d)));
        self.angle_dirs.extend(system);
    }

    fn resolve(&self, sys: &dyn System, name: &str, quoted: bool, from: &str, cache: &mut Cache) -> Place {
        let near = quoted.then(|| from_dir(parent(from), name)).filter(|path| cache.is_file(sys, path));
        let quote_dirs = self.quote_ids.iter().copied().zip(&self.quote_dirs).filter(|_| quoted);
        let dirs = quote_dirs.chain(self.angle_ids.iter().copied().zip(&self.angle_dirs));
        if let Some(path) = near.or_else(|| cache.first_file(sys, name, dirs)) {
            return if self.owns(&path) { Place::Ours(path) } else { Place::Elsewhere };
        }
        let after = self.after_dirs.iter().map(|d| from_dir(d, name)).any(|path| self.owns(&path) && cache.is_file(sys, &path));
        if after { Place::Unsure } else { Place::Unknown }
    }

    fn intern(&mut self, path: &str) -> usize {
        if let Some(n) = self.ids.get(path) {
            return *n;
        }
        self.ids.insert(path.into(), self.nodes.len());
        self.nodes.push(Node { path: path.into(), ..Node::default() });
        self.nodes.len() - 1
    }

    /// Is this `ui_*.h` one of the project's own headers after all?
    fn has_own_ui(&self, sys: &dyn System, name: &str, quoted: bool, from: &str, cache: &mut Cache) -> bool {
        matches!(self.resolve(sys, name, quoted, from, cache), Place::Ours(path) if !path.contains("_autogen/"))
    }

    /// Reads the sources and every project file they include.
    pub fn read(&mut self, sys: &dyn System, sources: &[String], cache: &mut Cache) {
        for s in sources {
            self.intern(s);
        }
        self.quote_ids = self.quote_dirs.iter().map(|d| cache.number(d)).collect();
        self.angle_ids = self.angle_dirs.iter().map(|d| cache.number(d)).collect();
        let mut n = 0;
        while n < self.nodes.len() {
            if !cache.scans.contains_key(&self.nodes[n].path) {
                cache.read_ahead(sys, self.nodes[n..].iter().map(|x| &*x.path));
            }
            let mut node = Node { path: self.nodes[n].path.clone(), ..Node::default() };
            match cache.scan(sys, &node.path) {
                Some(file) => {
                    node.timed = file.timed;
                    for (at, x) in file.items.iter().enumerate() {
                        self.add_item(sys, &mut node, at, x, cache);
                    }
                }
                None => node.odd = true,
            }
            self.nodes[n] = node;
            n += 1;
        }
        self.finish();
    }

    fn add_item(&mut self, sys: &dyn System, node: &mut Node, at: usize, x: &Item, cache: &mut Cache) {
        let (plain, braced) = (x.plain, x.braced);
        match x.kind {
            Kind::Odd => node.odd = true,
            Kind::Guard => node.macros.push(x.name.clone()),
            Kind::Test => node.tests.push(x.name.clone()),
            Kind::Pragma => {
                node.pragma = true;
                node.first_macro.get_or_insert(at);
            }
            Kind::Macro => {
                node.macros.push(x.name.clone());
                node.first_macro.get_or_insert(at);
            }
            Kind::Angled | Kind::Quoted => {
                node.config |= is_config(&x.name);
                if is_moc(&x.name) {
                    return;
                }
                let quoted = x.kind == Kind::Quoted;
                // Whether such a file is there already depends on timing, so don't look.
                let made = self.made.contains(base(&x.name));
                node.later |= made && !is_ui(&x.name);
                let known = if made || (is_ui(&x.name) && !self.has_own_ui(sys, &x.name, quoted, &node.path, cache)) {
                    false
                } else {
                    match self.resolve(sys, &x.name, quoted, &node.path, cache) {
                        Place::Ours(path) => return node.edges.push(Edge { to: self.intern(&path), plain, braced, at }),
                        Place::Elsewhere => true,
                        Place::Unknown => !quoted,
                        Place::Unsure => {
                            node.odd = true;
                            !quoted
                        }
                    }
                };
                node.outside.push(Outside { name: x.name.clone(), known, plain, braced, at });
            }
        }
    }

    /// Works out which files reach something outside the project.
    fn finish(&mut self) {
        let mut included_by: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for (n, node) in self.nodes.iter().enumerate() {
            node.edges.iter().for_each(|e| included_by[e.to].push(n));
        }
        let mut todo: Vec<usize> = (0..self.nodes.len()).filter(|n| !self.nodes[*n].outside.is_empty()).collect();
        while let Some(n) = todo.pop() {
            if !std::mem::replace(&mut self.nodes[n].reaches, true) {
                todo.extend(&included_by[n]);
            }
        }
        for n in 0..self.nodes.len() {
            let node = &self.nodes[n];
            self.nodes[n].nested = node.outside.iter().any(|o| o.braced) || node.edges.iter().any(|e| e.braced && self.nodes[e.to].reaches);
        }
    }

    /// `n` and every file it includes. With `plain`, only includes outside `#if` count.
    pub fn reach(&self, n: usize, plain: bool) -> Vec<usize> {
        let mut seen = vec![false; self.nodes.len()];
        seen[n] = true;
        let mut found = vec![n];
        let mut i = 0;
        while i < found.len() {
            for e in self.nodes[found[i]].edges.iter().filter(|e| e.plain || !plain) {
                if !std::mem::replace(&mut seen[e.to], true) {
                    found.push(e.to);
                }
            }
            i += 1;
        }
        found
    }

    /// Why this source can't use any PCH (safety rule 2), or `None` if it can.
    pub fn refuses(&self, n: usize) -> Option<&'static str> {
        let node = &self.nodes[n];
        if node.config {
            return Some("includes a config header");
        }
        let edges = node.edges.iter().filter(|e| self.nodes[e.to].reaches).map(|e| e.at);
        let last = node.outside.iter().map(|o| o.at).chain(edges).max().unwrap_or(0);
        if node.first_macro.is_some_and(|at| at < last) {
            return Some("sets a macro or pragma before its last system include");
        }
        self.reach(n, false).into_iter().find_map(|m| match &self.nodes[m] {
            x if x.odd => Some("has an include the planner can't follow"),
            x if x.pragma && m != n => Some("a project header has a pragma that can change code"),
            x if x.timed => Some("uses the time of the build"),
            x if x.later => Some("includes a file the build makes"),
            x if x.nested => Some("has a system include inside braces"),
            _ => None,
        })
    }

    fn outside(&self, n: usize, plain: bool) -> impl Iterator<Item = &Outside> {
        self.reach(n, plain).into_iter().flat_map(|m| &self.nodes[m].outside)
    }

    /// The system headers this source always includes, itself or through project headers.
    pub fn system_headers(&self, n: usize) -> HashSet<String> {
        self.outside(n, true).filter(|o| o.known && o.plain).map(|o| o.name.clone()).collect()
    }

    /// Every header this source may include from outside, whatever the macros are.
    pub fn all_headers(&self, n: usize) -> HashSet<String> {
        self.outside(n, false).filter(|o| !is_ui(&o.name)).map(|o| o.name.clone()).collect()
    }

    /// Every header the group always needs from outside, for `missing_probe`.
    pub fn needed(&self) -> Vec<String> {
        let all = self.nodes.iter().flat_map(|n| &n.outside).filter(|o| o.plain && !is_ui(&o.name));
        all.map(|o| o.name.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
    }

    /// Does this source always include one of these?
    pub fn needs_any(&self, n: usize, names: &HashSet<String>) -> bool {
        self.outside(n, true).any(|o| o.plain && names.contains(&o.name))
    }
}

#[cfg(test)]
mod tests {
    use super::super::plan_tests::{world, World};
    use super::*;

    /// The project with this source, and files under /w.
    fn project(files: &[(&str, &str)], flags: &[&str], made: &[&str]) -> Project {
        let w: World = world(&[]);
        files.iter().for_each(|(path, text)| w.put(&from_dir("/w", path), text));
        let mut p = Project::new("/w", "/w", Rc::new(made.iter().map(|m| m.to_string()).collect()));
        p.add_dirs("/w/build", &flags.iter().map(|f| f.to_string()).collect::<Vec<_>>());
        p.read(&w, &["/w/a.cpp".to_string(), "/w/z.cpp".to_string()], &mut Cache::new(2));
        p
    }

    /// The answer for /w/a.cpp: a reason, or its system headers.
    fn answer(files: &[(&str, &str)], flags: &[&str], made: &[&str]) -> String {
        let p = project(files, flags, made);
        p.refuses(0).map_or_else(|| p.system_headers(0).into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(" "), String::from)
    }

    fn plain(files: &[(&str, &str)]) -> String {
        answer(files, &["-I/w/inc"], &[])
    }

    #[test]
    fn system_headers_directly_and_through_the_project() {
        assert_eq!(plain(&[("a.cpp", "#include <x>\n#include \"b.h\"\n#include <c.h>\n"), ("b.h", "#pragma once\n#include <y>\n"), ("inc/c.h", "#include <z>\n")]), "x y z");
        // Only what is always included counts.
        assert_eq!(plain(&[("a.cpp", "#include <x>\n#ifdef A\n#include <y>\n#include \"b.h\"\n#endif\n"), ("b.h", "#include <z>\n")]), "x");
        // Quoted names that lead nowhere are not known to be system headers.
        assert_eq!(plain(&[("a.cpp", "#include <x>\n#include \"y.h\"\n")]), "x");
        // Headers that include each other.
        assert_eq!(plain(&[("a.cpp", "#include \"b.h\"\n"), ("b.h", "#pragma once\n#include \"c.h\"\n"), ("c.h", "#pragma once\n#include \"b.h\"\n#include <x>\n")]), "x");
    }

    #[test]
    fn include_directories() {
        let files = [("a.cpp", "#include <b.h>\n#include \"c.h\"\n"), ("one/b.h", "#include <x>\n"), ("two/c.h", "#include <y>\n")];
        assert_eq!(answer(&files, &["-O2", "-I", "../one", "-iquote", "/w/two"], &[]), "x y");
        assert_eq!(answer(&files, &["-isystem/w/one", "-idirafter", "/usr/two", "-iquote", "../two"], &[]), "x y");
        assert_eq!(answer(&files, &["-iquote/w/one", "-I/w/two"], &[]), "b.h y"); // -iquote isn't for <b.h>
        let mut p = Project::new("/w", "/real", Rc::default());
        p.add_dirs("/w/build", &["-O2", "-I/usr/include/q", "-Iinc", "-isystem", "/real/x", "-isystem", "/usr/y", "-I/work/z", "-DX"].map(String::from));
        assert_eq!(p.angle_dirs.join(" "), "/usr/include/q /w/build/inc /work/z /real/x /usr/y");
        assert_eq!(p.system_flags.join(" "), "-O2 -I/usr/include/q -isystem /usr/y -I/work/z -DX");
    }

    #[test]
    fn directories_are_searched_in_clangs_order() {
        let source = ("a.cpp", "#include \"opts.h\"\n#include <x>\n");
        let files = [source, ("inc/opts.h", "#include <right>\n"), ("third/opts.h", "#include <wrong>\n")];
        for (flags, expected) in [
            (&["-isystem", "../third", "-I../inc"][..], "right x"),
            (&["-I../third", "-I../inc"], "wrong x"),
            (&["-I../third", "-I../inc", "-isystem../third"], "right x"), // the first -I doesn't count
            (&["-idirafter../third", "-I../inc"], "right x"),
            (&["-I../third", "-iquote../inc"], "right x"),
            // Whether the system has one too isn't known here.
            (&["-idirafter../third"], "has an include the planner can't follow"),
        ] {
            assert_eq!(answer(&files, flags, &[]), expected, "{flags:?}");
        }
        // Outside the project, and found first.
        let outside = [source, ("../o/opts.h", ""), ("inc/opts.h", "#include <wrong>\n")];
        assert_eq!(answer(&outside, &["-I/o", "-I../inc"], &[]), "opts.h x");
        assert_eq!(answer(&outside, &["-I../inc", "-I/o"], &[]), "wrong x");
    }

    #[test]
    fn a_files_own_directory_comes_first() {
        let files = [("a.cpp", "#include \"s/b.h\"\n"), ("s/b.h", "#include \"o.h\"\n"), ("s/o.h", "#include <right>\n"), ("inc/o.h", "#include <wrong>\n"), ("o.h", "#include <wrong>\n")];
        assert_eq!(answer(&files, &["-iquote../inc", "-I../inc", "-I.."], &[]), "right");
        // But only for "NAME".
        let files = [("a.cpp", "#include <o.h>\n"), ("o.h", "#include <wrong>\n"), ("inc/o.h", "#include <right>\n")];
        assert_eq!(answer(&files, &["-iquote..", "-I../inc"], &[]), "right");
    }

    #[test]
    fn the_same_name_again_leads_to_the_same_file() {
        let files = [("a.cpp", "#include <o.h>\n#include \"o.h\"\n"), ("z.cpp", "#include \"s/b.h\"\n"), ("s/b.h", "#include <o.h>\n#include \"p.h\"\n"), ("two/o.h", "#include <x>\n"), ("three/o.h", "#include <wrong>\n"), ("q/p.h", "#include <y>\n")];
        let p = project(&files, &["-iquote../q", "-I../one", "-I../two", "-I../three"], &[]);
        assert!(p.system_headers(0) == HashSet::from(["x".into()]) && p.system_headers(1) == HashSet::from(["x".into(), "y".into()]));
        // Two groups with other directories share what is known about each.
        let w: World = world(&[]);
        files.iter().for_each(|(path, text)| w.put(&from_dir("/w", path), text));
        let mut cache = Cache::new(1);
        for (flags, expected) in [(["-I../two", "-I../three"], "x"), (["-I../three", "-I../two"], "wrong"), (["-I../one", "-I../two"], "x")] {
            let mut p = Project::new("/w", "/w", Rc::default());
            p.add_dirs("/w/build", &flags.map(String::from));
            p.read(&w, &["/w/a.cpp".to_string()], &mut cache);
            assert_eq!(p.system_headers(0), HashSet::from([expected.into()]), "{flags:?}");
        }
    }

    #[test]
    fn macros_before_a_system_include() {
        let no = "sets a macro or pragma before its last system include";
        for (files, expected) in [
            (&[("a.cpp", "#define A\n#include <x>\n")][..], no),
            (&[("a.cpp", "#include <x>\n#undef A\n#include \"b.h\"\n"), ("b.h", "#include <y>\n")], no),
            (&[("a.cpp", "#define A\n#include \"y.h\"\n")], no),
            (&[("a.cpp", "#define A\n#include \"b.h\"\n"), ("b.h", "#include \"c.h\"\n"), ("c.h", "#include \"d.h\"\n"), ("d.h", "#include <y>\n")], no),
            (&[("a.cpp", "#include <y>\n#pragma pack(1)\n#include <x>\n")], no),
            (&[("a.cpp", "#include <x>\n#pragma pack(1)\n")], "x"),
            // These can't change a system header.
            (&[("a.cpp", "#include <x>\n#define A\n")], "x"),
            (&[("a.cpp", "#include <x>\n#define A\n#include \"b.h\"\n"), ("b.h", "int b;\n")], "x"),
            (&[("a.cpp", "#include <x>\n#define A\n#include \"moc_a.cpp\"\n#include \"a.moc\"\n")], "x"),
        ] {
            assert_eq!(plain(files), expected, "{files:?}");
        }
    }

    #[test]
    fn other_reasons_to_refuse() {
        for (files, expected) in [
            (&[("a.cpp", "#include \"config-a.h\"\n#include <x>\n"), ("config-a.h", "")][..], "includes a config header"),
            (&[("a.cpp", "#include <config.h>\n#include <x>\n")], "includes a config header"),
            (&[("a.cpp", "#include <x>\n#include \"b.h\"\n"), ("b.h", "#include B\n")], "has an include the planner can't follow"),
            (&[("a.cpp", "extern \"C\" {\n#include <x>\n}\n")], "has a system include inside braces"),
            (&[("a.cpp", "#include <y>\nnamespace n {\n#include \"b.h\"\n}\n"), ("b.h", "#include <x>\n")], "has a system include inside braces"),
            (&[("a.cpp", "#include <y>\nnamespace n {\n#include \"b.h\"\n}\n"), ("b.h", "int b;\n")], "y"),
            (&[("a.cpp", "#include <x>\nconst char *f() { return __DATE__; }\n")], "uses the time of the build"),
            (&[], "has an include the planner can't follow"), // the source can't be read
        ] {
            assert_eq!(plain(files), expected, "{files:?}");
        }
    }

    #[test]
    fn the_same_in_headers_behind_an_if_or_behind_other_headers() {
        for (text, expected) in [
            ("#include B\n", "has an include the planner can't follow"),
            ("#include \"gen.h\"\n", "includes a file the build makes"),
            ("namespace n {\n#include <y>\n}\n", "has a system include inside braces"),
            ("#pragma pack(1)\n", "a project header has a pragma that can change code"),
            ("const char *t = __TIME__;\n", "uses the time of the build"),
        ] {
            assert_eq!(answer(&[("a.cpp", "#include <x>\n#ifdef A\n#include \"b.h\"\n#endif\n"), ("b.h", text)], &[], &["gen.h"]), expected);
            assert_eq!(answer(&[("a.cpp", "#include <x>\n#include \"c.h\"\n"), ("c.h", "#if 0\n#else\n#include \"b.h\"\n#endif\n"), ("b.h", text)], &[], &["gen.h"]), expected);
        }
    }

    #[test]
    fn files_the_build_makes_count_the_same_before_and_after_they_exist() {
        let no = "includes a file the build makes";
        let made = ["gen.h", "ui_a.h"];
        let a = ("a.cpp", "#include <x>\n#include \"gen.h\"\n");
        assert_eq!(answer(&[a], &[], &made), no);
        assert_eq!(answer(&[a, ("gen.h", "")], &[], &made), no);
        assert_eq!(answer(&[("a.cpp", "#include <x>\n#include \"b.h\"\n"), ("b.h", "#ifdef A\n#include <d/gen.h>\n#endif\n")], &[], &made), no);
        // Made from .ui files: safe, and not looked into.
        let u = ("a.cpp", "#include <x>\n#include \"ui_a.h\"\n");
        assert_eq!(answer(&[u], &[], &made), "x");
        assert_eq!(answer(&[u, ("ui_a.h", "#include <y>\n")], &[], &made), "x");
        assert_eq!(answer(&[u], &[], &[]), "x");
        assert_eq!(answer(&[u, ("b_autogen/include/ui_a.h", "#include <y>\n")], &["-I/w/b_autogen/include"], &[]), "x");
        // Written by hand.
        assert_eq!(answer(&[u, ("ui_a.h", "#include <y>\n")], &[], &[]), "x y");
    }

    #[test]
    fn headers_that_do_not_exist() {
        let source = "#include <x>\n#include \"has.h\"\n#include \"ui_a.h\"\n#ifdef W\n#include <windows.h>\n#endif\n";
        let p = project(&[("a.cpp", source), ("has.h", "#include \"gone.h\"\n"), ("z.cpp", "#include <x>\n")], &[], &[]);
        assert_eq!(p.needed().join(" "), "gone.h x");
        let gone = HashSet::from(["gone.h".to_string()]);
        assert!(p.needs_any(0, &gone) && !p.needs_any(1, &gone));
        assert!(p.all_headers(0).contains("windows.h") && !p.all_headers(0).contains("ui_a.h"));
    }

    #[test]
    fn many_files_at_once() {
        let names: Vec<String> = (0..40).map(|i| format!("{i}.h")).collect();
        let source: String = names.iter().map(|n| format!("#include \"{n}\"\n")).collect();
        let texts: Vec<String> = (0..40).map(|i| format!("#include <s{i}>\n")).collect();
        let mut files: Vec<(&str, &str)> = names.iter().map(String::as_str).zip(texts.iter().map(String::as_str)).collect();
        files.push(("a.cpp", &source));
        assert_eq!(answer(&files, &[], &[]).split(' ').count(), 40);
    }
}
