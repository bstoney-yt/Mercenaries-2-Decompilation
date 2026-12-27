//! How much memory the process has, as the system counts it.

/// The process's memory, in bytes. What a system does not say is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessMemory {
    /// In physical memory now (Linux `VmRSS`, Windows working set).
    pub resident: u64,
    /// The most that was.
    pub peak: Option<u64>,
    /// Its own, not files' (Linux `RssAnon`; Windows private commit,
    /// which counts what is paged out too).
    pub private: Option<u64>,
    /// Swapped out (Linux `VmSwap`).
    pub swapped: Option<u64>,
}

/// Reads `/proc/self/status`'s text; `None` without a `VmRSS`.
#[cfg_attr(windows, allow(dead_code))]
fn from_status(text: &str) -> Option<ProcessMemory> {
    let kb = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .map(|kb| kb * 1024)
    };
    Some(ProcessMemory {
        resident: kb("VmRSS")?,
        peak: kb("VmHWM"),
        private: kb("RssAnon"),
        swapped: kb("VmSwap"),
    })
}

/// This process's memory now, or `None` where it can't be asked.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn process_memory() -> Option<ProcessMemory> {
    from_status(&std::fs::read_to_string("/proc/self/status").ok()?)
}

/// This process's memory now, or `None` where it can't be asked.
#[cfg(windows)]
pub fn process_memory() -> Option<ProcessMemory> {
    use windows::Win32::System::Threading::GetCurrentProcess;

    /// `PROCESS_MEMORY_COUNTERS_EX`.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        /// Paged and non-paged pool quotas, each its peak and now.
        quotas: [usize; 4],
        pagefile: usize,
        peak_pagefile: usize,
        private: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(
            process: *mut core::ffi::c_void,
            counters: *mut Counters,
            cb: u32,
        ) -> i32;
    }

    let mut c = Counters {
        cb: size_of::<Counters>() as u32,
        ..Counters::default()
    };
    // SAFETY: the pseudo handle needs no closing; `c` is writable, laid
    // out as the call expects, and its size is given.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess().0, &mut c, c.cb) };
    (ok != 0).then_some(ProcessMemory {
        resident: c.working_set as u64,
        peak: Some(c.peak_working_set as u64),
        private: Some(c.private as u64),
        swapped: None,
    })
}

/// This process's memory now, or `None` where it can't be asked.
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
pub fn process_memory() -> Option<ProcessMemory> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_file_gives_bytes() {
        let text = "Name:\tgame\nVmPeak:\t  900 kB\nVmHWM:\t  300 kB\nVmRSS:\t  200 kB\n\
                    RssAnon:\t  150 kB\nVmSwap:\t    4 kB\nThreads:\t9\n";
        assert_eq!(
            from_status(text),
            Some(ProcessMemory {
                resident: 200 << 10,
                peak: Some(300 << 10),
                private: Some(150 << 10),
                swapped: Some(4 << 10),
            })
        );
        assert_eq!(from_status("Name:\tgame\n"), None);
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn this_process_has_some() {
        let m = process_memory().unwrap();
        assert!(m.resident > 0);
        assert!(m.peak.unwrap() >= m.resident / 2, "{m:?}");
    }
}
