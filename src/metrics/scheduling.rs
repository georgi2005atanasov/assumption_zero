//! Boundary snapshots. /proc/self/status switch counts describe the main thread,
//! while getrusage(RUSAGE_SELF) includes every thread, including exited threads.
use serde::Serialize;
#[derive(Clone, Serialize)]
pub(crate) struct ThreadSwitches {
    tid: u32,
    voluntary: i64,
    involuntary: i64,
    name: String,
    user_ticks: i64,
    system_ticks: i64,
    start_time_ticks: i64,
}
#[derive(Clone, Serialize)]
pub(crate) struct Snapshot {
    pub capture_start_ns: i64,
    pub capture_end_ns: i64,
    pub os_threads: Option<i64>,
    pub voluntary: Option<i64>,
    pub involuntary: Option<i64>,
    pub main_thread_voluntary: Option<i64>,
    pub main_thread_involuntary: Option<i64>,
    threads: Vec<ThreadSwitches>,
    source: String,
    pub error: Option<String>,
    clock_ticks_per_second: Option<i64>,
    unreadable_thread_ids: Vec<u32>,
}
#[cfg(target_os = "linux")]
fn stat(text: &str) -> std::io::Result<(String, i64, i64, i64)> {
    let first = text.find('(').ok_or_else(|| std::io::Error::other("stat comm missing"))?;
    let last = text.rfind(')').filter(|&n| n > first).ok_or_else(|| std::io::Error::other("stat comm incomplete"))?;
    let fields: Vec<_> = text[last+1..].split_whitespace().collect();
    let number = |n: usize| fields.get(n).ok_or_else(|| std::io::Error::other("stat truncated"))?
        .parse::<i64>().map_err(std::io::Error::other);
    Ok((text[first+1..last].into(), number(11)?, number(12)?, number(19)?))
}
#[cfg(target_os = "linux")]
fn field(text: &str, key: &str) -> std::io::Result<i64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| std::io::Error::other(format!("Missing /proc field {key}")))
}
pub(crate) fn capture() -> Snapshot {
    let mut s = Snapshot {
        capture_start_ns: super::ticks(),
        capture_end_ns: 0,
        os_threads: None,
        voluntary: None,
        involuntary: None,
        main_thread_voluntary: None,
        main_thread_involuntary: None,
        threads: vec![],
        source: "unavailable".into(),
        error: Some("Context-switch telemetry requires Linux".into()),
        clock_ticks_per_second: None,
        unreadable_thread_ids: vec![],
    };
    #[cfg(target_os = "linux")]
    {
        let result = (|| -> std::io::Result<()> {
            let status = std::fs::read_to_string("/proc/self/status")?;
            s.os_threads = Some(field(&status, "Threads:")?);
            s.main_thread_voluntary = Some(field(&status, "voluntary_ctxt_switches:")?);
            s.main_thread_involuntary = Some(field(&status, "nonvoluntary_ctxt_switches:")?);
            s.clock_ticks_per_second = Some(unsafe { libc::sysconf(libc::_SC_CLK_TCK) });
            for entry in std::fs::read_dir("/proc/self/task")? {
                let entry = entry?;
                let tid = entry.file_name().to_string_lossy().parse().map_err(std::io::Error::other)?;
                if let (Ok(text), Ok(cpu)) = (std::fs::read_to_string(entry.path().join("status")),
                    std::fs::read_to_string(entry.path().join("stat"))) {
                    let (name, user_ticks, system_ticks, start_time_ticks) = stat(&cpu)?;
                    s.threads.push(ThreadSwitches {
                        tid, name, user_ticks, system_ticks, start_time_ticks,
                        voluntary: field(&text, "voluntary_ctxt_switches:")?,
                        involuntary: field(&text, "nonvoluntary_ctxt_switches:")?,
                    });
                } else { s.unreadable_thread_ids.push(tid); }
            }
            s.threads.sort_by_key(|t| t.tid);
            let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
            if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let usage = unsafe { usage.assume_init() };
            s.voluntary = Some(usage.ru_nvcsw);
            s.involuntary = Some(usage.ru_nivcsw);
            s.source = "getrusage(RUSAGE_SELF); /proc/self/status; /proc/self/task/*/{status,stat}".into();
            Ok(())
        })();
        s.error = result.err().map(|e| e.to_string());
    }
    s.capture_end_ns = super::ticks();
    s
}
pub(crate) fn report(start: &Snapshot, end: &Snapshot) -> serde_json::Value {
    let diff = |a: Option<i64>, b: Option<i64>| a.zip(b).map(|(a, b)| a - b);
    serde_json::json!({"start":start,"end":end,"voluntary":diff(end.voluntary,start.voluntary),
        "involuntary":diff(end.involuntary,start.involuntary),
        "main_thread_voluntary":diff(end.main_thread_voluntary,start.main_thread_voluntary),
        "main_thread_involuntary":diff(end.main_thread_involuntary,start.main_thread_involuntary),
        "scope":"process-wide getrusage deltas; /proc status is main-thread-only; per-thread snapshots are non-atomic"})
}
#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn stat_handles_nested_parentheses() {
        let fields = (3..51).map(|n| if n == 3 { "S".into() } else { n.to_string() }).collect::<Vec<_>>().join(" ");
        assert_eq!(super::stat(&format!("321 (worker (pool) 7) {fields}")).unwrap(), ("worker (pool) 7".into(),14,15,22));
    }
    #[test]
    fn process_counters_advance() {
        let a = super::capture();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = super::capture();
        assert!(a.error.is_none());
        assert!(b.error.is_none());
        assert!(b.voluntary.unwrap() >= a.voluntary.unwrap());
        assert!(b.os_threads.unwrap() > 0);
    }
}
