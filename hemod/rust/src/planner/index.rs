//! The index, and how much memory the PCHs may take.

use super::system::System;
use super::{join, parent, text_of};
use std::collections::HashSet;

/// How much memory all PCHs of all builds may use together, in percent.
const SHARE: u64 = 25;
/// A PCH of Qt and standard headers is about 35 MB. Used before the real size is known.
const TYPICAL: u64 = 64_000_000;

/// The index: two header lines, then `KEY<TAB>SOURCE<TAB>READS` lines. hemocc++ relies on
/// all of them.
pub fn render(given: &str, real: &str, mut lines: Vec<String>) -> String {
    lines.sort();
    let lines: String = lines.into_iter().map(|l| l + "\n").collect();
    format!("hemod-index-2\nwork\t{given}\t{real}\n{lines}")
}

/// `MemTotal` in bytes, from the text of /proc/meminfo.
fn total_memory(meminfo: &str) -> u64 {
    let line = meminfo.lines().find_map(|l| l.strip_prefix("MemTotal:")).unwrap_or("");
    line.replace("kB", "").trim().parse::<u64>().unwrap_or(0) * 1024
}

/// Bytes in the PCHs of all builds, this one's `own` directory left out.
fn used_by_others(sys: &dyn System, own: &str) -> u64 {
    let all = parent(own);
    let others = sys.list(all).into_iter().filter(|n| n.starts_with("hemod-")).map(|n| join(all, &n)).filter(|d| d != own);
    // Another user's directory can't be read.
    others.flat_map(|d| sys.list(&d).into_iter().map(move |f| join(&d, &f))).filter_map(|f| sys.stat(&f).ok()?).map(|s| s.len).sum()
}

/// How many bytes the PCHs of this build may take.
pub fn allowance(sys: &dyn System, dir: &str) -> u64 {
    let all = total_memory(&text_of(&sys.read("/proc/meminfo").unwrap_or_default())) / 100 * SHARE;
    all.saturating_sub(used_by_others(sys, &sys.resolve(dir)))
}

/// How many PCHs to build at most.
pub fn most_groups(allowed: u64, jobs: usize) -> usize {
    usize::try_from(allowed / TYPICAL).unwrap_or(usize::MAX).min(jobs.clamp(1, 32))
}

/// Removes what a failed or refused PCH left behind. The hook removes the whole directory
/// later, so a file that stays only takes up memory until then.
pub fn sweep(sys: &dyn System, dir: &str, keep: &HashSet<String>) {
    sys.list(dir).iter().filter(|f| f.contains(".pch") && !keep.contains(*f)).for_each(|f| sys.remove(&join(dir, f)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format() {
        assert_eq!(render("/w", "/r", vec!["b\tx\t-".into(), "a\ty\t1".into()]), "hemod-index-2\nwork\t/w\t/r\na\ty\t1\nb\tx\t-\n");
    }

    #[test]
    fn limits() {
        assert_eq!(total_memory("MemFree: 1 kB\nMemTotal:       16000000 kB\n"), 16_384_000_000);
        assert_eq!(total_memory(""), 0);
        assert_eq!((most_groups(0, 8), most_groups(TYPICAL * 3, 8), most_groups(u64::MAX, 8), most_groups(u64::MAX, 100), most_groups(u64::MAX, 0)), (0, 3, 8, 32, 1));
    }
}
