//! Painting helpers for cards that are rotated (fan) or seen in perspective
//! (carousel). egui only draws axis-aligned rounded rects, so these build
//! meshes in a card's own flat coordinates and pass every vertex through a
//! mapping to the screen.

use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, TextureId, Vec2, epaint::WHITE_UV, pos2};

/// Grid lines across `[0, len]`, dense near both ends so rounded corners
/// (radius `r`) get enough vertices.
fn grid_lines(len: f32, r: f32, interior: usize) -> Vec<f32> {
    let r = r.min(len / 2.0);
    let mut lines = vec![0.0, r * 0.08, r * 0.3, r * 0.6, r];
    for i in 1..interior {
        lines.push(r + (len - 2.0 * r) * i as f32 / interior as f32);
    }
    lines.extend([len - r, len - r * 0.6, len - r * 0.3, len - r * 0.08, len]);
    lines.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    lines
}

/// Pulls a point inside a rounded rect of size `size` and radius `r` onto its
/// rounded corner if it lies in a corner's cut-away area.
fn round_corner(p: Vec2, size: Vec2, r: f32) -> Vec2 {
    let cx = p.x.clamp(r, size.x - r);
    let cy = p.y.clamp(r, size.y - r);
    let d = Vec2::new(p.x - cx, p.y - cy);
    let len = d.length();
    if len > r { Vec2::new(cx, cy) + d * (r / len) } else { p }
}

/// How a mesh is filled: a solid color, or a texture region tinted by a color.
#[derive(Clone, Copy)]
pub enum Fill {
    Solid(Color32),
    Texture { id: TextureId, uv: Rect, tint: Color32 },
}

/// Segments the straight middle of a warped mesh is cut into, across and down.
/// The rounded corners always get their own lines. A mapping that keeps straight
/// lines straight and evenly spaced (rotation, scale) needs one segment; one
/// that bends spacing along an axis needs more across that axis.
#[derive(Clone, Copy)]
pub struct Grid {
    pub columns: usize,
    pub rows: usize,
}

impl Grid {
    /// For affine mappings.
    pub const FLAT: Grid = Grid { columns: 1, rows: 1 };

    /// `columns` segments across, one down: the mapping scales y by a function
    /// of x only.
    pub const fn across(columns: usize) -> Grid {
        Grid { columns, rows: 1 }
    }
}

/// A rounded rect `local` (in card coordinates) mapped through `map`,
/// subdivided by `grid` so non-affine mappings stay close to correct.
pub fn warped_rounded_rect(local: Rect, radius: f32, fill: Fill, map: &dyn Fn(Pos2) -> Pos2, grid: Grid) -> Mesh {
    let size = local.size();
    let xs = grid_lines(size.x, radius, grid.columns);
    let ys = grid_lines(size.y, radius, grid.rows);
    let (texture, uv_rect, color) = match fill {
        Fill::Solid(color) => (TextureId::default(), Rect::from_min_max(WHITE_UV, WHITE_UV), color),
        Fill::Texture { id, uv, tint } => (id, uv, tint),
    };

    let mut mesh = Mesh::with_texture(texture);
    for &y in &ys {
        for &x in &xs {
            let p = round_corner(Vec2::new(x, y), size, radius);
            let uv = pos2(
                uv_rect.min.x + uv_rect.width() * p.x / size.x,
                uv_rect.min.y + uv_rect.height() * p.y / size.y,
            );
            mesh.vertices.push(egui::epaint::Vertex {
                pos: map(local.min + p),
                uv,
                color,
            });
        }
    }
    let columns = xs.len() as u32;
    for row in 0..ys.len() as u32 - 1 {
        for col in 0..columns - 1 {
            let i = row * columns + col;
            mesh.add_triangle(i, i + 1, i + columns);
            mesh.add_triangle(i + 1, i + columns + 1, i + columns);
        }
    }
    mesh
}

/// The outline of a mapped rounded rect, for borders.
pub fn warped_outline(local: Rect, radius: f32, map: &dyn Fn(Pos2) -> Pos2, stroke: Stroke) -> Shape {
    let r = radius.min(local.width() / 2.0).min(local.height() / 2.0);
    let corners = [
        (pos2(local.max.x - r, local.min.y + r), -90.0f32),
        (pos2(local.max.x - r, local.max.y - r), 0.0),
        (pos2(local.min.x + r, local.max.y - r), 90.0),
        (pos2(local.min.x + r, local.min.y + r), 180.0),
    ];
    let mut points = Vec::new();
    for (center, start) in corners {
        for step in 0..=6 {
            let angle = (start + step as f32 * 15.0).to_radians();
            points.push(map(center + Vec2::new(angle.cos(), angle.sin()) * r));
        }
    }
    Shape::closed_line(points, stroke)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_points_land_on_the_arc() {
        let size = Vec2::new(100.0, 60.0);
        let p = round_corner(Vec2::ZERO, size, 10.0);
        assert!(((p - Vec2::splat(10.0)).length() - 10.0).abs() < 1e-4);
        assert_eq!(round_corner(Vec2::new(50.0, 30.0), size, 10.0), Vec2::new(50.0, 30.0));
        assert_eq!(round_corner(Vec2::new(50.0, 0.0), size, 10.0), Vec2::new(50.0, 0.0));
    }

    #[test]
    fn identity_mapping_covers_the_rect() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), Vec2::new(100.0, 50.0));
        let mesh = warped_rounded_rect(
            rect,
            8.0,
            Fill::Solid(Color32::WHITE),
            &|p| p,
            Grid { columns: 8, rows: 4 },
        );
        let bounds = mesh.calc_bounds();
        assert!((bounds.min - rect.min).length() < 0.01 && (bounds.max - rect.max).length() < 0.01);
        assert!(mesh.is_valid());
    }

    #[test]
    fn a_flat_grid_covers_the_same_area_with_fewer_triangles() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), Vec2::new(100.0, 50.0));
        let rotate = |p: Pos2| pos2(p.x * 0.8 - p.y * 0.6, p.x * 0.6 + p.y * 0.8);
        let fine = warped_rounded_rect(
            rect,
            8.0,
            Fill::Solid(Color32::WHITE),
            &rotate,
            Grid { columns: 16, rows: 8 },
        );
        let flat = warped_rounded_rect(rect, 8.0, Fill::Solid(Color32::WHITE), &rotate, Grid::FLAT);
        assert!(flat.indices.len() < fine.indices.len() / 2);
        assert!((flat.calc_bounds().min - fine.calc_bounds().min).length() < 0.01);
        assert!((flat.calc_bounds().max - fine.calc_bounds().max).length() < 0.01);
        assert!(flat.is_valid());
    }
}
