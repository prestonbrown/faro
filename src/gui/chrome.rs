//! What every style draws around its entries: the search field, toolbar, badges and highlights.

use super::*;

/// Marks a pinned app that has an open window: a short bar under its icon,
/// as docks do.
pub(super) fn draw_running_bar(painter: &Painter, icon: Rect, palette: Palette) {
    let size = Vec2::new((icon.width() * 0.45).max(10.0), 3.5);
    let bar = Rect::from_center_size(pos2(icon.center().x, icon.max.y + 4.0), size);
    painter.rect_filled(bar, size.y / 2.0, palette.accent);
}

pub(super) fn draw_badge(painter: &Painter, center: Pos2, number: usize, palette: Palette) {
    let badge = Rect::from_center_size(center, Vec2::splat(20.0));
    painter.rect_filled(badge, 4.0, palette.accent);
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        number.to_string(),
        bold(14.0),
        palette.on_accent,
    );
}

pub(super) fn draw_search(painter: &Painter, search: Rect, query: &str, palette: Palette) {
    painter.rect(
        search,
        8.0,
        palette.field,
        Stroke::new(1.5, palette.accent.gamma_multiply(0.85)),
        StrokeKind::Inside,
    );
    let font = FontId::proportional(18.0);
    let text_pos = Pos2::new(search.min.x + 14.0, search.center().y);
    let caret_x = if query.is_empty() {
        painter.text(text_pos, Align2::LEFT_CENTER, "Type to search", font, palette.text_dim);
        text_pos.x
    } else {
        painter
            .text(text_pos, Align2::LEFT_CENTER, query, font, palette.text)
            .max
            .x
            + 1.0
    };
    painter.line_segment(
        [
            pos2(caret_x, search.center().y - 11.0),
            pos2(caret_x, search.center().y + 11.0),
        ],
        Stroke::new(1.5, palette.text),
    );
}

/// Registers a click target for the entry at `position`; returns whether it
/// is hovered.
pub(super) fn item_target(
    ui: &Ui,
    ctx: &DrawCtx,
    layout: &LayoutResult,
    pointer: &mut PointerState,
    rect: Rect,
    position: usize,
) -> bool {
    let response = ui.interact(rect, Id::new(("entry", layout.entries[position])), Sense::click());
    if response.clicked()
        && let Some(activation) = layout.activation_at(position)
    {
        ctx.send(GuiEvent::Activate(activation));
    }
    if response.hovered() {
        pointer.hovered_item = Some(position);
        pointer.pointing = true;
    }
    response.hovered()
}

/// The selection highlight's rect, sliding between cards as the selection
/// position animates.
pub(super) fn highlight_rect(layout: &LayoutResult) -> Option<Rect> {
    let rects = &layout.computed.item_rects;
    let position = layout.selection_position.max(0.0);
    let (from, to) = (position.floor() as usize, position.ceil() as usize);
    let a = rects.get(from).filter(|r| r.is_positive())?;
    let b = rects.get(to).filter(|r| r.is_positive()).unwrap_or(a);
    let t = position - from as f32;
    Some(Rect::from_min_max(a.min.lerp(b.min, t), a.max.lerp(b.max, t)))
}

pub(super) fn draw_highlight_glow(painter: &Painter, rect: Rect, radius: f32, palette: Palette) {
    painter.add(
        Shadow {
            offset: [0, 0],
            blur: 18,
            spread: 1,
            color: palette.accent.gamma_multiply(0.45),
        }
        .as_shape(rect, radius),
    );
}

pub(super) fn draw_toolbar(
    ui: &Ui,
    painter: &Painter,
    layout: &LayoutResult,
    ctx: &DrawCtx,
    pointer: &mut PointerState,
) {
    let palette = ctx.palette;
    for (button, rect) in &layout.computed.toolbar_rects {
        let id = match button {
            ToolbarButton::Style(style) => Id::new(("style", *style as u8)),
            ToolbarButton::Settings => Id::new("settings"),
        };
        let response = ui.interact(*rect, id, Sense::click());
        let active = *button == ToolbarButton::Style(layout.computed.style);
        if response.hovered() {
            pointer.pointing = true;
        }
        let fill = if response.hovered() {
            palette.card_hover
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if active {
            Stroke::new(1.5, palette.accent)
        } else {
            Stroke::new(1.0, palette.card_border)
        };
        painter.rect(*rect, 7.0, fill, stroke, StrokeKind::Inside);
        let color = if active { palette.accent } else { palette.text_dim };
        match button {
            ToolbarButton::Style(style) => draw_style_glyph(painter, *style, rect.shrink(8.0), color),
            ToolbarButton::Settings => draw_gear_glyph(painter, rect.shrink(8.0), color),
        }
        if response.clicked()
            && let Some(action) = button.click_action(active)
        {
            ctx.send(action.into());
        }
    }
}

/// A gear: a ring with eight teeth and a hub.
fn draw_gear_glyph(painter: &Painter, r: Rect, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let center = r.center();
    let radius = r.width().min(r.height()) / 2.0;
    painter.circle_stroke(center, radius * 0.62, stroke);
    painter.circle_stroke(center, radius * 0.24, stroke);
    for tooth in 0..8 {
        let a = tooth as f32 * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(a.cos(), a.sin());
        painter.line_segment(
            [center + dir * radius * 0.62, center + dir * radius],
            Stroke::new(2.2, color),
        );
    }
}

/// A small line drawing of each style for its toolbar button.
fn draw_style_glyph(painter: &Painter, style: Style, r: Rect, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let cell = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_min_size(
            pos2(r.min.x + x * r.width(), r.min.y + y * r.height()),
            Vec2::new(w * r.width(), h * r.height()),
        )
    };
    match style {
        Style::Grid => {
            for (x, y) in [(0.0, 0.0), (0.55, 0.0), (0.0, 0.55), (0.55, 0.55)] {
                painter.rect_stroke(cell(x, y, 0.45, 0.45), 1.5, stroke, StrokeKind::Inside);
            }
        }
        Style::Icons => {
            for (x, y) in [
                (0.15, 0.25),
                (0.5, 0.25),
                (0.85, 0.25),
                (0.15, 0.75),
                (0.5, 0.75),
                (0.85, 0.75),
            ] {
                painter.circle_filled(pos2(r.min.x + x * r.width(), r.min.y + y * r.height()), 1.9, color);
            }
        }
        Style::Strip => {
            for x in [0.0, 0.36, 0.72] {
                painter.rect_stroke(cell(x, 0.3, 0.28, 0.4), 1.5, stroke, StrokeKind::Inside);
            }
        }
        Style::List => {
            for y in [0.15, 0.5, 0.85] {
                let y = r.min.y + y * r.height();
                painter.circle_filled(pos2(r.min.x + 1.5, y), 1.5, color);
                painter.line_segment([pos2(r.min.x + 5.0, y), pos2(r.max.x, y)], stroke);
            }
        }
        Style::Carousel => {
            painter.rect_stroke(cell(0.28, 0.1, 0.44, 0.8), 1.5, stroke, StrokeKind::Inside);
            for (inner, outer) in [(0.2, 0.0), (0.8, 1.0)] {
                let (xi, xo) = (r.min.x + inner * r.width(), r.min.x + outer * r.width());
                painter.line_segment(
                    [
                        pos2(xi, r.min.y + 0.25 * r.height()),
                        pos2(xo, r.min.y + 0.15 * r.height()),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        pos2(xi, r.min.y + 0.75 * r.height()),
                        pos2(xo, r.min.y + 0.85 * r.height()),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        pos2(xo, r.min.y + 0.15 * r.height()),
                        pos2(xo, r.min.y + 0.85 * r.height()),
                    ],
                    stroke,
                );
            }
        }
        Style::Fan => {
            let pivot = pos2(r.center().x, r.max.y + r.height() * 0.6);
            for angle in [-24.0f32, 0.0, 24.0] {
                let a = angle.to_radians();
                let map = |p: Pos2| {
                    let v = p - pivot;
                    pivot + Vec2::new(v.x * a.cos() - v.y * a.sin(), v.x * a.sin() + v.y * a.cos())
                };
                let card = Rect::from_center_size(
                    pos2(r.center().x, r.min.y + r.height() * 0.42),
                    Vec2::new(r.width() * 0.42, r.height() * 0.8),
                );
                painter.add(warped_outline(card, 1.5, &map, stroke));
            }
        }
    }
}
