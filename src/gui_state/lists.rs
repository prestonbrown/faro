//! Window, pinned and closed lists: updating them, what is selected, what choosing it does.

use super::*;

impl GuiState {
    pub fn update_from_config(&mut self, config: &Config) {
        self.keeping_selection(|state| state.layout_params.update_from_config(config));
    }

    /// Sets the COSMIC theme's corner radii, which apply where the config has none.
    pub fn set_theme_radii(&mut self, window: f32, item: f32) {
        self.layout_params.set_theme_radii(window, item);
    }

    /// Replaces the pinned apps shown in the grid, icons and list layouts.
    pub fn set_pinned(&mut self, pinned: Vec<PinnedApp>) {
        self.keeping_selection(|state| state.pinned = pinned);
    }

    /// The most recently closed windows, newest first.
    #[cfg(test)]
    pub fn closed(&self) -> &[ClosedWindow] {
        &self.closed
    }

    /// What the selection currently points at.
    pub fn selected_entry(&self) -> Option<Entry> {
        self.entries.get(self.selected_item).copied()
    }

    pub fn style(&self) -> Style {
        self.style_override.unwrap_or(self.layout_params.default_style)
    }

    pub fn set_style_override(&mut self, style: Option<Style>) {
        self.keeping_selection(|state| state.style_override = style);
    }

    /// What the selection points at, in terms that survive the window,
    /// pinned and closed lists changing underneath it.
    fn selection_key(&self) -> Option<SelectionKey> {
        Some(match self.selected_entry()? {
            Entry::Window(i) => SelectionKey::Window(self.items[i].id),
            Entry::Pinned(i) => SelectionKey::Pinned(self.pinned[i].app_id.clone()),
            Entry::Closed(i) => SelectionKey::Closed(self.closed[i].app_id.clone(), self.closed[i].title.clone()),
        })
    }

    fn position_of(&self, key: &SelectionKey) -> Option<usize> {
        self.entries.iter().position(|&entry| match (entry, key) {
            (Entry::Window(i), SelectionKey::Window(id)) => self.items[i].id == *id,
            (Entry::Pinned(i), SelectionKey::Pinned(app_id)) => self.pinned[i].app_id == *app_id,
            (Entry::Closed(i), SelectionKey::Closed(app_id, title)) => self.closed[i].is(app_id, title),
            _ => false,
        })
    }

    /// Applies `change` to the lists and keeps the same thing selected. When
    /// the selected window is gone, the selection moves to the nearest window
    /// at or before its old position, so it never drifts onto a pinned or
    /// closed entry.
    fn keeping_selection(&mut self, change: impl FnOnce(&mut Self)) {
        let key = self.selection_key();
        let old = self.selected_item;
        change(self);
        self.refresh_visible();
        let found = key.as_ref().and_then(|key| self.position_of(key));
        let index = found.or_else(|| {
            let windows = self.window_positions();
            windows
                .iter()
                .rev()
                .find(|&&pos| pos <= old)
                .or(windows.first())
                .copied()
        });
        if let Some(index) = index {
            self.selected_item = index;
            if index != old {
                self.selection_position = index as f32;
                self.selection_velocity = 0.0;
            }
        }
    }

    pub(super) fn refresh_visible(&mut self) {
        let query = self.query.to_lowercase();
        self.entries = self.entries_for(&query);
        self.selected_item = self.selected_item.min(self.entries.len().saturating_sub(1));
        self.needs_repaint = true;
    }

    /// Positions in `entries` of the windows, in display order.
    pub(super) fn window_positions(&self) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&i| matches!(self.entries[i], Entry::Window(_)))
            .collect()
    }

    /// The windows' ids, the ones closest to the selection first.
    pub fn windows_by_distance(&self) -> Vec<u32> {
        let mut windows: Vec<(usize, u32)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| match entry {
                Entry::Window(index) => Some((i.abs_diff(self.selected_item), self.items[*index].id)),
                _ => None,
            })
            .collect();
        windows.sort_by_key(|(distance, _)| *distance);
        windows.into_iter().map(|(_, id)| id).collect()
    }

    pub fn add_item(&mut self, id: u32) {
        self.keeping_selection(|state| state.items.push(Item::new(id)));
    }

    pub fn update_item_title(&mut self, id: u32, new_title: String) {
        self.keeping_selection(|state| {
            state.items.with_id(id, |item| item.title = new_title);
            state.forget_reopened(id);
        });
    }

    pub fn update_item_app_id(&mut self, id: u32, new_app_id: String) {
        self.keeping_selection(|state| {
            state.items.with_id(id, |item| item.app_id = new_app_id);
            state.forget_reopened(id);
        });
    }

    /// Drops the closed entry a window has just reopened.
    fn forget_reopened(&mut self, id: u32) {
        if let Some(item) = self.items.iter().find(|item| item.id == id) {
            self.closed.retain(|c| !c.is(&item.app_id, &item.title));
        }
    }

    /// Moves a window to the front of the most-recently-used order.
    pub fn signal_item_activation(&mut self, id: u32) {
        if let Some(pos) = self.items.iter().position(|item| item.id == id) {
            self.items[pos].last_active = Some(Instant::now());
            self.items[..=pos].rotate_right(1);
            self.refresh_visible();
        }
    }

    pub fn remove_item(&mut self, id: u32) {
        self.keeping_selection(|state| {
            if let Some(item) = state.items.iter().find(|item| item.id == id)
                && !item.app_id.is_empty()
            {
                let closed = ClosedWindow {
                    app_id: item.app_id.clone(),
                    title: item.title.clone(),
                    closed_at: Instant::now(),
                };
                state.closed.retain(|c| !c.is(&closed.app_id, &closed.title));
                state.closed.insert(0, closed);
                state.closed.truncate(CLOSED_LIMIT);
            }
            state.items.retain(|item| item.id != id);
        });
    }

    pub fn get_first_item_id(&self) -> Option<u32> {
        self.items.first().map(|item| item.id)
    }

    pub fn update_item_preview(
        &mut self,
        id: u32,
        preview: (&[u8], usize),
        load_texture: impl FnOnce(String, ColorImage, TextureOptions) -> TextureHandle,
    ) {
        let options = TextureOptions {
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..TextureOptions::LINEAR
        };
        self.items.with_id(id, |item| {
            let (rgb, width) = preview;
            let image_size = [width, rgb.len() / width / 3];
            let color_image = ColorImage::from_rgb(image_size, rgb);

            if let Some((texture_handle, size)) = &mut item.preview {
                texture_handle.set(color_image, options);
                *size = image_size;
            } else {
                item.preview = Some((
                    load_texture(format!("preview-{}", item.id), color_image, options),
                    image_size,
                ));
            };
        });
        self.needs_repaint = true;
    }

    /// Size of the preview currently shown for an item, if it has one.
    pub fn item_preview_size(&self, id: u32) -> Option<[usize; 2]> {
        self.items
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| item.preview.as_ref().map(|(_, size)| *size))
    }

    /// Size to scale a captured window to. Wide or tall windows are clamped to
    /// the 1:2 to 2.4:1 aspect range.
    pub fn calculate_preview_size(&self, original_size: (u32, u32)) -> (u32, u32) {
        let (original_width, original_height) = original_size;
        let width = original_width * PREVIEW_HEIGHT / original_height.max(1);
        (width.clamp(PREVIEW_HEIGHT / 2, PREVIEW_HEIGHT * 12 / 5), PREVIEW_HEIGHT)
    }

    /// Called each time the switcher opens: clears the search, selects the
    /// window used before the current one and restarts the opening animation.
    pub fn reset_selected_item(&mut self) {
        self.query.clear();
        self.refresh_visible();
        let windows = self.window_positions();
        self.selected_item = windows
            .get(windows.len().min(2).saturating_sub(1))
            .copied()
            .unwrap_or(0);
        self.selection_position = self.selected_item as f32;
        self.selection_velocity = 0.0;
        self.list_scroll = 0;
        self.hovered_item = None;
        self.open_progress = 0.0;
        self.held = false;
        self.last_tick = None;
        self.late_move = false;
        self.needs_repaint = true;
    }

    /// The selected window; `None` when the selection is a pinned app or a
    /// closed window.
    pub fn get_selected_item_id(&self) -> Option<u32> {
        match self.selected_entry()? {
            Entry::Window(index) => Some(self.items[index].id),
            _ => None,
        }
    }

    /// What choosing the selected entry does.
    pub fn selected_activation(&self) -> Option<Activation> {
        self.activation_at(self.selected_item)
    }

    /// What choosing the entry at `position` does.
    pub fn activation_at(&self, position: usize) -> Option<Activation> {
        let entry = *self.entries.get(position)?;
        Some(activation_for(&self.items, &self.pinned, &self.closed, entry))
    }

    /// The window shown with number badge `number` (1-based), if any.
    pub fn get_numbered_item_id(&self, number: usize) -> Option<u32> {
        let ordinal = number.checked_sub(1)?;
        let position = *self.window_positions().get(ordinal)?;
        match self.entries[position] {
            Entry::Window(index) => Some(self.items[index].id),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui_state::test_support::*;

    #[test]
    fn opening_selects_the_previous_window() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.reset_selected_item();
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    #[test]
    fn windows_are_listed_from_the_selection_outward() {
        let mut state = state_with(&[("a", "v"), ("b", "w"), ("c", "x"), ("d", "y"), ("e", "z")]);
        state.reset_selected_item();
        state.select_next_item();
        state.select_next_item();
        assert_eq!(state.windows_by_distance(), [3, 2, 4, 1, 0]);
    }

    #[test]
    fn opening_with_one_window_selects_it() {
        let mut state = state_with(&[("only", "x")]);
        state.reset_selected_item();
        assert_eq!(state.get_selected_item_id(), Some(0));
    }

    #[test]
    fn number_badges_follow_display_order() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.signal_item_activation(2);
        assert_eq!(state.get_numbered_item_id(1), Some(2));
        assert_eq!(state.get_numbered_item_id(3), Some(1));
        assert_eq!(state.get_numbered_item_id(0), None);
        assert_eq!(state.get_numbered_item_id(4), None);
    }

    #[test]
    fn activation_records_when_a_window_was_used() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        assert!(state.items.iter().all(|i| i.last_active().is_none()));
        state.signal_item_activation(1);
        assert_eq!(state.items[0].id, 1);
        assert!(state.items[0].last_active().is_some());
        assert!(state.items[1].last_active().is_none());
    }

    fn title_ids(state: &GuiState) -> Vec<String> {
        state.closed().iter().map(|c| c.title().to_owned()).collect()
    }

    #[test]
    fn closed_windows_keep_the_five_newest_first() {
        let mut state = state_with(&[
            ("w0", "a0"),
            ("w1", "a1"),
            ("w2", "a2"),
            ("w3", "a3"),
            ("w4", "a4"),
            ("w5", "a5"),
            ("w6", "a6"),
        ]);
        for id in 0..7 {
            state.remove_item(id);
        }
        assert_eq!(title_ids(&state), ["w6", "w5", "w4", "w3", "w2"]);
        assert_eq!(state.closed()[0].app_id(), "a6");
    }

    #[test]
    fn a_window_closed_without_an_app_id_is_not_remembered() {
        let mut state = state_with(&[("anon", "")]);
        state.remove_item(0);
        assert!(state.closed().is_empty());
    }

    #[test]
    fn a_reopened_window_leaves_the_closed_list() {
        let mut state = state_with(&[("notes", "editor"), ("other", "editor"), ("keep", "term")]);
        state.remove_item(0);
        state.remove_item(1);
        state.remove_item(2);
        assert_eq!(title_ids(&state), ["keep", "other", "notes"]);

        // Title arrives before the app id, as it can on the wire.
        state.add_item(10);
        state.update_item_title(10, "notes".to_string());
        assert_eq!(state.closed().len(), 3, "title alone is not a match");
        state.update_item_app_id(10, "editor".to_string());
        assert_eq!(title_ids(&state), ["keep", "other"]);

        // Same title under another app is a different window.
        state.add_item(11);
        state.update_item_app_id(11, "browser".to_string());
        state.update_item_title(11, "keep".to_string());
        assert_eq!(title_ids(&state), ["keep", "other"]);
    }

    #[test]
    fn closing_the_same_window_twice_lists_it_once() {
        let mut state = state_with(&[("notes", "editor"), ("notes", "editor")]);
        state.remove_item(0);
        state.remove_item(1);
        assert_eq!(title_ids(&state), ["notes"]);
    }

    #[test]
    fn display_order_is_pinned_then_windows_then_closed() {
        let mut state = state_with_sections(Style::Grid);
        assert_eq!(
            entry_list(&mut state),
            [
                Entry::Pinned(0),
                Entry::Pinned(1),
                Entry::Window(0),
                Entry::Window(1),
                Entry::Window(2),
                Entry::Closed(0),
                Entry::Closed(1)
            ]
        );
    }

    #[test]
    fn switching_to_a_windows_only_style_moves_a_closed_selection_to_the_nearest_window() {
        for style in [Style::Strip, Style::Carousel, Style::Fan] {
            let mut state = state_with_sections(Style::Grid);
            state.select_index(6);
            state.selection_position = 6.0;
            assert_eq!(state.selected_entry(), Some(Entry::Closed(1)));

            state.set_style_override(Some(style));

            assert_eq!(state.selected_entry(), Some(Entry::Window(2)), "{style:?}");
            assert_eq!(
                state.selection_position, 2.0,
                "{style:?}: the animated position follows the selection"
            );
        }
    }

    #[test]
    fn switching_to_a_windows_only_style_keeps_a_selected_window() {
        let mut state = state_with_sections(Style::Grid);
        state.select_index(3);
        assert_eq!(state.selected_entry(), Some(Entry::Window(1)));
        state.selection_position = 3.0;

        state.set_style_override(Some(Style::Strip));

        assert_eq!(state.selected_entry(), Some(Entry::Window(1)));
        assert_eq!(state.selection_position, 1.0);
    }

    #[test]
    fn strip_carousel_and_fan_show_windows_only() {
        for style in [Style::Strip, Style::Carousel, Style::Fan] {
            let mut state = state_with_sections(style);
            assert_eq!(
                entry_list(&mut state),
                [Entry::Window(0), Entry::Window(1), Entry::Window(2)],
                "{style:?}"
            );
        }
    }

    /// Pinned [y, p], windows 0 1 2, closed [gone2, gone1]; selects window 2.
    fn sections_with_last_window_selected() -> GuiState {
        let mut state = state_with_sections(Style::Grid);
        state.select_index(4);
        assert_eq!(state.get_selected_item_id(), Some(2));
        state
    }

    #[test]
    fn closing_another_window_keeps_the_selection() {
        let mut state = sections_with_last_window_selected();
        state.remove_item(0);
        assert_eq!(state.get_selected_item_id(), Some(2));
    }

    #[test]
    fn closing_the_selected_window_moves_to_a_window_not_the_closed_section() {
        let mut state = sections_with_last_window_selected();
        state.remove_item(2);
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    #[test]
    fn opening_and_reopening_windows_keeps_the_selected_closed_entry() {
        let mut state = state_with_sections(Style::Grid);
        state.select_index(6);
        assert_eq!(state.selected_entry(), Some(Entry::Closed(1)));
        state.add_item(9);
        assert_eq!(state.selected_entry(), Some(Entry::Closed(1)));
        state.update_item_title(9, "gone2".into());
        state.update_item_app_id(9, "g2".into());
        assert_eq!(state.selected_entry(), Some(Entry::Closed(0)));
        assert_eq!(state.closed()[0].title, "gone1");
    }

    #[test]
    fn changing_the_pinned_list_keeps_the_selected_pinned_app() {
        let mut state = state_with_sections(Style::Grid);
        state.select_index(1);
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(1)));
        state.set_pinned(vec![
            PinnedApp::new("new", "New"),
            PinnedApp::new("y", "Why"),
            PinnedApp::new("p", "Pee"),
        ]);
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(2)));
    }

    #[test]
    fn opening_selects_the_previous_window_even_with_sections() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        assert_eq!(state.selected_entry(), Some(Entry::Window(1)));
        assert_eq!(state.get_selected_item_id(), Some(1));
        assert_eq!(state.get_numbered_item_id(1), Some(0));
        assert_eq!(state.get_numbered_item_id(3), Some(2));
        assert_eq!(state.get_numbered_item_id(4), None);
    }

    #[test]
    fn pinned_app_with_an_open_window_switches_to_its_latest_window() {
        let mut state = state_with(&[("one", "calc"), ("two", "calc"), ("other", "term")]);
        state.set_pinned(vec![PinnedApp::new("CALC", "Calculator")]);
        state.set_style_override(Some(Style::Grid));
        state.signal_item_activation(1);
        assert_eq!(state.activation_at(0), Some(Activation::Window(1)));
        state.signal_item_activation(0);
        assert_eq!(state.activation_at(0), Some(Activation::Window(0)));
    }

    #[test]
    fn pinned_app_without_a_window_asks_to_launch() {
        let mut state = state_with(&[("other", "term")]);
        state.set_pinned(vec![PinnedApp::new("org.gnome.Calculator", "Calculator")]);
        state.set_style_override(Some(Style::Grid));
        assert_eq!(
            state.activation_at(0),
            Some(Activation::Launch("org.gnome.Calculator".to_string()))
        );
        assert_eq!(state.activation_at(1), Some(Activation::Window(0)));
        assert_eq!(state.activation_at(2), None);
    }

    #[test]
    fn a_closed_window_asks_to_launch_its_app() {
        let mut state = state_with(&[("notes", "editor")]);
        state.set_style_override(Some(Style::Icons));
        state.remove_item(0);
        assert_eq!(state.activation_at(0), Some(Activation::Launch("editor".to_string())));
    }

    #[test]
    fn number_badges_count_windows_only() {
        let mut state = state_with_sections(Style::Grid);
        let layout = state.calculate_layout();
        let badges: Vec<Option<usize>> = (0..layout.entries.len()).map(|p| layout.number_badge(p)).collect();
        assert_eq!(badges, [None, None, Some(1), Some(2), Some(3), None, None]);
    }

    #[test]
    fn a_style_change_keeps_the_selected_window() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        state.set_style_override(Some(Style::Strip));
        assert_eq!(state.get_selected_item_id(), Some(1));
        state.set_style_override(Some(Style::List));
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    #[test]
    fn preview_capture_size_keeps_aspect_within_limits() {
        let state = GuiState::default();
        assert_eq!(state.calculate_preview_size((1920, 1080)), (640, PREVIEW_HEIGHT));
        assert_eq!(
            state.calculate_preview_size((5000, 500)),
            (PREVIEW_HEIGHT * 12 / 5, PREVIEW_HEIGHT)
        );
        assert_eq!(
            state.calculate_preview_size((300, 2000)),
            (PREVIEW_HEIGHT / 2, PREVIEW_HEIGHT)
        );
    }
}
