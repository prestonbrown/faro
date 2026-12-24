//! Threads that help the daemon loop draw a frame.
//!
//! The calling thread always draws too, and a frame is done as soon as nobody is drawing: a helper that
//! has not woken up by then is not waited for. On a machine with every core busy, waking can take longer
//! than the whole frame.

use std::sync::{Arc, Condvar, Mutex, PoisonError};

/// The closure helpers run, with its lifetime erased. `RasterPool::run` keeps it alive while any helper
/// can call it.
#[derive(Clone, Copy)]
struct Work(*const (dyn Fn() + Sync + 'static));

// SAFETY: the closure behind the pointer is `Sync`, and `RasterPool::run` outlives every call to it.
unsafe impl Send for Work {}

#[derive(Default)]
struct State {
    /// The frame being drawn; `None` between frames.
    work: Option<Work>,
    /// Counts frames, so a helper joins each one at most once.
    frame: u64,
    /// Helpers inside the closure.
    running: usize,
    quit: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// A frame started, or the pool is going away.
    start: Condvar,
    /// The last running helper left.
    idle: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn help(&self) {
        let mut seen = 0;
        let mut state = self.lock();
        loop {
            if state.quit {
                return;
            }
            match state.work {
                Some(work) if state.frame != seen => {
                    seen = state.frame;
                    state.running += 1;
                    drop(state);
                    let left = Left(self);
                    // SAFETY: `running` was raised under the lock while the work was offered, and `run`
                    // does not return before it is back to zero.
                    unsafe { (*work.0)() };
                    drop(left);
                    state = self.lock();
                }
                _ => state = self.start.wait(state).unwrap_or_else(PoisonError::into_inner),
            }
        }
    }
}

/// Counts a helper out of the frame, also when the drawing code panics.
struct Left<'a>(&'a Shared);

impl Drop for Left<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.running -= 1;
        if state.running == 0 {
            self.0.idle.notify_one();
        }
    }
}

/// Withdraws the work and waits for the helpers inside it, also when the caller's own share panics.
struct Finish<'a>(&'a Shared);

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.work = None;
        while state.running > 0 {
            state = self.0.idle.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Helper threads. Dropping the pool ends them without waiting.
pub struct RasterPool {
    shared: Arc<Shared>,
}

impl RasterPool {
    /// Starts `helpers` threads, each running `on_start` first. A thread that cannot be started is
    /// reported and left out.
    pub fn new(helpers: usize, on_start: impl Fn(usize) + Send + Clone + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        for index in 0..helpers {
            let (thread_shared, on_start) = (shared.clone(), on_start.clone());
            let spawned = std::thread::Builder::new()
                .name(format!("faro-raster-{index}"))
                .stack_size(512 * 1024)
                .spawn(move || {
                    on_start(index);
                    thread_shared.help();
                });
            if let Err(err) = spawned {
                tracing::warn!("cannot start a raster thread, drawing on fewer: {err}");
                break;
            }
        }
        Self { shared }
    }

    /// Calls `work` on this thread and on every helper that wakes up in time. Returns when all calls have
    /// returned, so `work` has to share out its steps itself and return when none are left.
    pub fn run(&self, work: &(dyn Fn() + Sync)) {
        // SAFETY: only the lifetime changes. `Finish` takes the pointer back and waits for its users
        // before this function returns.
        let erased = Work(unsafe { std::mem::transmute::<*const (dyn Fn() + Sync), *const (dyn Fn() + Sync)>(work) });
        {
            let mut state = self.shared.lock();
            state.work = Some(erased);
            state.frame += 1;
        }
        self.shared.start.notify_all();
        let _finish = Finish(&self.shared);
        work();
    }
}

impl Drop for RasterPool {
    fn drop(&mut self) {
        self.shared.lock().quit = true;
        self.shared.start.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{
            Barrier,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        time::Duration,
    };

    #[test]
    fn every_step_is_done_once_when_run_returns() {
        let pool = RasterPool::new(3, |_| ());
        for _ in 0..200 {
            let next = AtomicUsize::new(0);
            let done: Vec<AtomicUsize> = (0..50).map(|_| AtomicUsize::new(0)).collect();
            pool.run(&|| {
                while let Some(step) = done.get(next.fetch_add(1, Ordering::Relaxed)) {
                    step.fetch_add(1, Ordering::Relaxed);
                }
            });
            assert!(done.iter().all(|step| step.load(Ordering::Relaxed) == 1));
        }
    }

    #[test]
    fn helpers_draw_alongside_the_caller() {
        let pool = RasterPool::new(1, |_| ());
        // Both calls have to be inside the work at once to get past this.
        let both = Barrier::new(2);
        pool.run(&|| {
            both.wait();
        });
    }

    #[test]
    fn a_helper_that_never_wakes_is_not_waited_for() {
        let (release, held) = mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(held));
        let pool = RasterPool::new(1, move |_| {
            let _ = held.lock().unwrap().recv();
        });
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            let calls = AtomicUsize::new(0);
            pool.run(&|| {
                calls.fetch_add(1, Ordering::Relaxed);
            });
            done.send(calls.into_inner()).unwrap();
        });
        assert_eq!(finished.recv_timeout(Duration::from_secs(10)), Ok(1));
        drop(release);
    }
}
