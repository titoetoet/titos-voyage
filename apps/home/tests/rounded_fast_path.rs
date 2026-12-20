// The uniform-fill fast path of the rounded rectangles must draw exactly what the
// per-pixel path draws.

use home::color::{Color, GRAY10, BLACK, WHITE};
use home::framebuffer::{Framebuffer, Pixmap};
use home::geom::{CornerSpec, BorderSpec};
use home::rect;

fn draw(uniform: bool, corners: CornerSpec, thickness: u16) -> Vec<u8> {
    let mut fb = Pixmap::new(200, 120, 1);
    fb.draw_rectangle(&rect![0, 0, 200, 120], WHITE);
    let rect = rect![10, 7, 190, 113];
    let border = BorderSpec { thickness, color: BLACK };
    if uniform {
        fb.draw_rounded_rectangle_with_border(&rect, &corners, &border, &GRAY10);
        fb.draw_rounded_rectangle(&rect![60, 40, 140, 80], &corners, GRAY10);
    } else {
        let fill = |_: i32, _: i32| -> Color { GRAY10 };
        fb.draw_rounded_rectangle_with_border(&rect, &corners, &border, &fill);
        // Reference for the plain rounded rectangle: drawn pixel by pixel with a
        // zero-thickness border of the same color.
        fb.draw_rounded_rectangle_with_border(&rect![60, 40, 140, 80], &corners,
                                              &BorderSpec { thickness: 0, color: GRAY10 }, &fill);
    }
    fb.data
}

#[test]
fn rounded_rectangles_fast_path() {
    for corners in [CornerSpec::Uniform(18), CornerSpec::North(12), CornerSpec::Uniform(0)] {
        for thickness in [0, 2, 5] {
            assert!(draw(true, corners.clone(), thickness) == draw(false, corners.clone(), thickness),
                    "{:?} thickness {}", corners, thickness);
        }
    }
}
