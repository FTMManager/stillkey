//! The canvas of docs/12 section 3: fills that stay inside it, and the copy
//! to a framebuffer with its own order of bytes and its own stride.

use sk_ui::tokens::{BASE, CYAN, VOID};
use sk_ui::{Canvas, Order, PIXEL, Rect, Target};

/// The pixel at `x`, `y` of a picture whose rows are `stride` bytes apart.
fn pixel(bytes: &[u8], stride: usize, x: usize, y: usize) -> [u8; 4] {
    bytes[y * stride + x * PIXEL..][..PIXEL].try_into().unwrap()
}

#[test]
fn a_token_is_these_three_bytes_and_a_zero() {
    for (token, bytes) in [(VOID, [0x06, 0x08, 0x0C, 0]), (BASE, [0x0A, 0x0D, 0x12, 0]), (CYAN, [0x3D, 0xDC, 0xFF, 0])]
    {
        let mut one = [0xEEu8; 4];
        let mut canvas = Canvas::new(&mut one, 1, 1).unwrap();
        canvas.fill(Rect::new(0, 0, 1, 1), token);
        assert_eq!(canvas.bytes(), bytes);
    }
}

#[test]
fn a_canvas_needs_a_size_and_its_bytes() {
    let mut bytes = [0u8; 4 * 3 * PIXEL + 5];
    assert!(Canvas::new(&mut bytes, 0, 3).is_none());
    assert!(Canvas::new(&mut bytes, 4, 0).is_none());
    assert!(Canvas::new(&mut bytes, 4, 4).is_none());
    assert!(Canvas::new(&mut bytes, u32::MAX, u32::MAX).is_none());
    // Bytes beyond the picture are not part of it.
    let canvas = Canvas::new(&mut bytes, 4, 3).unwrap();
    assert_eq!((canvas.width(), canvas.height(), canvas.bytes().len()), (4, 3, 4 * 3 * PIXEL));
}

#[test]
fn a_fill_changes_the_pixels_of_its_rectangle_and_no_other() {
    let mut bytes = [0u8; 5 * 4 * PIXEL];
    let mut canvas = Canvas::new(&mut bytes, 5, 4).unwrap();
    canvas.fill(Rect::new(1, 1, 3, 2), 0x112233);
    for y in 0..4 {
        for x in 0..5 {
            let inside = (1..4).contains(&x) && (1..3).contains(&y);
            let want = if inside { [0x11, 0x22, 0x33, 0] } else { [0; 4] };
            assert_eq!(pixel(canvas.bytes(), 5 * PIXEL, x, y), want, "pixel {x},{y}");
        }
    }
}

#[test]
fn nothing_is_drawn_outside_the_canvas() {
    let mut bytes = [0u8; 4 * 3 * PIXEL + 8];
    let mut canvas = Canvas::new(&mut bytes, 4, 3).unwrap();
    // Reaches over the right and the lower edge: the part inside is filled.
    canvas.fill(Rect::new(2, 1, 10, 10), 0xFFFFFF);
    let filled = |canvas: &Canvas| canvas.bytes().chunks_exact(PIXEL).filter(|px| px[0] == 0xFF).count();
    assert_eq!(filled(&canvas), 2 * 2);
    // Wholly outside, empty, or so large that a sum would overflow.
    for rect in [
        Rect::new(4, 0, 1, 1),
        Rect::new(0, 3, 1, 1),
        Rect::new(0, 0, 0, 3),
        Rect::new(0, 0, 4, 0),
        Rect::new(u32::MAX, 0, 5, 5),
        Rect::new(0, u32::MAX, 5, 5),
    ] {
        canvas.fill(rect, 0xFFFFFF);
        assert_eq!(filled(&canvas), 4, "{rect:?}");
    }
    canvas.fill(Rect::new(3, 2, u32::MAX, u32::MAX), 0xFFFFFF);
    assert_eq!(filled(&canvas), 4, "the corner pixel was white already");
    canvas.fill(Rect::new(0, 0, u32::MAX, u32::MAX), 0xFFFFFF);
    assert_eq!(filled(&canvas), 12);
    // The bytes behind the picture were never the canvas's.
    assert_eq!(bytes[4 * 3 * PIXEL..], [0; 8]);
}

#[test]
fn a_rectangle_is_cut_to_a_picture() {
    assert_eq!(Rect::new(2, 1, 10, 10).within(4, 3), Some(Rect::new(2, 1, 2, 2)));
    assert_eq!(Rect::new(0, 0, 4, 3).within(4, 3), Some(Rect::new(0, 0, 4, 3)));
    assert_eq!(Rect::new(4, 0, 1, 1).within(4, 3), None);
    assert_eq!(Rect::new(1, 1, 0, 1).within(4, 3), None);
    assert_eq!(Rect::new(1, 1, u32::MAX, u32::MAX).within(4, 3), Some(Rect::new(1, 1, 3, 2)));
}

/// A picture of 3 by 2 whose pixel at `x`, `y` is red `x`, green `y`, blue 7.
fn sample(bytes: &mut [u8]) -> Canvas<'_> {
    let mut canvas = Canvas::new(bytes, 3, 2).unwrap();
    for y in 0..2 {
        for x in 0..3 {
            canvas.fill(Rect::new(x, y, 1, 1), x << 16 | y << 8 | 7);
        }
    }
    canvas
}

#[test]
fn the_copy_to_bgrx_turns_each_pixel_and_leaves_the_rows_ends_alone() {
    let mut bytes = [0u8; 3 * 2 * PIXEL];
    let canvas = sample(&mut bytes);
    // Rows of five pixels for a picture of three.
    let target = Target { width: 3, height: 2, stride: 20, order: Order::Bgrx };
    let mut out = [0xEEu8; 40];
    assert!(canvas.copy_out(Rect::new(0, 0, 3, 2), &target, &mut out));
    for y in 0..2 {
        for x in 0..3 {
            assert_eq!(pixel(&out, 20, x, y), [7, y as u8, x as u8, 0], "pixel {x},{y}");
        }
        assert_eq!(out[y * 20 + 12..(y + 1) * 20], [0xEE; 8], "the end of row {y}");
    }
}

#[test]
fn the_copy_to_rgbx_keeps_each_pixel() {
    let mut bytes = [0u8; 3 * 2 * PIXEL];
    let canvas = sample(&mut bytes);
    let target = Target { width: 3, height: 2, stride: 12, order: Order::Rgbx };
    let mut out = [0xEEu8; 24];
    assert!(canvas.copy_out(Rect::new(0, 0, 3, 2), &target, &mut out));
    assert_eq!(out, canvas.bytes());
}

#[test]
fn the_copy_takes_the_rectangle_and_nothing_else() {
    let mut bytes = [0u8; 3 * 2 * PIXEL];
    let canvas = sample(&mut bytes);
    let target = Target { width: 3, height: 2, stride: 16, order: Order::Bgrx };
    let mut out = [0xEEu8; 32];
    assert!(canvas.copy_out(Rect::new(1, 1, 9, 9), &target, &mut out));
    for y in 0..2 {
        for x in 0..4 {
            let inside = y == 1 && (1..3).contains(&x);
            let want = if inside { [7, 1, x as u8, 0] } else { [0xEE; 4] };
            assert_eq!(pixel(&out, 16, x, y), want, "pixel {x},{y}");
        }
    }
    // A rectangle outside the picture copies nothing, and that is no failure.
    let mut out = [0xEEu8; 32];
    assert!(canvas.copy_out(Rect::new(3, 0, 1, 1), &target, &mut out));
    assert_eq!(out, [0xEE; 32]);
}

#[test]
fn a_smaller_framebuffer_gets_the_part_that_fits() {
    let mut bytes = [0u8; 3 * 2 * PIXEL];
    let canvas = sample(&mut bytes);
    let target = Target { width: 2, height: 1, stride: 8, order: Order::Rgbx };
    let mut out = [0xEEu8; 8];
    assert!(canvas.copy_out(Rect::new(0, 0, 3, 2), &target, &mut out));
    assert_eq!(out, [0, 0, 7, 0, 1, 0, 7, 0]);
}

#[test]
fn a_framebuffer_that_is_not_what_its_record_says_gets_nothing() {
    let mut bytes = [0u8; 3 * 2 * PIXEL];
    let canvas = sample(&mut bytes);
    let whole = Rect::new(0, 0, 3, 2);
    // The last row may end with its last pixel: 16 + 12 bytes are enough.
    let target = Target { width: 3, height: 2, stride: 16, order: Order::Bgrx };
    let mut out = [0xEEu8; 28];
    assert!(canvas.copy_out(whole, &target, &mut out));
    // One byte less is not.
    let mut out = [0xEEu8; 27];
    assert!(!canvas.copy_out(whole, &target, &mut out));
    assert_eq!(out, [0xEE; 27]);
    // Rows that are shorter than the picture is wide; no size at all.
    let mut out = [0xEEu8; 64];
    for target in [
        Target { width: 3, height: 2, stride: 11, order: Order::Bgrx },
        Target { width: 0, height: 2, stride: 16, order: Order::Bgrx },
        Target { width: 3, height: 0, stride: 16, order: Order::Bgrx },
        Target { width: u32::MAX, height: u32::MAX, stride: u32::MAX, order: Order::Bgrx },
    ] {
        assert!(!canvas.copy_out(whole, &target, &mut out));
        assert_eq!(out, [0xEE; 64]);
    }
}
