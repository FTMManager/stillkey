//! Every rectangle of the screens, from the screen's size (docs/05 section
//! 3). The programs draw in these rectangles and `xtask` samples its
//! screenshots in the same ones.

use sk_ui::Rect;

/// The height of the top bar.
pub const TOP_BAR_ROWS: u32 = 32;
/// The height of the shelf.
pub const SHELF_ROWS: u32 = 40;
/// The height of a row of a table or a list, and of a line of the
/// Workbench's detail pane: 16 rows of text with 6 above and 6 below.
pub const ROW: u32 = 28;
/// The height of a line of running text.
pub const LINE: u32 = 20;
/// The padding of a panel.
pub const PADDING: u32 = 16;
/// The smallest screen the desktop is drawn on (docs/12 section 4).
pub const MIN_WIDTH: u32 = 1024;
pub const MIN_HEIGHT: u32 = 720;

/// The width of the launcher's panel.
pub const LAUNCHER_WIDTH: u32 = 640;
/// How many rows of the launcher's list are on the screen at once.
pub const LAUNCHER_ROWS: u32 = 6;
/// The lines of the launcher's details.
pub const DETAIL_LINES: u32 = 3;

/// Where the top bar says that the Workbench shows registers: 26 cells
/// after the first glyph of the bar, which leaves the system's name and 12
/// cells for what is in front; 16 cells wide.
const MARKER_CELL: u32 = 26;
const MARKER_CELLS: u32 = 16;
/// The width of a tile's place on the shelf, of which the last 8 pixels are
/// the space to the next tile, and the height of a tile.
pub const TILE_WIDTH: u32 = 160;
pub const TILE_ROWS: u32 = 32;
/// What the shelf keeps free of tiles: its label on the left, and on the
/// right the padding, the 26 cells of its two keys and a space.
const SHELF_LABEL: u32 = 96;
const SHELF_KEYS: u32 = PADDING + 26 * 8 + 24;

/// The width of the request sheet.
pub const SHEET_WIDTH: u32 = 640;
/// The height of the sheet's band.
pub const SHEET_BAND_ROWS: u32 = 40;
/// The lines the sheet has for a path.
pub const SHEET_PATH_LINES: u32 = 2;
/// The lines the sheet has for what allowing means.
pub const SHEET_TEXT_LINES: u32 = 5;
/// The width and the height of a button, and half the space between the two
/// of a sheet.
pub const BUTTON_WIDTH: u32 = 136;
pub const BUTTON_ROWS: u32 = 32;
const BUTTON_APART: u32 = 24;
/// How many rows of a list sheet are on the screen at once.
pub const LIST_ROWS: u32 = 12;
/// The lines a list sheet has for what it says under its list.
pub const LIST_NOTE_LINES: u32 = 2;
/// The side of the box of a row's tick, and where it begins in its row:
/// after the bar of the selection and a cell.
const TICK: u32 = 12;
const TICK_AT: u32 = 12;

/// The share of the screen's width that the Workbench's table takes, in
/// hundredths.
pub const TABLE_SHARE: u32 = 58;

/// The bands of the desktop, from the top: the top bar, the app area, the
/// shelf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub screen: Rect,
    pub top_bar: Rect,
    pub app: Rect,
    pub shelf: Rect,
}

/// The launcher (docs/05 section 3.1): a panel in the middle of the app
/// area, and in it, from the top, a title, the field that filters, the list,
/// the details of the selected row and a line of hints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launcher {
    pub panel: Rect,
    pub title: Rect,
    pub field: Rect,
    pub list: Rect,
    pub details: Rect,
    pub hint: Rect,
}

/// The request sheet (docs/05 section 3.3): from the top its band, a title,
/// the three facts, what allowing means, the two buttons and a line of
/// hints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sheet {
    pub rect: Rect,
    pub band: Rect,
    pub title: Rect,
    pub facts: Rect,
    pub text: Rect,
    pub deny: Rect,
    pub allow: Rect,
    pub hint: Rect,
}

/// The list sheet and the access sheet (docs/05 section 3.4): from the top
/// its band, a title, who asks, the list, what is said under it, the two
/// buttons and a line of hints. It is as high as its rows need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListSheet {
    pub rect: Rect,
    pub band: Rect,
    pub title: Rect,
    pub who: Rect,
    pub list: Rect,
    pub note: Rect,
    pub deny: Rect,
    pub allow: Rect,
    pub hint: Rect,
}

/// The Workbench (docs/05 section 3.2), which has the whole screen: a
/// header, the table with its column heads on the left, the detail pane with
/// its title on the right, the strip of events and the line of keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bench {
    pub screen: Rect,
    pub header: Rect,
    pub heads: Rect,
    pub table: Rect,
    pub title: Rect,
    pub detail: Rect,
    pub events: Rect,
    pub keys: Rect,
}

/// Whether the desktop is drawn on a screen of this size.
pub const fn fits(width: u32, height: u32) -> bool {
    width >= MIN_WIDTH && height >= MIN_HEIGHT
}

/// `rows` rows of [`ROW`] from the top of `area`; `None` beyond the area.
fn row_of(area: Rect, index: u32) -> Option<Rect> {
    let top = index.checked_mul(ROW)?;
    let fits = top.checked_add(ROW).is_some_and(|bottom| bottom <= area.h);
    fits.then(|| Rect::new(area.x, area.y + top, area.w, ROW))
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

    /// The strip that tells how a request ended: the last row of the app
    /// area.
    pub fn strip(&self) -> Rect {
        let rows = ROW.min(self.app.h);
        Rect::new(self.app.x, self.app.bottom() - rows, self.app.w, rows)
    }

    /// Where the top bar says that the Workbench shows registers.
    pub fn marker(&self) -> Rect {
        let x = self.top_bar.x.saturating_add(PADDING + MARKER_CELL * 8);
        Rect::new(x, self.top_bar.y.saturating_add(8), MARKER_CELLS * 8, 16)
    }

    /// The part of the shelf that has the tiles.
    pub fn tiles(&self) -> Rect {
        let x = self.shelf.x.saturating_add(SHELF_LABEL);
        let right = self.shelf.right().saturating_sub(SHELF_KEYS).max(x);
        Rect::new(x, self.shelf.y + (SHELF_ROWS - TILE_ROWS) / 2, right - x, TILE_ROWS)
    }

    /// How many tiles the shelf has places for.
    pub fn tile_count(&self) -> u32 {
        self.tiles().w / TILE_WIDTH
    }

    /// The tile at place `index` from the left; `None` beyond the places.
    pub fn tile(&self, index: u32) -> Option<Rect> {
        let tiles = self.tiles();
        let fits = index < self.tile_count();
        fits.then(|| Rect::new(tiles.x + index * TILE_WIDTH, tiles.y, TILE_WIDTH - 8, TILE_ROWS))
    }

    /// The launcher, in the middle of the app area. On a screen that does
    /// not fit ([`fits`]) its rectangles may leave the screen.
    pub fn launcher(&self) -> Launcher {
        let inner = LAUNCHER_WIDTH - 2 * PADDING;
        let list_rows = LAUNCHER_ROWS * ROW;
        let detail_rows = DETAIL_LINES * ROW;
        // From the top: the title, the field, a rule, the list, a rule, the
        // details, a rule, the hints; 8 rows around each rule.
        let height = 48 + ROW + 16 + list_rows + 16 + detail_rows + 16 + ROW + PADDING;
        let x = self.app.x + self.app.w.saturating_sub(LAUNCHER_WIDTH) / 2;
        let y = self.app.y + self.app.h.saturating_sub(height) / 2;
        let field = y + 48;
        let list = field + ROW + 16;
        let details = list + list_rows + 16;
        let hint = details + detail_rows + 16;
        Launcher {
            panel: Rect::new(x, y, LAUNCHER_WIDTH, height),
            title: Rect::new(x + PADDING, y + 8, inner, 40),
            field: Rect::new(x + PADDING, field, inner, ROW),
            list: Rect::new(x + 8, list, LAUNCHER_WIDTH - 16, list_rows),
            details: Rect::new(x + PADDING, details, inner, detail_rows),
            hint: Rect::new(x + PADDING, hint, inner, ROW),
        }
    }

    /// The request sheet, in the middle of what is below the top bar, which
    /// stays as it is while a sheet is open.
    pub fn sheet(&self) -> Sheet {
        let inner = SHEET_WIDTH - 2 * PADDING;
        // The App line, the lines of the path, the line of the volume and
        // the Action line.
        let fact_rows = (3 + SHEET_PATH_LINES) * ROW;
        let text_rows = SHEET_TEXT_LINES * LINE;
        let below = self.screen.h.saturating_sub(TOP_BAR_ROWS);
        let title = SHEET_BAND_ROWS + PADDING;
        let facts = title + 24 + PADDING;
        let text = facts + fact_rows + 12;
        let buttons = text + text_rows + PADDING;
        let hint = buttons + BUTTON_ROWS + PADDING;
        let height = hint + ROW + 12;
        let x = self.screen.x + self.screen.w.saturating_sub(SHEET_WIDTH) / 2;
        let y = TOP_BAR_ROWS + below.saturating_sub(height) / 2;
        let middle = x + SHEET_WIDTH / 2;
        Sheet {
            rect: Rect::new(x, y, SHEET_WIDTH, height),
            band: Rect::new(x, y, SHEET_WIDTH, SHEET_BAND_ROWS),
            title: Rect::new(x + PADDING, y + title, inner, 24),
            facts: Rect::new(x + PADDING, y + facts, inner, fact_rows),
            text: Rect::new(x + PADDING, y + text, inner, text_rows),
            deny: Rect::new(middle - BUTTON_APART - BUTTON_WIDTH, y + buttons, BUTTON_WIDTH, BUTTON_ROWS),
            allow: Rect::new(middle + BUTTON_APART, y + buttons, BUTTON_WIDTH, BUTTON_ROWS),
            hint: Rect::new(x + PADDING, y + hint, inner, ROW),
        }
    }

    /// The sheet of a list of `rows` rows, in the middle of what is below
    /// the top bar: a row for each, one at least and [`LIST_ROWS`] at most.
    pub fn list_sheet(&self, rows: u32) -> ListSheet {
        let inner = SHEET_WIDTH - 2 * PADDING;
        let list_rows = rows.clamp(1, LIST_ROWS) * ROW;
        let below = self.screen.h.saturating_sub(TOP_BAR_ROWS);
        let title = SHEET_BAND_ROWS + PADDING;
        let who = title + 24 + 8;
        let list = who + ROW + 4;
        let note = list + list_rows + 8;
        let buttons = note + LIST_NOTE_LINES * LINE + PADDING;
        let hint = buttons + BUTTON_ROWS + 12;
        let height = hint + ROW + 12;
        let x = self.screen.x + self.screen.w.saturating_sub(SHEET_WIDTH) / 2;
        let y = TOP_BAR_ROWS + below.saturating_sub(height) / 2;
        let middle = x + SHEET_WIDTH / 2;
        ListSheet {
            rect: Rect::new(x, y, SHEET_WIDTH, height),
            band: Rect::new(x, y, SHEET_WIDTH, SHEET_BAND_ROWS),
            title: Rect::new(x + PADDING, y + title, inner, 24),
            who: Rect::new(x + PADDING, y + who, inner, ROW),
            list: Rect::new(x + 8, y + list, SHEET_WIDTH - 16, list_rows),
            note: Rect::new(x + PADDING, y + note, inner, LIST_NOTE_LINES * LINE),
            deny: Rect::new(middle - BUTTON_APART - BUTTON_WIDTH, y + buttons, BUTTON_WIDTH, BUTTON_ROWS),
            allow: Rect::new(middle + BUTTON_APART, y + buttons, BUTTON_WIDTH, BUTTON_ROWS),
            hint: Rect::new(x + PADDING, y + hint, inner, ROW),
        }
    }

    /// The Workbench, on the whole screen.
    pub fn bench(&self) -> Bench {
        let (width, height) = (self.screen.w, self.screen.h);
        // The table ends on the 8 pixel grid; one column divides it from the
        // detail pane.
        let table = (u64::from(width) * u64::from(TABLE_SHARE) / 100) as u32 / 8 * 8;
        let detail = (table + 1).min(width);
        let top = TOP_BAR_ROWS + ROW;
        let body = height.saturating_sub(top + 2 * ROW);
        Bench {
            screen: self.screen,
            header: Rect::new(0, 0, width, TOP_BAR_ROWS),
            heads: Rect::new(0, TOP_BAR_ROWS, table, ROW),
            table: Rect::new(0, top, table, body),
            title: Rect::new(detail, TOP_BAR_ROWS, width - detail, ROW),
            detail: Rect::new(detail, top, width - detail, body),
            events: Rect::new(0, top + body, width, ROW),
            keys: Rect::new(0, top + body + ROW, width, ROW),
        }
    }
}

impl Launcher {
    /// The rectangle of the list's row `index`, counted from the first row
    /// that is on the screen; `None` from [`LAUNCHER_ROWS`] on.
    pub fn row(&self, index: u32) -> Option<Rect> {
        row_of(self.list, index)
    }

    /// The rectangle of line `index` of the details.
    pub fn detail(&self, index: u32) -> Option<Rect> {
        row_of(self.details, index)
    }
}

impl Sheet {
    /// The rectangle of line `index` of the facts.
    pub fn fact(&self, index: u32) -> Option<Rect> {
        row_of(self.facts, index)
    }
}

impl ListSheet {
    /// The rectangle of the list's row `index`, counted from the first row
    /// that is on the screen; `None` beyond the rows the sheet has.
    pub fn row(&self, index: u32) -> Option<Rect> {
        row_of(self.list, index)
    }

    /// The box of the tick of that row.
    pub fn tick(&self, index: u32) -> Option<Rect> {
        let row = self.row(index)?;
        Some(Rect::new(row.x + TICK_AT, row.y + (ROW - TICK) / 2, TICK, TICK))
    }
}

impl Bench {
    /// How many rows of the table are on the screen at once.
    pub fn rows(&self) -> u32 {
        self.table.h / ROW
    }

    /// The rectangle of the table's row `index`, counted from the first row
    /// that is on the screen.
    pub fn row(&self, index: u32) -> Option<Rect> {
        row_of(self.table, index)
    }

    /// How many lines the detail pane has.
    pub fn lines(&self) -> u32 {
        self.detail.h / ROW
    }

    /// The rectangle of line `index` of the detail pane.
    pub fn line(&self, index: u32) -> Option<Rect> {
        row_of(self.detail, index)
    }
}
