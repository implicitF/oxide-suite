//! alloy: compiles C++ files in groups that were checked to mean the same as the files alone.

use alloy::record::{self, Record, Work};
use alloy::{build, ir, learn};
use std::collections::HashMap;
use std::process::ExitCode;
use std::time::Instant;

/// How long each step of a finished build took, by object, in seconds.
fn times(dir: &str) -> HashMap<String, f64> {
    let text = std::fs::read_to_string(format!("{dir}/.ninja_log")).unwrap_or_default();
    text.lines().filter_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        Some((f.get(3)?.to_string(), (f[1].parse::<f64>().ok()? - f[0].parse::<f64>().ok()?) / 1000.0))
    }).collect()
}

/// Options with a value, then the rest.
struct Options<'a>(HashMap<&'a str, &'a str>, Vec<String>);

impl<'a> Options<'a> {
    fn read(all: &'a [String], known: &[&str]) -> Result<Options<'a>, String> {
        let (mut found, mut rest, mut words) = (HashMap::new(), Vec::new(), all.iter());
        while let Some(w) = words.next() {
            match w.strip_prefix("--") {
                Some(name) if known.contains(&name) => drop(found.insert(name, words.next().ok_or(format!("{w} needs a value"))?.as_str())),
                Some(_) => return Err(format!("there is no option {w}")),
                None => rest.push(w.clone()),
            }
        }
        Ok(Options(found, rest))
    }

    fn get(&self, name: &str) -> Result<&'a str, String> {
        self.0.get(name).copied().ok_or(format!("--{name} is missing"))
    }

    fn number(&self, name: &str, or: f64) -> Result<f64, String> {
        self.0.get(name).map_or(Ok(or), |v| v.parse().map_err(|_| format!("--{name} needs a number")))
    }
}

fn processors() -> f64 {
    std::thread::available_parallelism().map_or(4.0, |n| n.get() as f64)
}

/// How many compilers can run at once. One with a large group can need over 1 GB.
fn compilers() -> f64 {
    let free = std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.trim().split(' ').next()?.parse::<f64>().ok()));
    processors().min((free.unwrap_or(8e6) / 1.25e6).floor()).max(1.0)
}

fn real() -> String {
    std::env::var("ALLOY_CXX").ok().filter(|c| !c.is_empty()).unwrap_or_else(|| "clang++".into())
}

fn learn(all: &[String]) -> Result<(), String> {
    let o = Options::read(all, &["work", "record", "package", "jobs", "most", "limit", "for"])?;
    let start = Instant::now();
    let say = |t: String| eprintln!("[{:5.1} s] {t}", start.elapsed().as_secs_f64());
    let work = Work::new(o.get("work")?);
    let (mut files, mut uses, mut dir_of, mut took) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (n, d) in o.1.iter().enumerate() {
        let (mut found, others) = build::compiles(d)?;
        say(format!("{}: {} C++ compiles, {others} that alloy leaves alone", work.hide(d), found.len()));
        found.iter_mut().filter(|f| f.flags[0].ends_with("alloycc++")).for_each(|f| f.flags[0] = real());
        uses.push(build::uses(&std::fs::read_to_string(format!("{d}/build.ninja")).map_err(|e| format!("{d}/build.ninja: {e}"))?));
        let times = times(d);
        took.extend(found.iter().map(|f| times.get(&f.out).copied().unwrap_or(1.0)));
        dir_of.extend(found.iter().map(|_| n));
        files.extend(found);
    }
    let tmp = std::env::temp_dir().join(format!("alloy-learn-{}", std::process::id()));
    std::fs::create_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let jobs = o.number("jobs", compilers())? as usize;
    let settings = learn::Settings { most: o.number("most", 12.0)? as usize, jobs, build_jobs: o.number("for", processors())? as usize, limit: o.get("limit").ok().map(|_| o.number("limit", 0.0)).transpose()?, explain: std::env::var_os("ALLOY_VERBOSE").is_some() };
    let l = learn::learn(&files, &uses, &dir_of, &took, &tmp.to_string_lossy(), &settings, &say);
    let _ = std::fs::remove_dir_all(&tmp);
    let l = l?;
    let grouped: usize = l.groups.iter().map(|g| g.files.len()).sum();
    let result = format!("{grouped} of {} C++ files in {} groups, so {} compiles", files.len(), l.groups.len(), files.len() - grouped + l.groups.len());
    say(format!("{result}; {} tries, {} definitions compared", l.tried, l.definitions));
    l.notes.iter().filter(|n| *n.1 > 0).for_each(|(why, n)| say(format!("  {n}: {why}")));
    if let Ok(path) = o.get("record") {
        let mut r = record::make(&l, &files, &o.1, &real(), &work, jobs)?;
        r.about.insert(0, ("package".into(), o.get("package")?.into()));
        r.about.push(("groups".into(), result));
        r.about.push(("compared".into(), format!("{} definitions, all the same before optimization", l.definitions)));
        std::fs::write(path, r.render()).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}

/// Checks the record of a package that was just configured, and gets its groups ready.
fn plan(all: &[String]) -> Result<(), String> {
    let o = Options::read(all, &["work", "record", "to", "jobs"])?;
    let (path, to) = (o.get("record")?, o.get("to")?);
    let work = Work::new(o.get("work")?);
    let text = std::fs::read_to_string(path).map_err(|_| format!("there is no record {path}"))?;
    let r = Record::parse(&text).map_err(|e| format!("{path}: {e}"))?;
    let changed = r.stale(&real(), &work, o.number("jobs", processors())? as usize);
    if !changed.is_empty() {
        let more = if changed.len() > 3 { format!(", and {} more", changed.len() - 3) } else { String::new() };
        return Err(format!("the record is stale: {}{more}", changed[..changed.len().min(3)].join("; ")));
    }
    let (files, groups) = record::prepare(&r, &work, to)?;
    println!("{files} files in {groups} groups");
    Ok(())
}

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let result = match all.split_first() {
        Some((c, rest)) if c == "learn" => learn(rest),
        Some((c, rest)) if c == "plan" => plan(rest),
        Some((c, [file, name])) if c == "show" => std::fs::read(file).map(|t| ir::show(&t, name).iter().for_each(|t| println!("{t}"))).map_err(|e| e.to_string()),
        _ => Err("usage: alloy learn --work DIR [--record FILE --package NAME] [--jobs N] [--for JOBS] [--most N] [--limit SECONDS] BUILD_DIR...\n       alloy plan --work DIR --record FILE --to DIR [--jobs N]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("alloy: {e}");
            ExitCode::FAILURE
        }
    }
}
