//! Animation: the opening fade, the selection's slide and spring, hover and repaint flags.

use super::*;

/// How fast animated values close on their target, per second. At 14/s a move
/// is 95% done in about 210 ms.
const ANIMATION_RATE: f32 = 14.0;

/// Opening fade-in duration, seconds.
const OPEN_DURATION: f32 = 0.16;

/// Where the fade of a revealed switcher starts: one 60 Hz frame in, so that the first frame shows it.
const REVEAL_PROGRESS: f32 = 1.0 / 60.0 / OPEN_DURATION;

/// Carousel selection spring: natural frequency (rad/s) and damping ratio.
/// A one-card move overshoots about 5% and comes to rest in about 0.5 s.
const SPRING_FREQUENCY: f32 = 15.0;

const SPRING_DAMPING: f32 = 0.68;

/// The most time one frame may move things by, about two 60 Hz refreshes. When frames come later than that,
/// a move takes longer instead of jumping.
const MAX_STEP: f32 = 0.034;

/// A frame this long after the one before makes the rest of the move stop at its target: an overshoot
/// looks smooth only with enough frames to show it.
const LATE_FRAME: f32 = 0.025;

/// Moves `current` toward `target` by the share an exponential approach at
/// `ANIMATION_RATE` covers in `dt` seconds. Never overshoots.
pub fn approach(current: f32, target: f32, dt: f32) -> f32 {
    let share = 1.0 - (-dt.max(0.0) * ANIMATION_RATE).exp();
    let next = current + (target - current) * share;
    if (target - next).abs() < 0.002 { target } else { next }
}

/// Advances a damped spring pulling `position` toward `target` by `dt`
/// seconds. Returns the new position and velocity; both snap to rest once
/// the motion is too small to see.
pub fn spring(position: f32, velocity: f32, target: f32, dt: f32) -> (f32, f32) {
    const SUBSTEP: f32 = 1.0 / 240.0;
    let (mut x, mut v) = (position, velocity);
    let mut left = dt.max(0.0);
    while left > 0.0 {
        let h = left.min(SUBSTEP);
        let accel = -SPRING_FREQUENCY * SPRING_FREQUENCY * (x - target) - 2.0 * SPRING_DAMPING * SPRING_FREQUENCY * v;
        v += accel * h;
        x += v * h;
        left -= h;
    }
    if (target - x).abs() < 0.002 && v.abs() < 0.05 {
        (target, 0.0)
    } else {
        (x, v)
    }
}

impl GuiState {
    /// Keeps the open switcher fully transparent and its opening fade idle
    /// until `reveal`. Selection changes still apply.
    pub fn hold(&mut self) {
        self.held = true;
        self.open_progress = 0.0;
        self.last_tick = None;
        self.needs_repaint = true;
    }

    /// Ends a `hold`: the opening fade runs from `now`, whenever its first frame is drawn.
    pub fn reveal(&mut self, now: Instant) {
        if self.held {
            self.held = false;
            self.open_progress = REVEAL_PROGRESS;
            self.last_tick = Some(now);
            self.needs_repaint = true;
        }
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn selection_position(&self) -> f32 {
        self.selection_position
    }

    pub fn open_progress(&self) -> f32 {
        self.open_progress
    }

    /// Advances animations to `now`. Returns whether any is still running.
    pub fn tick(&mut self, now: Instant) -> bool {
        let dt = self
            .last_tick
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32());
        self.last_tick = Some(now);
        self.late_move |= dt > LATE_FRAME;
        let dt = dt.min(MAX_STEP);

        if !self.held {
            self.open_progress = (self.open_progress + dt / OPEN_DURATION).min(1.0);
        }
        let target = self.selected_item as f32;
        if self.style() == Style::Carousel {
            let (position, velocity) = spring(self.selection_position, self.selection_velocity, target, dt);
            let passed = (target - self.selection_position) * (target - position) < 0.0;
            (self.selection_position, self.selection_velocity) = if self.late_move && passed {
                (target, 0.0)
            } else {
                (position, velocity)
            };
        } else {
            self.selection_position = approach(self.selection_position, target, dt);
            self.selection_velocity = 0.0;
        }

        let animating = self.is_animating();
        if animating {
            self.needs_repaint = true;
        } else {
            // Frames stop while nothing moves, so the next animation's first
            // frame must not count the idle time since this one.
            self.last_tick = None;
            self.late_move = false;
        }
        animating
    }

    pub fn is_animating(&self) -> bool {
        (self.open_progress < 1.0 && !self.held)
            || self.selection_position != self.selected_item as f32
            || self.selection_velocity != 0.0
    }

    pub fn set_hovered_item(&mut self, index: Option<usize>) {
        if self.hovered_item != index {
            self.hovered_item = index;
            self.needs_repaint = true;
        }
    }

    pub fn needs_repaint(&self) -> bool {
        self.needs_repaint
    }

    pub fn mark_dirty(&mut self) {
        self.needs_repaint = true;
    }

    pub fn mark_repainted(&mut self) {
        self.needs_repaint = false;
    }

    pub fn set_monitor_width(&mut self, width: u32) {
        self.monitor_width = width;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::gui_state::test_support::*;

    fn run_ticks(state: &mut GuiState, start: Instant, from_ms: u64, to_ms: u64) -> bool {
        let mut animating = false;
        for ms in (from_ms..=to_ms).step_by(16) {
            animating = state.tick(start + Duration::from_millis(ms));
        }
        animating
    }

    #[test]
    fn a_held_switcher_stays_transparent_and_idle() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.reset_selected_item();
        state.hold();
        let start = Instant::now();
        let animating = run_ticks(&mut state, start, 0, 1000);
        assert_eq!(state.open_progress, 0.0);
        assert!(!animating, "no busy frames while held");
        assert!(!state.is_animating());
    }

    #[test]
    fn selection_still_moves_while_held() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.reset_selected_item();
        state.hold();
        state.select_next_item();
        assert_eq!(state.get_selected_item_id(), Some(2));
        let start = Instant::now();
        assert!(
            state.tick(start) || state.tick(start + Duration::from_millis(16)),
            "selection animates"
        );
        run_ticks(&mut state, start, 32, 2000);
        assert_eq!(state.selection_position, state.selected_item as f32);
        assert_eq!(state.open_progress, 0.0);
    }

    #[test]
    fn revealing_fades_in_from_the_moment_of_the_reveal() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        state.reset_selected_item();
        state.hold();
        let start = Instant::now();
        run_ticks(&mut state, start, 0, 1000);
        // The long idle before the reveal does not count toward the fade.
        let reveal = start + Duration::from_millis(1000);
        state.reveal(reveal);
        state.tick(reveal);
        assert!(
            state.open_progress > 0.0 && state.open_progress < 0.2,
            "the first frame shows faintly: {}",
            state.open_progress
        );
        assert!(state.is_animating());
        let animating = run_ticks(&mut state, reveal, 32, 1500);
        assert_eq!(state.open_progress, 1.0);
        assert!(!animating);
    }

    /// Steps a one-card move at 60 fps and measures it: it must never move
    /// backward or past the target, take no frame step over a quarter of the
    /// distance, look finished (within 5%) by 0.25 s and stop by 0.5 s.
    #[test]
    fn selection_animation_is_smooth_and_settles() {
        let frame = 1.0 / 60.0;
        let mut position = 0.0;
        let mut steps = Vec::new();
        let mut frames = 0;
        let mut looks_done_at = None;
        while position != 1.0 {
            let next = approach(position, 1.0, frame);
            steps.push(next - position);
            position = next;
            frames += 1;
            if position >= 0.95 && looks_done_at.is_none() {
                looks_done_at = Some(frames as f32 * frame);
            }
            assert!(frames < 600, "never settled");
        }
        let looks_done_at = looks_done_at.unwrap();
        assert!(looks_done_at <= 0.25, "95% at {looks_done_at} s");
        assert!(steps.iter().all(|&s| s >= 0.0), "moved backward");
        assert!(position <= 1.0, "overshot");
        let max_step = steps.iter().cloned().fold(0.0, f32::max);
        assert!(max_step < 0.25, "max step {max_step}");
        assert!(frames as f32 * frame < 0.5, "took {} s", frames as f32 * frame);
    }

    /// Steps a one-card carousel move at 60 fps and measures it: no frame
    /// step over a fifth of the distance, one visible overshoot of 2-8% that
    /// does not ring back past 1%, 95% of the way by 0.3 s, at rest by 0.8 s.
    #[test]
    fn carousel_spring_overshoots_once_and_settles() {
        let frame = 1.0 / 60.0;
        let (mut x, mut v) = (0.0f32, 0.0f32);
        let mut path = vec![x];
        while !(x == 1.0 && v == 0.0) {
            (x, v) = spring(x, v, 1.0, frame);
            path.push(x);
            assert!(path.len() < 600, "never settled");
        }
        let settled_at = (path.len() - 1) as f32 * frame;
        let max_step = path.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        let peak = path.iter().cloned().fold(0.0, f32::max) - 1.0;
        let peak_at = path.iter().position(|&p| p - 1.0 == peak).unwrap();
        let ring = path[peak_at..].iter().map(|&p| 1.0 - p).fold(0.0, f32::max);
        let near = path.iter().position(|&p| p >= 0.95).unwrap() as f32 * frame;
        assert!(max_step < 0.2, "max step {max_step}");
        assert!((0.02..0.08).contains(&peak), "overshoot {peak}");
        assert!(ring < 0.01, "rang back {ring}");
        assert!(near <= 0.3, "95% at {near} s");
        assert!(settled_at < 0.8, "settled at {settled_at} s");
    }

    /// A new target mid-move keeps the card's speed instead of restarting.
    #[test]
    fn carousel_spring_carries_speed_into_a_new_target() {
        let (x, v) = spring(0.0, 0.0, 1.0, 0.05);
        assert!(v > 0.0);
        let (x2, _) = spring(x, v, 2.0, 1.0 / 60.0);
        let (x2_from_rest, _) = spring(x, 0.0, 2.0, 1.0 / 60.0);
        assert!(x2 > x2_from_rest);
    }

    /// A switch after the carousel has been still for a while starts from
    /// where it was: the idle time is not counted as animation time.
    #[test]
    fn carousel_switch_after_idle_starts_smoothly() {
        let windows = many(5);
        let mut state = state_with(&refs(&windows));
        state.set_style_override(Some(Style::Carousel));
        state.reset_selected_item();
        let start = Instant::now();
        let mut now = start;
        while state.tick(now) {
            now += Duration::from_millis(16);
        }
        let from = state.selection_position;

        now += Duration::from_secs(2);
        state.select_next_item();
        state.tick(now);
        let first = (state.selection_position - from).abs();
        state.tick(now + Duration::from_millis(16));
        let second = (state.selection_position - from).abs();
        assert!(first < 0.05, "first frame moved {first}");
        assert!(second < 0.2, "second frame moved {second}");
    }

    #[test]
    fn grid_jumps_on_wrap_but_carousel_animates() {
        let windows = many(8);

        let mut grid = state_with(&refs(&windows));
        grid.set_style_override(Some(Style::Grid));
        grid.reset_selected_item();
        grid.select_previous_item();
        grid.select_previous_item();
        assert_eq!(grid.selection_position, 7.0);

        let mut carousel = state_with(&refs(&windows));
        carousel.set_style_override(Some(Style::Carousel));
        carousel.reset_selected_item();
        carousel.select_previous_item();
        carousel.select_previous_item();
        assert_eq!(carousel.selection_position, 1.0);
        let start = Instant::now();
        carousel.tick(start);
        assert!(carousel.tick(start + Duration::from_millis(16)));
        assert!(carousel.selection_position > 1.0 && carousel.selection_position < 7.0);
    }

    #[test]
    fn opening_animation_finishes() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        state.reset_selected_item();
        let start = Instant::now();
        state.tick(start);
        assert!(state.is_animating());
        assert!(!run_ticks(&mut state, start, 16, 200));
    }

    /// Moves a carousel of six from the second to the third window, or on to the fourth when a second press
    /// comes at frame `again`, with these gaps between frames, and returns every position shown.
    fn carousel_path(gaps_ms: &[u64], again: Option<usize>) -> Vec<f32> {
        let windows = many(6);
        let mut state = state_with(&refs(&windows));
        state.set_style_override(Some(Style::Carousel));
        state.reset_selected_item();
        let mut now = Instant::now();
        while state.tick(now) {
            now += Duration::from_millis(16);
        }
        state.select_next_item();
        state.tick(now);
        let mut path = vec![state.selection_position];
        for (frame, gap) in gaps_ms.iter().cycle().enumerate() {
            if again == Some(frame) {
                state.select_next_item();
            }
            now += Duration::from_millis(*gap);
            let moving = state.tick(now);
            path.push(state.selection_position);
            if !moving {
                return path;
            }
            assert!(frame < 600, "never settled");
        }
        unreachable!()
    }

    fn largest_step(path: &[f32]) -> f32 {
        path.windows(2).map(|w| w[1] - w[0]).fold(0.0, f32::max)
    }

    fn never_backward(path: &[f32]) -> bool {
        path.windows(2).all(|w| w[1] >= w[0])
    }

    #[test]
    fn late_frames_slow_a_carousel_move_down_instead_of_jumping() {
        for gaps in [&[60][..], &[250], &[16, 16, 120, 16, 45]] {
            let path = carousel_path(gaps, None);
            assert_eq!((path[0], *path.last().unwrap()), (1.0, 2.0));
            assert!(largest_step(&path) < 0.27, "{gaps:?}: {path:?}");
            assert!(never_backward(&path), "{gaps:?}: {path:?}");
            assert!(path.iter().all(|&p| p <= 2.0), "{gaps:?} overshot: {path:?}");
        }
        // The same frames, only later: the same steps.
        assert_eq!(carousel_path(&[60], None), carousel_path(&[250], None));
    }

    #[test]
    fn a_second_press_mid_move_with_late_frames_keeps_going_smoothly() {
        for gaps in [&[60][..], &[16, 90, 33]] {
            let path = carousel_path(gaps, Some(3));
            assert_eq!(*path.last().unwrap(), 3.0);
            assert!(largest_step(&path) < 0.45, "{gaps:?}: {path:?}");
            assert!(never_backward(&path), "{gaps:?}: {path:?}");
            assert!(path.iter().all(|&p| p <= 3.0), "{gaps:?} overshot: {path:?}");
        }
    }

    #[test]
    fn a_late_frame_before_closing_does_not_affect_the_next_opening() {
        // The largest position of a one-window move right after opening, all frames on time.
        let peak = |state: &mut GuiState, mut now: Instant| {
            state.reset_selected_item();
            state.tick(now);
            state.select_next_item();
            let mut peak = 0.0f32;
            while state.tick(now) {
                peak = peak.max(state.selection_position);
                now += Duration::from_millis(16);
            }
            peak
        };
        let windows = many(6);
        let mut state = state_with(&refs(&windows));
        state.set_style_override(Some(Style::Carousel));
        let start = Instant::now();
        assert!(peak(&mut state, start) > 2.02, "a move on time overshoots");

        state.select_next_item();
        state.tick(start + Duration::from_secs(10));
        state.tick(start + Duration::from_secs(11));
        assert!(peak(&mut state, start + Duration::from_secs(12)) > 2.02);
    }
}
