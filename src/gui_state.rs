use egui::{ColorImage, Pos2, Rect, TextureHandle, Vec2};

use crate::{config_worker::Config, theme::Palette};

#[derive(Default)]
pub struct Item {
    pub id: u32,
    title: String,
    app_id: String,
    preview: Option<(TextureHandle, [usize; 2])>,
}

impl Item {
    fn new(id: u32) -> Self {
        Self {
            id,
            ..Default::default()
        }
    }

    pub fn get_preview(&self) -> &Option<(TextureHandle, [usize; 2])> {
        &self.preview
    }

    pub fn get_app_id(&self) -> &str {
        &self.app_id
    }

    pub fn get_title(&self) -> &str {
        match (self.title.is_empty(), self.app_id.is_empty()) {
            (false, _) => &self.title,
            (true, false) => &self.app_id,
            (true, true) => "Untitled window",
        }
    }

    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || self.title.to_lowercase().contains(query)
            || self.app_id.to_lowercase().contains(query)
    }
}

trait ItemVecExt {
    fn with_id(&mut self, id: u32, f: impl FnOnce(&mut Item));
}

impl ItemVecExt for Vec<Item> {
    fn with_id(&mut self, id: u32, f: impl FnOnce(&mut Item)) {
        if let Some(item) = self.iter_mut().find(|item| item.id == id) {
            f(item)
        }
    }
}

pub struct LayoutParams {
    window_raw_max_width: u32,
    pub window_corner_radius: f32,
    pub window_padding: u32,
    pub blur: bool,
    items_horizontal_gap: u32,
    items_vertical_gap: u32,
    pub item_stroke: u32,
    pub item_padding: u32,
    pub item_corner_radius: f32,
    pub icon_size: u32,
    pub header_height: u32,
    pub search_height: u32,
    pub section_label_height: u32,
    preview_height: u32,
    preview_min_width: u32,
    preview_max_width: u32,
    min_window_width: u32,
    pub preview_corner_radius: f32,
    pub palette: Palette,
}

impl LayoutParams {
    pub fn update_from_config(&mut self, config: &Config) {
        self.window_corner_radius = config.window.border_radius;
        self.window_padding = config.window.padding;
        [self.items_horizontal_gap, self.items_vertical_gap] = config.window.gap;
        self.window_raw_max_width = config.window.max_width;
        self.blur = config.window.blur;

        self.item_padding = config.item.padding;
        self.item_corner_radius = config.item.border_radius;
        self.item_stroke = config.item.border_width;
        self.icon_size = config.item.icon_size;
        self.preview_height = config.item.thumbnail_height;
        self.preview_min_width = config.item.thumbnail_height;
        self.preview_max_width = config.item.thumbnail_height * 2;
        self.palette = Palette::load();
    }
}

impl Default for LayoutParams {
    fn default() -> Self {
        let mut params = Self {
            window_raw_max_width: 0,
            window_corner_radius: 0.0,
            window_padding: 0,
            blur: false,
            items_horizontal_gap: 0,
            items_vertical_gap: 0,
            item_stroke: 0,
            item_padding: 0,
            item_corner_radius: 0.0,
            icon_size: 0,
            header_height: 34,
            search_height: 46,
            section_label_height: 28,
            preview_height: 0,
            preview_min_width: 0,
            preview_max_width: 0,
            min_window_width: 520,
            preview_corner_radius: 6.0,
            palette: Palette::load(),
        };
        params.update_from_config(&Config::default());
        params
    }
}

pub struct LayoutComputed {
    pub window_height: u32,
    pub window_width: u32,
    pub search_rect: Rect,
    pub section_label_pos: Pos2,
    /// One rect per visible item, in `LayoutResult::visible` order.
    pub item_rects: Vec<Rect>,
}

impl Default for LayoutComputed {
    fn default() -> Self {
        Self {
            window_height: 0,
            window_width: 0,
            search_rect: Rect::NOTHING,
            section_label_pos: Pos2::ZERO,
            item_rects: Vec::new(),
        }
    }
}

pub struct LayoutResult<'a> {
    pub items: &'a [Item],
    /// Indices into `items` of the windows matching the query, in display order.
    pub visible: &'a [usize],
    pub query: &'a str,
    /// Index into `visible`.
    pub selected_item: Option<usize>,
    pub hovered_item: Option<usize>,
    pub params: &'a LayoutParams,
    pub computed: &'a LayoutComputed,
}

#[derive(Default)]
pub struct GuiState {
    items: Vec<Item>,
    query: String,
    visible: Vec<usize>,
    /// Index into `visible`.
    selected_item: usize,
    hovered_item: Option<usize>,
    needs_repaint: bool,
    monitor_width: u32,
    layout_params: LayoutParams,
    layout_computed: LayoutComputed,
}

impl GuiState {
    pub fn update_from_config(&mut self, config: &Config) {
        self.layout_params.update_from_config(config);
        self.needs_repaint = true;
    }

    fn refresh_visible(&mut self) {
        let query = self.query.to_lowercase();
        self.visible = (0..self.items.len())
            .filter(|&index| self.items[index].matches(&query))
            .collect();
        self.selected_item = self.selected_item.min(self.visible.len().saturating_sub(1));
        self.needs_repaint = true;
    }

    pub fn add_item(&mut self, id: u32) {
        self.items.push(Item::new(id));
        self.refresh_visible();
    }

    pub fn update_item_title(&mut self, id: u32, new_title: String) {
        self.items.with_id(id, |item| item.title = new_title);
        self.refresh_visible();
    }

    pub fn update_item_app_id(&mut self, id: u32, new_app_id: String) {
        self.items.with_id(id, |item| item.app_id = new_app_id);
        self.refresh_visible();
    }

    /// Moves a window to the front of the most-recently-used order.
    pub fn signal_item_activation(&mut self, id: u32) {
        if let Some(pos) = self.items.iter().position(|item| item.id == id) {
            self.items[..=pos].rotate_right(1);
            self.refresh_visible();
        }
    }

    pub fn remove_item(&mut self, id: u32) {
        self.items.retain(|item| item.id != id);
        self.refresh_visible();
    }

    pub fn get_first_item_id(&self) -> Option<u32> {
        self.items.first().map(|item| item.id)
    }

    pub fn update_item_preview(
        &mut self,
        id: u32,
        preview: (&[u8], usize),
        load_texture: impl FnOnce(String, ColorImage) -> TextureHandle,
    ) {
        self.items.with_id(id, |item| {
            let (rgb, width) = preview;
            let image_size = [width, rgb.len() / width / 3];
            let color_image = ColorImage::from_rgb(image_size, rgb);

            if let Some((texture_handle, size)) = &mut item.preview {
                texture_handle.set(color_image, Default::default());
                *size = image_size;
            } else {
                item.preview = Some((
                    load_texture(format!("preview-{}", item.id), color_image),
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

    pub fn calculate_preview_size(&self, original_size: (u32, u32)) -> (u32, u32) {
        let (original_width, original_height) = original_size;
        let preview_height = self.layout_params.preview_height;
        let preview_width = original_width * preview_height / original_height.max(1);
        let preview_width = preview_width.clamp(
            self.layout_params.preview_min_width,
            self.layout_params.preview_max_width,
        );
        (preview_width, preview_height)
    }

    /// Called each time the switcher opens: clears the search and selects the
    /// window used before the current one.
    pub fn reset_selected_item(&mut self) {
        self.query.clear();
        self.refresh_visible();
        self.selected_item = self.visible.len().min(2).saturating_sub(1);
        self.hovered_item = None;
        self.needs_repaint = true;
    }

    pub fn get_selected_item_id(&self) -> Option<u32> {
        self.visible
            .get(self.selected_item)
            .map(|&index| self.items[index].id)
    }

    /// The window shown with number badge `number` (1-based), if any.
    pub fn get_numbered_item_id(&self, number: usize) -> Option<u32> {
        let index = number.checked_sub(1)?;
        self.visible.get(index).map(|&index| self.items[index].id)
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn push_query(&mut self, text: &str) {
        self.query.extend(text.chars().filter(|c| !c.is_control()));
        self.selected_item = 0;
        self.refresh_visible();
    }

    pub fn pop_query(&mut self) {
        if self.query.pop().is_some() {
            self.selected_item = 0;
            self.refresh_visible();
        }
    }

    pub fn select_next_item(&mut self) {
        if self.visible.is_empty() {
            return;
        }
        self.selected_item = (self.selected_item + 1) % self.visible.len();
        self.needs_repaint = true;
    }

    pub fn select_previous_item(&mut self) {
        if self.visible.is_empty() {
            return;
        }
        self.selected_item = (self.selected_item + self.visible.len() - 1) % self.visible.len();
        self.needs_repaint = true;
    }

    /// Moves the selection to the card above or below, picking the one whose
    /// center is horizontally closest.
    pub fn select_vertical(&mut self, down: bool) {
        let rects = &self.layout_computed.item_rects;
        let Some(current) = rects.get(self.selected_item) else {
            return;
        };
        let (cx, cy) = (current.center().x, current.center().y);
        let best = rects
            .iter()
            .enumerate()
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
            self.selected_item = index;
            self.needs_repaint = true;
        }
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

    pub fn mark_repainted(&mut self) {
        self.needs_repaint = false;
    }

    pub fn set_monitor_width(&mut self, width: u32) {
        self.monitor_width = width;
    }

    fn get_item_width(&self, item: &Item) -> u32 {
        let content_width = match item.preview {
            Some((_, [width, _])) => width as u32,
            _ => self.layout_params.preview_min_width,
        };
        content_width + self.layout_params.item_padding * 2
    }

    fn get_item_height(&self) -> u32 {
        let p = &self.layout_params;
        p.header_height + p.preview_height + p.item_padding * 2
    }

    fn get_window_max_width(&self) -> u32 {
        if self.layout_params.window_raw_max_width > 100 {
            return self.layout_params.window_raw_max_width;
        };

        let width = self.monitor_width * self.layout_params.window_raw_max_width / 100;
        if width > 0 { width } else { 99999 }
    }

    pub fn get_params(&self) -> &LayoutParams {
        &self.layout_params
    }

    /// Lays out the visible cards in centered rows. The window is sized for
    /// every open window, not just the matches, so it keeps its size while the
    /// user types a search.
    pub fn calculate_layout(&mut self) -> LayoutResult<'_> {
        let p = &self.layout_params;
        let available_row_width = self.get_window_max_width().saturating_sub(p.window_padding * 2);

        let all_widths: Vec<u32> = self.items.iter().map(|i| self.get_item_width(i)).collect();
        let visible_widths: Vec<u32> = self.visible.iter().map(|&i| all_widths[i]).collect();

        let (all_rows, all_longest) =
            pack_rows(&all_widths, available_row_width, p.items_horizontal_gap);
        let (rows, _) = pack_rows(&visible_widths, available_row_width, p.items_horizontal_gap);

        let content_width = all_longest.max(p.min_window_width.saturating_sub(p.window_padding * 2));
        let row_height = self.get_item_height();
        let header_height = p.search_height + p.items_vertical_gap + p.section_label_height;
        let rows_height = |count: usize| {
            count as u32 * row_height + (count as u32).saturating_sub(1) * p.items_vertical_gap
        };

        let window_width = content_width + p.window_padding * 2;
        let window_height = p.window_padding * 2
            + header_height
            + rows_height(all_rows.len().max(1));

        let padding = p.window_padding as f32;
        let search_rect = Rect::from_min_size(
            Pos2::new(padding, padding),
            Vec2::new(content_width as f32, p.search_height as f32),
        );
        let section_label_pos = Pos2::new(
            padding + 2.0,
            padding + (p.search_height + p.items_vertical_gap) as f32,
        );

        let mut item_rects = Vec::new();
        let mut y = padding + header_height as f32;
        for row in rows {
            let row_width: u32 = row.iter().sum::<u32>()
                + (row.len() as u32).saturating_sub(1) * p.items_horizontal_gap;
            let mut x = padding + (content_width - row_width) as f32 / 2.0;
            for item_width in row {
                item_rects.push(Rect::from_min_size(
                    Pos2::new(x, y),
                    Vec2::new(item_width as f32, row_height as f32),
                ));
                x += (item_width + p.items_horizontal_gap) as f32;
            }
            y += (row_height + p.items_vertical_gap) as f32;
        }

        self.layout_computed = LayoutComputed {
            window_height,
            window_width,
            search_rect,
            section_label_pos,
            item_rects,
        };

        LayoutResult {
            items: &self.items,
            visible: &self.visible,
            query: &self.query,
            selected_item: (!self.visible.is_empty()).then_some(self.selected_item),
            hovered_item: self.hovered_item,
            params: &self.layout_params,
            computed: &self.layout_computed,
        }
    }
}

/// Greedily packs widths into rows no wider than `max_width`. Returns the rows
/// and the width of the widest one.
fn pack_rows(widths: &[u32], max_width: u32, gap: u32) -> (Vec<Vec<u32>>, u32) {
    let mut rows: Vec<(Vec<u32>, u32)> = Vec::new();
    for &width in widths {
        if let Some((row, row_width)) = rows.last_mut()
            && *row_width + gap + width <= max_width
        {
            row.push(width);
            *row_width += gap + width;
            continue;
        }
        rows.push((vec![width], width));
    }
    let longest = rows.iter().map(|(_, w)| *w).max().unwrap_or(0);
    (rows.into_iter().map(|(row, _)| row).collect(), longest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(windows: &[(&str, &str)]) -> GuiState {
        let mut state = GuiState::default();
        for (id, (title, app_id)) in windows.iter().enumerate() {
            state.add_item(id as u32);
            state.update_item_title(id as u32, title.to_string());
            state.update_item_app_id(id as u32, app_id.to_string());
        }
        state
    }

    #[test]
    fn opening_selects_the_previous_window() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.reset_selected_item();
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    #[test]
    fn opening_with_one_window_selects_it() {
        let mut state = state_with(&[("only", "x")]);
        state.reset_selected_item();
        assert_eq!(state.get_selected_item_id(), Some(0));
    }

    #[test]
    fn search_matches_title_or_app_id_case_insensitively() {
        let mut state = state_with(&[
            ("Inbox - Mail", "thunderbird"),
            ("README.md", "org.gnome.TextEditor"),
            ("Discord", "brave-discord"),
        ]);
        state.reset_selected_item();
        state.push_query("TEXT");
        assert_eq!(state.get_selected_item_id(), Some(1));
        state.pop_query();
        state.pop_query();
        state.pop_query();
        state.pop_query();
        state.push_query("disc");
        assert_eq!(state.get_selected_item_id(), Some(2));
        assert_eq!(state.get_numbered_item_id(2), None);
    }

    #[test]
    fn search_with_no_match_selects_nothing() {
        let mut state = state_with(&[("a", "x")]);
        state.push_query("zzz");
        assert_eq!(state.get_selected_item_id(), None);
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
    fn selection_wraps_both_ways() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        state.reset_selected_item();
        state.select_next_item();
        assert_eq!(state.get_selected_item_id(), Some(0));
        state.select_previous_item();
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    #[test]
    fn window_size_ignores_the_search_filter() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        let before = {
            let layout = state.calculate_layout();
            (layout.computed.window_width, layout.computed.window_height)
        };
        state.push_query("a");
        let layout = state.calculate_layout();
        assert_eq!(
            (layout.computed.window_width, layout.computed.window_height),
            before
        );
        assert_eq!(layout.computed.item_rects.len(), 1);
    }

    #[test]
    fn rows_wrap_at_max_width() {
        let (rows, longest) = pack_rows(&[100, 100, 100], 250, 10);
        assert_eq!(rows, vec![vec![100, 100], vec![100]]);
        assert_eq!(longest, 210);
    }

    #[test]
    fn select_vertical_moves_between_rows() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.layout_params.window_raw_max_width = 400;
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
}
