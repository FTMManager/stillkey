//! What the tests of the `ui` library share.

#![allow(dead_code)]

use sk_ui::{Canvas, PIXEL, Rect};

/// The colour most tests start a picture in.
pub const GROUND: u32 = 0x01_02_03;
/// The colour most tests draw in.
pub const INK: u32 = 0xF1_E2_D3;

/// The bytes of a picture of `width` by `height` in which every pixel has
/// the colour `rgb`.
pub fn picture(width: u32, height: u32, rgb: u32) -> Vec<u8> {
    let pixel = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0];
    pixel.repeat((width * height) as usize)
}

/// The part `rect` of the canvas as rows of text: `#` where a pixel has the
/// colour `ink`, `.` where it has another.
pub fn art(canvas: &Canvas, rect: Rect, ink: u32) -> Vec<String> {
    let mark = |x, y| if canvas.at(x, y) == Some(ink) { '#' } else { '.' };
    (rect.y..rect.bottom()).map(|y| (rect.x..rect.right()).map(|x| mark(x, y)).collect::<String>()).collect()
}

/// How many pixels of the canvas have the colour `rgb`.
pub fn count(canvas: &Canvas, rgb: u32) -> usize {
    let pixel = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0];
    canvas.bytes().chunks_exact(PIXEL).filter(|at| *at == pixel).count()
}

/// Every pixel of the canvas outside `rect` has the colour `rgb`.
pub fn untouched_outside(canvas: &Canvas, rect: Rect, rgb: u32) -> bool {
    let inside = |x, y| x >= rect.x && x < rect.right() && y >= rect.y && y < rect.bottom();
    (0..canvas.height()).all(|y| (0..canvas.width()).all(|x| inside(x, y) || canvas.at(x, y) == Some(rgb)))
}

/// The three channels of a colour.
pub fn channels(rgb: u32) -> [u8; 3] {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
}
