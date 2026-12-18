use std::fmt::Debug;

use crate::{
    config_worker::Config, gui_state::GuiState, icon_helper::IconWorker,
    image_resizer::ImageResizer, theme,
};
use egui::{
    Align2, ClippedPrimitive, Color32, ColorImage, Context, CornerRadius, CursorIcon, Event,
    FontFamily, FontId, FullOutput, Id, Image, Pos2, RawInput, Rect, Sense, Shadow, Stroke,
    StrokeKind, TextureHandle, TexturesDelta, Vec2,
    ahash::{HashMap, HashMapExt},
    text::{LayoutJob, TextFormat, TextWrapping},
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

pub enum GuiEvent {
    ItemClicked(u32),
    CloseClicked(u32),
    Dismissed,
}

pub struct Gui {
    egui_ctx: Context,

    state: GuiState,
    cursor_icon: CursorIcon,
    /// Scale every egui frame is laid out at, so frames built for input handling
    /// never flip the font atlas between scales.
    pixels_per_point: f32,
    /// Texture changes from frames whose paint output was discarded; the renderer
    /// needs them all or its copy of the atlas drifts.
    pending_textures: TexturesDelta,
    icons: HashMap<String, TextureHandle>,

    icon_resizer: ImageResizer<String>,
    icon_worker: IconWorker,

    event_tx: UnboundedSender<GuiEvent>,
    event_rx: UnboundedReceiver<GuiEvent>,
}

impl Debug for Gui {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gui").finish()
    }
}

impl Gui {
    pub fn new(config: &Config) -> Self {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let context = Context::default();
        theme::install_system_font(&context);

        let mut gui = Self {
            egui_ctx: context,
            state: Default::default(),
            cursor_icon: CursorIcon::Default,
            pixels_per_point: 1.0,
            pending_textures: TexturesDelta::default(),
            icons: HashMap::new(),
            icon_resizer: ImageResizer::new(),
            icon_worker: IconWorker::new(),
            event_rx,
            event_tx,
        };
        gui.update_from_config(config);
        gui
    }

    pub fn update_from_config(&mut self, config: &Config) {
        self.state.update_from_config(config);
    }

    pub async fn recv(&mut self) -> Option<GuiEvent> {
        loop {
            tokio::select! {
                Some(event) = self.event_rx.recv() => return event.into(),
                Some((app_id, icon_image)) = self.icon_worker.recv() => {
                    let icon_size = self.state.get_params().icon_size;
                    self.icon_resizer.resize_image(app_id, icon_image, (icon_size, icon_size));
                }
                Some((app_id, icon_image)) = self.icon_resizer.recv() => {
                    let image_size = [icon_image.width() as usize, icon_image.height() as usize];
                    let color_image = ColorImage::from_rgba_unmultiplied(image_size, icon_image.buffer());

                    let texture_handle = self.egui_ctx
                        .load_texture(&app_id, color_image, Default::default());
                    self.icons.insert(app_id, texture_handle);
                }
            };
        }
    }

    pub fn add_item(&mut self, id: u32) {
        self.state.add_item(id);
    }

    pub fn update_item_title(&mut self, id: u32, new_title: String) {
        self.state.update_item_title(id, new_title);
    }
    pub fn update_item_app_id(&mut self, id: u32, new_app_id: String) {
        if !self.icons.contains_key(&new_app_id) {
            self.icon_worker.get_icon(&new_app_id);
        }
        self.state.update_item_app_id(id, new_app_id);
    }
    pub fn signal_item_activation(&mut self, id: u32) {
        self.state.signal_item_activation(id);
    }
    pub fn remove_item(&mut self, id: u32) {
        self.state.remove_item(id);
    }
    pub fn get_first_item_id(&self) -> Option<u32> {
        self.state.get_first_item_id()
    }
    pub fn update_item_preview(&mut self, id: u32, preview_rgba: &[u8], preview_width: u32) {
        self.state.update_item_preview(
            id,
            (preview_rgba, preview_width as usize),
            |name, color_image| {
                self.egui_ctx
                    .load_texture(name, color_image, Default::default())
            },
        );
    }

    pub fn reset_selected_item(&mut self) {
        self.state.reset_selected_item();
    }

    pub fn get_selected_item_id(&self) -> Option<u32> {
        self.state.get_selected_item_id()
    }

    pub fn item_preview_size(&self, id: u32) -> Option<[usize; 2]> {
        self.state.item_preview_size(id)
    }

    pub fn calculate_preview_size(&self, current_size: (u32, u32)) -> (u32, u32) {
        self.state.calculate_preview_size(current_size)
    }

    pub fn select_previous_item(&mut self) {
        self.state.select_previous_item()
    }

    pub fn select_next_item(&mut self) {
        self.state.select_next_item()
    }

    pub fn corner_radius(&self) -> f32 {
        self.state.get_params().window_corner_radius
    }

    pub fn blur(&self) -> bool {
        self.state.get_params().blur
    }

    pub fn handle_events(&mut self, events: Vec<Event>) {
        for event in &events {
            match event {
                Event::Text(text) => {
                    // With an empty search, 1-9 jump straight to the numbered window.
                    if self.state.query().is_empty()
                        && let Some(number) = text.parse::<usize>().ok().filter(|n| (1..=9).contains(n))
                    {
                        if let Some(id) = self.state.get_numbered_item_id(number) {
                            self.event_tx.send(GuiEvent::ItemClicked(id)).unwrap();
                        }
                        continue;
                    }
                    self.state.push_query(text);
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => match key {
                    egui::Key::Tab if modifiers.shift => self.state.select_previous_item(),
                    egui::Key::Tab | egui::Key::ArrowRight => self.state.select_next_item(),
                    egui::Key::ArrowLeft => self.state.select_previous_item(),
                    egui::Key::ArrowDown => self.state.select_vertical(true),
                    egui::Key::ArrowUp => self.state.select_vertical(false),
                    egui::Key::Backspace => self.state.pop_query(),
                    egui::Key::Enter => {
                        if let Some(id) = self.state.get_selected_item_id() {
                            self.event_tx.send(GuiEvent::ItemClicked(id)).unwrap();
                        }
                    }
                    egui::Key::Escape => self.event_tx.send(GuiEvent::Dismissed).unwrap(),
                    _ => (),
                },
                _ => (),
            }
        }

        let raw_input = RawInput {
            events,
            focused: true,
            ..Default::default()
        };
        self.build_ui(raw_input);
    }

    pub fn get_window_dimensions(&mut self) -> (u32, u32) {
        let layout = self.state.calculate_layout();
        (layout.computed.window_width, layout.computed.window_height)
    }

    pub fn set_monitor_width(&mut self, width: u32) {
        self.state.set_monitor_width(width);
    }

    fn build_ui(&mut self, mut raw_input: RawInput) -> FullOutput {
        raw_input.viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                native_pixels_per_point: Some(self.pixels_per_point),
                ..Default::default()
            },
        );
        let layout = self.state.calculate_layout();
        let p = layout.params;
        let palette = p.palette;
        let mut hovered_item_updated = None;
        let mut close_hovered = false;

        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            let painter = ui.painter().clone();
            let window_rect = Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(
                    layout.computed.window_width as f32,
                    layout.computed.window_height as f32,
                ),
            );

            // Panel: translucent fill over the compositor blur, hairline border.
            painter.rect(
                window_rect.shrink(0.5),
                p.window_corner_radius,
                palette.panel,
                Stroke::new(1.0, palette.panel_border),
                StrokeKind::Inside,
            );

            // Search field. It always has focus: typing filters right away.
            let search = layout.computed.search_rect;
            painter.rect(
                search,
                8.0,
                palette.field,
                Stroke::new(1.5, palette.accent.gamma_multiply(0.85)),
                StrokeKind::Inside,
            );
            let text_font = FontId::proportional(18.0);
            let text_pos = Pos2::new(search.min.x + 14.0, search.center().y);
            let caret_x = if layout.query.is_empty() {
                painter.text(text_pos, Align2::LEFT_CENTER, "Type to search", text_font.clone(), palette.text_dim);
                text_pos.x
            } else {
                painter
                    .text(text_pos, Align2::LEFT_CENTER, layout.query, text_font.clone(), palette.text)
                    .max
                    .x
                    + 1.0
            };
            painter.line_segment(
                [
                    Pos2::new(caret_x, search.center().y - 10.0),
                    Pos2::new(caret_x, search.center().y + 10.0),
                ],
                Stroke::new(1.5, palette.text),
            );

            let label = if layout.visible.is_empty() {
                "No matching windows"
            } else if layout.query.is_empty() {
                "Open windows"
            } else {
                "Matching windows"
            };
            painter.text(
                layout.computed.section_label_pos,
                Align2::LEFT_TOP,
                label,
                FontId::new(17.0, FontFamily::Name("bold".into())),
                palette.text,
            );

            for (position, (rect, &item_index)) in layout
                .computed
                .item_rects
                .iter()
                .zip(layout.visible)
                .enumerate()
            {
                let item = &layout.items[item_index];
                let rect = *rect;
                let selected = layout.selected_item == Some(position);
                let hovered = layout.hovered_item == Some(position);

                let response = ui.interact(rect, Id::new(("card", item.id)), Sense::click());
                if response.hovered() {
                    hovered_item_updated = Some(position);
                }

                if selected {
                    painter.add(
                        Shadow {
                            offset: [0, 0],
                            blur: 18,
                            spread: 1,
                            color: palette.accent.gamma_multiply(0.45),
                        }
                        .as_shape(rect, p.item_corner_radius),
                    );
                }
                let (fill, stroke) = if selected {
                    (palette.card_hover, Stroke::new(p.item_stroke as f32, palette.accent))
                } else if hovered {
                    (palette.card_hover, Stroke::new(1.0, palette.text_dim.gamma_multiply(0.6)))
                } else {
                    (palette.card, Stroke::new(1.0, palette.card_border))
                };
                painter.rect(rect, p.item_corner_radius, fill, stroke, StrokeKind::Inside);

                let inner = rect.shrink(p.item_padding as f32);
                let header = Rect::from_min_size(inner.min, Vec2::new(inner.width(), p.header_height as f32));
                let mut x = header.min.x + 2.0;

                if position < 9 {
                    let badge = Rect::from_center_size(
                        Pos2::new(x + 10.0, header.center().y - 2.0),
                        Vec2::splat(20.0),
                    );
                    painter.rect_filled(badge, 4.0, palette.accent);
                    painter.text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        (position + 1).to_string(),
                        FontId::new(14.0, FontFamily::Name("bold".into())),
                        palette.on_accent,
                    );
                    x = badge.max.x + 8.0;
                }

                let icon_size = p.icon_size as f32;
                if let Some(icon) = self.icons.get(item.get_app_id()) {
                    let icon_rect = Rect::from_center_size(
                        Pos2::new(x + icon_size / 2.0, header.center().y - 2.0),
                        Vec2::splat(icon_size),
                    );
                    Image::from_texture((icon.id(), icon_rect.size())).paint_at(ui, icon_rect);
                    x = icon_rect.max.x + 8.0;
                }

                let close_size = 22.0;
                let title_right = if selected { header.max.x - close_size - 6.0 } else { header.max.x };
                let title = ellipsized(
                    item.get_title(),
                    FontId::proportional(16.0),
                    palette.text,
                    (title_right - x).max(0.0),
                );
                let galley = ui.fonts_mut(|fonts| fonts.layout_job(title));
                painter.galley(
                    Pos2::new(x, header.center().y - 2.0 - galley.size().y / 2.0),
                    galley,
                    palette.text,
                );

                if selected {
                    let close_rect = Rect::from_center_size(
                        Pos2::new(header.max.x - close_size / 2.0, header.center().y - 2.0),
                        Vec2::splat(close_size),
                    );
                    let close = ui.interact(close_rect, Id::new(("close", item.id)), Sense::click());
                    if close.hovered() {
                        close_hovered = true;
                        painter.rect_filled(close_rect, 4.0, palette.text_dim.gamma_multiply(0.35));
                    }
                    let c = close_rect.center();
                    let arm = 5.5;
                    let stroke = Stroke::new(1.6, palette.text);
                    painter.line_segment([c + Vec2::new(-arm, -arm), c + Vec2::new(arm, arm)], stroke);
                    painter.line_segment([c + Vec2::new(-arm, arm), c + Vec2::new(arm, -arm)], stroke);
                    if close.clicked() {
                        self.event_tx.send(GuiEvent::CloseClicked(item.id)).unwrap();
                    } else if response.clicked() {
                        self.event_tx.send(GuiEvent::ItemClicked(item.id)).unwrap();
                    }
                } else if response.clicked() {
                    self.event_tx.send(GuiEvent::ItemClicked(item.id)).unwrap();
                }

                let thumb_area = Rect::from_min_max(
                    Pos2::new(inner.min.x, header.max.y),
                    inner.max,
                );
                if let Some((handle, [width, height])) = item.get_preview() {
                    let size = Vec2::new(*width as f32, *height as f32);
                    let thumb = Rect::from_center_size(thumb_area.center(), size);
                    Image::from_texture((handle.id(), size))
                        .corner_radius(CornerRadius::same(p.preview_corner_radius as u8))
                        .paint_at(ui, thumb);
                } else {
                    painter.rect_filled(thumb_area, p.preview_corner_radius, palette.field);
                    if let Some(icon) = self.icons.get(item.get_app_id()) {
                        let icon_rect = Rect::from_center_size(thumb_area.center(), Vec2::splat(48.0));
                        Image::from_texture((icon.id(), icon_rect.size())).paint_at(ui, icon_rect);
                    }
                }
            }
        });

        self.cursor_icon = if hovered_item_updated.is_some() || close_hovered {
            CursorIcon::PointingHand
        } else {
            CursorIcon::Default
        };

        self.state.set_hovered_item(hovered_item_updated);

        self.pending_textures
            .append(std::mem::take(&mut full_output.textures_delta));
        full_output
    }

    pub fn needs_repaint(&self) -> bool {
        self.state.needs_repaint()
    }

    pub fn get_cursor_icon(&mut self) -> &CursorIcon {
        &self.cursor_icon
    }

    pub fn get_output(
        &mut self,
        width: f32,
        height: f32,
        pixels_per_point: f32,
    ) -> (TexturesDelta, Vec<ClippedPrimitive>) {
        // `width`/`height` are logical points; rasterization happens at `pixels_per_point`.
        self.pixels_per_point = pixels_per_point;
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
            )),
            focused: true,
            ..Default::default()
        };

        let full_output = self.build_ui(raw_input);
        let primitives = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);

        self.state.mark_repainted();
        (std::mem::take(&mut self.pending_textures), primitives)
    }
}

/// A single-line layout job that ends in an ellipsis when wider than `max_width`.
fn ellipsized(text: &str, font: FontId, color: Color32, max_width: f32) -> LayoutJob {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.wrap = TextWrapping {
        max_width,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    job
}
