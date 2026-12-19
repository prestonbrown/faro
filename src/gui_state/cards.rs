//! Where the carousel's and the fan's cards sit.

use super::*;

/// Where a carousel card sits, `d` cards from the selection (negative to the
/// left), once the opening animation has spread the cards by `spread`.
pub struct CarouselCard {
    /// Offset of the card's center from the selected card's, before perspective.
    pub x: f32,
    /// Depth behind the stage plane.
    pub z: f32,
    /// Turn about the vertical axis, in radians.
    pub angle: f32,
    /// Size multiplier: `CAROUSEL_SELECTED_GROW` at the center, easing to 1
    /// one card away.
    pub grow: f32,
}

pub fn carousel_card(d: f32, spread: f32) -> CarouselCard {
    use metrics::*;
    let w = STAGE_HEIGHT * CAROUSEL_THUMB * TYPICAL_ASPECT + CARD_PAD * 2.0;
    let near = d.abs().min(1.0);
    let beyond = (d.abs() - 1.0).max(0.0);
    let side = d.signum();
    let extra = CAROUSEL_SELECTED_GROW - 1.0;
    // Neighbors step aside by the half-width the selected card gains, so the
    // larger card covers no more of them.
    let make_room = near * extra * w / 2.0;
    CarouselCard {
        x: side * ((near * CAROUSEL_NEAR + beyond * CAROUSEL_BEYOND) * w + make_room) * spread,
        z: (near * CAROUSEL_DEPTH_NEAR + beyond * CAROUSEL_DEPTH_BEYOND) * w,
        angle: -side * near * CAROUSEL_TURN_DEGREES.to_radians(),
        grow: 1.0 + extra * (1.0 - near),
    }
}

impl CarouselCard {
    /// Screen offset from the selected card's center of the point `u` along
    /// the card's width from its center, and the perspective scale there.
    pub fn project(&self, u: f32) -> (f32, f32) {
        let u = u * self.grow;
        let world_x = self.x + u * self.angle.cos();
        let world_z = self.z + u * self.angle.sin();
        let scale = metrics::CAROUSEL_FOCAL / (metrics::CAROUSEL_FOCAL + world_z);
        (world_x * scale, scale * self.grow)
    }
}

/// Where a fan card sits, `d` cards from the selection.
pub struct FanCard {
    /// Rotation about the pivot below the stage, in radians.
    pub angle: f32,
    /// 1 for the raised selected card, 0 for the rest.
    pub lift: f32,
    pub scale: f32,
    /// Distance from the pivot to the card's center.
    pub arc_radius: f32,
}

pub fn fan_card(d: f32, spread: f32) -> FanCard {
    use metrics::*;
    let lift = 1.0 - d.abs().min(1.0);
    FanCard {
        angle: d * FAN_STEP_DEGREES.to_radians() * spread,
        lift,
        scale: FAN_LOWERED_SCALE + (FAN_RAISED_SCALE - FAN_LOWERED_SCALE) * lift,
        arc_radius: STAGE_HEIGHT * (FAN_RADIUS + FAN_LIFT * lift),
    }
}

/// How far right of the selected card's center the carousel's or fan's
/// cards reach when `beside` cards (fractional while the selection slides)
/// sit to its right. Mirrored, the same holds for the left. Cards are taken
/// at the widest window shape.
pub fn stage_extent(style: Style, beside: f32) -> f32 {
    use metrics::*;
    let h = STAGE_HEIGHT;
    let (side_cards, thumb, header) = if style == Style::Fan {
        (FAN_SIDE_CARDS, FAN_THUMB, FAN_HEADER)
    } else {
        (CAROUSEL_SIDE_CARDS, CAROUSEL_THUMB, CAROUSEL_HEADER)
    };
    let reach = side_cards as f32 + 1.0;
    let half_w = (h * thumb * MAX_ASPECT + CARD_PAD * 2.0) / 2.0;
    let half_h = (header + h * thumb + CARD_PAD) / 2.0;
    let right_edge = |d: f32| -> f32 {
        if style == Style::Fan {
            let card = fan_card(d, 1.0);
            let (sin, cos) = card.angle.sin_cos();
            card.arc_radius * sin + (half_w * cos + half_h * sin.abs()) * card.scale
        } else {
            let card = carousel_card(d, 1.0);
            card.project(half_w).0.max(card.project(-half_w).0)
        }
    };
    (0..)
        .map(|i| beside.min(reach - 0.01) - i as f32)
        .take_while(|&d| d > -reach)
        .map(right_edge)
        .fold(0.0, f32::max)
}

/// How far right of the stage's center the selected card sits so that the
/// group of `count` cards is centered, with the selection at `position`.
pub fn stage_focus_offset(style: Style, count: usize, position: f32) -> f32 {
    let last = count.saturating_sub(1) as f32;
    let position = position.clamp(0.0, last);
    (stage_extent(style, position) - stage_extent(style, last - position)) / 2.0
}
