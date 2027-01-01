//! alloycc++: a C++ compiler that is Clang, except for files that alloy put into a group.
//! For one file of a group, its leader, it compiles all of them, and for the others an empty
//! file. So the build has the same objects as always, and links them as always.
//!
//! If the group doesn't compile, or isn't what was checked, the leader's object is made from
//! all files one by one instead. That works because the build only compiles the leader when
//! everything is there that any of them needs.

use alloy::build;
use alloy::learn::join;
use alloy::record::{key, list_sum, text_sum, Task, Work};
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Output, Stdio};

fn real() -> OsString {
    std::env::var_os("ALLOY_CXX").filter(|c| !c.is_empty()).unwrap_or_else(|| "clang++".into())
}

/// Becomes Clang.
fn plain(args: &[OsString]) -> ExitCode {
    let e = Command::new(real()).args(args).exec();
    eprintln!("alloycc++: can't run {}: {e}", real().display());
    ExitCode::from(127)
}

/// The same compile for another source, and with other results.
fn command(args: &[String], source: &str, new: &str, out: &str, deps: Option<&str>) -> Command {
    let mut c = Command::new(real());
    let mut words = args.iter();
    while let Some(w) = words.next() {
        match w.as_str() {
            "-o" => {
                words.next();
                c.args(["-o", out]);
            }
            "-MF" => {
                let was = words.next();
                c.arg("-MF").arg(deps.or(was.map(String::as_str)).unwrap_or(""));
            }
            // It would leave out the headers of the system.
            "-MMD" => drop(c.arg("-MD")),
            _ if w == source => drop(c.arg(new)),
            _ => drop(c.arg(w)),
        }
    }
    c.env("CCACHE_DISABLE", "1");
    c
}

fn run(mut c: Command) -> Result<Output, String> {
    c.stdin(Stdio::null()).output().map_err(|e| format!("can't run {}: {e}", real().display()))
}

struct Job<'a> {
    dir: &'a str,
    cwd: &'a str,
    args: &'a [String],
    source: &'a str,
    out: &'a str,
    deps: Option<&'a str>,
    task: Task,
}

impl Job<'_> {
    /// Compiles the group. `Err` says why that can't be used.
    fn group(&self, n: &str) -> Result<(), String> {
        let sources: Vec<(String, String)> = self.task.members.iter().map(|(_, s)| std::fs::read(s).map(|t| (s.clone(), String::from_utf8_lossy(&t).into_owned())).map_err(|e| format!("{s}: {e}"))).collect::<Result<_, _>>()?;
        if self.task.modules {
            for (out, _) in &self.task.members {
                if !std::fs::read(format!("{out}.modmap")).is_ok_and(|o| build::no_modules(&o)) {
                    return Err(format!("{out} may use C++ modules"));
                }
            }
        }
        let text = alloy::learn::text(self.cwd, &sources.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect::<Vec<_>>());
        let work = Work::new(&std::fs::read_to_string(format!("{}/work", self.dir)).map_err(|e| e.to_string())?);
        if text_sum(&work, &text) != self.task.text {
            return Err("its files aren't put together as in the check".into());
        }
        let path = format!("{}/{n}.cpp", self.dir);
        std::fs::write(&path, text).map_err(|e| format!("{path}: {e}"))?;
        let mut compile = command(self.args, self.source, &path, self.out, None);
        compile.args(alloy::learn::as_always(self.cwd, sources.iter().map(|s| s.0.as_str())));
        let made = run(compile)?;
        if !made.status.success() {
            let text = String::from_utf8_lossy(&made.stderr).into_owned();
            return Err(format!("the group doesn't compile: {}", text.lines().find(|l| l.contains("error: ")).unwrap_or("no reason given")));
        }
        self.check(&work, &path)?;
        let _ = std::io::stderr().write_all(&made.stderr);
        Ok(())
    }

    /// Did it read exactly the files that it read when it was checked? A new file somewhere
    /// could hide another one.
    fn check(&self, work: &Work, path: &str) -> Result<(), String> {
        let deps = self.deps.ok_or("the compile lists no files")?;
        let list = oxide_core::words(&std::fs::read(deps).map_err(|e| format!("{deps}: {e}"))?).ok_or("can't read the list of files")?;
        let read: Vec<String> = list.iter().map(|w| join(self.cwd, &String::from_utf8_lossy(w))).filter(|p| p != path && *p != join("/", path)).collect();
        if list_sum(work, &read) != self.task.list {
            return Err("it read other files than when it was checked".into());
        }
        // Those of the system were looked at before the build. Its own can be new.
        let own = std::fs::read_to_string(format!("{}/own", self.dir)).map_err(|e| e.to_string())?;
        let own: std::collections::HashMap<&str, &str> = own.lines().filter_map(|l| l.split_once('\t')).map(|(s, p)| (p, s)).collect();
        for p in read.iter().filter(|p| work.owns(p)) {
            if work.sum(p).as_deref() != own.get(work.hide(p).as_str()).copied() {
                return Err(format!("{} isn't what it was when the group was checked", work.hide(p)));
            }
        }
        Ok(())
    }

    /// Makes the same object from the files one by one.
    fn singly(&self, n: &str) -> Result<ExitCode, String> {
        let (mut objects, mut read) = (Vec::new(), Vec::new());
        for (i, (out, source)) in self.task.members.iter().enumerate() {
            let (object, deps) = (format!("{}/{n}.{i}.o", self.dir), format!("{}/{n}.{i}.d", self.dir));
            // Names that are made from the object's, such as the file for modules.
            let args: Vec<String> = self.args.iter().map(|a| if a.starts_with('@') { a.replace(self.out, out) } else { a.clone() }).collect();
            let made = run(command(&args, self.source, source, &object, Some(&deps)))?;
            let _ = std::io::stderr().write_all(&made.stderr);
            if !made.status.success() {
                return Ok(ExitCode::from(made.status.code().unwrap_or(1) as u8));
            }
            read.extend(oxide_core::words(&std::fs::read(&deps).unwrap_or_default()).unwrap_or_default());
            let _ = std::fs::remove_file(&deps);
            objects.push(object);
        }
        // Only the options that choose the kind of processor matter to the linker here.
        let kind = self.args.iter().filter(|a| a.starts_with("-m") || a.starts_with("--target="));
        let mut link = Command::new(real());
        link.args(kind).args(["-r", "-nostdlib", "-o", self.out]).args(&objects);
        let made = run(link)?;
        let _ = std::io::stderr().write_all(&made.stderr);
        if let Some(deps) = self.deps {
            let escape = |w: &[u8]| String::from_utf8_lossy(w).replace('\\', "\\\\").replace(' ', "\\ ").replace('#', "\\#").replace('$', "$$");
            let list: Vec<String> = read.iter().map(|w| escape(w)).collect();
            std::fs::write(deps, format!("{}: {}\n", escape(self.out.as_bytes()), list.join(" \\\n "))).map_err(|e| format!("{deps}: {e}"))?;
        }
        objects.iter().for_each(|o| drop(std::fs::remove_file(o)));
        Ok(if made.status.success() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
    }
}

fn main() -> ExitCode {
    let given: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(dir) = std::env::var("ALLOY_DIR").ok().filter(|d| !d.is_empty()) else { return plain(&given) };
    let Some(args) = given.iter().map(|a| a.to_str().map(String::from)).collect::<Option<Vec<String>>>() else { return plain(&given) };
    let after = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str);
    let Some(out) = after("-o").filter(|_| args.iter().any(|a| a == "-c")) else { return plain(&given) };
    let Ok(cwd) = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()) else { return plain(&given) };
    let Ok(order) = std::fs::read_to_string(format!("{dir}/out/{}", key(&cwd, out))) else { return plain(&given) };

    let mut whole = vec!["clang++".to_string()];
    whole.extend(args.iter().cloned());
    let task = order.trim().split_once(' ').and_then(|(what, n)| Some((what, n, Task::parse(&std::fs::read_to_string(format!("{dir}/{n}.task")).ok()?)?)));
    let (Some((what, n, task)), Some(c)) = (task, build::read(&cwd, &whole)) else { return plain(&given) };
    // The object belongs to a group, so this must be the compile that was checked. If it
    // isn't, neither is the one that has the code of all.
    if !task.members.iter().any(|(o, s)| o == out && *s == c.source) {
        eprintln!("alloycc++: {out} is now made from {}, which isn't what was checked", c.source);
        return ExitCode::FAILURE;
    }
    if what == "none" {
        let e = command(&args, &c.source, &format!("{dir}/empty.cpp"), out, None).exec();
        eprintln!("alloycc++: can't run {}: {e}", real().display());
        return ExitCode::from(127);
    }
    let job = Job { dir: &dir, cwd: &cwd, args: &args, source: &c.source, out, deps: after("-MF"), task };
    let result = job.group(n).or_else(|why| {
        // One line at once, because several can write.
        let line = format!("{out}: {why}\n");
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(format!("{dir}/singly")).and_then(|mut f| f.write_all(line.as_bytes()));
        job.singly(n).map(|code| if code == ExitCode::SUCCESS { Ok(()) } else { Err(code) }).and_then(|r: Result<(), ExitCode>| r.map_err(|_| "a file of the group doesn't compile".into()))
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("alloycc++: {out}: {why}");
            ExitCode::FAILURE
        }
    }
}
