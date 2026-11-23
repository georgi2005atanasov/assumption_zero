//! Boundary snapshots. /proc/self/status switch counts describe the main thread,
//! while getrusage(RUSAGE_SELF) includes every thread, including exited threads.
use serde::Serialize;
#[derive(Clone, Serialize)]
pub(crate) struct ThreadSwitches {
    tid: u32,
    voluntary: i64,
    involuntary: i64,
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
    };
    #[cfg(target_os = "linux")]
    {
        let result = (|| -> std::io::Result<()> {
            let status = std::fs::read_to_string("/proc/self/status")?;
            s.os_threads = Some(field(&status, "Threads:")?);
            s.main_thread_voluntary = Some(field(&status, "voluntary_ctxt_switches:")?);
            s.main_thread_involuntary = Some(field(&status, "nonvoluntary_ctxt_switches:")?);
            for entry in std::fs::read_dir("/proc/self/task")? {
                let entry = entry?;
                if let Ok(text) = std::fs::read_to_string(entry.path().join("status")) {
                    s.threads.push(ThreadSwitches {
                        tid: entry
                            .file_name()
                            .to_string_lossy()
                            .parse()
                            .map_err(std::io::Error::other)?,
                        voluntary: field(&text, "voluntary_ctxt_switches:")?,
                        involuntary: field(&text, "nonvoluntary_ctxt_switches:")?,
                    });
                }
            }
            s.threads.sort_by_key(|t| t.tid);
            let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
            if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let usage = unsafe { usage.assume_init() };
            s.voluntary = Some(usage.ru_nvcsw);
            s.involuntary = Some(usage.ru_nivcsw);
            s.source = "getrusage(RUSAGE_SELF); /proc/self/status; /proc/self/task/*/status".into();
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
