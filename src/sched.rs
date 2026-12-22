//! Scheduling position of the threads that draw a frame.
//!
//! Frames are short bursts of work. On a busy machine a thread that waits for its turn behind a
//! compile job misses the frame, so drawing threads ask the kernel for a better place in line. Every
//! request is best effort: without the permission for it (see `RLIMIT_NICE`) it is skipped.

/// What a drawing thread asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Favor {
    /// Nice value to set on the thread, or `None` to keep it.
    pub nice: Option<i32>,
    /// Time slice in nanoseconds for the default scheduling class, or `None` to keep it.
    pub slice_ns: Option<u64>,
}

#[repr(C)]
#[derive(Default)]
struct SchedAttr {
    size: u32,
    policy: u32,
    flags: u64,
    nice: i32,
    priority: u32,
    runtime: u64,
    deadline: u64,
    period: u64,
}

/// Applies `favor` to the calling thread; returns what was applied.
pub fn favor_current_thread(favor: Favor) -> Favor {
    let mut applied = Favor {
        nice: None,
        slice_ns: None,
    };
    let tid = unsafe { libc::syscall(libc::SYS_gettid) };
    if let Some(nice) = favor.nice
        && unsafe { libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, nice) } == 0
    {
        applied.nice = Some(nice);
    }
    if let Some(slice) = favor.slice_ns {
        let current = unsafe { libc::getpriority(libc::PRIO_PROCESS, tid as libc::id_t) };
        let attr = SchedAttr {
            size: size_of::<SchedAttr>() as u32,
            policy: libc::SCHED_OTHER as u32,
            nice: current,
            runtime: slice,
            ..SchedAttr::default()
        };
        if unsafe { libc::syscall(libc::SYS_sched_setattr, tid, &attr as *const SchedAttr, 0u32) } == 0 {
            applied.slice_ns = Some(slice);
        }
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current_nice() -> i32 {
        let tid = unsafe { libc::syscall(libc::SYS_gettid) };
        unsafe { libc::getpriority(libc::PRIO_PROCESS, tid as libc::id_t) }
    }

    #[test]
    fn nice_applies_to_the_calling_thread_only() {
        let main_before = current_nice();
        let (applied, inside) = std::thread::spawn(|| {
            let applied = favor_current_thread(Favor {
                nice: Some(7),
                slice_ns: None,
            });
            (applied, current_nice())
        })
        .join()
        .unwrap();
        assert_eq!(
            applied,
            Favor {
                nice: Some(7),
                slice_ns: None
            }
        );
        assert_eq!(inside, 7);
        assert_eq!(current_nice(), main_before);
    }

    #[test]
    fn empty_request_changes_nothing() {
        std::thread::spawn(|| {
            let before = current_nice();
            let applied = favor_current_thread(Favor {
                nice: None,
                slice_ns: None,
            });
            assert_eq!(
                applied,
                Favor {
                    nice: None,
                    slice_ns: None
                }
            );
            assert_eq!(current_nice(), before);
        })
        .join()
        .unwrap();
    }
}
