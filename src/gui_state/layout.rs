//! Layout math for the six styles.

use super::*;

#[derive(Clone, Copy, PartialEq)]
enum ListLine {
    Heading(Section),
    /// Index into the entries.
    Row(usize),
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

impl GuiState {
    /// Grid card width for an item: thumbnail at `thumbnail_height`, between
    /// square and 2:1.
    fn grid_card_width(&self, item: &Item) -> u32 {
        let h = self.layout_params.thumbnail_height as f32;
        let thumb = (item.aspect() * h).clamp(h, h * 2.0);
        thumb.round() as u32 + self.layout_params.item_padding * 2
    }

    fn grid_card_height(&self) -> u32 {
        let p = &self.layout_params;
        p.header_height + p.thumbnail_height + p.item_padding * 2
    }

    fn get_window_max_width(&self) -> u32 {
        // Unbounded until a percentage has a monitor width to apply to.
        self.layout_params
            .window_max_width
            .resolve(self.monitor_width)
            .unwrap_or(u32::MAX)
    }

    fn content_max_width(&self) -> u32 {
        self.get_window_max_width()
            .saturating_sub(self.layout_params.window_padding * 2)
    }

    pub fn get_params(&self) -> &LayoutParams {
        &self.layout_params
    }

    /// Lays out the active style. The width depends on every open window, not
    /// just the search matches; the grid, icons and list get shorter as a
    /// search filters entries out.
    pub fn calculate_layout(&mut self) -> LayoutResult<'_> {
        let style = self.style();
        let mut computed = match style {
            Style::Grid => self.layout_grid(),
            Style::Icons => self.layout_icons(),
            Style::Strip => self.layout_strip(),
            Style::List => self.layout_list(),
            Style::Carousel | Style::Fan => self.layout_stage(),
        };
        computed.style = style;
        computed.full_height = computed.full_height.max(computed.window_height);
        computed.toolbar_rects = self.toolbar_rects(&computed);
        self.layout_computed = computed;

        LayoutResult {
            items: &self.items,
            entries: &self.entries,
            pinned: &self.pinned,
            closed: &self.closed,
            query: &self.query,
            selected_item: (!self.entries.is_empty()).then_some(self.selected_item),
            selection_position: self.selection_position,
            open_progress: self.open_progress,
            hovered_item: self.hovered_item,
            params: &self.layout_params,
            computed: &self.layout_computed,
        }
    }

    fn toolbar_width() -> f32 {
        ToolbarButton::ALL.len() as f32 * (metrics::TOOLBAR_BUTTON + metrics::TOOLBAR_GAP)
    }

    /// Search field (leaving room for the toolbar) and section label across
    /// the top. Returns them and where the content starts.
    fn header(&self, content_width: f32) -> (Rect, Pos2, f32) {
        let p = &self.layout_params;
        let padding = p.window_padding as f32;
        let search_rect = Rect::from_min_size(
            Pos2::new(padding, padding),
            Vec2::new(content_width - Self::toolbar_width() - 8.0, p.search_height as f32),
        );
        let label = Pos2::new(padding + 2.0, padding + (p.search_height + p.items_vertical_gap) as f32);
        let content_top = padding + (p.search_height + p.items_vertical_gap + p.section_label_height) as f32;
        (search_rect, label, content_top)
    }

    fn toolbar_rects(&self, computed: &LayoutComputed) -> Vec<(ToolbarButton, Rect)> {
        let padding = self.layout_params.window_padding as f32;
        let size = metrics::TOOLBAR_BUTTON;
        let y = match computed.search_rect {
            Some(search) => search.center().y - size / 2.0,
            None => padding,
        };
        let left = computed.window_width as f32 - padding - Self::toolbar_width() + metrics::TOOLBAR_GAP;
        ToolbarButton::ALL
            .into_iter()
            .enumerate()
            .map(|(i, button)| {
                let x = left + i as f32 * (size + metrics::TOOLBAR_GAP);
                (button, Rect::from_min_size(Pos2::new(x, y), Vec2::splat(size)))
            })
            .collect()
    }

    fn min_content_width(&self) -> u32 {
        self.layout_params
            .min_window_width
            .saturating_sub(self.layout_params.window_padding * 2)
    }

    /// Search header over sections of centered rows. Each section has a
    /// heading and rows of cells of one height. The width fits `all_entries`
    /// (everything, unfiltered) so it holds while `shown_entries` change with
    /// the search; the height fits `shown_entries`.
    fn rows_layout(
        &self,
        all_entries: &[Entry],
        shown_entries: &[Entry],
        width_of: &dyn Fn(Entry) -> u32,
        height_of: &dyn Fn(Section) -> u32,
        max_content_width: u32,
    ) -> LayoutComputed {
        let p = &self.layout_params;
        let gap = p.items_horizontal_gap;
        let sections_of = |entries: &[Entry]| -> Vec<(Section, Vec<u32>)> {
            let mut sections: Vec<(Section, Vec<u32>)> = Vec::new();
            for &entry in entries {
                match sections.last_mut() {
                    Some((section, widths)) if *section == entry.section() => widths.push(width_of(entry)),
                    _ => sections.push((entry.section(), vec![width_of(entry)])),
                }
            }
            // An empty switcher still shows the windows heading.
            if sections.is_empty() {
                sections.push((Section::Windows, Vec::new()));
            }
            sections
        };
        let all = sections_of(all_entries);
        let shown = sections_of(shown_entries);

        // (widest row, total height) of the sections once packed into rows.
        let measure = |sections: &[(Section, Vec<u32>)]| -> (u32, u32) {
            let mut widest = 0;
            let mut height = 0;
            for (index, (section, widths)) in sections.iter().enumerate() {
                let (rows, longest) = pack_rows(widths, max_content_width, gap);
                widest = widest.max(longest);
                let count = rows.len().max(1) as u32;
                height += p.section_label_height + count * height_of(*section) + (count - 1) * p.items_vertical_gap;
                if index > 0 {
                    height += p.items_vertical_gap + metrics::SECTION_GAP as u32;
                }
            }
            (widest, height)
        };
        // A filtered or re-ranked list can pack into a wider or taller set of
        // rows than the full one, so the window grows to hold either.
        let (all_width, all_height) = measure(&all);
        let (shown_width, shown_height) = measure(&shown);
        let content_width = all_width.max(shown_width).max(self.min_content_width());
        let (search_rect, label, _) = self.header(content_width as f32);

        let padding = p.window_padding as f32;
        let mut rects = Vec::new();
        let mut labels = Vec::new();
        let mut y = label.y;
        for (index, (section, widths)) in shown.iter().enumerate() {
            if index > 0 {
                y += metrics::SECTION_GAP;
            }
            labels.push((Pos2::new(label.x, y), *section));
            y += p.section_label_height as f32;
            let cell_height = height_of(*section);
            let (rows, _) = pack_rows(widths, max_content_width, gap);
            for row in rows {
                let row_width: u32 = row.iter().sum::<u32>() + (row.len() as u32).saturating_sub(1) * gap;
                let mut x = padding + content_width.saturating_sub(row_width) as f32 / 2.0;
                for width in row {
                    rects.push(Rect::from_min_size(
                        Pos2::new(x, y),
                        Vec2::new(width as f32, cell_height as f32),
                    ));
                    x += (width + gap) as f32;
                }
                y += (cell_height + p.items_vertical_gap) as f32;
            }
        }
        LayoutComputed {
            window_width: content_width + p.window_padding * 2,
            window_height: label.y as u32 + shown_height + p.window_padding,
            full_height: label.y as u32 + all_height + p.window_padding,
            search_rect: Some(search_rect),
            section_labels: labels,
            item_rects: rects,
            ..Default::default()
        }
    }

    fn layout_grid(&self) -> LayoutComputed {
        let [compact_w, compact_h] = metrics::COMPACT_CELL;
        let width_of = |entry: Entry| match entry {
            Entry::Window(i) => self.grid_card_width(&self.items[i]),
            _ => compact_w as u32,
        };
        let height_of = |section: Section| match section {
            Section::Windows => self.grid_card_height(),
            _ => compact_h as u32,
        };
        self.rows_layout(
            &self.entries_for(""),
            &self.entries,
            &width_of,
            &height_of,
            self.content_max_width(),
        )
    }

    fn layout_icons(&self) -> LayoutComputed {
        let [cell_w, cell_h] = metrics::ICON_CELL;
        let columns = metrics::ICON_COLUMNS;
        let launcher_width = columns * cell_w as u32 + (columns - 1) * self.layout_params.items_horizontal_gap;
        self.rows_layout(
            &self.entries_for(""),
            &self.entries,
            &|_| cell_w as u32,
            &|_| cell_h as u32,
            self.content_max_width().min(launcher_width),
        )
    }

    fn layout_strip(&self) -> LayoutComputed {
        let p = &self.layout_params;
        let cell = metrics::STRIP_CELL;
        let gap = metrics::STRIP_GAP;
        let padding = p.window_padding as f32;
        let per_row = (((self.content_max_width() as f32 + gap) / (cell + gap)) as u32)
            .clamp(1, metrics::STRIP_MAX_COLUMNS) as usize;
        let columns = self.items.len().clamp(1, per_row) as f32;
        let min_width = Self::toolbar_width() + 200.0;
        let content_width = (columns * cell + (columns - 1.0) * gap).max(min_width);
        let top = padding + metrics::TOOLBAR_BUTTON + 10.0;
        let rows = self.items.len().div_ceil(per_row).max(1) as f32;
        let grid_height = rows * cell + (rows - 1.0) * gap;

        let rects = (0..self.entries.len())
            .map(|index| {
                let row = index / per_row;
                let in_row = (self.entries.len() - row * per_row).min(per_row) as f32;
                let row_width = in_row * cell + (in_row - 1.0).max(0.0) * gap;
                let x0 = padding + (content_width - row_width) / 2.0;
                let col = (index % per_row) as f32;
                Rect::from_min_size(
                    Pos2::new(x0 + col * (cell + gap), top + row as f32 * (cell + gap)),
                    Vec2::splat(cell),
                )
            })
            .collect();
        let caption_top = top + grid_height + 10.0;
        LayoutComputed {
            window_width: (content_width + padding * 2.0) as u32,
            window_height: (caption_top + metrics::CAPTION_HEIGHT + padding) as u32,
            item_rects: rects,
            caption_rect: Some(Rect::from_min_size(
                Pos2::new(padding, caption_top),
                Vec2::new(content_width, metrics::CAPTION_HEIGHT),
            )),
            ..Default::default()
        }
    }

    /// The list's lines: a heading before each section when more than one
    /// section is listed, then one row per entry (its index in `entries`).
    fn list_lines(entries: &[Entry]) -> Vec<ListLine> {
        let multiple = entries.windows(2).any(|pair| pair[0].section() != pair[1].section());
        let mut lines = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if multiple && (index == 0 || entries[index - 1].section() != entry.section()) {
                lines.push(ListLine::Heading(entry.section()));
            }
            lines.push(ListLine::Row(index));
        }
        lines
    }

    fn layout_list(&mut self) -> LayoutComputed {
        let content_width = metrics::LIST_WIDTH
            .min(self.content_max_width() as f32)
            .max(metrics::LIST_MIN_WIDTH);
        let (search_rect, _, _) = self.header(content_width);
        let top = search_rect.max.y + 10.0;
        let max_height = metrics::LIST_MAX_ROWS as f32 * metrics::LIST_ROW;
        let height_of = |line: &ListLine| match line {
            ListLine::Heading(_) => metrics::LIST_HEADING,
            ListLine::Row(_) => metrics::LIST_ROW,
        };
        let span = |lines: &[ListLine]| lines.iter().map(height_of).sum::<f32>();

        let full_height = span(&Self::list_lines(&self.entries_for(""))).clamp(metrics::LIST_ROW, max_height);
        let lines = Self::list_lines(&self.entries);
        let shown_height = span(&lines).clamp(metrics::LIST_ROW, max_height);

        if let Some(selected) = lines.iter().position(|l| *l == ListLine::Row(self.selected_item)) {
            if selected < self.list_scroll {
                self.list_scroll = selected;
                if selected > 0 && matches!(lines[selected - 1], ListLine::Heading(_)) {
                    self.list_scroll -= 1;
                }
            }
            while span(&lines[self.list_scroll..=selected]) > max_height {
                self.list_scroll += 1;
            }
        }
        self.list_scroll = self.list_scroll.min(lines.len().saturating_sub(1));
        while self.list_scroll > 0 && span(&lines[self.list_scroll - 1..]) <= max_height {
            self.list_scroll -= 1;
        }

        let padding = self.layout_params.window_padding as f32;
        let mut rects = vec![Rect::NOTHING; self.entries.len()];
        let mut labels = Vec::new();
        let mut y = 0.0;
        for line in &lines[self.list_scroll..] {
            if y + height_of(line) > max_height {
                break;
            }
            match line {
                ListLine::Heading(section) => labels.push((Pos2::new(padding + 14.0, top + y + 6.0), *section)),
                ListLine::Row(index) => {
                    rects[*index] = Rect::from_min_size(
                        Pos2::new(padding, top + y),
                        Vec2::new(content_width, metrics::LIST_ROW - 4.0),
                    );
                }
            }
            y += height_of(line);
        }
        LayoutComputed {
            window_width: (content_width + padding * 2.0) as u32,
            window_height: (top + shown_height + padding) as u32,
            full_height: (top + full_height + padding) as u32,
            search_rect: Some(search_rect),
            section_labels: labels,
            item_rects: rects,
            ..Default::default()
        }
    }

    /// The stage width the carousel or fan needs for the open windows: room
    /// for the widest the group of cards gets as the selection moves along it.
    fn stage_width(&self) -> f32 {
        use metrics::*;
        let style = self.style();
        let beside = self.items.len().saturating_sub(1);
        let widest = (0..=beside)
            .map(|left| stage_extent(style, left as f32) + stage_extent(style, (beside - left) as f32))
            .fold(0.0, f32::max);
        let max = (self.content_max_width() as f32).clamp(STAGE_MIN_WIDTH, STAGE_MAX_WIDTH);
        (widest + 2.0 * STAGE_MARGIN).clamp(STAGE_MIN_WIDTH, max)
    }

    /// Carousel and fan: a stage sized for the windows, a dock of icons under
    /// it, then the selected window's title.
    fn layout_stage(&self) -> LayoutComputed {
        let padding = self.layout_params.window_padding as f32;
        let content_width = self.stage_width();
        let stage = Rect::from_min_size(
            Pos2::new(padding, padding + metrics::TOOLBAR_BUTTON + 4.0),
            Vec2::new(content_width, metrics::STAGE_HEIGHT),
        );

        let cell = metrics::DOCK_CELL;
        let gap = metrics::DOCK_GAP;
        let fit = (((content_width + gap) / (cell + gap)) as usize).max(1);
        let count = self.entries.len().min(fit);
        // Slide the dock so the selection stays in view when it can't show every window.
        let first = self
            .selected_item
            .saturating_sub(count / 2)
            .min(self.entries.len().saturating_sub(count));
        let dock_width = count as f32 * cell + count.saturating_sub(1) as f32 * gap;
        let dock_x = padding + (content_width - dock_width) / 2.0;
        let dock_y = stage.max.y + 12.0;
        let rects = (0..self.entries.len())
            .map(|index| {
                if index < first || index >= first + count {
                    return Rect::NOTHING;
                }
                Rect::from_min_size(
                    Pos2::new(dock_x + (index - first) as f32 * (cell + gap), dock_y),
                    Vec2::splat(cell),
                )
            })
            .collect();
        let caption_top = dock_y + cell + 8.0;
        LayoutComputed {
            window_width: (content_width + padding * 2.0) as u32,
            window_height: (caption_top + metrics::CAPTION_HEIGHT + padding) as u32,
            item_rects: rects,
            caption_rect: Some(Rect::from_min_size(
                Pos2::new(padding, caption_top),
                Vec2::new(content_width, metrics::CAPTION_HEIGHT),
            )),
            stage_rect: Some(stage),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui_state::test_support::*;

    #[test]
    fn searching_keeps_the_width_and_top_and_shrinks_sectioned_styles() {
        for style in Style::ALL {
            let mut state = state_with_sections(style);
            let before = state.calculate_layout().computed.clone_sizes();
            state.push_query("a");
            let layout = state.calculate_layout();
            let (width, height, full) = layout.computed.clone_sizes();
            assert_eq!((width, full), (before.0, before.2), "{style:?}");
            if style_has_sections(style) {
                assert!(height < before.1, "{style:?}: {height} not below {}", before.1);
            } else {
                assert_eq!(height, before.1, "{style:?}");
            }
            // Window "a" only; "y"/"Why" and "p" do not contain an "a".
            let shown = layout.computed.item_rects.iter().filter(|r| r.is_positive()).count();
            assert_eq!(shown, 1, "{style:?}");
            assert!(
                layout
                    .computed
                    .item_rects
                    .iter()
                    .filter(|r| r.is_positive())
                    .all(|r| r.max.y <= height as f32),
                "{style:?}"
            );
        }
    }

    #[test]
    fn a_reordered_search_result_stays_inside_the_window() {
        let mut state = state_with(&[("a", "a"), ("b", "b"), ("c", "c")]);
        state.layout_params.items_horizontal_gap = 0;
        state.layout_params.min_window_width = 0;
        let widths = [40, 10, 55];
        let width_of = |entry: Entry| match entry {
            Entry::Window(i) => widths[i],
            _ => 0,
        };
        let all = [Entry::Window(0), Entry::Window(1), Entry::Window(2)];
        // Packs as [40 55] [10]: a 95-wide row, where the full list's widest is 55.
        let shown = [Entry::Window(0), Entry::Window(2), Entry::Window(1)];
        let computed = state.rows_layout(&all, &shown, &width_of, &|_| 10, 100);
        for rect in &computed.item_rects {
            assert!(
                rect.min.x >= 0.0 && rect.max.x <= computed.window_width as f32,
                "{rect:?} in {}",
                computed.window_width
            );
        }
    }

    #[test]
    fn carousel_and_fan_grow_with_the_window_count_up_to_a_limit() {
        for style in [Style::Carousel, Style::Fan] {
            let width = |count: usize| {
                let mut state = state_with(&refs(&many(count)));
                state.set_style_override(Some(style));
                state.set_monitor_width(3440);
                state.calculate_layout().computed.window_width
            };
            let (one, three, twelve, forty) = (width(1), width(3), width(12), width(40));
            assert!(one < three && three < twelve, "{style:?}: {one} {three} {twelve}");
            assert!(three < 1200, "{style:?}: three windows need {three} px");
            assert_eq!(twelve, forty, "{style:?}: past the cards shown, the width holds");
        }
    }

    #[test]
    fn the_card_group_is_centered_on_the_stage() {
        for style in [Style::Carousel, Style::Fan] {
            assert_eq!(stage_focus_offset(style, 1, 0.0), 0.0, "{style:?}");
            assert_eq!(stage_focus_offset(style, 3, 1.0), 0.0, "{style:?}");
            let first = stage_focus_offset(style, 3, 0.0);
            assert!(first < 0.0, "{style:?}: the first card sits left of center");
            assert_eq!(stage_focus_offset(style, 3, 2.0), -first, "{style:?}");
            // The group never spills past the stage edges.
            let mut state = state_with(&refs(&many(3)));
            state.set_style_override(Some(style));
            state.set_monitor_width(3440);
            let half_stage = state.calculate_layout().computed.stage_rect.unwrap().width() / 2.0;
            for position in [0.0, 0.5, 1.0, 1.5, 2.0] {
                let offset = stage_focus_offset(style, 3, position);
                let left = offset - stage_extent(style, position);
                let right = offset + stage_extent(style, 2.0 - position);
                assert!(left >= -half_stage && right <= half_stage, "{style:?} at {position}");
            }
        }
    }

    #[test]
    fn every_style_keeps_items_and_toolbar_inside_the_window() {
        let windows = many(30);
        for style in Style::ALL {
            let mut state = state_with(&refs(&windows));
            for id in 0..4 {
                state.remove_item(100 + id);
            }
            for n in 0..4 {
                state.add_item(100 + n);
                state.update_item_app_id(100 + n, format!("closing{n}"));
                state.remove_item(100 + n);
            }
            state.set_pinned(
                (0..3)
                    .map(|n| PinnedApp::new(format!("pin{n}"), format!("Pinned {n}")))
                    .collect(),
            );
            state.set_style_override(Some(style));
            state.set_monitor_width(2560);
            state.reset_selected_item();
            for _ in 0..20 {
                state.select_next_item();
            }
            check_inside(&mut state, style);
            // And with the selection on the last entry of every kind.
            for _ in 0..40 {
                state.select_adjacent(true);
                check_inside(&mut state, style);
            }
        }
    }

    #[test]
    fn the_toolbar_lists_every_layout_then_the_gear() {
        let layouts: Vec<Style> = ToolbarButton::ALL
            .iter()
            .filter_map(|button| match button {
                ToolbarButton::Style(style) => Some(*style),
                ToolbarButton::Settings => None,
            })
            .collect();
        assert_eq!(layouts, Style::ALL);
        assert_eq!(ToolbarButton::ALL.last(), Some(&ToolbarButton::Settings));
    }

    #[test]
    fn the_gear_asks_for_settings_and_a_layout_button_asks_for_its_style() {
        assert_eq!(
            ToolbarButton::Settings.click_action(false),
            Some(ToolbarAction::OpenSettings)
        );
        // The gear is never "active", so it responds even when the flag is set.
        assert_eq!(
            ToolbarButton::Settings.click_action(true),
            Some(ToolbarAction::OpenSettings)
        );
        assert_eq!(
            ToolbarButton::Style(Style::Fan).click_action(false),
            Some(ToolbarAction::ChooseStyle(Style::Fan))
        );
        assert_eq!(ToolbarButton::Style(Style::Fan).click_action(true), None);
    }

    #[test]
    fn the_toolbar_fits_the_narrowest_window_with_the_widest_padding() {
        for style in Style::ALL {
            let mut state = state_with(&[("only", "app")]);
            let mut config = Config::default();
            config.window.padding = 100;
            config.window.max_width = 1;
            state.update_from_config(&config);
            state.set_style_override(Some(style));
            state.set_monitor_width(1280);
            check_inside(&mut state, style);
        }
    }

    fn check_inside(state: &mut GuiState, style: Style) {
        let layout = state.calculate_layout();
        let window = Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(
                layout.computed.window_width as f32,
                layout.computed.window_height as f32,
            ),
        );
        for rect in layout.computed.item_rects.iter().filter(|r| r.is_positive()) {
            assert!(window.contains_rect(*rect), "{style:?}: {rect:?} outside {window:?}");
        }
        assert_eq!(
            layout.computed.toolbar_rects.last().map(|(button, _)| *button),
            Some(ToolbarButton::Settings),
            "{style:?}: the gear is the last toolbar button"
        );
        for (_, rect) in &layout.computed.toolbar_rects {
            assert!(
                window.contains_rect(*rect),
                "{style:?}: toolbar {rect:?} outside {window:?}"
            );
            if let Some(search) = layout.computed.search_rect {
                assert!(!search.intersects(*rect), "{style:?}: toolbar overlaps search");
            }
        }
        let buttons = &layout.computed.toolbar_rects;
        for (i, (a, ra)) in buttons.iter().enumerate() {
            for (b, rb) in &buttons[i + 1..] {
                assert!(!ra.intersects(*rb), "{style:?}: {a:?} overlaps {b:?}");
            }
        }
        for (pos, _) in &layout.computed.section_labels {
            assert!(window.contains(*pos), "{style:?}: heading {pos:?} outside {window:?}");
        }
        let selected = layout.computed.item_rects[layout.selected_item.unwrap()];
        assert!(selected.is_positive(), "{style:?}: selection scrolled out of view");
    }

    #[test]
    fn rows_wrap_at_max_width() {
        let (rows, longest) = pack_rows(&[100, 100, 100], 250, 10);
        assert_eq!(rows, vec![vec![100, 100], vec![100]]);
        assert_eq!(longest, 210);
    }

    #[test]
    fn percent_width_does_not_wrap_rows_until_the_monitor_width_is_known() {
        let row_ys = |monitor_width| {
            let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z"), ("d", "w"), ("e", "v"), ("f", "u")]);
            state.set_style_override(Some(Style::Grid));
            state.layout_params.window_max_width = MaxWidth::Percent(30);
            state.layout_params.min_window_width = 0;
            state.set_monitor_width(monitor_width);
            state.calculate_layout();
            let mut ys: Vec<i32> = state
                .layout_computed
                .item_rects
                .iter()
                .map(|r| r.min.y as i32)
                .collect();
            ys.dedup();
            ys.len()
        };
        assert_eq!(row_ys(0), 1);
        assert!(row_ys(1000) > 1);
    }

    /// The selected carousel card is drawn 15% larger and shrinks to normal
    /// size as it moves one card away; its neighbors stay as visible.
    #[test]
    fn carousel_selected_card_is_larger_and_neighbors_stay_visible() {
        let w = 420.0 * 0.6 * 1.6 + 20.0;
        let half_width = |d: f32| carousel_card(d, 1.0).project(w / 2.0).0 - carousel_card(d, 1.0).project(0.0).0;
        assert!(
            (half_width(0.0) - 1.15 * w / 2.0).abs() < 0.5,
            "selected half width {}",
            half_width(0.0)
        );
        let (_, height_scale) = carousel_card(0.0, 1.0).project(0.0);
        assert!(
            (height_scale - 1.15).abs() < 0.001,
            "selected height scale {height_scale}"
        );
        assert_eq!(carousel_card(1.0, 1.0).grow, 1.0);
        assert_eq!(carousel_card(-2.0, 1.0).grow, 1.0);
        let halfway = carousel_card(0.5, 1.0).grow;
        assert!(halfway > 1.0 && halfway < 1.15, "halfway grow {halfway}");

        // How much of the right neighbor shows past the selected card's edge.
        let center_edge = carousel_card(0.0, 1.0).project(w / 2.0).0;
        let neighbor = carousel_card(1.0, 1.0);
        let neighbor_outer = neighbor.project(w / 2.0).0.max(neighbor.project(-w / 2.0).0);
        let visible = neighbor_outer - center_edge;
        assert!(visible > 0.55 * w, "neighbor shows {visible} of {w}");
    }

    #[test]
    fn sections_stack_pinned_windows_closed_down_the_grid() {
        let mut state = state_with_sections(Style::Grid);
        let layout = state.calculate_layout();
        let labels: Vec<Section> = layout.computed.section_labels.iter().map(|(_, s)| *s).collect();
        assert_eq!(labels, [Section::Pinned, Section::Windows, Section::Closed]);
        let ys: Vec<f32> = layout.computed.section_labels.iter().map(|(p, _)| p.y).collect();
        assert!(ys[0] < ys[1] && ys[1] < ys[2], "{ys:?}");
        let rects = &layout.computed.item_rects;
        assert!(rects[0].max.y <= rects[2].min.y, "pinned above windows");
        assert!(rects[4].max.y <= rects[5].min.y, "windows above closed");
    }

    #[test]
    fn list_width_follows_max_width_between_its_own_bounds() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        state.set_style_override(Some(Style::List));
        state.layout_params.window_padding = 20;
        for (max, window) in [(2000, 800), (600, 600), (200, 460)] {
            state.layout_params.window_max_width = MaxWidth::Pixels(max);
            let layout = state.calculate_layout();
            assert_eq!(layout.computed.window_width, window, "max width {max}");
            assert!(layout.computed.item_rects[1].max.x <= window as f32 - 20.0);
        }
    }

    #[test]
    fn list_scrolls_to_a_selection_in_the_closed_section() {
        let windows = many(14);
        let mut state = state_with(&refs(&windows));
        for id in [12, 13] {
            state.remove_item(id);
        }
        state.set_style_override(Some(Style::List));
        state.reset_selected_item();
        for _ in 0..12 {
            state.select_adjacent(true);
        }
        assert!(matches!(state.selected_entry(), Some(Entry::Closed(_))));
        let layout = state.calculate_layout();
        assert!(layout.computed.item_rects[layout.selected_item.unwrap()].is_positive());
        assert!(
            layout
                .computed
                .section_labels
                .iter()
                .any(|(_, s)| *s == Section::Closed)
        );
    }
}
