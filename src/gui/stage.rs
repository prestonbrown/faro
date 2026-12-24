//! Drawing for the 3D styles: carousel and fan.

use super::*;
use crate::gui_state::{StagePass, stage_passes};

/// The row of icons under the carousel and fan.
fn draw_dock(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if !rect.is_positive() {
            continue;
        }
        if item_target(ui, ctx, layout, pointer, *rect, position) {
            painter.rect_filled(*rect, 10.0, palette.card_hover);
        }
    }
    draw_cell_highlight(painter, layout, palette, 12.0);
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if let (true, Some(item)) = (rect.is_positive(), layout.window(position)) {
            let icon = Rect::from_center_size(rect.center(), Vec2::splat(metrics::DOCK_ICON));
            paint_icon_or_initial(ui, painter, ctx, item, icon);
        }
    }
}

/// A card drawn through `map` from its flat coordinates: background, title
/// row and thumbnail. `title_angle` is `Some` when text can be drawn (flat or
/// only rotated); perspective-skewed cards skip the title.
struct CardSpec<'a> {
    item: &'a Item,
    size: Vec2,
    header: f32,
    tint: Color32,
    title_angle: Option<f32>,
    title_opacity: f32,
    title_scale: f32,
    badge: Option<usize>,
    age: String,
    /// The mapping is affine (a fan card), so flat grids draw it exactly.
    affine: bool,
}

impl CardSpec<'_> {
    /// `columns` segments across for perspective cards; affine cards need none.
    fn grid(&self, columns: usize) -> Grid {
        if self.affine { Grid::FLAT } else { Grid::across(columns) }
    }
}

const STAGE_RADIUS: f32 = 12.0;

fn stage_card_size(item: &Item, thumb_height: f32, header: f32, pad: f32) -> Vec2 {
    let thumb_width = thumb_height * item.aspect().clamp(metrics::MIN_ASPECT, metrics::MAX_ASPECT);
    Vec2::new(thumb_width + pad * 2.0, header + thumb_height + pad)
}

fn draw_warped_card(ui: &Ui, painter: &Painter, ctx: &DrawCtx, spec: &CardSpec, map: &dyn Fn(Pos2) -> Pos2) {
    let palette = ctx.palette;
    let local = Rect::from_min_size(Pos2::ZERO, spec.size);
    let pad = 10.0;
    let card_color = tint(palette.card_hover, spec.tint);
    painter.add(Shape::mesh(warped_rounded_rect(
        local,
        STAGE_RADIUS,
        Fill::Solid(card_color),
        map,
        spec.grid(12),
    )));

    let thumb_local = Rect::from_min_max(pos2(pad, spec.header), pos2(spec.size.x - pad, spec.size.y - pad));
    match spec.item.get_preview() {
        Some((handle, _)) => {
            let fill = Fill::Texture {
                id: handle.id(),
                uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                tint: spec.tint,
            };
            painter.add(Shape::mesh(warped_rounded_rect(
                thumb_local,
                6.0,
                fill,
                map,
                spec.grid(16),
            )));
        }
        None => {
            painter.add(Shape::mesh(warped_rounded_rect(
                thumb_local,
                6.0,
                Fill::Solid(tint(palette.field, spec.tint)),
                map,
                spec.grid(6),
            )));
            if let Some(icon) = ctx.icon(spec.item) {
                let icon_local = Rect::from_center_size(thumb_local.center(), Vec2::splat(thumb_local.height() * 0.35));
                let fill = Fill::Texture {
                    id: icon.id(),
                    uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    tint: spec.tint,
                };
                painter.add(Shape::mesh(warped_rounded_rect(
                    icon_local,
                    0.0,
                    fill,
                    map,
                    spec.grid(4),
                )));
            }
        }
    }

    // Header: badge, icon, title, age; all placed through the same mapping.
    let mut x = pad + 2.0;
    let row_y = spec.header / 2.0;
    if let Some(number) = spec.badge {
        let badge = Rect::from_center_size(pos2(x + 10.0, row_y), Vec2::splat(20.0));
        painter.add(Shape::mesh(warped_rounded_rect(
            badge,
            4.0,
            Fill::Solid(tint(palette.accent, spec.tint)),
            map,
            spec.grid(2),
        )));
        if let Some(angle) = spec.title_angle {
            let job = text_job(
                &number.to_string(),
                bold(14.0 * spec.title_scale),
                palette.on_accent,
                40.0,
                1,
                Align::LEFT,
            );
            let mut painter = painter.clone();
            painter.multiply_opacity(spec.title_opacity);
            place_text(ui, &painter, job, map(badge.center()), angle, true);
        }
        x += 28.0;
    }
    if let Some(icon) = ctx.icon(spec.item) {
        let icon_local = Rect::from_min_size(pos2(x, row_y - 10.0), Vec2::splat(20.0));
        let fill = Fill::Texture {
            id: icon.id(),
            uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint: spec.tint,
        };
        painter.add(Shape::mesh(warped_rounded_rect(
            icon_local,
            0.0,
            fill,
            map,
            spec.grid(2),
        )));
        x += 28.0;
    }
    let Some(angle) = spec.title_angle else { return };
    let mut painter = painter.clone();
    painter.multiply_opacity(spec.title_opacity);
    let painter = &painter;
    let mut right = spec.size.x - pad;
    if !spec.age.is_empty() {
        let job = text_job(
            &spec.age,
            FontId::proportional(13.0 * spec.title_scale),
            tint(palette.text_dim, spec.tint),
            80.0,
            1,
            Align::LEFT,
        );
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let width = galley.size().x / spec.title_scale;
        right -= width + 8.0;
        let anchor = map(pos2(right + 8.0, row_y - galley.size().y / spec.title_scale / 2.0));
        painter.add(TextShape::new(anchor, galley, palette.text_dim).with_angle(angle));
    }
    let job = text_job(
        spec.item.get_title(),
        FontId::proportional(16.0 * spec.title_scale),
        tint(palette.text, spec.tint),
        ((right - x) * spec.title_scale).max(0.0),
        1,
        Align::LEFT,
    );
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let anchor = map(pos2(x, row_y - galley.size().y / spec.title_scale / 2.0));
    painter.add(TextShape::new(anchor, galley, palette.text).with_angle(angle));
}

/// Paints text with its top-left (or center, if `centered`) at `at`, rotated by `angle`.
fn place_text(ui: &Ui, painter: &Painter, job: LayoutJob, at: Pos2, angle: f32, centered: bool) {
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let offset = if centered { galley.size() / 2.0 } else { Vec2::ZERO };
    let rotated = Vec2::new(
        offset.x * angle.cos() - offset.y * angle.sin(),
        offset.x * angle.sin() + offset.y * angle.cos(),
    );
    painter.add(TextShape::new(at - rotated, galley, Color32::WHITE).with_angle(angle));
}

/// Multiplies a color by a gray/alpha tint.
fn tint(color: Color32, tint: Color32) -> Color32 {
    color * tint
}

/// Brightness and opacity for a card `distance` slots from the selection.
fn depth_tint(distance: f32, fade_from: f32, fade_over: f32) -> Color32 {
    let d = distance.abs();
    let light = 1.0 - 0.32 * d.min(1.0) - 0.06 * (d - 1.0).max(0.0);
    let alpha = (1.0 - (d - fade_from).max(0.0) / fade_over).clamp(0.0, 1.0);
    let l = (light.clamp(0.3, 1.0) * alpha * 255.0) as u8;
    Color32::from_rgba_premultiplied(l, l, l, (alpha * 255.0) as u8)
}

/// The painter for one drawing of a card with these screen `bounds`. A second drawing covers only its share of
/// the overlap with the card before, whose bounds are `before`; this drawing's bounds take their place.
fn pass_painter(painter: &Painter, over: Option<f32>, bounds: Rect, before: &mut Rect) -> Painter {
    let before = std::mem::replace(before, bounds);
    let Some(share) = over else { return painter.clone() };
    let mut clip = painter.clip_rect();
    if bounds.center().x < before.center().x {
        clip.max.x = clip.max.x.min(egui::lerp(before.min.x..=bounds.max.x, share));
    } else {
        clip.min.x = clip.min.x.max(egui::lerp(before.max.x..=bounds.min.x, share));
    }
    painter.with_clip_rect(clip)
}

/// Registers a click target over a mapped card's bounding box.
fn stage_target(
    ui: &Ui,
    ctx: &DrawCtx,
    layout: &LayoutResult,
    pointer: &mut PointerState,
    corners: [Pos2; 4],
    position: usize,
) {
    let rect = Rect::from_points(&corners);
    item_target(ui, ctx, layout, pointer, rect, position);
}

pub(super) fn draw_carousel(
    ui: &Ui,
    painter: &Painter,
    layout: &LayoutResult,
    ctx: &DrawCtx,
    pointer: &mut PointerState,
) {
    let Some(stage) = layout.computed.stage_rect else {
        return;
    };
    let palette = ctx.palette;
    let header = metrics::CAROUSEL_HEADER;
    let pad = metrics::CARD_PAD;
    let thumb_height = stage.height() * metrics::CAROUSEL_THUMB;
    let spread = ease_out_cubic(layout.open_progress);
    let offset = stage_focus_offset(Style::Carousel, layout.entries.len(), layout.selection_position) * spread;
    let center = pos2(stage.center().x + offset, stage.min.y + stage.height() * 0.43);
    let stage_painter = painter.with_clip_rect(stage.expand(4.0));

    let reach = metrics::CAROUSEL_SIDE_CARDS as f32 + 1.0;
    let mut before = Rect::NOTHING;
    for StagePass { position, over } in stage_passes(layout.selection_position, layout.entries.len(), reach) {
        let Some(item) = layout.window(position) else { continue };
        let d = position as f32 - layout.selection_position;
        // Neighbors tuck in beside the center card; further ones stack behind them.
        let card = carousel_card(d, spread);
        let size = stage_card_size(item, thumb_height, header, pad);
        let project = |p: Pos2, mirror: bool| {
            let u = p.x - size.x / 2.0;
            let v = if mirror { size.y + (size.y - p.y) } else { p.y } - size.y / 2.0;
            let (x, scale) = card.project(u);
            center + Vec2::new(x, v * scale)
        };
        let map = |p: Pos2| project(p, false);
        let local = Rect::from_min_size(Pos2::ZERO, size);
        let corners = [
            map(local.left_top()),
            map(local.right_top()),
            map(local.right_bottom()),
            map(local.left_bottom()),
        ];
        let stage_painter = pass_painter(&stage_painter, over, Rect::from_points(&corners), &mut before);
        // Titles are drawn flat, so they fade out before the card has turned enough to show it.
        let title_opacity: f32 = 1.0 - d.abs() / 0.15;

        // Reflection: the card mirrored below itself, fading out.
        if over.is_none()
            && let Some((handle, _)) = item.get_preview()
        {
            let mirror = |p: Pos2| project(p, true);
            let thumb_local = Rect::from_min_max(pos2(pad, header), pos2(size.x - pad, size.y - pad));
            let fill = Fill::Texture {
                id: handle.id(),
                uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                tint: depth_tint(d, 3.5, 3.0),
            };
            let mut mesh = warped_rounded_rect(thumb_local, 6.0, fill, &mirror, Grid { columns: 12, rows: 6 });
            let (top, bottom) = (mirror(pos2(0.0, size.y)).y, mirror(pos2(0.0, header)).y);
            for vertex in &mut mesh.vertices {
                let t = ((vertex.pos.y - top) / (bottom - top).max(1.0)).clamp(0.0, 1.0);
                vertex.color = vertex.color.gamma_multiply(0.22 * (1.0f32 - t).powi(2));
            }
            stage_painter.add(Shape::mesh(mesh));
        }

        let spec = CardSpec {
            item,
            size,
            header,
            tint: depth_tint(d, 3.5, 3.0),
            title_angle: (title_opacity > 0.0).then_some(0.0),
            title_opacity: title_opacity.max(0.0),
            title_scale: 1.0,
            badge: layout.number_badge(position),
            age: age_label(item.last_active(), ctx.now),
            affine: false,
        };
        draw_warped_card(ui, &stage_painter, ctx, &spec, &map);
        if layout.selected_item == Some(position) && d.abs() < 0.5 {
            let stroke = Stroke::new(2.5, palette.accent.gamma_multiply(1.0 - d.abs() * 2.0));
            stage_painter.add(warped_outline(local, STAGE_RADIUS, &map, stroke));
        }
        if over.is_none() {
            stage_target(ui, ctx, layout, pointer, corners, position);
        }
    }

    draw_dock(ui, painter, layout, ctx, pointer);
    draw_caption(ui, painter, layout, ctx, None);
}

/// Fan: windows dealt like a hand of cards along an arc. The selection rises
/// out of the hand; windows of the same app are outlined so their siblings
/// are easy to spot; each card says how long ago it was used.
pub(super) fn draw_fan(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let Some(stage) = layout.computed.stage_rect else {
        return;
    };
    let palette = ctx.palette;
    let header = metrics::FAN_HEADER;
    let pad = metrics::CARD_PAD;
    let thumb_height = stage.height() * metrics::FAN_THUMB;
    let radius = stage.height() * metrics::FAN_RADIUS;
    let lift_height = stage.height() * metrics::FAN_LIFT;
    let card_height = header + thumb_height + pad;
    // The raised card's top sits just under the stage's top edge.
    let selected_center_y = stage.min.y + 24.0 + card_height * metrics::FAN_RAISED_SCALE / 2.0;
    let spread = ease_out_cubic(layout.open_progress);
    let offset = stage_focus_offset(Style::Fan, layout.entries.len(), layout.selection_position) * spread;
    let pivot = pos2(stage.center().x + offset, selected_center_y + radius + lift_height);
    let stage_painter = painter.with_clip_rect(stage.expand(4.0));
    let reach = metrics::FAN_SIDE_CARDS as f32 + 1.0;
    let mut before = Rect::NOTHING;
    for StagePass { position, over } in stage_passes(layout.selection_position, layout.entries.len(), reach) {
        let Some(item) = layout.window(position) else { continue };
        let d = position as f32 - layout.selection_position;
        let FanCard {
            angle,
            lift,
            scale,
            arc_radius,
        } = fan_card(d, spread);
        let size = stage_card_size(item, thumb_height, header, pad);
        let card_center = pivot + Vec2::new(angle.sin(), -angle.cos()) * arc_radius;
        let (sin, cos) = angle.sin_cos();
        let map = move |p: Pos2| {
            let v = (p - pos2(size.x / 2.0, size.y / 2.0)) * scale;
            card_center + Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
        };
        let local = Rect::from_min_size(Pos2::ZERO, size);
        let corners = [
            map(local.left_top()),
            map(local.right_top()),
            map(local.right_bottom()),
            map(local.left_bottom()),
        ];
        let stage_painter = pass_painter(&stage_painter, over, Rect::from_points(&corners), &mut before);
        let card_tint = depth_tint(d * 0.6, 4.5, 3.0);

        // Soft drop shadow under each card.
        let shadow_map = |p: Pos2| map(p) + Vec2::new(0.0, 10.0 + 8.0 * lift);
        let shadow_color = Color32::from_black_alpha((60.0 * card_tint.a() as f32 / 255.0) as u8);
        if over.is_none() {
            stage_painter.add(Shape::mesh(warped_rounded_rect(
                local.expand(4.0),
                STAGE_RADIUS + 4.0,
                Fill::Solid(shadow_color),
                &shadow_map,
                Grid::FLAT,
            )));
        }

        let spec = CardSpec {
            item,
            size,
            header,
            tint: card_tint,
            title_angle: Some(angle),
            title_opacity: 1.0,
            title_scale: scale,
            badge: layout.number_badge(position),
            age: age_label(item.last_active(), ctx.now),
            affine: true,
        };
        draw_warped_card(ui, &stage_painter, ctx, &spec, &map);

        let selected = layout.selected_item == Some(position);
        if selected && d.abs() < 0.6 {
            let stroke = Stroke::new(2.5, palette.accent.gamma_multiply(1.0 - d.abs() / 0.6));
            stage_painter.add(warped_outline(local, STAGE_RADIUS, &map, stroke));
        } else if layout.is_same_app_as_selection(position) {
            let stroke = Stroke::new(1.5, palette.accent.gamma_multiply(0.55 * card_tint.a() as f32 / 255.0));
            stage_painter.add(warped_outline(local, STAGE_RADIUS, &map, stroke));
        }
        if over.is_none() {
            stage_target(ui, ctx, layout, pointer, corners, position);
        }
    }

    draw_dock(ui, painter, layout, ctx, pointer);
    let secondary = layout
        .selected_item
        .and_then(|position| layout.window(position))
        .map(|item| {
            let siblings = (0..layout.entries.len())
                .filter_map(|position| layout.window(position))
                .filter(|other| same_app(other.get_app_id(), item.get_app_id()))
                .count();
            let mut line = age_sentence(item.last_active(), ctx.now);
            if siblings > 1 {
                line.push_str(&format!(" · {siblings} windows of this app, outlined"));
            }
            line
        });
    draw_caption(ui, painter, layout, ctx, secondary);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_cards_fade_out_and_darken() {
        assert_eq!(depth_tint(0.0, 3.5, 3.0).a(), 255);
        assert!(depth_tint(1.0, 3.5, 3.0).r() < depth_tint(0.0, 3.5, 3.0).r());
        assert_eq!(depth_tint(7.0, 3.5, 3.0).a(), 0);
    }
}
