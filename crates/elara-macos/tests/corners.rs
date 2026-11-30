//! Checks the shape of the round screen corners. Nothing is put on screen.
#![cfg(target_os = "macos")]

use elara_macos::render_screen_corner;

/// The alpha of the pixel at `x`, `y` of a corner drawn `side` pixels square, counting rows
/// from the top as the image is laid out.
fn alpha(pixels: &[u8], side: usize, x: usize, y: usize) -> u8 {
    pixels[(y * side + x) * 4 + 3]
}

#[test]
fn the_bottom_left_corner_is_black_at_the_corner_and_clear_towards_the_middle() {
    let (side, pixels) = render_screen_corner(10., 2., false);
    assert_eq!(side, 20);
    // The very corner of the display, bottom left, is covered.
    assert_eq!(alpha(&pixels, side, 0, side - 1), 255);
    // The corner towards the middle of the display, top right, is clear.
    assert_eq!(alpha(&pixels, side, side - 1, 0), 0);
    // The other two corners of the square are where the curve meets the edges of the
    // display: all but clear, the curve fading out smoothly there.
    assert!(alpha(&pixels, side, 0, 0) < 16);
    assert!(alpha(&pixels, side, side - 1, side - 1) < 16);
    // The middle of the square is outside the circle: black.
    assert_eq!(alpha(&pixels, side, 2, side - 3), 255);
    // Only pure black is drawn.
    assert!(pixels
        .chunks(4)
        .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0));
}

#[test]
fn the_bottom_right_corner_is_the_mirror_image() {
    let (side, left) = render_screen_corner(10., 2., false);
    let (_, right) = render_screen_corner(10., 2., true);
    for y in 0..side {
        for x in 0..side {
            // Give or take a step of smoothing at the edge of the curve.
            let (l, r) = (
                alpha(&left, side, x, y),
                alpha(&right, side, side - 1 - x, y),
            );
            assert!(l.abs_diff(r) <= 2, "at {x}, {y}: {l} and {r}");
        }
    }
}

#[test]
fn the_curve_follows_a_circle_of_the_radius() {
    let (side, pixels) = render_screen_corner(10., 2., false);
    // On the diagonal from the display's corner inwards, the curve is crossed at
    // r - r / sqrt(2) from the corner: about 5.9 pixels here.
    let covered: Vec<u8> = (0..side)
        .map(|i| alpha(&pixels, side, i, side - 1 - i))
        .collect();
    assert!(covered[..5].iter().all(|a| *a == 255), "{covered:?}");
    assert!(covered[7..].iter().all(|a| *a == 0), "{covered:?}");
}
