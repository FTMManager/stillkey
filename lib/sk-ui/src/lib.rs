//! The `ui` library (docs/12 section 3): what `desktop` and the programs
//! with a window draw with. Tokens in two themes, a canvas over RGBX8888
//! bytes with a clip, flat fills, the panel gradient, text in three sizes,
//! icons, a copy from another picture, and the copy to a framebuffer in that
//! framebuffer's own format. Beside them the outline: the text a program
//! publishes of what its surface shows (docs/13 section 8.8).
//!
//! Pure code over byte slices, tested on the host. Nothing here panics on
//! any rectangle, any size or any text.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod buf;
pub mod font;
#[rustfmt::skip]
pub mod fonts;
pub mod icons;
pub mod outline;
pub mod tokens;
pub mod widgets;

use font::Size;
use tokens::{DIM, Theme};

/// Bytes a pixel, in a canvas and in a framebuffer.
pub const PIXEL: usize = 4;

/// A rectangle in pixels: its left and top edge, its width and its height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    /// The first column to the right of the rectangle.
    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.w)
    }

    /// The first row below the rectangle.
    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.h)
    }

    pub const fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// The part of the rectangle that lies in a picture of `width` by
    /// `height`; `None` when no pixel of it does.
    pub fn within(self, width: u32, height: u32) -> Option<Rect> {
        self.intersect(Rect::new(0, 0, width, height))
    }

    /// The pixels in both rectangles; `None` when there is none.
    pub fn intersect(self, other: Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (right, bottom) = (self.right().min(other.right()), self.bottom().min(other.bottom()));
        if x >= right || y >= bottom {
            return None;
        }
        Some(Rect { x, y, w: right - x, h: bottom - y })
    }

    /// The smallest rectangle that holds both. An empty rectangle adds
    /// nothing.
    pub fn union(self, other: Rect) -> Rect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let (right, bottom) = (self.right().max(other.right()), self.bottom().max(other.bottom()));
        Rect { x, y, w: right - x, h: bottom - y }
    }

    /// Whether every pixel of `other` is in this rectangle.
    pub fn contains(self, other: Rect) -> bool {
        other.x >= self.x && other.y >= self.y && other.right() <= self.right() && other.bottom() <= self.bottom()
    }

    pub fn overlaps(self, other: Rect) -> bool {
        self.intersect(other).is_some()
    }

    /// The rectangle with `by` pixels taken off each side; empty when
    /// nothing is left.
    pub fn inset(self, by: u32) -> Rect {
        let both = by.saturating_mul(2);
        if self.w <= both || self.h <= both {
            return Rect::new(self.x.saturating_add(by), self.y.saturating_add(by), 0, 0);
        }
        Rect { x: self.x + by, y: self.y + by, w: self.w - both, h: self.h - both }
    }

    /// The rectangle with `by` pixels added on each side, as far as there
    /// are columns and rows for them.
    pub fn outset(self, by: u32) -> Rect {
        let (x, y) = (self.x.saturating_sub(by), self.y.saturating_sub(by));
        let (right, bottom) = (self.right().saturating_add(by), self.bottom().saturating_add(by));
        Rect { x, y, w: right - x, h: bottom - y }
    }
}

/// The order of the bytes of a framebuffer's pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Red first, as in a canvas.
    Rgbx,
    /// Blue first.
    Bgrx,
}

/// A framebuffer to copy to: its size in pixels, the bytes from one row to
/// the next, and the order of a pixel's bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub order: Order,
}

/// The thresholds of the 4 by 4 ordered dither, in sixteenths.
const DITHER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

const fn pixel(rgb: u32) -> [u8; PIXEL] {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0]
}

/// A picture to draw into: four bytes a pixel, red first, the fourth zero,
/// row after row from the top with no bytes between the rows. Every drawing
/// call changes only pixels inside the clip, which is the whole picture
/// until `set_clip` says otherwise.
pub struct Canvas<'a> {
    bytes: &'a mut [u8],
    width: u32,
    height: u32,
    clip: Rect,
}

impl<'a> Canvas<'a> {
    /// A canvas over the first `width * height * 4` of `bytes`; `None`
    /// without a size or with fewer bytes than that.
    pub fn new(bytes: &'a mut [u8], width: u32, height: u32) -> Option<Canvas<'a>> {
        if width == 0 || height == 0 {
            return None;
        }
        let len = usize::try_from(u64::from(width) * u64::from(height)).ok()?.checked_mul(PIXEL)?;
        Some(Canvas { bytes: bytes.get_mut(..len)?, width, height, clip: Rect::new(0, 0, width, height) })
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The whole picture as a rectangle.
    pub const fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    /// The picture.
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }

    /// The colour of the pixel at `x`, `y`; `None` outside the picture.
    pub fn at(&self, x: u32, y: u32) -> Option<u32> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = (y as usize * self.width as usize + x as usize) * PIXEL;
        let at = &self.bytes[start..start + PIXEL];
        Some(u32::from(at[0]) << 16 | u32::from(at[1]) << 8 | u32::from(at[2]))
    }

    /// Limits every drawing call to the part of `clip` that lies in the
    /// picture. A clip with no pixel in the picture lets nothing be drawn.
    pub fn set_clip(&mut self, clip: Rect) {
        self.clip = clip.within(self.width, self.height).unwrap_or_default();
    }

    /// Drawing reaches the whole picture again.
    pub fn reset_clip(&mut self) {
        self.clip = self.bounds();
    }

    pub const fn clip(&self) -> Rect {
        self.clip
    }

    /// The bytes of the pixels `x` to `x + w` of row `y`, which the caller
    /// has clipped.
    fn span(&mut self, x: u32, y: u32, w: u32) -> &mut [u8] {
        let start = (y as usize * self.width as usize + x as usize) * PIXEL;
        &mut self.bytes[start..start + w as usize * PIXEL]
    }

    /// Gives every pixel of `rect` inside the clip the colour `0xRRGGBB`.
    pub fn fill(&mut self, rect: Rect, rgb: u32) {
        let Some(rect) = rect.intersect(self.clip) else {
            return;
        };
        let colour = pixel(rgb);
        for y in rect.y..rect.bottom() {
            for at in self.span(rect.x, y, rect.w).chunks_exact_mut(PIXEL) {
                at.copy_from_slice(&colour);
            }
        }
    }

    /// The outline of `rect`, `thick` pixels wide, drawn inside it.
    pub fn frame(&mut self, rect: Rect, thick: u32, rgb: u32) {
        if rect.is_empty() || thick == 0 {
            return;
        }
        if rect.w <= thick.saturating_mul(2) || rect.h <= thick.saturating_mul(2) {
            return self.fill(rect, rgb);
        }
        let sides = rect.h - thick * 2;
        self.fill(Rect::new(rect.x, rect.y, rect.w, thick), rgb);
        self.fill(Rect::new(rect.x, rect.bottom() - thick, rect.w, thick), rgb);
        self.fill(Rect::new(rect.x, rect.y + thick, thick, sides), rgb);
        self.fill(Rect::new(rect.right() - thick, rect.y + thick, thick, sides), rgb);
    }

    /// The outline of `rect`, one pixel wide, in dashes of four pixels with
    /// four between them.
    pub fn dashes(&mut self, rect: Rect, rgb: u32) {
        if rect.is_empty() {
            return;
        }
        let on = |step: u32| step % 8 < 4;
        for x in (rect.x..rect.right()).filter(|x| on(x - rect.x)) {
            self.fill(Rect::new(x, rect.y, 1, 1), rgb);
            self.fill(Rect::new(x, rect.bottom() - 1, 1, 1), rgb);
        }
        for y in (rect.y..rect.bottom()).filter(|y| on(y - rect.y)) {
            self.fill(Rect::new(rect.x, y, 1, 1), rgb);
            self.fill(Rect::new(rect.right() - 1, y, 1, 1), rgb);
        }
    }

    /// Fills `rect` with a gradient from `top`, in its first row, to
    /// `bottom`, in its last, with an ordered dither between them so that
    /// dark colours do not band (docs/05 section 6).
    pub fn gradient(&mut self, rect: Rect, top: u32, bottom: u32) {
        let Some(part) = rect.intersect(self.clip) else {
            return;
        };
        let steps = u64::from(rect.h.saturating_sub(1).max(1));
        let (from, to) = (pixel(top), pixel(bottom));
        for y in part.y..part.bottom() {
            let step = u64::from(y - rect.y);
            // Each channel in sixteenths, so the dither has something to
            // round.
            let mut fine = [0u32; 3];
            for (channel, fine) in fine.iter_mut().enumerate() {
                let (a, b) = (u64::from(from[channel]), u64::from(to[channel]));
                *fine = ((a * 16 * (steps - step.min(steps)) + b * 16 * step.min(steps)) / steps) as u32;
            }
            let thresholds = DITHER[(y % 4) as usize];
            let first = part.x;
            for (index, at) in self.span(part.x, y, part.w).chunks_exact_mut(PIXEL).enumerate() {
                let threshold = thresholds[(first as usize + index) % 4];
                for channel in 0..3 {
                    at[channel] = ((fine[channel] + threshold) / 16).min(255) as u8;
                }
                at[3] = 0;
            }
        }
    }

    /// Draws the pixels that are set in `rows`, a picture of one bit a
    /// pixel `width` wide whose left pixel is bit 15 of a row, with its top
    /// left corner at `x`, `y`.
    pub fn bits(&mut self, x: u32, y: u32, rows: &[u16], width: u32, rgb: u32) {
        let width = width.min(16);
        let height = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        let Some(part) = Rect::new(x, y, width, height).intersect(self.clip) else {
            return;
        };
        let colour = pixel(rgb);
        for row_y in part.y..part.bottom() {
            let row = rows[(row_y - y) as usize];
            if row == 0 {
                continue;
            }
            let first = part.x - x;
            for (index, at) in self.span(part.x, row_y, part.w).chunks_exact_mut(PIXEL).enumerate() {
                if row & (0x8000 >> (first as usize + index)) != 0 {
                    at.copy_from_slice(&colour);
                }
            }
        }
    }

    /// Draws `text` in one row of cells whose top left corner is at `x`,
    /// `y`, and gives the column after its last cell. A character without a
    /// glyph is drawn as `?`.
    pub fn text(&mut self, x: u32, y: u32, size: Size, rgb: u32, text: &str) -> u32 {
        let mut at = x;
        for ch in text.chars() {
            if at < self.clip.right() {
                self.bits(at, y, font::glyph(size, ch), size.width(), rgb);
            }
            at = at.saturating_add(size.width());
        }
        at
    }

    /// Draws `text` so that its last cell ends at the column `end`, and
    /// gives the column of its first cell. Text wider than there is room
    /// for starts at column 0 and runs past `end`.
    pub fn text_end(&mut self, end: u32, y: u32, size: Size, rgb: u32, text: &str) -> u32 {
        let x = end.saturating_sub(size.of(text));
        self.text(x, y, size, rgb, text);
        x
    }

    /// Copies the picture `src`, `src_width` by `src_height` pixels in the
    /// format of a canvas, to the canvas with its top left corner at the
    /// top left corner of `dest`. Only what lies in `dest`, in the clip and
    /// in the source is copied; with `dim`, each pixel as it is under a
    /// modal sheet in that theme. A source shorter than its size says is
    /// not drawn at all.
    pub fn blit(&mut self, dest: Rect, src: &[u8], src_width: u32, src_height: u32, dim: Option<Theme>) {
        let pixels = usize::try_from(u64::from(src_width) * u64::from(src_height)).ok();
        let whole = pixels.and_then(|pixels| pixels.checked_mul(PIXEL));
        if !whole.is_some_and(|whole| src.len() >= whole) {
            return;
        }
        let covered = Rect::new(dest.x, dest.y, dest.w.min(src_width), dest.h.min(src_height));
        let Some(part) = covered.intersect(self.clip) else {
            return;
        };
        for y in part.y..part.bottom() {
            let from_row = (y - dest.y) as usize * src_width as usize + (part.x - dest.x) as usize;
            let from = &src[from_row * PIXEL..][..part.w as usize * PIXEL];
            let to = self.span(part.x, y, part.w);
            match dim {
                None => {
                    for (to, from) in to.chunks_exact_mut(PIXEL).zip(from.chunks_exact(PIXEL)) {
                        to.copy_from_slice(&[from[0], from[1], from[2], 0]);
                    }
                }
                Some(Theme::Normal) => {
                    for (to, from) in to.chunks_exact_mut(PIXEL).zip(from.chunks_exact(PIXEL)) {
                        let dimmed = [DIM[from[0] as usize], DIM[from[1] as usize], DIM[from[2] as usize], 0];
                        to.copy_from_slice(&dimmed);
                    }
                }
                Some(Theme::Contrast) => to.fill(0),
            }
        }
    }

    /// Makes every pixel of `rect` inside the clip what it is under a modal
    /// sheet in `theme` (docs/05 section 2.3).
    pub fn dim(&mut self, rect: Rect, theme: Theme) {
        let Some(rect) = rect.intersect(self.clip) else {
            return;
        };
        for y in rect.y..rect.bottom() {
            let span = self.span(rect.x, y, rect.w);
            match theme {
                Theme::Normal => {
                    for at in span.chunks_exact_mut(PIXEL) {
                        at.copy_from_slice(&[DIM[at[0] as usize], DIM[at[1] as usize], DIM[at[2] as usize], 0]);
                    }
                }
                Theme::Contrast => span.fill(0),
            }
        }
    }

    /// Copies the pixels of `rect` to the same places of the framebuffer
    /// `out`, in its order of bytes. What lies outside the canvas or the
    /// framebuffer is left out; the clip does not count. Returns `false`,
    /// with nothing written, when `out` is not a buffer of the size and
    /// stride that `target` names.
    pub fn copy_out(&self, rect: Rect, target: &Target, out: &mut [u8]) -> bool {
        let stride = target.stride as usize;
        // The last row may end with its last pixel.
        let needed = (target.height as usize)
            .checked_sub(1)
            .and_then(|rows| rows.checked_mul(stride))
            .and_then(|bytes| bytes.checked_add((target.width as usize).checked_mul(PIXEL)?));
        let fits = needed.is_some_and(|needed| out.len() >= needed);
        if target.width == 0 || !fits || stride / PIXEL < target.width as usize {
            return false;
        }
        let Some(rect) = rect.within(self.width.min(target.width), self.height.min(target.height)) else {
            return true;
        };
        let (left, len) = (rect.x as usize * PIXEL, rect.w as usize * PIXEL);
        let row = self.width as usize * PIXEL;
        for y in rect.y as usize..(rect.y + rect.h) as usize {
            let from = &self.bytes[y * row + left..][..len];
            let to = &mut out[y * stride + left..][..len];
            match target.order {
                Order::Rgbx => to.copy_from_slice(from),
                Order::Bgrx => {
                    for (to, from) in to.chunks_exact_mut(PIXEL).zip(from.chunks_exact(PIXEL)) {
                        to.copy_from_slice(&[from[2], from[1], from[0], 0]);
                    }
                }
            }
        }
        true
    }
}
