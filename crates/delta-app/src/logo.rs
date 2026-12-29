//! The Delta mark: one equilateral triangle with a smaller, inverted triangle
//! cut out of it.
//!
//! `assets/logo.svg` is the canonical drawing; the app has no SVG renderer of
//! its own for this, so this module paints the same geometry with egui shapes
//! and rasterises it for the window icon. The counter points inward, which
//! makes the mark 3-fold symmetric: the band is the same width at all three
//! corners instead of pooling at the base.

use egui::{Color32, Pos2, Rect, Shape, Stroke, Vec2};

/// Outer circumradius, as a fraction of the mark's shortest side.
const RADIUS: f32 = 0.42;
/// Inner circumradius, as a fraction of the outer one.
const HOLE: f32 = 0.42;
/// Below this size the cut-out closes up, so the mark is drawn solid.
const DETAIL: f32 = 16.0;

/// Points of an equilateral triangle of circumradius `radius` around `center`,
/// `spin` radians from pointing up.
fn triangle(center: Pos2, radius: f32, spin: f32) -> [Pos2; 3] {
    std::array::from_fn(|corner| {
        let angle = -std::f32::consts::FRAC_PI_2 + spin + corner as f32 * std::f32::consts::TAU / 3.0;
        center + Vec2::new(angle.cos(), angle.sin()) * radius
    })
}

/// The triangle and its counter, centred by their bounding box.
fn geometry(rect: Rect) -> ([Pos2; 3], [Pos2; 3]) {
    let size = rect.width().min(rect.height());
    let radius = size * RADIUS;
    // A triangle's centroid sits a quarter of its circumradius above the centre
    // of its bounding box, so shift it down to centre the drawn shape.
    let center = rect.center() + Vec2::new(0.0, radius * 0.25);
    (
        triangle(center, radius, 0.0),
        triangle(center, radius * HOLE, std::f32::consts::PI),
    )
}

/// Paint the mark into `rect`: the triangle in `ink`, its counter in `paper`.
pub fn draw(painter: &egui::Painter, rect: Rect, ink: Color32, paper: Color32) {
    let (outer, hole) = geometry(rect);
    painter.add(Shape::convex_polygon(outer.to_vec(), ink, Stroke::NONE));
    if rect.width().min(rect.height()) >= DETAIL {
        painter.add(Shape::convex_polygon(hole.to_vec(), paper, Stroke::NONE));
    }
}

/// A 128×128 window icon: the same mark, rasterised with supersampling.
///
/// An icon has no surface to blend with, so the counter stays transparent and
/// KDE composites it over whatever the launcher or task manager paints.
pub fn icon_data() -> egui::IconData {
    const SIZE: usize = 128;
    const SAMPLES: usize = 4;
    // The icon mark uses the Flat accent ink; it is drawn before any theme
    // choice is loaded.
    const INK: Color32 = Color32::from_rgb(0x5E, 0x6A, 0xD2);

    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(SIZE as f32));
    let (outer, hole) = geometry(rect);
    let step = 1.0 / SAMPLES as f32;
    let total = (SAMPLES * SAMPLES) as f32;

    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut covered = 0.0f32;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let point = Pos2::new(
                        x as f32 + (sx as f32 + 0.5) * step,
                        y as f32 + (sy as f32 + 0.5) * step,
                    );
                    if inside(point, &outer) && !inside(point, &hole) {
                        covered += 1.0;
                    }
                }
            }
            if covered == 0.0 {
                continue;
            }
            let slot = (y * SIZE + x) * 4;
            rgba[slot] = INK.r();
            rgba[slot + 1] = INK.g();
            rgba[slot + 2] = INK.b();
            rgba[slot + 3] = (covered / total * 255.0).round() as u8;
        }
    }

    egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}

/// Point-in-triangle test, whatever order the corners come in.
fn inside(point: Pos2, triangle: &[Pos2; 3]) -> bool {
    let side = |a: Pos2, b: Pos2| {
        (point.x - b.x) * (a.y - b.y) - (a.x - b.x) * (point.y - b.y)
    };
    let d1 = side(triangle[0], triangle[1]);
    let d2 = side(triangle[1], triangle[2]);
    let d3 = side(triangle[2], triangle[0]);
    let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(negative && positive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counter_is_the_same_size_at_every_corner() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(64.0));
        let (outer, hole) = geometry(rect);
        let outer_sides: Vec<f32> = (0..3)
            .map(|i| outer[i].distance(outer[(i + 1) % 3]))
            .collect();
        let hole_sides: Vec<f32> = (0..3)
            .map(|i| hole[i].distance(hole[(i + 1) % 3]))
            .collect();
        for pair in [outer_sides, hole_sides] {
            let spread = pair[0].max(pair[1]).max(pair[2]) - pair[0].min(pair[1]).min(pair[2]);
            assert!(spread < 0.01, "equilateral: {pair:?}");
        }
    }

    #[test]
    fn the_mark_sits_in_the_middle_of_its_box() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0));
        let (outer, _) = geometry(rect);
        let top = outer.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let bottom = outer.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        assert!((top - (100.0 - bottom)).abs() < 0.01, "top {top}, bottom {bottom}");
    }
}
