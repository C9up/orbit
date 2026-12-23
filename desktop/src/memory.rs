//! What the process takes, for the benchmark.

pub fn rss_mb() -> Option<u64> {
    use sysinfo::{Pid, ProcessesToUpdate, System};
    let me = Pid::from_u32(std::process::id());
    let mut system = System::new().ok()?;
    system.refresh_processes(ProcessesToUpdate::Some(&[me]), true);
    Some(system.process(me)?.memory() / 1_000_000)
}

/// Linux: shared pages divided among the processes that share them.
pub fn pss_mb() -> Option<u64> {
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
    let line = rollup.lines().find(|line| line.starts_with("Pss:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024 / 1_000_000)
}
