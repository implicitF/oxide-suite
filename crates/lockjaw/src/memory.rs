//! How much memory is left, for the computer and for the control groups this process is in.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

/// A place that limits memory: the whole computer, or a control group with a limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub total: u64,
    pub free: u64,
}

pub struct Memory {
    groups: Vec<PathBuf>,
    pressure: PathBuf,
    last: Option<(Instant, u64)>,
}

/// The number after `name` in text such as /proc/meminfo or memory.stat.
fn field(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|l| l.strip_prefix(name)?.trim_start_matches(':').split_whitespace().next()?.parse().ok())
}

pub fn computer(meminfo: &str) -> Option<Room> {
    Some(Room { total: field(meminfo, "MemTotal")? * 1024, free: field(meminfo, "MemAvailable")? * 1024 })
}

/// Files in the page cache count as used, but the kernel drops them when it needs room.
/// Files in a tmpfs count as `file` too, and can't be dropped.
pub fn group(max: &str, current: &str, stat: &str) -> Option<Room> {
    let total: u64 = max.trim().parse().ok()?; // "max" means no limit
    let cache = (field(stat, "inactive_file ")? + field(stat, "active_file ")?).saturating_sub(field(stat, "file_dirty ").unwrap_or(0));
    Some(Room { total, free: total.saturating_sub(current.trim().parse::<u64>().ok()?.saturating_sub(cache)) })
}

/// Microseconds in which some process had to wait for memory, since the start.
fn waited(pressure: &str) -> Option<u64> {
    pressure.lines().find(|l| l.starts_with("some "))?.rsplit("total=").next()?.trim().parse().ok()
}

impl Memory {
    pub fn new() -> Memory {
        let own = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        let own = own.lines().find_map(|l| l.strip_prefix("0::/")).unwrap_or("").to_string();
        let mut groups = Vec::new();
        let mut at = PathBuf::from("/sys/fs/cgroup").join(own);
        while at.as_os_str().len() > "/sys/fs/cgroup".len() {
            groups.push(at.clone());
            at.pop();
        }
        groups.retain(|g| fs::read_to_string(g.join("memory.max")).is_ok());
        let limited = groups.iter().find(|g| fs::read_to_string(g.join("memory.max")).is_ok_and(|m| m.trim() != "max"));
        let pressure = limited.map(|g| g.join("memory.pressure")).unwrap_or_else(|| "/proc/pressure/memory".into());
        Memory { groups, pressure, last: None }
    }

    /// The tightest of all limits.
    pub fn room(&self) -> Option<Room> {
        let read = |g: &PathBuf, name: &str| fs::read_to_string(g.join(name)).ok();
        let groups = self.groups.iter().filter_map(|g| group(&read(g, "memory.max")?, &read(g, "memory.current")?, &read(g, "memory.stat")?));
        let all = fs::read_to_string("/proc/meminfo").ok().and_then(|t| computer(&t));
        groups.chain(all).min_by_key(|r| r.free)
    }

    /// The share of the time since the last call in which something waited for memory.
    pub fn pressure(&mut self) -> f64 {
        let Some(now) = fs::read_to_string(&self.pressure).ok().and_then(|t| waited(&t)) else { return 0.0 };
        let time = Instant::now();
        let share = match self.last {
            Some((then, before)) => now.saturating_sub(before) as f64 / (time - then).as_micros().max(1) as f64,
            None => 0.0,
        };
        self.last = Some((time, now));
        share
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_computer() {
        let text = "MemTotal:       1000 kB\nMemFree:         10 kB\nMemAvailable:    400 kB\n";
        assert_eq!(computer(text), Some(Room { total: 1000 << 10, free: 400 << 10 }));
        assert_eq!(computer("MemTotal: 5 kB\n"), None);
    }

    #[test]
    fn cache_is_free_but_a_tmpfs_is_not() {
        let stat = "anon 500\nfile 400\nfile_dirty 20\ninactive_file 100\nactive_file 50\nshmem 250\n";
        assert_eq!(group("1000\n", "900\n", stat), Some(Room { total: 1000, free: 230 }));
        assert_eq!(group("max\n", "900\n", stat), None);
    }

    #[test]
    fn reads_the_pressure() {
        assert_eq!(waited("some avg10=0.00 avg60=0.00 avg300=0.00 total=4010673\nfull avg10=0.00 total=7\n"), Some(4010673));
        assert_eq!(waited(""), None);
    }
}
