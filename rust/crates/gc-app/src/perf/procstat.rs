//! This process's CPU time, memory and read totals, from the operating
//! system (no extra crates on Linux; `windows-sys` on Windows).
//!
//! - Linux: `/proc/self/stat` (user + system time in clock ticks, taken as
//!   100 per second, the fixed `USER_HZ` of Linux on x86 and Arm),
//!   `/proc/self/status` (`VmRSS`, `VmHWM`) and `/proc/self/io` (`rchar`).
//! - Windows: `GetProcessTimes`, `GetProcessMemoryInfo` (working set and
//!   peak working set, what Task Manager and `measure-electron.ps1` show)
//!   and `GetProcessIoCounters` (`ReadTransferCount`).
//! - Elsewhere: nothing (`None`).

/// One reading.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sample {
    /// User plus system CPU time since the process started.
    pub cpu_secs: f64,
    /// Resident set (working set) now.
    pub rss_bytes: u64,
    /// Highest resident set so far.
    pub peak_rss_bytes: u64,
    /// Bytes read by any read call (files, pipes, sockets), if known.
    pub read_bytes: Option<u64>,
}

#[cfg(target_os = "linux")]
pub fn sample() -> Option<Sample> {
    const TICKS_PER_SEC: f64 = 100.0;
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // Fields after the command name, which may itself hold spaces.
    let rest = &stat[stat.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    // f[0] is field 3 (state); utime is field 14, stime field 15.
    let utime: f64 = f.get(11)?.parse().ok()?;
    let stime: f64 = f.get(12)?.parse().ok()?;
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb = |key: &str| -> Option<u64> {
        let line = status.lines().find(|l| l.starts_with(key))?;
        line[key.len()..]
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
            .map(|k| k * 1024)
    };
    let rss = kb("VmRSS:")?;
    let peak = kb("VmHWM:").unwrap_or(rss);
    let read_bytes = std::fs::read_to_string("/proc/self/io").ok().and_then(|s| {
        s.lines()
            .find_map(|l| l.strip_prefix("rchar:"))
            .and_then(|v| v.trim().parse().ok())
    });
    Some(Sample {
        cpu_secs: (utime + stime) / TICKS_PER_SEC,
        rss_bytes: rss,
        peak_rss_bytes: peak,
        read_bytes,
    })
}

#[cfg(windows)]
pub fn sample() -> Option<Sample> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS,
    };
    let ft = |f: &FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let mut mem = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let cb = mem.cb;
    let mut io = IO_COUNTERS::default();
    // SAFETY: plain Win32 calls on the current-process pseudo handle (never
    // closed) with out-parameters that live on this stack frame and are
    // fully sized (`mem.cb` is the struct's size).
    let (times_ok, mem_ok, io_ok) = unsafe {
        let me = GetCurrentProcess();
        (
            GetProcessTimes(me, &mut created, &mut exited, &mut kernel, &mut user) != 0,
            GetProcessMemoryInfo(me, &mut mem, cb) != 0,
            GetProcessIoCounters(me, &mut io) != 0,
        )
    };
    if !times_ok || !mem_ok {
        return None;
    }
    Some(Sample {
        // FILETIME counts 100 ns units.
        cpu_secs: (ft(&kernel) + ft(&user)) as f64 / 1e7,
        rss_bytes: mem.WorkingSetSize as u64,
        peak_rss_bytes: mem.PeakWorkingSetSize as u64,
        read_bytes: io_ok.then_some(io.ReadTransferCount),
    })
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn sample() -> Option<Sample> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn sample_reads_this_process() {
        let a = super::sample().expect("supported OS");
        // Burn a little CPU so the clock moves at least one tick.
        let t = std::time::Instant::now();
        let mut x = 0u64;
        while t.elapsed() < std::time::Duration::from_millis(60) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(1));
        }
        let b = super::sample().expect("supported OS");
        assert!(b.cpu_secs >= a.cpu_secs);
        assert!(b.cpu_secs > 0.0);
        assert!(b.rss_bytes > 0);
        assert!(b.peak_rss_bytes >= b.rss_bytes);
    }
}
