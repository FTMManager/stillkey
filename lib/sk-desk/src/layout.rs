//! Every rectangle of the desktop, from the screen's size (docs/05 section
//! 3.1). `xtask` samples its screenshots in these same rectangles.

use sk_ui::Rect;

/// The height of the top bar.
pub const TOP_BAR_ROWS: u32 = 32;
/// The height of the shelf.
pub const SHELF_ROWS: u32 = 40;

/// The bands of the desktop, from the top: the top bar, the app area, the
/// shelf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub screen: Rect,
    pub top_bar: Rect,
    pub app: Rect,
    pub shelf: Rect,
}

impl Layout {
    /// The layout of a screen of `width` by `height`; `None` when the two
    /// bars leave no row for an app.
    pub fn of(width: u32, height: u32) -> Option<Layout> {
        let app = height.checked_sub(TOP_BAR_ROWS + SHELF_ROWS).filter(|&rows| rows > 0 && width > 0)?;
        Some(Layout {
            screen: Rect::new(0, 0, width, height),
            top_bar: Rect::new(0, 0, width, TOP_BAR_ROWS),
            app: Rect::new(0, TOP_BAR_ROWS, width, app),
            shelf: Rect::new(0, TOP_BAR_ROWS + app, width, SHELF_ROWS),
        })
    }
}
