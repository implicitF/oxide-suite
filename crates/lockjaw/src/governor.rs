//! Decides how many more jobs may start.
//!
//! A compiler that just started uses little memory and will use much more. So waiting until
//! memory is short is too late: those that already run would still grow. This looks ahead:
//! from what finished jobs used, it estimates what the running ones will still need, and
//! only lets new ones start if that fits, too.

use crate::memory::Room;
use std::collections::VecDeque;

const MIB: u64 = 1 << 20;
/// For a job of which nothing is known.
pub const UNKNOWN: u64 = 512 * MIB;
/// How many finished jobs count. Later parts of a build can need more or less.
pub const RECENT: usize = 64;

pub struct Seen<'a> {
    /// Slots in the pool that wait to be taken, slots kept back, and all there are.
    pub free: usize,
    pub held: usize,
    pub size: usize,
    /// Memory and threads of each running job of every build.
    pub jobs: &'a [(u64, u32)],
    /// The most that each finished job used.
    pub peaks: &'a [u64],
    pub room: Room,
    pub pressure: f64,
    pub now_ms: u64,
}

#[derive(Debug, PartialEq, Clone, Copy, Default)]
pub struct Orders {
    pub hold: usize,
    pub release: usize,
    /// Slots that were taken by a process that ended without giving them back.
    pub replace: usize,
}

#[derive(Default)]
pub struct Governor {
    /// What this package needed for a job the last time.
    pub before: Option<u64>,
    gaps: VecDeque<usize>,
    waiting: bool,
    missing: Option<(u64, usize)>,
}

/// Kept free for everything else on the computer.
pub fn reserve(room: Room) -> u64 {
    (room.total / 20).max(512 * MIB).min(room.total / 8)
}

/// What to expect of one job: the average of the larger half.
pub fn need(before: Option<u64>, peaks: &[u64], running: &[(u64, u32)]) -> u64 {
    let mut all: Vec<u64> = peaks.iter().copied().chain(running.iter().map(|j| j.0)).collect();
    all.sort_unstable();
    let half = &all[all.len() / 2..];
    let seen = half.iter().sum::<u64>() / half.len().max(1) as u64;
    // A few small jobs at the start, such as those of a configure step, say little.
    let guess = if peaks.len() < 8 { before.unwrap_or(UNKNOWN) } else { 0 };
    seen.max(guess).max(32 * MIB)
}

impl Governor {
    pub fn decide(&mut self, s: &Seen) -> Orders {
        let need = need(self.before, s.peaks, s.jobs);
        let out = s.size.saturating_sub(s.free + s.held);
        // Slots that are taken, but whose job doesn't show yet. A program with several
        // threads can also hold several slots, so only what is new in the last moments counts.
        let gap = out.saturating_sub(s.jobs.len());
        let usual = self.gaps.iter().copied().min().unwrap_or(0);
        self.gaps.push_back(gap);
        if self.gaps.len() > 5 {
            self.gaps.pop_front();
        }
        let growth: u64 = s.jobs.iter().map(|j| need.saturating_sub(j.0)).sum::<u64>() + gap.saturating_sub(usual) as u64 * need;
        let spare = s.room.free.saturating_sub(reserve(s.room)).saturating_sub(growth);
        self.waiting = s.pressure > if self.waiting { 0.05 } else { 0.20 };
        let mut allowed = if self.waiting { 0 } else { (spare / need) as usize };
        if s.jobs.is_empty() && out == 0 {
            allowed = allowed.max(1); // never stop a build for good
        }
        let replace = self.lost(s, out);
        let mut orders = Orders { replace, ..Orders::default() };
        if s.free > allowed {
            orders.hold = s.free - allowed;
        } else {
            orders.release = s.held.min(allowed - s.free);
        }
        orders
    }

    /// Slots that no running job can have: all of them taken together hold at most one for
    /// each thread. It has to stay so for five seconds.
    fn lost(&mut self, s: &Seen, out: usize) -> usize {
        let most: usize = s.jobs.iter().map(|j| j.1.max(1) as usize).sum();
        let missing = out.saturating_sub(most);
        match self.missing {
            _ if missing == 0 => self.missing = None,
            Some((since, least)) => {
                let least = least.min(missing);
                self.missing = Some((since, least));
                if s.now_ms.saturating_sub(since) >= 5000 {
                    self.missing = None;
                    return least;
                }
            }
            None => self.missing = Some((s.now_ms, missing)),
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const GIB: u64 = 1 << 30;

    fn seen<'a>(free: usize, held: usize, jobs: &'a [(u64, u32)], peaks: &'a [u64], free_memory: u64) -> Seen<'a> {
        Seen { free, held, size: 16, jobs, peaks, room: Room { total: 16 * GIB, free: free_memory }, pressure: 0.0, now_ms: 0 }
    }

    #[test]
    fn with_enough_memory_it_does_nothing() {
        assert_eq!(Governor::default().decide(&seen(16, 0, &[], &[], 15 * GIB)), Orders::default());
    }

    #[test]
    fn expects_what_the_larger_half_used() {
        assert_eq!(need(None, &[100 * MIB; 10], &[]), 100 * MIB);
        let mut peaks = [100 * MIB; 10];
        peaks[..5].fill(GIB);
        assert_eq!(need(None, &peaks, &[]), GIB);
        assert_eq!(need(None, &[MIB], &[]), UNKNOWN);
        assert_eq!(need(Some(2 * GIB), &[MIB], &[]), 2 * GIB);
        assert_eq!(need(None, &[MIB], &[(3 * GIB, 1)]), 3 * GIB * 1 / 1);
    }

    #[test]
    fn counts_what_running_jobs_will_still_need() {
        // 8 jobs of 1 GiB each just started. 9 GiB look free, but they are spoken for.
        let (jobs, peaks) = ([(0, 1); 8], [GIB; 40]);
        let o = Governor::default().decide(&seen(8, 0, &jobs, &peaks, 9 * GIB));
        assert_eq!(o, Orders { hold: 8, ..Orders::default() });
        // The same jobs fully grown, with the same memory free: there is room for 8 more.
        let o = Governor::default().decide(&seen(0, 8, &[(GIB, 1); 8], &peaks, 9 * GIB));
        assert_eq!(o, Orders { release: 8, ..Orders::default() });
    }

    #[test]
    fn counts_a_slot_whose_job_does_not_show_yet() {
        let mut g = Governor::default();
        g.decide(&seen(16, 0, &[], &[GIB; 40], 15 * GIB));
        let o = g.decide(&seen(8, 0, &[], &[GIB; 40], 9 * GIB));
        assert_eq!(o.hold, 8);
    }

    #[test]
    fn waits_while_the_kernel_struggles() {
        let mut g = Governor::default();
        let jobs = [(GIB, 1); 4];
        let mut s = seen(12, 0, &jobs, &[GIB; 40], 12 * GIB);
        s.pressure = 0.3;
        assert_eq!(g.decide(&s).hold, 12);
        (s.free, s.held, s.pressure) = (0, 12, 0.1); // still too much to go on
        assert_eq!(g.decide(&s), Orders::default());
        s.pressure = 0.01;
        assert!(g.decide(&s).release > 0);
    }

    #[test]
    fn one_job_can_always_run() {
        let o = Governor::default().decide(&seen(0, 16, &[], &[8 * GIB; 40], GIB));
        assert_eq!(o.release, 1);
    }

    #[test]
    fn replaces_lost_slots_after_a_while() {
        let mut g = Governor::default();
        let jobs = [(MIB, 1), (MIB, 3)]; // these can hold 4 of the 7 that are out
        let mut s = seen(9, 0, &jobs, &[MIB; 40], 15 * GIB);
        assert_eq!(g.decide(&s).replace, 0);
        s.now_ms = 4000;
        assert_eq!(g.decide(&s).replace, 0);
        s.now_ms = 5000;
        assert_eq!(g.decide(&s).replace, 3);
        s.free = 12;
        s.now_ms = 11000;
        assert_eq!(g.decide(&s).replace, 0);
    }
}
