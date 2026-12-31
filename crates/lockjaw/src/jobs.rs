//! Which jobs a build runs now, and how much memory each uses.

use std::collections::HashMap;
use std::fs;

#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: i32,
    pub parent: i32,
    pub name: String,
    pub stopped: bool,
    pub threads: u32,
    pub start: u64,
    pub memory: u64,
}

/// One job: what a build tool started, with everything below it.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub pid: i32,
    pub start: u64,
    pub threads: u32,
    pub memory: u64,
    pub stopped: bool,
    pub all: Vec<i32>,
}

/// Programs that take job slots and give them to what they start.
const TOOLS: [&str; 8] = ["make", "gmake", "ninja", "ninja-build", "ninja-referenc", "ninja-reference", "cargo", "cmake"];

pub fn parse(stat: &str, page: u64) -> Option<Process> {
    // The name is in brackets and can hold anything, brackets too.
    let (pid, rest) = stat.split_once(" (")?;
    let (name, rest) = rest.rsplit_once(") ")?;
    let f: Vec<&str> = rest.split_whitespace().collect();
    Some(Process {
        pid: pid.parse().ok()?,
        name: name.to_string(),
        stopped: *f.first()? == "T",
        parent: f.get(1)?.parse().ok()?,
        threads: f.get(17)?.parse().ok()?,
        start: f.get(19)?.parse().ok()?,
        memory: f.get(21)?.parse::<u64>().ok()? * page,
    })
}

pub fn processes() -> Vec<Process> {
    let Ok(dir) = fs::read_dir("/proc") else { return Vec::new() };
    dir.flatten()
        .filter(|e| e.file_name().as_encoded_bytes()[0].is_ascii_digit())
        .filter_map(|e| parse(&fs::read_to_string(e.path().join("stat")).ok()?, 4096))
        .collect()
}

/// The jobs below the process `root`.
pub fn below(root: i32, all: &[Process]) -> Vec<Job> {
    let mut children: HashMap<i32, Vec<&Process>> = HashMap::new();
    for p in all {
        children.entry(p.parent).or_default().push(p);
    }
    // Everything below a process, itself included, and whether a build tool is among it.
    let family = |top: &Process| {
        let (mut found, mut next, mut tool) = (Vec::new(), vec![top.pid], false);
        let mut names: HashMap<i32, &Process> = HashMap::from([(top.pid, top)]);
        while let Some(pid) = next.pop() {
            let p = names[&pid];
            tool |= TOOLS.contains(&p.name.as_str());
            found.push(p.clone());
            for c in children.get(&pid).into_iter().flatten() {
                names.insert(c.pid, c);
                next.push(c.pid);
            }
        }
        (found, tool)
    };
    let (mut jobs, mut next) = (Vec::new(), vec![(root, false)]);
    while let Some((pid, by_tool)) = next.pop() {
        for c in children.get(&pid).into_iter().flatten() {
            let tool = TOOLS.contains(&c.name.as_str());
            if by_tool && !tool {
                let (family, inner) = family(c);
                if !inner {
                    jobs.push(Job {
                        pid: c.pid,
                        start: c.start,
                        threads: family.iter().map(|p| p.threads).max().unwrap_or(1),
                        memory: family.iter().map(|p| p.memory).sum(),
                        stopped: family.iter().any(|p| p.stopped),
                        all: family.iter().map(|p| p.pid).collect(),
                    });
                    continue;
                }
            }
            next.push((c.pid, by_tool || tool)); // such as a shell that runs make again
        }
    }
    jobs.sort_by_key(|j| (j.start, j.pid));
    jobs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: i32, parent: i32, name: &str, memory: u64) -> Process {
        Process { pid, parent, name: name.into(), stopped: false, threads: 1, start: pid as u64, memory }
    }

    #[test]
    fn reads_a_strange_name() {
        let line = "42 (a) S (b) T 7 42 42 0 -1 4194304 1 2 3 4 5 6 7 8 20 0 3 0 999 12345 11 18446744073709551615";
        let want = Process { pid: 42, parent: 7, name: "a) S (b".into(), stopped: true, threads: 3, start: 999, memory: 11 * 4096 };
        assert_eq!(parse(line, 4096), Some(want));
        assert_eq!(parse("42 (a", 4096), None);
    }

    #[test]
    fn a_job_is_what_a_tool_started() {
        let all = [
            p(1, 0, "init", 1), p(2, 1, "bash", 1), p(3, 2, "ninja", 9),
            p(4, 3, "sh", 1), p(5, 4, "g++", 2), p(6, 5, "cc1plus", 100), p(7, 5, "as", 5),
            p(8, 3, "clang++", 50),
            p(9, 1, "firefox", 5000), // not ours
        ];
        let jobs = below(2, &all);
        assert_eq!(jobs.iter().map(|j| (j.pid, j.memory, j.all.len())).collect::<Vec<_>>(), [(4, 108, 4), (8, 50, 1)]);
    }

    #[test]
    fn a_make_that_runs_make_is_no_job() {
        let all = [p(2, 1, "bash", 1), p(3, 2, "make", 1), p(4, 3, "sh", 1), p(5, 4, "make", 1), p(6, 5, "cc", 7), p(7, 3, "cc", 8)];
        assert_eq!(below(2, &all).iter().map(|j| j.pid).collect::<Vec<_>>(), [6, 7]);
    }

    #[test]
    fn shells_alone_are_no_jobs() {
        assert!(below(2, &[p(2, 1, "bash", 1), p(3, 2, "sed", 1)]).is_empty());
    }
}
