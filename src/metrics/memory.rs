//! Native resident-memory measurements. Failure is never represented as zero.
use std::io;
#[cfg(target_os = "linux")]
fn linux_field(field: &str) -> io::Result<u64> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    status
        .lines()
        .find_map(|l| l.strip_prefix(field))
        .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
        .and_then(|v| v.checked_mul(1024))
        .ok_or_else(|| io::Error::other(format!("Missing or invalid {field}")))
}
pub(crate) fn resident_bytes() -> io::Result<u64> {
    #[cfg(target_os = "linux")]
    {
        linux_field("VmRSS:")
    }
    #[cfg(target_os = "macos")]
    {
        let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::zeroed();
        let size = std::mem::size_of::<libc::proc_taskinfo>();
        let n = unsafe {
            libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDTASKINFO,
                0,
                info.as_mut_ptr().cast(),
                size as i32,
            )
        };
        if n != size as i32 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { info.assume_init() }.pti_resident_size)
    }
    #[cfg(windows)]
    {
        windows::memory().map(|m| m.working_set as u64)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Err(io::Error::other(
            "Resident memory is unsupported on this OS",
        ))
    }
}
pub(crate) fn peak_resident_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        linux_field("VmHWM:").ok()
    }
    #[cfg(windows)]
    {
        windows::memory().ok().map(|m| m.peak_working_set as u64)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}
#[cfg(windows)]
mod windows {
    use std::{ffi::c_void, io};
    #[repr(C)]
    #[derive(Default)]
    pub(super) struct Counters {
        size: u32,
        page_faults: u32,
        pub peak_working_set: usize,
        pub working_set: usize,
        peak_paged: usize,
        paged: usize,
        peak_nonpaged: usize,
        nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut Counters, size: u32)
        -> i32;
    }
    pub(super) fn memory() -> io::Result<Counters> {
        let mut m = Counters {
            size: std::mem::size_of::<Counters>() as u32,
            ..Default::default()
        };
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(m)
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn resident_memory_is_present() {
        assert!(super::resident_bytes().unwrap() > 0);
    }
}
