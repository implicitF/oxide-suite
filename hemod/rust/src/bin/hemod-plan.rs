//! Builds precompiled headers for groups of similar C++ compiles.

use hemod::planner::plan::{plan, Args};
use hemod::planner::system::Host;
use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "Usage: hemod-plan [OPTIONS] --dir <DIR> --headers <DIR> --work <DIR>";

const HELP: &str = "
Options:
      --dir <DIR>            Where the PCHs and the index go
      --headers <DIR>        Where the umbrella headers go
      --work <DIR>           The package's work directory. Headers in it never go in a PCH
      --build-dir <DIR>      Ninja build directory. Can be given more than once
  -j, --jobs <JOBS>          How many programs to run at once [default: 1]
      --pchs <N>             How many PCHs to build at most, if memory allows. As many as jobs, if 0
                             [default: 0]
      --record <FILE>        Plan nothing unless everything is as in this record
      --write-record <FILE>  Write a record of this plan. Needs --deps and --built
      --no-record            Don't check anything. Only for hemod's own tests
      --deps <FILE>          What the compiles read: 'build-dir DIR' and the output of 'ninja -t
                             deps' there, for each directory
      --built <DIR>          Where the work directory of that finished build is now
  -h, --help                 Print help
";

/// `None` if it only asks for help.
fn parse(given: impl Iterator<Item = String>) -> Result<Option<Args>, String> {
    let mut a = Args { jobs: 1, ..Args::default() };
    let mut seen: Vec<String> = Vec::new();
    let mut given = given.peekable();
    while let Some(arg) = given.next() {
        let (name, mut value) = match arg.split_once('=') {
            Some((name, value)) if arg.starts_with("--") => (name.to_string(), Some(value.to_string())),
            _ if arg.starts_with("-j") && arg.len() > 2 => ("--jobs".into(), Some(arg[2..].to_string())),
            _ if arg == "-j" => ("--jobs".into(), None),
            _ => (arg.clone(), None),
        };
        let shown = match name.as_str() {
            "-h" | "--help" if value.is_none() => return Ok(None),
            "--no-record" if value.is_none() => {
                a.no_record = true;
                continue;
            }
            "--dir" | "--headers" | "--work" | "--build-dir" | "--built" => format!("{name} <DIR>"),
            "--record" | "--write-record" | "--deps" => format!("{name} <FILE>"),
            "--jobs" => format!("{name} <JOBS>"),
            "--pchs" => format!("{name} <N>"),
            _ => return Err(format!("unexpected argument '{arg}' found")),
        };
        if value.is_none() {
            value = given.next_if(|v| v == "-" || !v.starts_with('-'));
        }
        let value = value.ok_or_else(|| format!("a value is required for '{shown}' but none was supplied"))?;
        if name != "--build-dir" && seen.contains(&name) {
            return Err(format!("the argument '{shown}' cannot be used multiple times"));
        }
        let number = || value.parse::<usize>().map_err(|_| format!("invalid value '{value}' for '{shown}': expected a number"));
        let file = || Some(value.clone()).filter(|v| !v.is_empty());
        match name.as_str() {
            "--dir" => a.dir = value,
            "--headers" => a.headers = value,
            "--work" => a.work = value,
            "--build-dir" => a.build_dirs.push(value),
            "--jobs" => a.jobs = number()?,
            "--pchs" => a.pchs = number()?,
            "--record" => a.record = file(),
            "--write-record" => a.write_record = file(),
            "--deps" => a.deps = file(),
            _ => a.built = file(),
        }
        seen.push(name);
    }
    let missing: String = ["--dir", "--headers", "--work"].iter().filter(|n| !seen.iter().any(|s| s == *n)).map(|n| format!("\n  {n} <DIR>")).collect();
    if !missing.is_empty() {
        return Err(format!("the following required arguments were not provided:{missing}"));
    }
    Ok(Some(a))
}

fn main() -> ExitCode {
    let args = match parse(std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned())) {
        Ok(args) => args,
        Err(why) => {
            eprintln!("error: {why}\n\n{USAGE}\n\nFor more information, try '--help'.");
            return ExitCode::from(2);
        }
    };
    let answer = match args {
        None => Ok(format!("Builds precompiled headers for groups of similar C++ compiles\n\n{USAGE}\n{HELP}")),
        Some(a) => {
            let start = Instant::now();
            plan(&a, &Host::default()).map(|r| r.show(start.elapsed().as_millis())).map_err(|e| e.to_string())
        }
    };
    let done = answer.and_then(|text| std::io::stdout().write_all(text.as_bytes()).map_err(|e| format!("stdout: {}", hemod::sys::describe(&e))));
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("hemod-plan: {why}");
            ExitCode::FAILURE
        }
    }
}
