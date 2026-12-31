//! Makes the plan, step by step.

use super::graph::{self, Group, Unit, Why};
use super::headers::{self, Chosen, Tree};
use super::project::{time_words, Cache, Project};
use super::record::{self, one_line, path_of, Lock, Pch, Work};
use super::scan::{words_in, Kind, Words};
use super::system::{Answer, Request, System};
use super::{base, from_dir, index, join, normalize, parent, text_of, IoError};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;

/// A PCH has to save more than it costs, so it needs a few compiles.
const MIN_SOURCES: usize = 4;
/// A header goes in the PCH if this many sources include it.
const MIN_USES: usize = 3;
/// How many PCHs there can be, however many jobs. Also in index.rs.
const MOST: usize = 32;

/// See the help in bin/hemod-plan.rs.
#[derive(Clone, Default)]
pub struct Args {
    pub dir: String,
    pub headers: String,
    pub work: String,
    pub build_dirs: Vec<String>,
    pub jobs: usize,
    /// 0 for as many as jobs.
    pub pchs: usize,
    // One of these three, so that a check can't be left out by mistake.
    pub record: Option<String>,
    pub write_record: Option<String>,
    pub no_record: bool,
    pub deps: Option<String>,
    pub built: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum PlanError {
    /// Clang runs in the build directory, so relative paths would lead elsewhere.
    Relative(String),
    Io(IoError),
    /// `hemod-key` failed.
    Key(String),
    /// Not exactly one of the options about records.
    NoRecord,
    /// The record can't be written.
    Record(String),
}

impl From<IoError> for PlanError {
    fn from(e: IoError) -> PlanError {
        PlanError::Io(e)
    }
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            PlanError::Relative(path) => write!(f, "{path} is not an absolute path"),
            PlanError::Io(e) => write!(f, "{}: {}", e.path, e.why),
            PlanError::Key(why) => write!(f, "hemod-key failed: {}", why.trim()),
            PlanError::NoRecord => write!(f, "needs one of --record, --write-record with --deps and --built, and --no-record"),
            PlanError::Record(why) => write!(f, "no record: {why}"),
        }
    }
}

type Result<T> = std::result::Result<T, PlanError>;

fn no_record<T>(why: impl Into<String>) -> Result<T> {
    Err(PlanError::Record(why.into()))
}

#[derive(Default)]
pub struct Report {
    pub compiles: usize,
    pub planned: usize,
    pub pchs: usize,
    pub bytes: u64,
    /// Why the other compiles don't get a PCH.
    pub why: Why,
    /// One line for each group.
    pub groups: Vec<String>,
    /// What is no longer as in the record. If there is anything, no compile gets a PCH.
    pub stale: Vec<String>,
}

/// A source that may use its group's PCH.
struct Source {
    name: String,
    node: usize,
    /// What it always includes from outside.
    headers: HashSet<String>,
    /// The same with everything behind an `#if`.
    maybe: HashSet<String>,
}

struct Plan {
    group: Group,
    flags: Vec<String>,
    project: Project,
    sources: Vec<Source>,
    names: Vec<String>,
    /// Every other header these sources may include.
    rare: Vec<String>,
    /// See `empty_source`.
    empty: String,
    /// What the record has to say about it.
    lock: Pch,
}

/// ccache's prefix would run even if it is disabled, and distcc has no use for a PCH.
const PAST_CCACHE: &[(&str, &str)] = &[("CCACHE_DISABLE", "1"), ("CCACHE_PREFIX", "")];

fn request(argv: &[&str], cwd: &str) -> Request {
    Request { argv: argv.iter().map(|a| a.to_string()).collect(), cwd: cwd.into(), ..Request::default() }
}

fn clang(p: &Plan, flags: &[String], more: &[&str]) -> Request {
    let words = std::iter::once(&p.group.argv[0]).chain(flags).map(String::as_str);
    Request { env: PAST_CCACHE, ..request(&words.chain(more.iter().copied()).collect::<Vec<_>>(), &p.group.dir) }
}

/// The hemod-key that was installed with this hemocc++.
fn key_tool(hemocc: &str) -> String {
    if hemocc.contains('/') { join(parent(hemocc), "hemod-key") } else { "hemod-key".into() }
}

/// The compiles of every build directory, and everything the builds make.
fn find_units(a: &Args, sys: &dyn System, made: &mut HashSet<String>, why: &mut Why) -> Result<Vec<Unit>> {
    let asks: Vec<Request> = a.build_dirs.iter().flat_map(|d| [request(&["ninja", "-t", "compdb"], d), request(&["ninja", "-t", "targets", "all"], d)]).collect();
    let mut all = Vec::new();
    for (dir, answers) in a.build_dirs.iter().zip(sys.run_all(&asks, a.jobs)?.chunks_exact(2)) {
        let [commands, targets] = answers else { continue };
        if !commands.ok || !targets.ok {
            why.note("ninja can't read a build directory", 1);
        } else if let Some(found) = graph::units(&commands.out, why) {
            all.extend(found);
            graph::add_made(&text_of(&targets.out), dir, made);
        } else {
            why.note("ninja's output can't be read", 1);
        }
    }
    Ok(all)
}

fn is_generated(source: &str) -> bool {
    source.contains("_autogen/") || source.contains(".qt/") || base(source).starts_with("qrc_") || base(source).starts_with("moc_")
}

/// Picks the sources and candidate headers of one group.
fn study(sys: &dyn System, group: Group, flags: Vec<String>, work: &Work, made: &Rc<HashSet<String>>, cache: &mut Cache, why: &mut Why) -> Plan {
    let mut project = Project::new(&work.given, &work.real, made.clone());
    project.add_dirs(&group.dir, &flags);
    let mut there = Vec::new();
    let mut paths = Vec::new();
    for s in &group.sources {
        let path = from_dir(&group.dir, s);
        if is_generated(s) || made.contains(&path) {
            why.note("generated file", 1);
        } else if !matches!(sys.stat(&path), Ok(Some(_))) {
            why.note("doesn't exist yet", 1);
        } else {
            there.push(s);
            paths.push(path);
        }
    }
    project.read(sys, &paths, cache);
    let mut sources = Vec::new();
    let mut uses: HashMap<String, usize> = HashMap::new();
    for (name, path) in there.into_iter().zip(&paths) {
        let Some(&node) = project.ids.get(path) else { continue };
        if let Some(reason) = project.refuses(node) {
            why.note(reason, 1);
            continue;
        }
        let headers = project.system_headers(node);
        for h in &headers {
            *uses.entry(h.clone()).or_default() += 1;
        }
        sources.push(Source { name: name.clone(), node, headers, maybe: project.all_headers(node) });
    }
    let is_common = |h: &String| uses.get(h).is_some_and(|n| *n >= MIN_USES);
    let sorted = |all: BTreeSet<&String>| all.into_iter().cloned().collect();
    let names = sorted(uses.keys().filter(|h| is_common(h)).collect());
    let rare = sorted(sources.iter().flat_map(|s| &s.maybe).filter(|h| !is_common(h)).collect());
    Plan { group, flags, project, sources, names, rare, empty: String::new(), lock: Pch::default() }
}

/// What the headers behind a PCH test and set.
struct Macros<'a> {
    /// For each header that isn't in the PCH, by its number in the tree, what it tests.
    tests: Vec<Vec<String>>,
    /// For each tested macro, the files of the PCH that set it.
    sets: HashMap<&'a str, Vec<usize>>,
}

impl Macros<'_> {
    /// Does a source test a macro that it wouldn't have without the PCH? With `#ifdef
    /// PATH_MAX`, it would silently take the other branch. `files` are the project's files
    /// that it includes, `own` those of the system, and `maybe` the latter with everything
    /// behind an `#if`.
    fn are_foreign(&self, p: &Project, files: &[usize], own: &[usize], maybe: &[usize]) -> bool {
        if self.sets.is_empty() {
            return false;
        }
        let own: HashSet<&usize> = own.iter().collect();
        // Set in the PCH, but by none of the source's own headers.
        let is_foreign = |name: &String| self.sets.get(name.as_str()).is_some_and(|by| !by.iter().any(|f| own.contains(f)));
        files.iter().any(|n| p.nodes[*n].tests.iter().any(is_foreign)) || maybe.iter().any(|f| self.tests[*f].iter().any(is_foreign))
    }
}

/// Drops the sources for which these headers would mean something else than without a PCH,
/// or that would mean something else with these headers.
fn settle(sys: &dyn System, p: &mut Plan, c: &Chosen, t: &Tree, cache: &mut Cache, why: &mut Why) {
    let reached: Vec<Vec<usize>> = p.sources.iter().map(|s| p.project.reach(s.node, false)).collect();
    let nodes = || reached.iter().flatten().collect::<BTreeSet<_>>().into_iter().map(|n| &p.project.nodes[*n]);
    let mut macros: Words = time_words();
    macros.extend(nodes().flat_map(|n| &n.macros).cloned());
    let mut tested: HashSet<String> = nodes().flat_map(|n| &n.tests).cloned().collect();

    // What each source always and maybe includes from the system, and what those files test.
    // Files in the PCH were read without the source, so they don't count.
    let own: Vec<Vec<usize>> = p.sources.iter().map(|s| t.closure(&c.tops_of(&s.headers))).collect();
    let maybe: Vec<Vec<usize>> = p.sources.iter().map(|s| t.closure(&c.tops_of(&s.maybe))).collect();
    let mut looked = vec![false; t.paths.len()];
    c.files.iter().for_each(|f| looked[*f] = true);
    let others: Vec<usize> = maybe.iter().flatten().copied().filter(|f| !std::mem::replace(&mut looked[*f], true)).collect();
    cache.read_ahead(sys, others.iter().chain(&c.files).map(|f| t.paths[*f].as_str()));
    let mut m = Macros { tests: vec![Vec::new(); t.paths.len()], sets: HashMap::new() };
    for f in others {
        let Some(file) = cache.scan(sys, &t.paths[f]) else { continue };
        m.tests[f] = file.items.iter().filter(|x| x.kind == Kind::Test).map(|x| x.name.clone()).collect();
        tested.extend(m.tests[f].iter().cloned());
    }
    let mut used: HashSet<String> = HashSet::new();
    let mut usable = true;
    for f in &c.files {
        let (Ok(source), Some(file)) = (sys.read(&t.paths[*f]), cache.scan(sys, &t.paths[*f])) else {
            usable = false; // it could have anything in it
            continue;
        };
        used.extend(words_in(&text_of(&source), &macros).map(String::from));
        for x in file.items.iter().filter(|x| matches!(x.kind, Kind::Macro | Kind::Guard)) {
            if let Some(name) = tested.get(&x.name) {
                m.sets.entry(name).or_default().push(*f);
            }
        }
    }
    usable &= !time_words().iter().any(|w| used.contains(w));
    let clash: Vec<bool> = p.project.nodes.iter().map(|n| n.macros.iter().any(|m| used.contains(m))).collect();
    let mut i = 0..;
    p.sources.retain(|s| {
        let i = i.next().unwrap_or_default();
        let reason = if !usable || reached[i].iter().any(|n| clash[*n]) {
            Some("a project header sets a macro that the PCH's headers use")
        } else {
            c.refuses(&s.headers, &own[i]).or_else(|| {
                m.are_foreign(&p.project, &reached[i], &own[i], &maybe[i]).then_some("tests a macro that only the PCH's headers set")
            })
        };
        reason.inspect(|r| why.note(r, 1)).is_none()
    });
}

/// Drops the sources that need a header no one has. The build must be about to make it,
/// without telling ninja.
fn drop_missing(p: &mut Plan, missing: &HashSet<String>, why: &mut Why) {
    let before = p.sources.len();
    p.sources.retain(|s| !p.project.needs_any(s.node, missing));
    why.note("includes a file that doesn't exist", before - p.sources.len());
    p.names.retain(|n| !missing.contains(n));
}

/// Drops the sources with a rare header that Clang's list doesn't have, after it stopped at
/// an error. It may not have read all of the last one it lists.
fn drop_unread(p: &mut Plan, c: &Chosen, t: &Tree, why: &mut Why) {
    let unread: HashSet<&String> = p.rare.iter().filter(|n| c.tops.get(*n).is_none_or(|id| t.top.last() == Some(id))).collect();
    let before = p.sources.len();
    p.sources.retain(|s| !s.maybe.iter().any(|n| unread.contains(n)));
    why.note("has a header that doesn't work on its own", before - p.sources.len());
}

fn too_few(p: &Plan, why: &mut Why) -> bool {
    let few = p.sources.len() < MIN_SOURCES;
    if few {
        why.note("too few similar compiles", p.sources.len());
    }
    few
}

const NO_ERROR: &str = "no error message";

fn first_error(text: &[u8]) -> String {
    text_of(text).lines().find(|l| l.contains("error: ")).unwrap_or(NO_ERROR).to_string()
}

/// With a PCH, Clang leaves types that a source doesn't use out of its debug info. The code
/// is the same, but the files are not.
fn makes_debug_info(flags: &[String]) -> bool {
    flags.iter().any(|f| f.starts_with("-g") && f != "-g0")
}

pub fn plan(a: &Args, sys: &dyn System) -> Result<Report> {
    let records = [&a.record, &a.write_record, &a.deps, &a.built];
    let paths = [&a.dir, &a.headers, &a.work].into_iter().chain(&a.build_dirs).chain(records.into_iter().flatten());
    if let Some(p) = paths.into_iter().find(|p| !p.starts_with('/')) {
        return Err(PlanError::Relative(p.clone()));
    }
    let modes = [a.record.is_some(), a.write_record.is_some(), a.no_record];
    let writes = a.write_record.is_some();
    if modes.into_iter().filter(|m| *m).count() != 1 || a.deps.is_some() != writes || a.built.is_some() != writes {
        return Err(PlanError::NoRecord);
    }
    // Whatever happens now, nothing of an earlier plan may be used.
    sys.remove(&join(&a.dir, "index"));
    index::sweep(sys, &a.dir, &HashSet::new());
    make(a, sys)
}

fn read_lock(sys: &dyn System, path: &str) -> std::result::Result<Lock, String> {
    let text = sys.read(path).ok().and_then(|data| String::from_utf8(data).ok()).ok_or("the record can't be read")?;
    Lock::parse(&text)
}

fn make(a: &Args, sys: &dyn System) -> Result<Report> {
    let mut report = Report::default();
    let locks = !a.no_record;
    let mut made = HashSet::new();
    let found = find_units(a, sys, &mut made, &mut report.why)?;
    let made = Rc::new(made);
    report.compiles = found.len();
    if found.is_empty() {
        return Ok(report);
    }
    let old = match a.record.as_ref().map(|path| read_lock(sys, path)).transpose() {
        Ok(old) => old,
        Err(why) => {
            report.stale.push(why);
            return Ok(report);
        }
    };

    let tool = key_tool(&found[0].argv[0]);
    let keys = sys.run(&Request { stdin: graph::batch(&found), ..request(&[&tool, "--batch"], "/") })?;
    if !keys.ok {
        return Err(PlanError::Key(text_of(&keys.err)));
    }
    let groups = graph::group(&found, &text_of(&keys.out), &mut report.why).ok_or_else(|| PlanError::Key("an answer is missing".into()))?;

    // Flags of the groups worth a look.
    let (large, small): (Vec<Group>, Vec<Group>) = groups.into_iter().partition(|g| g.sources.len() >= MIN_SOURCES);
    small.iter().for_each(|g| report.why.note("too few similar compiles", g.sources.len()));
    let mut asks: Vec<Request> = large.iter().map(|g| {
        let mut ask = request(&[&tool, "--flags", "-C", &g.dir, "--"], &g.dir);
        ask.argv.extend_from_slice(&g.argv);
        ask
    }).collect();
    // Which Clang is this, behind hemocc++ and maybe ccache?
    if locks {
        asks.push(Request { env: PAST_CCACHE, ..request(&[&found[0].argv[0], "-###", "-c", "-x", "c++", "/dev/null", "-o", "/dev/null"], "/") });
    }
    let answers = sys.run_all(&asks, a.jobs)?;
    let work = Work { given: a.work.clone(), real: sys.resolve(&a.work) };
    let mut now = Lock::default();
    let mut programs = Vec::new();
    if let Some(answer) = answers.get(large.len()) {
        let Some((version, program)) = record::compiler_of(&text_of(&answer.err)) else { return no_record("can't tell which Clang this is") };
        if let Some(old) = old.as_ref().filter(|old| old.compiler != version) {
            report.stale.push(format!("Clang is now \"{version}\", and was \"{}\"", old.compiler));
            return Ok(report);
        }
        now.compiler = version;
        let libraries = record::libraries(&text_of(&sys.run(&request(&["ldd", &program], "/"))?.out));
        programs.push(program);
        programs.extend(libraries);
    }
    let mut cache = Cache::new(a.jobs);
    let mut plans: Vec<Plan> = Vec::new();
    for (g, answer) in large.into_iter().zip(&answers) {
        if !answer.ok {
            return Err(PlanError::Key(text_of(&answer.err)));
        }
        let text = text_of(&answer.out);
        let flags: Vec<String> = text.split_terminator('\0').map(String::from).collect();
        if makes_debug_info(&flags) {
            report.why.note("makes debug info, which a PCH changes", g.sources.len());
            continue;
        }
        let p = study(sys, g, flags, &work, &made, &mut cache, &mut report.why);
        if p.names.is_empty() {
            report.why.note("no common system headers", p.sources.len());
        } else if !too_few(&p, &mut report.why) {
            plans.push(p);
        }
    }

    // The largest groups first, as many as memory allows. Between equal ones, the order must
    // not depend on where the package is built, as the keys do.
    let allowed = index::allowance(sys, &a.dir);
    plans.sort_by_cached_key(|p| (std::cmp::Reverse(p.sources.len()), format!("{} {}", p.group.dir, p.group.argv.join(" "))));
    // A record has to have all of them, whatever this machine can do at once.
    let writes = a.write_record.is_some();
    let most = index::most_groups(allowed, if writes { MOST } else if a.pchs > 0 { a.pchs } else { a.jobs });
    if writes && most < plans.len().min(MOST) {
        return no_record("not enough memory for all PCHs");
    }
    let limited = plans.split_off(most.min(plans.len()));
    limited.iter().for_each(|p| report.why.note("over the limit for memory or jobs", p.sources.len()));

    // Ask Clang what the candidates lead to.
    let mut probes: Vec<Request> = Vec::new();
    let probe_files = |p: &Plan| ["probe", "missing", "rare"].map(|kind| join(&a.headers, &format!("{}.{kind}.h", p.group.key)));
    for p in &plans {
        let [probe, missing, rare] = probe_files(p);
        sys.write(&probe, headers::probe(&p.names).as_bytes(), 0o644)?;
        probes.push(clang(p, &p.flags, &["-w", "-H", "-fshow-skipped-includes", "-E", "-o", "/dev/null", "-x", "c++-header", &probe]));
        // Without the project's directories, so a file the build is just making doesn't count.
        sys.write(&missing, headers::missing_probe(&p.project.needed()).as_bytes(), 0o644)?;
        probes.push(clang(p, &p.project.system_flags, &["-w", "-E", "-P", "-x", "c++-header", &missing]));
        // On its own, so that a rare header that doesn't work here only affects its sources.
        // With -MG, Clang reads on after an include that doesn't exist.
        sys.write(&rare, headers::probe(&p.rare).as_bytes(), 0o644)?;
        probes.push(clang(p, &p.flags, &["-w", "-H", "-fshow-skipped-includes", "-M", "-MG", "-o", "/dev/null", "-x", "c++-header", &rare]));
        // As for an object, because for a header Clang leaves out options such as -flto.
        if locks {
            probes.push(clang(p, &p.flags, &["-###", "-c", "-x", "c++", "/dev/null", "-o", "/dev/null"]));
        }
    }
    let per_plan = if locks { 4 } else { 3 };
    if locks && !plans.is_empty() {
        // This reads 250 MB, so do it next to the others.
        let argv: Vec<&str> = ["sha256sum", "--"].into_iter().chain(programs.iter().map(String::as_str)).collect();
        probes.push(request(&argv, "/"));
    }
    let answers = sys.run_all(&probes, a.jobs)?;
    if let Some(sums) = answers.get(plans.len() * per_plan) {
        now.programs = record::sums_of(&text_of(&sums.out));
        match &old {
            Some(old) => report.stale = old.changed_programs(&now.programs),
            None if now.programs.len() != programs.len() => return no_record("Clang's own files can't be read"),
            None => {}
        }
    }
    let mut ready: Vec<Plan> = Vec::new();
    for (mut p, answers) in plans.into_iter().zip(answers.chunks(per_plan)) {
        probe_files(&p).iter().for_each(|f| sys.remove(f));
        let [common, missing, rare, own_args @ ..] = answers else { break };
        let key = &p.group.key;
        if let Some(failed) = [common, missing].into_iter().find(|x| !x.ok) {
            report.groups.push(format!("{key}: can't read its headers: {}", first_error(&failed.err)));
            report.why.note("the common headers don't work together", p.sources.len());
            continue;
        }
        let missing = text_of(&missing.out);
        if headers::has_assertions(&missing) {
            report.why.note("checks libstdc++'s assertions, whose messages a PCH changes", p.sources.len());
            continue;
        }
        drop_missing(&mut p, &headers::missing(&missing), &mut report.why);
        let t = Tree::parse(&format!("{}\n{}", text_of(&common.err), text_of(&rare.err)));
        let c = headers::choose(&p.names, &p.rare, &t, &p.project);
        if !rare.ok {
            drop_unread(&mut p, &c, &t, &mut report.why);
        }
        settle(sys, &mut p, &c, &t, &mut cache, &mut report.why);
        if too_few(&p, &mut report.why) {
            continue;
        }
        if let [own_args] = own_args {
            let Some(args) = work.args_of(&text_of(&own_args.err)) else { return no_record("can't read Clang's own arguments") };
            p.lock.args = one_line(&args);
            p.lock.sources = p.sources.iter().map(|s| work.hide(&from_dir(&p.group.dir, &s.name))).collect();
            p.lock.sources.sort();
        }
        p.empty = c.empty_source(&t);
        report.groups.push(format!("{}: {} sources, {} of {} common headers: {}", p.group.key, p.sources.len(), c.names.len(), p.names.len(), c.names.join(" ")));
        p.lock.headers = c.names;
        ready.push(p);
    }

    // Everything that can be compared before building a PCH.
    if let Some(old) = &old {
        let planned: Vec<Pch> = ready.iter().map(|p| p.lock.clone()).collect();
        let same = old.match_plan(&planned, limited.len());
        report.stale.extend(same.reasons);
        report.stale.extend(old.changed_files(sys, &work, a.jobs));
        if !report.stale.is_empty() {
            return Ok(report);
        }
        for (p, k) in ready.iter_mut().zip(same.of) {
            p.lock = old.pchs[k].clone();
        }
        ready.retain(|p| {
            report.why.note(&p.lock.unused, if p.lock.unused.is_empty() { 0 } else { p.sources.len() });
            p.lock.unused.is_empty()
        });
    }
    if ready.is_empty() {
        return Ok(report);
    }
    let results = build_pchs(a, sys, &ready, locks)?;
    let clean = test_pchs(a, sys, &ready)?;
    let mut keep = HashSet::new();
    let mut used: Vec<usize> = Vec::new();
    for (i, (p, (result, clean))) in ready.iter_mut().zip(results.iter().zip(clean)).enumerate() {
        let key = p.group.key.clone();
        let (pch, umbrella) = (join(&a.dir, &format!("{key}.pch")), join(&a.headers, &format!("{key}.h")));
        let there = sys.stat(&pch).ok().flatten().map_or(0, |s| s.len);
        let size = if result.ok { there } else { 0 };
        let unused = if size == 0 {
            let error = first_error(&result.err);
            report.groups.push(format!("{key}: no PCH: {error}"));
            // A record must not keep what may only have gone wrong this time.
            if writes && (error == NO_ERROR || error.contains("No space left")) {
                return no_record(format!("a PCH couldn't be built: {error}"));
            }
            "its PCH couldn't be built"
        } else if clean.is_none() {
            if writes {
                return no_record("a PCH couldn't be tested");
            }
            "its PCH couldn't be tested"
        } else if clean == Some(false) {
            "its PCH would add something to every object"
        } else if report.bytes + size > allowed {
            if writes {
                return no_record("not enough memory for all PCHs");
            }
            "over the limit for memory or jobs"
        } else {
            if locks {
                // Clang's own list, because the one from before the build could miss a file.
                let files = files_in(sys, &work, &p.group.dir, &format!("{pch}.d"), &umbrella)?;
                if old.is_some() {
                    report.stale.extend(p.lock.changed_files(&files));
                } else {
                    p.lock.files = files;
                }
            }
            keep.insert(format!("{key}.pch"));
            keep.insert(format!("{key}.pch.d")); // hemocc++ needs to know what is in it
            report.bytes += size;
            report.pchs += 1;
            used.push(i);
            continue;
        };
        p.lock.unused = unused.into();
        report.why.note(unused, p.sources.len());
    }
    if !report.stale.is_empty() {
        report.pchs = 0;
        report.bytes = 0;
        index::sweep(sys, &a.dir, &HashSet::new());
        ready.iter().for_each(|p| sys.remove(&join(&a.headers, &format!("{}.h", p.group.key)))); // the hook takes these as a sign of a PCH
        return Ok(report);
    }
    index::sweep(sys, &a.dir, &keep);
    if let (Some(record), Some(deps), Some(built)) = (&a.write_record, &a.deps, &a.built) {
        let read = what_was_read(a, sys, [&tool, deps, built], &work, &mut ready, &used)?;
        now.pchs = ready.iter().map(|p| p.lock.clone()).collect();
        sort_files(sys, &work, &made, &read, &mut now)?;
        sys.write(record, now.render().as_bytes(), 0o644)?;
    }
    let mut lines = Vec::new();
    for p in used.iter().map(|i| &ready[*i]) {
        let reads = p.lock.reads_by_source();
        for s in &p.sources {
            let sum = reads.get(&*work.hide(&from_dir(&p.group.dir, &s.name))).unwrap_or(&"-"); // only without a record
            lines.push(format!("{}\t{}\t{sum}", p.group.key, s.name));
            report.planned += p.objects_of(&s.name).count();
        }
    }
    if !lines.is_empty() {
        sys.write(&join(&a.dir, "index"), index::render(&work.given, &work.real, lines).as_bytes(), 0o444)?;
    }
    Ok(report)
}

/// Builds the PCHs. A failed one only costs its group the speedup.
fn build_pchs(a: &Args, sys: &dyn System, plans: &[Plan], locks: bool) -> Result<Vec<Answer>> {
    let mut builds = Vec::new();
    let mut touch = request(&["touch", "-d", "@1", "--"], "/");
    for p in plans {
        let file = join(&a.headers, &format!("{}.h", p.group.key));
        sys.write(&file, headers::umbrella(&p.lock.headers).as_bytes(), 0o644)?;
        let pch = join(&a.dir, &format!("{}.pch", p.group.key));
        let list = format!("{pch}.d");
        let mut more = vec!["-Xclang", "-fno-pch-timestamp", "-c", "-x", "c++-header", &file];
        if locks {
            more.extend(["-MD", "-MF", &list]);
        }
        more.extend(["-o", &pch]);
        builds.push(clang(p, &p.flags, &more));
        touch.argv.push(file);
    }
    // The build runs at the same time, and Ninja goes by when a compile started. If the
    // compile waited for us, an umbrella header would look newer than its result, and
    // "ninja install" would compile everything again.
    let dated = sys.run(&touch)?;
    if !dated.ok {
        return Err(IoError::new("touch", text_of(&dated.err).trim()).into());
    }
    Ok(sys.run_all(&builds, a.jobs)?)
}

/// The files in a finished PCH, with their checksums.
fn files_in(sys: &dyn System, work: &Work, dir: &str, list: &str, umbrella: &str) -> Result<Vec<String>> {
    let umbrella = normalize(umbrella);
    let files = record::dependencies(&sys.read(list)?, dir).into_iter().filter(|f| *f != umbrella);
    let mut all: Vec<String> = files.map(|f| work.sum(sys, &f).ok_or_else(|| IoError::new(f, "can't be read"))).collect::<std::result::Result<_, _>>()?;
    all.sort_by(|x, y| path_of(x).cmp(path_of(y)));
    Ok(all)
}

impl Plan {
    /// The objects made from a source. Two targets can compile one with the same flags.
    fn objects_of<'a>(&'a self, source: &'a str) -> impl Iterator<Item = &'a String> {
        self.group.objects.iter().filter(move |o| o.0 == source).map(|o| &o.1)
    }
}

/// Fills in the checksums of what each compile with a PCH read, and returns the lines that
/// they are made of (see `reads.rs`).
fn what_was_read(a: &Args, sys: &dyn System, [tool, deps, built]: [&str; 3], work: &Work, plans: &mut [Plan], used: &[usize]) -> Result<BTreeSet<String>> {
    let read = record::files_read(&text_of(&sys.read(deps)?));
    let mut compiles = Vec::new();
    let mut of: Vec<(usize, String)> = Vec::new();
    for i in used {
        let (p, dir) = (&plans[*i], &plans[*i].group.dir);
        for s in &p.sources {
            for o in p.objects_of(&s.name) {
                let Some(files) = read.get(&(dir.clone(), o.clone())) else { return no_record(format!("--deps doesn't say what {dir}: {o} reads")) };
                compiles.push(graph::Compile { dir, list: join(&a.dir, &format!("{}.pch.d", p.group.key)), files });
                of.push((*i, work.hide(&from_dir(dir, &s.name))));
            }
        }
    }
    let mut lines = BTreeSet::new();
    if compiles.is_empty() {
        return Ok(lines);
    }
    let r = sys.run(&Request { stdin: graph::lists(&compiles), ..request(&[tool, "--reads", &work.given, &work.real, built], "/") })?;
    if !r.ok {
        return no_record(text_of(&r.err).trim());
    }
    let mut sums: HashMap<(usize, String), String> = HashMap::new();
    let mut of = of.into_iter();
    for l in text_of(&r.out).lines() {
        if l.contains(' ') {
            lines.insert(l.to_string());
            continue;
        }
        let Some(source) = of.next() else { return no_record("hemod-key gave another number of answers") };
        if sums.get(&source).is_some_and(|sum| sum != l) {
            return no_record(format!("two compiles of {} with the same flags read other files", source.1));
        }
        sums.insert(source, l.to_string());
    }
    if of.next().is_some() {
        return no_record("hemod-key gave another number of answers");
    }
    for i in used {
        let lock = &mut plans[*i].lock;
        lock.reads = lock.sources.iter().map(|s| sums.get(&(*i, s.clone())).cloned().unwrap_or_default()).collect();
    }
    Ok(lines)
}

/// Puts what the compiles read into the record. What is there already, with the same
/// contents as after the build, can be checked before each build. The rest is made by the
/// build, whether Ninja knows about it or not.
fn sort_files(sys: &dyn System, work: &Work, made: &HashSet<String>, lines: &BTreeSet<String>, now: &mut Lock) -> Result<()> {
    let known: HashSet<String> = now.pchs.iter().flat_map(|p| &p.files).map(|f| path_of(f).to_string()).collect();
    for l in lines {
        if let Some(path) = l.strip_prefix("- ") {
            if !known.contains(path) {
                let Some(sum) = work.sum(sys, path) else { return no_record(format!("a compile read {path}, which is gone")) };
                now.read.push(sum);
            }
            continue;
        }
        let path = work.show(path_of(l));
        let there = if made.contains(&path) || sys.stat(&path)?.is_none() {
            None
        } else {
            let sum = work.sum(sys, &path);
            if sum.is_none() {
                return no_record(format!("{path} can't be read"));
            }
            sum
        };
        if there.as_ref() != Some(l) {
            now.made.push(l.clone());
        } else if !known.contains(path_of(l)) {
            now.read.push(l.clone());
        }
    }
    now.read.sort_by(|x, y| path_of(x).cmp(path_of(y)));
    now.made.sort_by(|x, y| path_of(x).cmp(path_of(y)));
    Ok(())
}

/// Compiles an almost empty source with and without each PCH, and compares the objects.
/// Whatever differs would be in every object that uses the PCH. `None` if that didn't work.
fn test_pchs(a: &Args, sys: &dyn System, plans: &[Plan]) -> Result<Vec<Option<bool>>> {
    let names = |p: &Plan| ["cpp", "o", "pch.o"].map(|end| join(&a.headers, &format!("{}.empty.{end}", p.group.key)));
    let mut asks = Vec::new();
    for p in plans {
        let [source, without, with] = names(p);
        sys.write(&source, p.empty.as_bytes(), 0o644)?;
        asks.push(clang(p, &p.flags, &["-w", "-c", &source, "-o", &without]));
        let pch = join(&a.dir, &format!("{}.pch", p.group.key));
        asks.push(clang(p, &p.flags, &["-w", "-include-pch", &pch, "-c", &source, "-o", &with]));
    }
    let answers = sys.run_all(&asks, a.jobs)?;
    Ok(plans.iter().zip(answers.chunks_exact(2)).map(|(p, answers)| {
        let files = names(p);
        let same = if answers.iter().all(|x| x.ok) {
            sys.read(&files[1]).ok().zip(sys.read(&files[2]).ok()).map(|(x, y)| x == y)
        } else {
            None
        };
        files.iter().for_each(|f| sys.remove(f));
        same
    }).collect())
}

impl Report {
    pub fn show(&self, ms: u128) -> String {
        let mut s = if self.stale.is_empty() {
            format!("{} of {} C++ compiles can use a PCH (PCHs: {}, {} MB, {ms} ms)\n", self.planned, self.compiles, self.pchs, self.bytes / 1_000_000)
        } else {
            format!("0 of {} C++ compiles can use a PCH, because the package's record is stale ({ms} ms)\n", self.compiles)
        };
        for x in self.stale.iter().take(6) {
            let _ = writeln!(s, "  stale: {x}");
        }
        if self.stale.len() > 6 {
            let _ = writeln!(s, "  stale: and {} more differences", self.stale.len() - 6);
        }
        for (reason, n) in &self.why.0 {
            let _ = writeln!(s, "  not: {n}, {reason}");
        }
        for g in &self.groups {
            let _ = writeln!(s, "  {g}");
        }
        s
    }
}
