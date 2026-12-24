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

/// One drawing of a stage card, in back-to-front order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StagePass {
    pub position: usize,
    /// `Some` for a second drawing of a card, over the one drawn just before, which covers it: only in this
    /// share of the width where they overlap, on the card's own side.
    pub over: Option<f32>,
}

/// The order in which `count` stage cards are drawn while `selection` is at the front: cards nearer to it
/// cover those further away, up to `reach` cards away.
///
/// Two cards on either side of the selection trade places as it moves. Around that moment the lower one is
/// drawn once more over part of the upper one, up to half of the overlap, so the edge between them moves
/// across and the overlap never changes at once. At rest every card is drawn once.
pub fn stage_passes(selection: f32, count: usize, reach: f32) -> Vec<StagePass> {
    /// Among cards at the same distance the right one is on top at rest. This moves the moment those trade
    /// places away from the resting position.
    const RIGHT_FIRST: f32 = 0.2;
    /// Only cards this near overlap one on the other side.
    const OVERLAP: f32 = 1.3;
    // Position, distance as far as covering goes, and the difference in distance over which a swap happens.
    let mut cards: Vec<(usize, f32, f32)> = (0..count)
        .map(|position| (position, position as f32 - selection))
        .filter(|(_, d)| d.abs() < reach)
        .map(|(position, d)| {
            if d.abs() < 1.0 {
                (position, d.abs(), 0.4)
            } else {
                (position, (d - RIGHT_FIRST).abs(), RIGHT_FIRST)
            }
        })
        .collect();
    cards.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut passes = Vec::with_capacity(cards.len() + 2);
    for (i, &(position, depth, band)) in cards.iter().enumerate() {
        passes.push(StagePass { position, over: None });
        let Some(&(below, below_depth, below_band)) = i.checked_sub(1).map(|i| &cards[i]) else {
            continue;
        };
        let share = (below_depth - depth) / band.min(below_band);
        if below_depth < OVERLAP && share < 0.999 {
            passes.push(StagePass {
                position: below,
                over: Some((1.0 - share) / 2.0),
            });
        }
    }
    passes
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

#[cfg(test)]
mod tests {
    use super::*;

    /// How much of the overlap of cards `a` and `b` shows card `a`.
    fn share_of(a: usize, b: usize, selection: f32) -> f32 {
        stage_passes(selection, 7, 7.0).iter().fold(0.0, |share, pass| {
            let part = pass.over.unwrap_or(1.0);
            if pass.position == a {
                share + (1.0 - share) * part
            } else if pass.position == b {
                share * (1.0 - part)
            } else {
                share
            }
        })
    }

    #[test]
    fn overlapping_cards_trade_places_gradually() {
        // The two cards a step goes between, and the two beside the resting card.
        for (a, b) in [(2, 3), (2, 4)] {
            let shares: Vec<f32> = (0..=200).map(|i| share_of(a, b, 2.0 + i as f32 / 100.0)).collect();
            let largest = shares.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(largest < 0.12, "{a} and {b}: {largest} in a hundredth of a step");
            assert!(shares[0] > 0.99, "{a} covers {b} while selected");
            assert!(shares[200] < 0.01, "{b} is nearer at the end");
        }
        assert!((share_of(2, 3, 2.5) - 0.5).abs() < 0.01);
    }

    #[test]
    fn at_rest_each_card_is_drawn_once_and_the_selected_one_last() {
        let positions: Vec<usize> = stage_passes(2.0, 5, 7.0)
            .iter()
            .map(|pass| {
                assert_eq!(pass.over, None);
                pass.position
            })
            .collect();
        assert_eq!(positions, [0, 4, 1, 3, 2]);
    }

    #[test]
    fn cards_out_of_reach_are_left_out() {
        let passes = stage_passes(0.0, 20, 3.0);
        assert_eq!(passes.iter().map(|pass| pass.position).collect::<Vec<_>>(), [2, 1, 0]);
    }
}
