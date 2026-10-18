//! Monotonic elapsed time and process CPU time in nanoseconds.

fn clock(id: libc::clockid_t) -> i64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(unsafe { libc::clock_gettime(id, &mut t) }, 0);
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

pub fn ticks() -> i64 {
    clock(libc::CLOCK_MONOTONIC)
}

pub(super) fn cpu() -> i64 {
    clock(libc::CLOCK_PROCESS_CPUTIME_ID)
}
