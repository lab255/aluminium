//! What a screen reader asks of a cell grid while a writer holds the grid's
//! lock (§6.8), the same rule for the native tests of all three backends,
//! which include this file.
//!
//! That no answer waits for the writer is proved by order: the writer lets
//! go only once the answers are there. That they are quick is a matter of
//! time: the median of a query's rounds by the clock, and its worst round in
//! this thread's CPU time, as a busy machine can stop the thread for longer
//! than any limit (67 ms once on a runner, among 2 ms answers).

use aluminium_core::prelude::*;
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long a [`LockHolder`] holds the lock for a reader that never answers.
/// Only a failing test waits this long.
const GIVES_UP: Duration = Duration::from_secs(30);

/// A writer on another thread that holds a grid's lock until it is told to
/// let go.
pub struct LockHolder {
    let_go: mpsc::Sender<()>,
    thread: std::thread::JoinHandle<bool>,
}

impl LockHolder {
    /// Returns once the writer has the lock. It puts "late" at `row` and
    /// `column` as it lets go.
    pub fn hold(sender: CellGridSender, row: u16, column: u16) -> LockHolder {
        let (locked, wait) = mpsc::channel();
        let (let_go, told) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut in_time = false;
            sender.update(|f| {
                locked.send(()).unwrap();
                in_time = told.recv_timeout(GIVES_UP).is_ok();
                f.put(row, column, "late", CellStyle::new());
            });
            in_time
        });
        wait.recv().unwrap();
        LockHolder { let_go, thread }
    }

    /// Tell the writer to let go. Fails if it no longer had the lock: then
    /// `what` waited for it until it gave up.
    pub fn let_go(self, what: &str) {
        let _ = self.let_go.send(());
        assert!(
            self.thread.join().unwrap(),
            "{what} waited for the writer's lock"
        );
    }
}

/// The times of each query's rounds: by the clock, and in CPU time.
#[derive(Default)]
pub struct Answers(BTreeMap<&'static str, (Vec<Duration>, Vec<Duration>)>);

impl Answers {
    /// One round of query `what`: the quickest of `tries`. One that passes
    /// through other processes can wait for any of them to be scheduled; one
    /// that is slow is slow every time.
    pub fn time<T>(&mut self, what: &'static str, tries: u32, mut query: impl FnMut() -> T) -> T {
        let mut ask = || {
            let (start, cpu) = (Instant::now(), thread_cpu());
            let answer = query();
            (answer, start.elapsed(), thread_cpu().saturating_sub(cpu))
        };
        let (mut answer, mut clock, mut cpu) = ask();
        for _ in 1..tries {
            let again = ask();
            answer = again.0;
            clock = clock.min(again.1);
            cpu = cpu.min(again.2);
        }
        let rounds = self.0.entry(what).or_default();
        rounds.0.push(clock);
        rounds.1.push(cpu);
        answer
    }

    /// Each query's median is under 20 ms by the clock, and its worst round
    /// under `worst` of CPU time.
    pub fn check(&self, worst: Duration) {
        let mut slow = Vec::new();
        for (what, (clock, cpu)) in &self.0 {
            let mut sorted = clock.clone();
            sorted.sort();
            let median = sorted[sorted.len() / 2];
            let most = *cpu.iter().max().unwrap();
            let line = format!("{what}: median {median:?} of {clock:?}, CPU {most:?} of {cpu:?}");
            println!("a11y, full history, {line}");
            if median >= Duration::from_millis(20) || most >= worst {
                slow.push(line);
            }
        }
        assert!(
            slow.is_empty(),
            "slow while the writer held the lock: {slow:#?}"
        );
    }
}

/// This thread's CPU time.
#[cfg(target_os = "macos")]
fn thread_cpu() -> Duration {
    extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    const CLOCK_THREAD_CPUTIME_ID: u32 = 16;
    // SAFETY: a libSystem function with no preconditions.
    Duration::from_nanos(unsafe { clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) })
}

/// This thread's CPU time.
#[cfg(target_os = "linux")]
fn thread_cpu() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid clock id and a pointer to a live timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// This thread's CPU time, in steps of the scheduler's tick (about 16 ms).
#[cfg(windows)]
fn thread_cpu() -> Duration {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: this thread's own handle, and four live out-parameters.
    unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut ended,
            &mut kernel,
            &mut user,
        )
    }
    .unwrap();
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}
