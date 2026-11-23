//! Host-wide monotonic timestamps and process CPU time, in nanoseconds.
#[cfg(unix)]
fn clock(id: libc::clockid_t) -> i64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(id, &mut t) },
        0,
        "clock_gettime failed"
    );
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

pub fn ticks() -> i64 {
    #[cfg(unix)]
    {
        clock(libc::CLOCK_MONOTONIC)
    }
    #[cfg(windows)]
    {
        windows::ticks()
    }
}

pub(crate) fn cpu() -> i64 {
    #[cfg(unix)]
    {
        clock(libc::CLOCK_PROCESS_CPUTIME_ID)
    }
    #[cfg(windows)]
    {
        windows::cpu()
    }
}

#[cfg(windows)]
mod windows {
    use std::{ffi::c_void, sync::OnceLock};
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    impl FileTime {
        fn value(&self) -> u64 {
            ((self.high as u64) << 32) | self.low as u64
        }
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(value: *mut i64) -> i32;
        fn QueryPerformanceFrequency(value: *mut i64) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    pub(super) fn ticks() -> i64 {
        static FREQUENCY: OnceLock<i64> = OnceLock::new();
        let f = *FREQUENCY.get_or_init(|| {
            let mut f = 0;
            assert_ne!(unsafe { QueryPerformanceFrequency(&mut f) }, 0);
            assert!(f > 0);
            f
        });
        let mut value = 0;
        assert_ne!(unsafe { QueryPerformanceCounter(&mut value) }, 0);
        i64::try_from((value as i128) * 1_000_000_000 / (f as i128)).expect("timestamp overflow")
    }
    pub(super) fn cpu() -> i64 {
        let (mut creation, mut exit, mut kernel, mut user) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
        assert_ne!(
            unsafe {
                GetProcessTimes(
                    GetCurrentProcess(),
                    &mut creation,
                    &mut exit,
                    &mut kernel,
                    &mut user,
                )
            },
            0
        );
        i64::try_from((kernel.value() as u128 + user.value() as u128) * 100)
            .expect("CPU time overflow")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn clocks_are_monotonic() {
        let t = super::ticks();
        let c = super::cpu();
        for i in 0..10000 {
            std::hint::black_box(i * i);
        }
        assert!(super::ticks() >= t);
        assert!(super::cpu() >= c);
    }
}
