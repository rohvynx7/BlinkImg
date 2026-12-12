//! Backs the `--timing <report>` switch used to produce the benchmark numbers.

use std::fmt::Write;
use std::path::PathBuf;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

/// Milliseconds since Windows created this process, so loader time counts too.
fn since_start() -> f64 {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    unsafe {
        let _ = GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        );
        let now = GetSystemTimePreciseAsFileTime();
        ticks(now).saturating_sub(ticks(created)) as f64 / 10_000.0
    }
}

fn peak_memory_mb() -> f64 {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let _ = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    counters.PeakWorkingSetSize as f64 / (1024.0 * 1024.0)
}

pub struct Timing {
    report: PathBuf,
    text: String,
    seen: Vec<&'static str>,
}

impl Timing {
    pub fn new(report: PathBuf) -> Self {
        Self {
            report,
            text: String::new(),
            seen: Vec::new(),
        }
    }

    pub fn mark(&mut self, event: &'static str) {
        if !self.seen.contains(&event) {
            self.seen.push(event);
            let _ = writeln!(self.text, "{event}: {:.1} ms", since_start());
        }
    }

    pub fn finish(mut self) {
        let _ = writeln!(self.text, "peak memory: {:.0} MB", peak_memory_mb());
        let _ = std::fs::write(&self.report, self.text);
    }
}
