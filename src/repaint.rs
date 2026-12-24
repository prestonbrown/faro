//! When the open switcher paints and when it asks the compositor to say that the next frame is due.
//!
//! At most one such request is out at a time: each answer leads to a paint, so a second one would double
//! the work for as long as something moves.

use std::time::{Duration, Instant};

/// How long to wait before trying again to put a frame on screen, about one 60 Hz refresh.
const RETRY: Duration = Duration::from_millis(16);

/// What became of a paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Painted {
    /// The frame is on its way to the screen.
    Committed,
    /// There is nothing to draw into yet. A paint follows once there is.
    NotReady,
    /// The graphics driver gave no frame to draw into this time.
    Failed,
}

/// The repaint state of one surface.
#[derive(Debug, Default)]
pub struct Repaint {
    /// The surface has shown a frame. Before that the compositor may not answer requests.
    shown: bool,
    /// A request has been made and not been answered.
    asked: bool,
    /// Something other than a running animation needs a new frame.
    wanted: bool,
    retry_at: Option<Instant>,
}

impl Repaint {
    /// Something changed. Returns whether to send a request now.
    pub fn want(&mut self) -> bool {
        self.wanted = true;
        let ask = self.shown && !self.asked;
        self.asked |= ask;
        ask
    }

    /// The compositor answered. Returns whether there is anything to paint.
    pub fn answered(&mut self, moving: bool) -> bool {
        self.asked = false;
        self.wanted || moving
    }

    /// A paint starts. Returns whether its commit should carry a request.
    pub fn starts(&mut self, moving: bool) -> bool {
        self.wanted = false;
        self.retry_at = None;
        let ask = moving && !self.asked;
        self.asked |= ask;
        ask
    }

    /// A paint ended, with something still `moving` or not. Returns whether to send a request now.
    ///
    /// A request made for a frame that was not committed stays with the surface and goes out with the next
    /// commit, so a failed frame is tried again by the clock and not by an answer.
    pub fn ended(&mut self, painted: Painted, moving: bool, now: Instant) -> bool {
        match painted {
            Painted::Committed => {
                self.shown = true;
                moving && !self.asked && self.want()
            }
            Painted::NotReady => false,
            Painted::Failed => {
                self.retry_at = Some(now + RETRY);
                false
            }
        }
    }

    /// When to paint again after a failed frame.
    pub fn retry_at(&self) -> Option<Instant> {
        self.retry_at
    }

    /// Whether no paint is due.
    pub fn is_idle(&self) -> bool {
        !self.asked && !self.wanted && self.retry_at.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A surface that has shown its first frame.
    fn shown() -> Repaint {
        let mut repaint = Repaint::default();
        repaint.starts(false);
        assert!(!repaint.ended(Painted::Committed, false, Instant::now()));
        repaint
    }

    #[test]
    fn a_failed_frame_is_tried_again_shortly_and_recovers() {
        let now = Instant::now();
        let mut repaint = shown();
        assert!(repaint.starts(true), "the commit carries a request");
        assert!(!repaint.ended(Painted::Failed, true, now));
        let retry = repaint
            .retry_at()
            .expect("no answer can come for a commit that never was");
        assert!(retry > now && retry <= now + Duration::from_millis(50));
        assert!(!repaint.is_idle());
        // The request still waits on the surface, so the second try adds none.
        assert!(!repaint.starts(true));
        assert!(!repaint.ended(Painted::Committed, true, now));
        assert_eq!(repaint.retry_at(), None);
        assert!(repaint.answered(true));
    }

    #[test]
    fn a_failed_frame_at_rest_is_tried_again_too() {
        let mut repaint = shown();
        assert!(repaint.want());
        assert!(repaint.answered(false));
        repaint.starts(false);
        repaint.ended(Painted::Failed, false, Instant::now());
        assert!(repaint.retry_at().is_some());
    }

    #[test]
    fn only_one_request_is_out_at_a_time() {
        let now = Instant::now();
        let mut repaint = shown();
        assert!(repaint.want());
        assert!(!repaint.want());
        // An extra paint while the answer is still to come.
        assert!(!repaint.starts(true));
        assert!(!repaint.ended(Painted::Committed, true, now));
        assert!(repaint.answered(true));
        assert!(repaint.starts(true));
    }

    #[test]
    fn an_animation_that_ends_in_the_frame_that_asked_leaves_nothing_to_paint() {
        let mut repaint = shown();
        assert!(repaint.starts(true));
        assert!(!repaint.ended(Painted::Committed, false, Instant::now()));
        assert!(!repaint.is_idle());
        assert!(!repaint.answered(false));
        assert!(repaint.is_idle());
    }

    #[test]
    fn a_change_during_the_last_frame_is_painted_when_the_answer_comes() {
        let mut repaint = shown();
        repaint.starts(true);
        repaint.ended(Painted::Committed, false, Instant::now());
        assert!(!repaint.want());
        assert!(repaint.answered(false));
    }

    #[test]
    fn motion_that_starts_in_a_frame_asks_for_the_next_one() {
        let mut repaint = shown();
        assert!(!repaint.starts(false));
        assert!(repaint.ended(Painted::Committed, true, Instant::now()));
    }

    #[test]
    fn nothing_is_asked_before_the_first_frame_shows() {
        let mut repaint = Repaint::default();
        assert!(!repaint.want());
        assert!(!repaint.starts(false));
        assert!(!repaint.ended(Painted::NotReady, false, Instant::now()));
        assert_eq!(repaint.retry_at(), None);
        repaint.starts(false);
        repaint.ended(Painted::Committed, false, Instant::now());
        assert!(repaint.want());
    }
}
