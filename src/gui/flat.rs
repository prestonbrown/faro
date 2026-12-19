//! Drawing for the flat styles: grid, icons, strip and list.

use super::*;

/// A grid card: header (badge, icon, title, close button) over a thumbnail.
#[allow(clippy::too_many_arguments)]
fn draw_card(
    ui: &Ui,
    painter: &Painter,
    ctx: &DrawCtx,
    layout: &LayoutResult,
    rect: Rect,
    position: usize,
    item: &Item,
    hovered: bool,
) {
    let p = layout.params;
    let palette = ctx.palette;
    let selected = layout.selected_item == Some(position);
    let (fill, stroke) = if selected || hovered {
        (
            palette.card_hover,
            Stroke::new(1.0, palette.text_dim.gamma_multiply(0.6)),
        )
    } else {
        (palette.card, Stroke::new(1.0, palette.card_border))
    };
    painter.rect(rect, p.item_corner_radius, fill, stroke, StrokeKind::Inside);

    let inner = rect.shrink(p.item_padding as f32);
    let header = Rect::from_min_size(inner.min, Vec2::new(inner.width(), p.header_height as f32));
    let row_y = header.center().y - 2.0;
    let mut x = header.min.x + 2.0;
    if let Some(number) = layout.number_badge(position) {
        draw_badge(painter, pos2(x + 10.0, row_y), number, palette);
        x += 28.0;
    }
    let icon_size = p.icon_size as f32;
    if let Some(icon) = ctx.icon(item) {
        paint_icon(
            ui,
            icon,
            Rect::from_min_size(pos2(x, row_y - icon_size / 2.0), Vec2::splat(icon_size)),
        );
        x += icon_size + 8.0;
    }

    let close_size = 22.0;
    let title_right = if selected {
        header.max.x - close_size - 6.0
    } else {
        header.max.x
    };
    let job = text_job(
        item.get_title(),
        FontId::proportional(16.0),
        palette.text,
        (title_right - x).max(0.0),
        1,
        Align::LEFT,
    );
    let job = highlight_match(job, layout.query, palette.accent);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    painter.galley(pos2(x, row_y - galley.size().y / 2.0), galley, palette.text);

    if selected {
        let close_rect = Rect::from_center_size(pos2(header.max.x - close_size / 2.0, row_y), Vec2::splat(close_size));
        let close = ui.interact(close_rect, Id::new(("close", item.id)), Sense::click());
        if close.hovered() {
            painter.rect_filled(close_rect, 4.0, palette.text_dim.gamma_multiply(0.35));
        }
        let c = close_rect.center();
        let arm = 5.5;
        let stroke = Stroke::new(1.6, palette.text);
        painter.line_segment([c + Vec2::new(-arm, -arm), c + Vec2::new(arm, arm)], stroke);
        painter.line_segment([c + Vec2::new(-arm, arm), c + Vec2::new(arm, -arm)], stroke);
        if close.clicked() {
            ctx.send(GuiEvent::CloseClicked(item.id));
        }
    }

    let thumb_area = Rect::from_min_max(pos2(inner.min.x, header.max.y), inner.max);
    if let Some((handle, _)) = item.get_preview() {
        let height = thumb_area.height();
        let width = (height * item.aspect()).min(thumb_area.width());
        let thumb = Rect::from_center_size(thumb_area.center(), Vec2::new(width, width / item.aspect()));
        Image::from_texture((handle.id(), thumb.size()))
            .corner_radius(CornerRadius::same(p.preview_corner_radius as u8))
            .paint_at(ui, thumb);
    } else {
        painter.rect_filled(thumb_area, p.preview_corner_radius, palette.field);
        if let Some(icon) = ctx.icon(item) {
            paint_icon(ui, icon, Rect::from_center_size(thumb_area.center(), Vec2::splat(48.0)));
        }
    }
}

/// A grid cell for a pinned app or closed window: icon, name and, for closed
/// windows, when they closed.
fn draw_compact_cell(
    ui: &Ui,
    painter: &Painter,
    ctx: &DrawCtx,
    layout: &LayoutResult,
    rect: Rect,
    position: usize,
    hovered: bool,
) {
    let Some(view) = entry_view(layout, ctx, position) else {
        return;
    };
    let p = layout.params;
    let palette = ctx.palette;
    let (fill, stroke) = if layout.selected_item == Some(position) || hovered {
        (
            palette.card_hover,
            Stroke::new(1.0, palette.text_dim.gamma_multiply(0.6)),
        )
    } else {
        (palette.card, Stroke::new(1.0, palette.card_border))
    };
    painter.rect(rect, p.item_corner_radius, fill, stroke, StrokeKind::Inside);

    let icon = Rect::from_min_size(
        pos2(
            rect.min.x + p.item_padding as f32 + 4.0,
            rect.center().y - metrics::COMPACT_ICON / 2.0,
        ),
        Vec2::splat(metrics::COMPACT_ICON),
    );
    paint_app_icon(ui, painter, ctx, view.app_id, view.label, icon, view.dimmed);
    if view.running {
        draw_running_bar(painter, icon, palette);
    }
    let x = icon.max.x + 12.0;
    let width = (rect.max.x - x - p.item_padding as f32).max(0.0);
    let color = if view.dimmed { palette.text_dim } else { palette.text };
    let title = text_job(view.label, FontId::proportional(15.0), color, width, 1, Align::LEFT);
    let title = highlight_match(title, layout.query, palette.accent);
    let title_galley = ui.fonts_mut(|fonts| fonts.layout_job(title));
    match view.detail {
        Some(detail) => {
            let job = text_job(
                &detail,
                FontId::proportional(13.0),
                palette.text_dim,
                width,
                1,
                Align::LEFT,
            );
            let detail_galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            let total = title_galley.size().y + 2.0 + detail_galley.size().y;
            let top = rect.center().y - total / 2.0;
            painter.galley(pos2(x, top), title_galley.clone(), color);
            painter.galley(
                pos2(x, top + title_galley.size().y + 2.0),
                detail_galley,
                palette.text_dim,
            );
        }
        None => {
            painter.galley(
                pos2(x, rect.center().y - title_galley.size().y / 2.0),
                title_galley,
                color,
            );
        }
    }
}

pub(super) fn draw_grid(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let radius = layout.params.item_corner_radius;
    let highlight = highlight_rect(layout);
    if let Some(rect) = highlight {
        draw_highlight_glow(painter, rect, radius, ctx.palette);
    }
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        // The close button inside a card takes the click before the card does.
        let hovered = item_target(ui, ctx, layout, pointer, *rect, position);
        match layout.window(position) {
            Some(item) => draw_card(ui, painter, ctx, layout, *rect, position, item, hovered),
            None => draw_compact_cell(ui, painter, ctx, layout, *rect, position, hovered),
        }
    }
    if let Some(rect) = highlight {
        let stroke = Stroke::new(layout.params.item_stroke as f32, ctx.palette.accent);
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    }
}

pub(super) fn draw_cell_highlight(painter: &Painter, layout: &LayoutResult, palette: Palette, radius: f32) {
    if let Some(rect) = highlight_rect(layout) {
        painter.rect(
            rect,
            radius,
            palette.accent.gamma_multiply(0.16),
            Stroke::new(2.0, palette.accent),
            StrokeKind::Inside,
        );
    }
}

pub(super) fn draw_icons(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if item_target(ui, ctx, layout, pointer, *rect, position) {
            painter.rect_filled(*rect, 10.0, palette.card_hover);
        }
    }
    draw_cell_highlight(painter, layout, palette, 10.0);
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        let icon = Rect::from_center_size(
            pos2(rect.center().x, rect.min.y + 14.0 + metrics::ICON_CELL_ICON / 2.0),
            Vec2::splat(metrics::ICON_CELL_ICON),
        );
        let text_pos = pos2(rect.center().x, icon.max.y + 8.0);
        let width = rect.width() - 16.0;
        if let Some(item) = layout.window(position) {
            paint_icon_or_initial(ui, painter, ctx, item, icon);
            if let Some(number) = layout.number_badge(position) {
                draw_badge(painter, pos2(rect.min.x + 16.0, rect.min.y + 16.0), number, palette);
            }
            let job = text_job(
                item.get_title(),
                FontId::proportional(15.0),
                palette.text,
                width,
                2,
                Align::Center,
            );
            let job = highlight_match(job, layout.query, palette.accent);
            paint_text(ui, painter, text_pos, job);
        } else if let Some(view) = entry_view(layout, ctx, position) {
            paint_app_icon(ui, painter, ctx, view.app_id, view.label, icon, view.dimmed);
            if view.running {
                draw_running_bar(painter, icon, palette);
            }
            let color = if view.dimmed { palette.text_dim } else { palette.text };
            let rows = if view.detail.is_some() { 1 } else { 2 };
            let title = text_job(
                view.label,
                FontId::proportional(15.0),
                color,
                width,
                rows,
                Align::Center,
            );
            let title = highlight_match(title, layout.query, palette.accent);
            let title_rect = paint_text(ui, painter, text_pos, title);
            if let Some(detail) = view.detail {
                let job = text_job(
                    &detail,
                    FontId::proportional(13.0),
                    palette.text_dim,
                    width,
                    1,
                    Align::Center,
                );
                paint_text(ui, painter, pos2(text_pos.x, title_rect.max.y + 2.0), job);
            }
        }
    }
}

pub(super) fn draw_caption(
    ui: &Ui,
    painter: &Painter,
    layout: &LayoutResult,
    ctx: &DrawCtx,
    secondary: Option<String>,
) {
    let Some(caption) = layout.computed.caption_rect else {
        return;
    };
    let palette = ctx.palette;
    let selected = layout.selected_item.and_then(|position| layout.window(position));
    let (title, color) = match (layout.query.is_empty(), selected) {
        (false, _) => (format!("Search: {}", layout.query), palette.accent),
        (true, Some(item)) => (item.get_title().to_owned(), palette.text),
        (true, None) => (String::new(), palette.text),
    };
    let title_job = text_job(
        &title,
        FontId::proportional(18.0),
        color,
        caption.width(),
        1,
        Align::Center,
    );
    let title_rect = paint_text(ui, painter, pos2(caption.center().x, caption.min.y), title_job);
    if let Some(line) = secondary {
        let job = text_job(
            &line,
            FontId::proportional(14.0),
            palette.text_dim,
            caption.width(),
            1,
            Align::Center,
        );
        paint_text(ui, painter, pos2(caption.center().x, title_rect.max.y + 2.0), job);
    }
}

pub(super) fn draw_strip(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if item_target(ui, ctx, layout, pointer, *rect, position) {
            painter.rect_filled(*rect, 10.0, palette.card_hover);
        }
    }
    draw_cell_highlight(painter, layout, palette, 10.0);
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        let Some(item) = layout.window(position) else { continue };
        paint_icon_or_initial(
            ui,
            painter,
            ctx,
            item,
            Rect::from_center_size(rect.center(), Vec2::splat(metrics::STRIP_ICON)),
        );
        if let Some(number) = layout.number_badge(position) {
            draw_badge(painter, rect.min + Vec2::splat(14.0), number, palette);
        }
    }
    draw_caption(ui, painter, layout, ctx, None);
}

pub(super) fn draw_list(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if !rect.is_positive() {
            continue;
        }
        if item_target(ui, ctx, layout, pointer, *rect, position) {
            painter.rect_filled(*rect, 8.0, palette.card_hover);
        }
    }
    if let Some(rect) = highlight_rect(layout) {
        painter.rect_filled(rect, 8.0, palette.accent.gamma_multiply(0.2));
        let bar = Rect::from_min_size(rect.min + Vec2::new(0.0, 8.0), Vec2::new(3.0, rect.height() - 16.0));
        painter.rect_filled(bar, 1.5, palette.accent);
    }
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if !rect.is_positive() {
            continue;
        }
        let icon = Rect::from_center_size(
            pos2(rect.min.x + 14.0 + metrics::LIST_ICON / 2.0, rect.center().y),
            Vec2::splat(metrics::LIST_ICON),
        );
        let x = icon.max.x + 14.0;
        let right = rect.max.x - 14.0;
        let mut title_right = right;
        let (label, right_text, color) = if let Some(item) = layout.window(position) {
            paint_icon_or_initial(ui, painter, ctx, item, icon);
            if let Some(number) = layout.number_badge(position) {
                painter.text(
                    pos2(right, rect.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{number}"),
                    bold(14.0),
                    palette.text_dim,
                );
                title_right -= 24.0;
            }
            (item.get_title(), age_label(item.last_active(), ctx.now), palette.text)
        } else if let Some(view) = entry_view(layout, ctx, position) {
            paint_app_icon(ui, painter, ctx, view.app_id, view.label, icon, view.dimmed);
            if view.running {
                draw_running_bar(painter, icon, palette);
            }
            let color = if view.dimmed { palette.text_dim } else { palette.text };
            (view.label, view.detail.unwrap_or_default(), color)
        } else {
            continue;
        };
        if !right_text.is_empty() {
            let age_rect = painter.text(
                pos2(title_right, rect.center().y),
                Align2::RIGHT_CENTER,
                right_text,
                FontId::proportional(14.0),
                palette.text_dim,
            );
            title_right = age_rect.min.x - 12.0;
        }
        let job = text_job(
            label,
            FontId::proportional(16.0),
            color,
            (title_right - x).max(0.0),
            1,
            Align::LEFT,
        );
        let job = highlight_match(job, layout.query, palette.accent);
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        painter.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
    }
}
