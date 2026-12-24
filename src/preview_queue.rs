//! The order in which an open switcher takes fresh window previews.
//!
//! A capture costs the compositor time on the graphics card and the daemon loop a few milliseconds, so
//! they run one after another, and the daemon asks for the next only while nothing on screen moves.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// How long one capture may keep the others waiting. The compositor answers one it cannot do right now
/// only when the window draws again.
const PATIENCE: Duration = Duration::from_millis(300);

#[derive(Debug, Default)]
pub struct PreviewQueue {
    waiting: VecDeque<u32>,
    current: Option<(u32, Instant)>,
}

impl PreviewQueue {
    /// Starts over with these windows, first one first.
    pub fn fill(&mut self, ids: impl IntoIterator<Item = u32>) {
        self.waiting = ids.into_iter().collect();
        self.current = None;
    }

    pub fn clear(&mut self) {
        self.fill([]);
    }

    /// The window to capture now; `None` while an earlier one is still being worked on.
    pub fn next(&mut self, now: Instant) -> Option<u32> {
        if self.current.is_some_and(|(_, since)| now < since + PATIENCE) {
            return None;
        }
        self.current = self.waiting.pop_front().map(|id| (id, now));
        self.current.map(|(id, _)| id)
    }

    /// The window's preview arrived, or it will not get one.
    pub fn finished(&mut self, id: u32) {
        self.current = self.current.filter(|(current, _)| *current != id);
    }

    /// When to stop waiting for the current capture and go on with the next.
    pub fn deadline(&self) -> Option<Instant> {
        self.current
            .filter(|_| !self.waiting.is_empty())
            .map(|(_, since)| since + PATIENCE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_window_at_a_time_in_the_given_order() {
        let now = Instant::now();
        let mut queue = PreviewQueue::default();
        queue.fill([3, 1, 2]);
        assert_eq!(queue.next(now), Some(3));
        assert_eq!(queue.next(now), None);
        queue.finished(7);
        assert_eq!(queue.next(now), None, "another window's result does not end the wait");
        queue.finished(3);
        assert_eq!(queue.next(now), Some(1));
        queue.finished(1);
        assert_eq!(queue.next(now), Some(2));
        queue.finished(2);
        assert_eq!(queue.next(now), None);
    }

    #[test]
    fn a_capture_that_never_answers_holds_up_the_next_one_only_for_a_while() {
        let now = Instant::now();
        let mut queue = PreviewQueue::default();
        queue.fill([3, 1]);
        assert_eq!(queue.deadline(), None);
        queue.next(now);
        let deadline = queue.deadline().unwrap();
        assert!(deadline > now);
        assert_eq!(queue.next(deadline - Duration::from_millis(1)), None);
        assert_eq!(queue.next(deadline), Some(1));
        assert_eq!(queue.deadline(), None, "nothing is left to go on with");
    }

    #[test]
    fn clearing_forgets_the_waiting_and_the_current_window() {
        let now = Instant::now();
        let mut queue = PreviewQueue::default();
        queue.fill([3, 1]);
        queue.next(now);
        queue.clear();
        assert_eq!((queue.next(now), queue.deadline()), (None, None));
    }
}
