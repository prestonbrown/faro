//! Scheduling position of the threads that draw a frame.
//!
//! Frames are short bursts of work. On a busy machine a thread that waits for its turn behind a
//! compile job misses the frame, so drawing threads ask the kernel for a better place in line. Every
//! request is best effort: without the permission for it (see `RLIMIT_NICE`) it is skipped.

/// Nice value drawing threads ask for: a frame is a few milliseconds of work, and on a machine busy with
/// compile jobs a thread waiting its turn is what misses the frame.
const DRAWING_NICE: i32 = -10;

/// What puts a process with this nice value and scheduling policy behind ordinary programs, in
/// words for the log; `None` when nothing does.
fn lowered(nice: i32, policy: i32) -> Option<String> {
    let policy = match policy {
        libc::SCHED_BATCH => Some("batch"),
        libc::SCHED_IDLE => Some("idle"),
        _ => None,
    };
    match (nice > 0, policy) {
        (false, None) => None,
        (true, None) => Some(format!("nice {nice}")),
        (false, Some(policy)) => Some(format!("{policy} scheduling")),
        (true, Some(policy)) => Some(format!("nice {nice}, {policy} scheduling")),
    }
}

/// Logs one line when this process runs at a lowered priority, which it inherits from whatever
/// started it and may not be able to undo.
pub fn warn_if_lowered() {
    // SAFETY: both calls only read this process's scheduling settings.
    let (nice, policy) = unsafe { (libc::getpriority(libc::PRIO_PROCESS, 0), libc::sched_getscheduler(0)) };
    if let Some(how) = lowered(nice, policy) {
        tracing::warn!("Running at a lowered priority ({how}): the switcher will be slow on a busy machine");
    }
}

/// Sets one thread's nice value; `false` when that is not allowed. Thread 0 is the calling one.
fn set_nice(thread: libc::id_t, nice: i32) -> bool {
    // SAFETY: a plain system call; Linux applies it to the one thread.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, thread, nice) == 0 }
}

fn current_nice() -> i32 {
    // SAFETY: only reads the calling thread's nice value.
    unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) }
}

/// Moves the calling thread ahead of ordinary programs for as long as it lives.
pub fn favor_drawing_thread() -> bool {
    current_nice() <= DRAWING_NICE || set_nice(0, DRAWING_NICE)
}

/// A thread moved ahead of ordinary programs until this is dropped.
#[derive(Debug)]
pub struct Favored {
    thread: libc::id_t,
    before: i32,
}

impl Favored {
    /// Moves the calling thread ahead; `None` when that is not allowed.
    pub fn current_thread() -> Option<Self> {
        let before = current_nice();
        // SAFETY: only reads the calling thread's ID.
        let thread = unsafe { libc::gettid() } as libc::id_t;
        favor_drawing_thread().then_some(Self { thread, before })
    }
}

impl Drop for Favored {
    fn drop(&mut self) {
        set_nice(self.thread, self.before);
    }
}

/// Puts the calling thread back among ordinary programs if it was started ahead of them. New threads and
/// programs inherit the place of whatever starts them. Safe to call between fork and exec.
pub fn drop_favor() {
    if current_nice() < 0 {
        set_nice(0, 0);
        // The disk priority that goes with the nice value: "none", of the calling thread.
        const WHO_PROCESS: libc::c_int = 1;
        // SAFETY: a plain system call on the calling thread.
        unsafe { libc::syscall(libc::SYS_ioprio_set, WHO_PROCESS, 0, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_favored_thread_goes_back_to_where_it_was() {
        std::thread::spawn(|| {
            assert!(set_nice(0, 4));
            // Without the permission nothing changes; either way the thread ends up where it began.
            let favored = Favored::current_thread();
            assert_eq!(current_nice(), if favored.is_some() { DRAWING_NICE } else { 4 });
            drop(favored);
            assert_eq!(current_nice(), 4);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn dropping_favor_leaves_an_ordinary_or_lowered_thread_alone() {
        std::thread::spawn(|| {
            set_nice(0, 3);
            drop_favor();
            assert_eq!(current_nice(), 3);
            if set_nice(0, -2) {
                drop_favor();
                assert_eq!(current_nice(), 0);
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_lowered_priority_or_policy_is_named() {
        assert_eq!(lowered(0, libc::SCHED_OTHER), None);
        assert_eq!(lowered(-3, libc::SCHED_OTHER), None);
        assert_eq!(lowered(1, libc::SCHED_OTHER).as_deref(), Some("nice 1"));
        assert_eq!(lowered(0, libc::SCHED_BATCH).as_deref(), Some("batch scheduling"));
        assert_eq!(lowered(0, libc::SCHED_IDLE).as_deref(), Some("idle scheduling"));
        assert_eq!(
            lowered(15, libc::SCHED_BATCH).as_deref(),
            Some("nice 15, batch scheduling")
        );
    }
}
