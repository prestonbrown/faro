//! Moving the selection.

use super::*;

impl GuiState {
    /// Selects an entry index. Grid-like styles jump instead of sliding the
    /// highlight across many cards (e.g. on wrap-around); the 3D styles always
    /// animate, since the motion is the point there.
    pub(super) fn select_index(&mut self, index: usize) {
        self.selected_item = index;
        let far = (index as f32 - self.selection_position).abs() > 2.5;
        if far && !matches!(self.style(), Style::Carousel | Style::Fan) {
            self.selection_position = index as f32;
            self.selection_velocity = 0.0;
        }
        self.needs_repaint = true;
    }

    /// Tab: the next window, wrapping. Pinned apps and closed windows are
    /// skipped; from one of them this lands on the first window.
    pub fn select_next_item(&mut self) {
        self.select_window(true);
    }

    /// Shift+Tab: the previous window, wrapping.
    pub fn select_previous_item(&mut self) {
        self.select_window(false);
    }

    fn select_window(&mut self, forward: bool) {
        let windows = self.window_positions();
        let n = windows.len();
        if n == 0 {
            return;
        }
        let next = match (windows.iter().position(|&p| p == self.selected_item), forward) {
            (Some(k), true) => (k + 1) % n,
            (Some(k), false) => (k + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        self.select_index(windows[next]);
    }

    /// Left and right arrows: the next or previous entry of any kind, wrapping.
    pub fn select_adjacent(&mut self, forward: bool) {
        let n = self.entries.len();
        if n == 0 {
            return;
        }
        self.select_index(if forward {
            (self.selected_item + 1) % n
        } else {
            (self.selected_item + n - 1) % n
        });
    }

    /// Moves the selection to the next (or previous) visible window of the
    /// selected window's app, wrapping. Does nothing when the app has no other
    /// visible window.
    pub fn select_same_app(&mut self, backwards: bool) {
        let count = self.entries.len();
        let Some(Entry::Window(current)) = self.entries.get(self.selected_item).copied() else {
            return;
        };
        let app_id = &self.items[current].app_id;
        let target = (1..count)
            .map(|step| {
                if backwards {
                    (self.selected_item + count - step) % count
                } else {
                    (self.selected_item + step) % count
                }
            })
            .find(|&index| matches!(self.entries[index], Entry::Window(i) if same_app(&self.items[i].app_id, app_id)));
        if let Some(index) = target {
            self.select_index(index);
        }
    }

    /// Moves the selection to the card above or below, picking the one whose
    /// center is horizontally closest.
    pub fn select_vertical(&mut self, down: bool) {
        let rects = &self.layout_computed.item_rects;
        let Some(current) = rects.get(self.selected_item).filter(|r| r.is_positive()) else {
            return;
        };
        let (cx, cy) = (current.center().x, current.center().y);
        let best = rects
            .iter()
            .enumerate()
            .filter(|(_, rect)| rect.is_positive())
            .filter(|(_, rect)| {
                if down {
                    rect.center().y > cy + 1.0
                } else {
                    rect.center().y < cy - 1.0
                }
            })
            .min_by(|(_, a), (_, b)| {
                let key = |r: &Rect| ((r.center().y - cy).abs(), (r.center().x - cx).abs());
                key(a).partial_cmp(&key(b)).unwrap()
            })
            .map(|(index, _)| index);
        if let Some(index) = best {
            self.select_index(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui_state::test_support::*;

    #[test]
    fn selection_wraps_both_ways() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        state.reset_selected_item();
        state.select_next_item();
        assert_eq!(state.get_selected_item_id(), Some(0));
        state.select_previous_item();
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    #[test]
    fn select_vertical_moves_between_rows() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.set_style_override(Some(Style::Grid));
        state.layout_params.window_max_width = MaxWidth::Pixels(400);
        state.layout_params.min_window_width = 0;
        state.reset_selected_item();
        state.calculate_layout();
        let first_row_y = state.layout_computed.item_rects[0].min.y;
        assert!(state.layout_computed.item_rects[2].min.y > first_row_y);
        state.select_vertical(true);
        assert_eq!(state.get_selected_item_id(), Some(2));
        state.select_vertical(true);
        assert_eq!(state.get_selected_item_id(), Some(2));
        state.select_vertical(false);
        assert_ne!(state.get_selected_item_id(), Some(2));
    }

    #[test]
    fn tab_cycles_open_windows_only() {
        for style in [Style::Grid, Style::Icons, Style::List] {
            let mut state = state_with_sections(style);
            state.reset_selected_item();
            let mut seen = vec![state.get_selected_item_id()];
            for _ in 0..4 {
                state.select_next_item();
                seen.push(state.get_selected_item_id());
            }
            assert_eq!(seen, [Some(1), Some(2), Some(0), Some(1), Some(2)], "{style:?}");
            for _ in 0..4 {
                state.select_previous_item();
                assert!(state.get_selected_item_id().is_some(), "{style:?}");
            }
            assert_eq!(state.get_selected_item_id(), Some(1), "{style:?}");
        }
    }

    #[test]
    fn arrows_walk_into_pinned_and_closed_entries() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        state.select_adjacent(true);
        state.select_adjacent(true);
        assert_eq!(state.selected_entry(), Some(Entry::Closed(0)));
        assert_eq!(state.selected_activation(), Some(Activation::Launch("g2".into())));
        state.select_adjacent(false);
        state.select_adjacent(false);
        state.select_adjacent(false);
        state.select_adjacent(false);
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(1)));
        assert_eq!(state.selected_activation(), Some(Activation::Launch("p".into())));
    }

    #[test]
    fn tab_from_a_pinned_or_closed_entry_returns_to_the_windows() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        state.select_adjacent(false);
        state.select_adjacent(false);
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(1)));
        state.select_next_item();
        assert_eq!(state.selected_entry(), Some(Entry::Window(0)));
        state.select_adjacent(false);
        state.select_previous_item();
        assert_eq!(state.selected_entry(), Some(Entry::Window(2)));
    }

    #[test]
    fn grid_arrows_down_reach_the_closed_row() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        state.calculate_layout();
        for _ in 0..3 {
            state.select_vertical(true);
            state.calculate_layout();
        }
        assert!(
            matches!(state.selected_entry(), Some(Entry::Closed(_))),
            "{:?}",
            state.selected_entry()
        );
        state.select_vertical(false);
        assert!(matches!(
            state.selected_entry(),
            Some(Entry::Window(_) | Entry::Pinned(_))
        ));
    }

    fn app_state() -> GuiState {
        // Display order: 0 kitty, 1 brave, 2 kitty, 3 brave, 4 kitty, 5 code.
        let mut state = state_with(&[
            ("k1", "kitty"),
            ("b1", "brave"),
            ("k2", "kitty"),
            ("b2", "brave"),
            ("k3", "kitty"),
            ("c1", "code"),
        ]);
        state.reset_selected_item();
        state
    }

    fn select_id(state: &mut GuiState, id: u32) {
        state.reset_selected_item();
        for _ in 0..10 {
            if state.get_selected_item_id() == Some(id) {
                return;
            }
            state.select_next_item();
        }
        panic!("item {id} not reachable");
    }

    #[test]
    fn same_app_cycling_skips_other_apps_and_wraps() {
        let mut state = app_state();
        select_id(&mut state, 0);
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(2));
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(4));
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(0));
    }

    #[test]
    fn same_app_cycling_ignores_case_and_skips_windows_without_an_app_id() {
        let mut state = state_with(&[("a", ""), ("b", "Kitty"), ("c", ""), ("d", "kitty")]);
        state.reset_selected_item();
        state.select_index(0);
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(0));
        state.select_index(1);
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(3));
    }

    #[test]
    fn windows_of_the_selected_app_are_marked_whatever_the_id_case() {
        let mut state = state_with(&[("a", "Kitty"), ("b", "brave"), ("c", "kitty"), ("d", "")]);
        state.reset_selected_item();
        select_id(&mut state, 0);
        let layout = state.calculate_layout();
        let marked: Vec<&str> = (0..4)
            .filter(|&p| layout.is_same_app_as_selection(p))
            .map(|p| layout.window(p).unwrap().get_title())
            .collect();
        assert_eq!(marked.len(), 2);
        assert!(marked.contains(&"a") && marked.contains(&"c"), "{marked:?}");
    }

    #[test]
    fn same_app_cycling_backwards_wraps() {
        let mut state = app_state();
        select_id(&mut state, 0);
        state.select_same_app(true);
        assert_eq!(state.get_selected_item_id(), Some(4));
        state.select_same_app(true);
        assert_eq!(state.get_selected_item_id(), Some(2));
    }

    #[test]
    fn same_app_cycling_with_one_window_stays_put() {
        let mut state = app_state();
        select_id(&mut state, 5);
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(5));
        state.select_same_app(true);
        assert_eq!(state.get_selected_item_id(), Some(5));
    }

    #[test]
    fn same_app_cycling_leaves_the_query_alone() {
        let mut state = app_state();
        state.push_query("k");
        assert_eq!(state.get_selected_item_id(), Some(0));
        state.select_same_app(false);
        assert_eq!(state.query(), "k");
        assert_eq!(state.get_selected_item_id(), Some(2));
    }

    #[test]
    fn same_app_cycling_only_sees_windows_matching_the_search() {
        let mut state = app_state();
        state.push_query("k2");
        // Only k2 matches; no other kitty window is visible.
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(2));
    }
}
