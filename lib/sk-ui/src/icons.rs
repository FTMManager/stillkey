//! The project's own icons (docs/05 section 2.4): the key, the key with a
//! slash, the key's outline, the shield, the warning triangle, the square
//! and the barred circle. Each is a row of bits for each row of a cell, the
//! left pixel in bit 15, as [`crate::Canvas::bits`] draws them. `build.rs`
//! makes the tables from `assets/icons`.

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// The width of every icon but [`KEY_LARGE`]; they are 16 rows high.
pub const WIDTH: u32 = 8;
/// The width of [`KEY_LARGE`], which is 24 rows high.
pub const LARGE_WIDTH: u32 = 12;
