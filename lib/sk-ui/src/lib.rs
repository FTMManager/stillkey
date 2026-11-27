//! The `ui` library (docs/12 section 3): what `desktop` and the programs
//! with a window draw with. This is its first part: the tokens of the first
//! frame, a canvas over RGBX8888 bytes, flat fills, and the copy to a
//! framebuffer in that framebuffer's own format.
//!
//! Pure code over byte slices, tested on the host. Nothing here panics on
//! any rectangle or any size.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

/// Design tokens of docs/05 section 2, as `0xRRGGBB`.
pub mod tokens {
    /// The ground of the desktop.
    pub const VOID: u32 = 0x06_08_0C;
    /// The top bar and the shelf.
    pub const BASE: u32 = 0x0A_0D_12;
    pub const CYAN: u32 = 0x3D_DC_FF;
}

/// Bytes a pixel, in a canvas and in a framebuffer.
pub const PIXEL: usize = 4;

/// A rectangle in pixels: its left and top edge, its width and its height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

    /// The part of the rectangle that lies in a picture of `width` by
    /// `height`; `None` when no pixel of it does.
    pub fn within(self, width: u32, height: u32) -> Option<Rect> {
        if self.x >= width || self.y >= height || self.w == 0 || self.h == 0 {
            return None;
        }
        Some(Rect { x: self.x, y: self.y, w: self.w.min(width - self.x), h: self.h.min(height - self.y) })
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

/// A picture to draw into: four bytes a pixel, red first, the fourth zero,
/// row after row from the top with no bytes between the rows.
pub struct Canvas<'a> {
    bytes: &'a mut [u8],
    width: u32,
    height: u32,
}

impl<'a> Canvas<'a> {
    /// A canvas over the first `width * height * 4` of `bytes`; `None`
    /// without a size or with fewer bytes than that.
    pub fn new(bytes: &'a mut [u8], width: u32, height: u32) -> Option<Canvas<'a>> {
        if width == 0 || height == 0 {
            return None;
        }
        let len = usize::try_from(u64::from(width) * u64::from(height)).ok()?.checked_mul(PIXEL)?;
        Some(Canvas { bytes: bytes.get_mut(..len)?, width, height })
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The picture.
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }

    /// Gives every pixel of `rect` that lies in the canvas the colour
    /// `0xRRGGBB`.
    pub fn fill(&mut self, rect: Rect, rgb: u32) {
        let Some(rect) = rect.within(self.width, self.height) else {
            return;
        };
        let pixel = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0];
        let row = self.width as usize * PIXEL;
        for y in rect.y..rect.y + rect.h {
            let start = y as usize * row + rect.x as usize * PIXEL;
            for at in self.bytes[start..start + rect.w as usize * PIXEL].chunks_exact_mut(PIXEL) {
                at.copy_from_slice(&pixel);
            }
        }
    }

    /// Copies the pixels of `rect` to the same places of the framebuffer
    /// `out`, in its order of bytes. What lies outside the canvas or the
    /// framebuffer is left out. Returns `false`, with nothing written, when
    /// `out` is not a buffer of the size and stride that `target` names.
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
