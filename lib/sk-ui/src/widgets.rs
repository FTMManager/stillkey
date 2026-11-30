//! The shapes every screen is made of (docs/05 sections 2.3 and 6), as
//! calls that draw into a canvas in a theme.

use crate::font::Size;
use crate::icons;
use crate::tokens::{HIGHLIGHT, PANEL_BOTTOM, PANEL_TOP, SHADOW, Theme, Token};
use crate::{Canvas, Rect};

/// The padding of a panel, and the space left of a band's first glyph.
pub const PADDING: u32 = 16;
/// The width of the bar that marks the selected row.
pub const SELECTION_BAR: u32 = 4;
/// How far the focus mark reaches beyond its control on each side.
pub const FOCUS_REACH: u32 = 3;

/// The row in which text of `size` is drawn to stand in the middle of
/// `rect`.
pub fn middle(rect: Rect, size: Size) -> u32 {
    rect.y.saturating_add(rect.h.saturating_sub(size.height()) / 2)
}

/// A panel. In the normal theme: the two-stop gradient, a highlight in its
/// first row and a shadow in its last. In Contrast+: black, with an outline.
pub fn panel(canvas: &mut Canvas, theme: Theme, rect: Rect) {
    if rect.is_empty() {
        return;
    }
    match theme {
        Theme::Normal => {
            canvas.gradient(rect, PANEL_TOP, PANEL_BOTTOM);
            canvas.fill(Rect::new(rect.x, rect.y, rect.w, 1), HIGHLIGHT);
            if rect.h > 1 {
                canvas.fill(Rect::new(rect.x, rect.bottom() - 1, rect.w, 1), SHADOW);
            }
        }
        Theme::Contrast => {
            canvas.fill(rect, theme.rgb(Token::Panel));
            canvas.frame(rect, 1, theme.rgb(Token::BorderStrong));
        }
    }
}

/// A hairline of `w` pixels from `x`, `y` to the right.
pub fn rule(canvas: &mut Canvas, theme: Theme, x: u32, y: u32, w: u32) {
    canvas.fill(Rect::new(x, y, w, 1), theme.rgb(Token::Border));
}

/// The focus mark: an outline of two pixels in `cyan` outside `control`,
/// with one pixel of `void` between them.
pub fn focus(canvas: &mut Canvas, theme: Theme, control: Rect) {
    canvas.frame(control.outset(1), 1, theme.rgb(Token::Void));
    canvas.frame(control.outset(FOCUS_REACH), 2, theme.rgb(Token::Cyan));
}

/// The mark of the focus a pane will have again when it is the active one:
/// one pixel of `border-strong` outside `control`, dashed in Contrast+,
/// where every boundary has that colour.
pub fn remembered(canvas: &mut Canvas, theme: Theme, control: Rect) {
    let colour = theme.rgb(Token::BorderStrong);
    match theme {
        Theme::Normal => canvas.frame(control.outset(1), 1, colour),
        Theme::Contrast => {
            canvas.frame(control.outset(1), 1, theme.rgb(Token::Void));
            canvas.dashes(control.outset(1), colour);
        }
    }
}

/// A button with its label in the middle, and the focus mark around it when
/// it has the focus. A label wider than the button is cut at its outline.
pub fn button(canvas: &mut Canvas, theme: Theme, rect: Rect, label: &str, focused: bool) {
    canvas.fill(rect, theme.rgb(Token::Raised));
    canvas.frame(rect, 1, theme.rgb(Token::BorderStrong));
    let outer = canvas.clip();
    if let Some(inner) = rect.inset(1).intersect(outer) {
        canvas.set_clip(inner);
        let x = rect.x.saturating_add(rect.w.saturating_sub(Size::Body.of(label)) / 2);
        canvas.text(x, middle(rect, Size::Body), Size::Body, theme.rgb(Token::Text), label);
        canvas.set_clip(outer);
    }
    if focused {
        focus(canvas, theme, rect);
    }
}

/// The ground of the selected row: the `select` fill and the bar of four
/// pixels in `cyan` at its left edge; in Contrast+ an outline as well.
pub fn selection(canvas: &mut Canvas, theme: Theme, row: Rect) {
    canvas.fill(row, theme.rgb(Token::Select));
    if theme == Theme::Contrast {
        canvas.frame(row, 1, theme.rgb(Token::BorderStrong));
    }
    canvas.fill(Rect::new(row.x, row.y, SELECTION_BAR.min(row.w), row.h), theme.rgb(Token::Cyan));
}

/// The trusted band (docs/05 section 3.3): `rect` in `cyan`, then the key
/// and `text` in `void`. Gives the column after the text.
pub fn band(canvas: &mut Canvas, theme: Theme, rect: Rect, size: Size, text: &str) -> u32 {
    canvas.fill(rect, theme.rgb(Token::Cyan));
    let ink = theme.rgb(Token::Void);
    let x = rect.x.saturating_add(PADDING);
    let (key, key_width, key_rows): (&[u16], u32, u32) = match size {
        Size::Body => (&icons::KEY, icons::WIDTH, 16),
        Size::Heading | Size::Title => (&icons::KEY_LARGE, icons::LARGE_WIDTH, 24),
    };
    canvas.bits(x, rect.y.saturating_add(rect.h.saturating_sub(key_rows) / 2), key, key_width, ink);
    let x = x.saturating_add(key_width).saturating_add(size.width());
    canvas.text(x, middle(rect, size), size, ink, text)
}
