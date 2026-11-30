//! Where everything is on the screens (docs/05 section 3, docs/12 section
//! 8.8).

use sk_desk::layout::{
    self, BUTTON_ROWS, BUTTON_WIDTH, DETAIL_LINES, LAUNCHER_ROWS, LAUNCHER_WIDTH, LINE, Layout, PADDING, ROW,
    SHEET_BAND_ROWS, SHEET_PATH_LINES, SHEET_TEXT_LINES, SHEET_WIDTH, SHELF_ROWS, TABLE_SHARE, TILE_ROWS, TILE_WIDTH,
    TOP_BAR_ROWS,
};
use sk_ui::Rect;

/// The screens the rectangles are held to: the reference, the smallest two
/// modes the loader may choose, and a large one.
const SCREENS: [(u32, u32); 5] = [(1280, 800), (1024, 768), (1024, 720), (1920, 1080), (2560, 1440)];

#[test]
fn the_figures_of_the_design_at_1280_by_800() {
    let layout = Layout::of(1280, 800).unwrap();
    assert_eq!((TOP_BAR_ROWS, SHELF_ROWS, ROW, PADDING, LINE), (32, 40, 28, 16, 20));
    assert_eq!(layout.screen, Rect::new(0, 0, 1280, 800));
    assert_eq!(layout.top_bar, Rect::new(0, 0, 1280, 32));
    assert_eq!(layout.app, Rect::new(0, 32, 1280, 728));
    assert_eq!(layout.shelf, Rect::new(0, 760, 1280, 40));
    assert_eq!(layout.strip(), Rect::new(0, 732, 1280, 28));
}

#[test]
fn the_bands_fill_a_smaller_screen_and_do_not_overlap() {
    for (width, height) in [(1024, 768), (640, 480), (1, 73)] {
        let layout = Layout::of(width, height).unwrap();
        let bands = [layout.top_bar, layout.app, layout.shelf];
        let mut next = 0;
        for band in bands {
            assert_eq!((band.x, band.w, band.y), (0, width, next), "{width}x{height}");
            assert!(band.h > 0);
            next += band.h;
        }
        assert_eq!(next, height);
        assert!(layout.app.contains(layout.strip()) && layout.strip().bottom() == layout.app.bottom());
    }
}

#[test]
fn a_screen_without_room_for_an_app_has_no_layout() {
    assert_eq!(Layout::of(1280, 72), None);
    assert_eq!(Layout::of(1280, 0), None);
    assert_eq!(Layout::of(0, 800), None);
}

#[test]
fn the_desktop_is_drawn_from_1024_by_720_on() {
    assert_eq!((layout::MIN_WIDTH, layout::MIN_HEIGHT), (1024, 720));
    assert!(layout::fits(1024, 720) && layout::fits(1280, 800) && layout::fits(1920, 1080));
    assert!(!layout::fits(1023, 720) && !layout::fits(1024, 719) && !layout::fits(800, 600));
    assert!(!layout::fits(0, 0) && !layout::fits(u32::MAX, 719));
}

#[test]
fn the_launcher_at_1280_by_800() {
    let launcher = Layout::of(1280, 800).unwrap().launcher();
    assert_eq!((LAUNCHER_WIDTH, LAUNCHER_ROWS, DETAIL_LINES), (640, 6, 3));
    assert_eq!(launcher.panel, Rect::new(320, 186, 640, 420), "640 wide, in the middle of the app area");
    assert_eq!(launcher.title, Rect::new(336, 194, 608, 40));
    assert_eq!(launcher.field, Rect::new(336, 234, 608, 28));
    assert_eq!(launcher.list, Rect::new(328, 278, 624, 168));
    assert_eq!(launcher.details, Rect::new(336, 462, 608, 84));
    assert_eq!(launcher.hint, Rect::new(336, 562, 608, 28));
    assert_eq!(launcher.row(0), Some(Rect::new(328, 278, 624, 28)));
    assert_eq!(launcher.row(5), Some(Rect::new(328, 418, 624, 28)));
    assert_eq!((launcher.row(6), launcher.row(u32::MAX)), (None, None));
    assert_eq!(launcher.detail(2), Some(Rect::new(336, 518, 608, 28)));
    assert_eq!(launcher.detail(3), None);
}

#[test]
fn the_sheet_at_1280_by_800() {
    let sheet = Layout::of(1280, 800).unwrap().sheet();
    assert_eq!((SHEET_WIDTH, SHEET_BAND_ROWS, SHEET_PATH_LINES, SHEET_TEXT_LINES), (640, 40, 2, 5));
    assert_eq!((BUTTON_WIDTH, BUTTON_ROWS), (136, 32));
    assert_eq!(sheet.rect, Rect::new(320, 190, 640, 452), "in the middle of what is below the top bar");
    assert_eq!(sheet.band, Rect::new(320, 190, 640, 40));
    assert_eq!(sheet.title, Rect::new(336, 246, 608, 24));
    assert_eq!(sheet.facts, Rect::new(336, 286, 608, 140));
    assert_eq!(sheet.text, Rect::new(336, 438, 608, 100));
    assert_eq!(sheet.deny, Rect::new(480, 554, 136, 32));
    assert_eq!(sheet.allow, Rect::new(664, 554, 136, 32));
    assert_eq!(sheet.hint, Rect::new(336, 602, 608, 28));
    assert_eq!(sheet.fact(0), Some(Rect::new(336, 286, 608, 28)));
    assert_eq!(sheet.fact(4), Some(Rect::new(336, 398, 608, 28)));
    assert_eq!(sheet.fact(5), None);
    // Neither button is nearer the middle or larger than the other.
    assert_eq!(640 - sheet.deny.right(), sheet.allow.x - 640);
    assert_eq!((sheet.deny.w, sheet.deny.h, sheet.deny.y), (sheet.allow.w, sheet.allow.h, sheet.allow.y));
}

#[test]
fn the_workbench_at_1280_by_800() {
    let bench = Layout::of(1280, 800).unwrap().bench();
    assert_eq!(TABLE_SHARE, 58);
    assert_eq!(bench.screen, Rect::new(0, 0, 1280, 800));
    assert_eq!(bench.header, Rect::new(0, 0, 1280, 32));
    assert_eq!(bench.heads, Rect::new(0, 32, 736, 28));
    assert_eq!(bench.table, Rect::new(0, 60, 736, 684), "about 58 hundredths of the width, on the grid");
    assert_eq!(bench.title, Rect::new(737, 32, 543, 28));
    assert_eq!(bench.detail, Rect::new(737, 60, 543, 684));
    assert_eq!(bench.events, Rect::new(0, 744, 1280, 28));
    assert_eq!(bench.keys, Rect::new(0, 772, 1280, 28));
    assert_eq!((bench.rows(), bench.lines()), (24, 24));
    assert_eq!(bench.row(0), Some(Rect::new(0, 60, 736, 28)));
    assert_eq!(bench.row(23), Some(Rect::new(0, 704, 736, 28)));
    assert_eq!(bench.row(24), None);
    assert_eq!(bench.line(1), Some(Rect::new(737, 88, 543, 28)));
    assert_eq!(bench.line(24), None);
}

/// No two of the rectangles share a pixel.
fn apart(what: &str, rects: &[(&str, Rect)]) {
    for (at, (name, rect)) in rects.iter().enumerate() {
        assert!(!rect.is_empty(), "{what}: {name} is empty");
        for (other_name, other) in &rects[at + 1..] {
            assert!(!rect.overlaps(*other), "{what}: {name} {rect:?} and {other_name} {other:?} overlap");
        }
    }
}

/// Every one of the rectangles lies in `outer`.
fn inside(what: &str, outer: Rect, rects: &[(&str, Rect)]) {
    for (name, rect) in rects {
        assert!(outer.contains(*rect), "{what}: {name} {rect:?} leaves {outer:?}");
    }
}

#[test]
fn nothing_overlaps_or_leaves_the_screen() {
    for (width, height) in SCREENS {
        let what = format!("{width}x{height}");
        let layout = Layout::of(width, height).unwrap();

        let launcher = layout.launcher();
        let mut parts = vec![
            ("title", launcher.title),
            ("field", launcher.field),
            ("details", launcher.details),
            ("hint", launcher.hint),
        ];
        let names = ["row 0", "row 1", "row 2", "row 3", "row 4", "row 5"];
        parts.extend(names.iter().enumerate().map(|(at, name)| (*name, launcher.row(at as u32).unwrap())));
        apart(&what, &parts);
        // No glyph within four pixels of the panel's edge (docs/05 section 1).
        inside(&what, launcher.panel.inset(4), &parts);
        inside(&what, launcher.list, &parts[4..]);
        inside(&what, layout.app, &[("launcher", launcher.panel)]);
        assert!(!launcher.panel.overlaps(layout.strip()), "{what}: the strip is below the launcher");
        let details: Vec<Rect> = (0..DETAIL_LINES).map(|at| launcher.detail(at).unwrap()).collect();
        assert!(details.iter().all(|line| launcher.details.contains(*line)));
        // The panel is in the middle, to a pixel.
        assert!((launcher.panel.x - layout.app.x).abs_diff(layout.app.right() - launcher.panel.right()) <= 1);
        assert!((launcher.panel.y - layout.app.y).abs_diff(layout.app.bottom() - launcher.panel.bottom()) <= 1);

        let sheet = layout.sheet();
        let parts = [
            ("band", sheet.band),
            ("title", sheet.title),
            ("facts", sheet.facts),
            ("text", sheet.text),
            ("deny", sheet.deny),
            ("allow", sheet.allow),
            ("hint", sheet.hint),
        ];
        apart(&what, &parts);
        inside(&what, sheet.rect, &parts);
        inside(&what, sheet.rect.inset(4), &parts[1..]);
        // The focus mark of a button stays in the sheet and off its neighbours.
        let marks = [
            ("deny", sheet.deny.outset(3)),
            ("allow", sheet.allow.outset(3)),
            ("text", sheet.text),
            ("hint", sheet.hint),
        ];
        apart(&what, &marks);
        inside(&what, sheet.rect, &marks);
        // The sheet covers neither the top bar, which is the trust signal, nor the shelf.
        assert!(!sheet.rect.overlaps(layout.top_bar) && !sheet.rect.overlaps(layout.shelf), "{what}");
        inside(&what, layout.app, &[("sheet", sheet.rect)]);
        let facts: Vec<Rect> = (0..3 + SHEET_PATH_LINES).map(|at| sheet.fact(at).unwrap()).collect();
        assert!(facts.iter().all(|line| sheet.facts.contains(*line)));

        let bench = layout.bench();
        let parts = [
            ("header", bench.header),
            ("heads", bench.heads),
            ("table", bench.table),
            ("title", bench.title),
            ("detail", bench.detail),
            ("events", bench.events),
            ("keys", bench.keys),
        ];
        apart(&what, &parts);
        inside(&what, layout.screen, &parts);
        // Together they are the whole screen but the one column between the
        // table and the detail pane.
        let covered: u64 = parts.iter().map(|(_, rect)| u64::from(rect.w) * u64::from(rect.h)).sum();
        let divider = u64::from(bench.heads.h + bench.table.h);
        assert_eq!(covered + divider, u64::from(width) * u64::from(height), "{what}");
        assert_eq!((bench.table.w % 8, bench.detail.x), (0, bench.table.w + 1), "{what}");
        let share = u64::from(bench.table.w) * 100 / u64::from(width);
        assert!((57..=58).contains(&share), "{what}: the table has {share} hundredths of the width");
        assert!(bench.rows() >= 20 && bench.row(bench.rows() - 1).is_some() && bench.row(bench.rows()).is_none());
        assert!(bench.table.contains(bench.row(bench.rows() - 1).unwrap()));
        assert!(bench.detail.contains(bench.line(bench.lines() - 1).unwrap()));
    }
}

#[test]
fn a_screen_too_small_for_the_desktop_still_gives_rectangles_without_a_panic() {
    for (width, height) in [(1, 73), (640, 480), (100, 100), (u32::MAX, u32::MAX), (u32::MAX, 73)] {
        let layout = Layout::of(width, height).unwrap();
        let (launcher, sheet, bench) = (layout.launcher(), layout.sheet(), layout.bench());
        assert_eq!((launcher.panel.w, sheet.rect.w), (LAUNCHER_WIDTH, SHEET_WIDTH));
        assert_eq!(bench.screen, layout.screen);
        assert!(layout.strip().h <= ROW);
    }
}

#[test]
fn the_marker_and_the_tiles_at_1280_by_800() {
    let layout = Layout::of(1280, 800).unwrap();
    assert_eq!(layout.marker(), Rect::new(224, 8, 128, 16));
    assert_eq!((TILE_WIDTH, TILE_ROWS), (160, 32));
    assert_eq!(layout.tiles(), Rect::new(96, 764, 936, 32));
    assert_eq!(layout.tile_count(), 5);
    assert_eq!(layout.tile(0), Some(Rect::new(96, 764, 152, 32)));
    assert_eq!(layout.tile(4), Some(Rect::new(736, 764, 152, 32)));
    assert_eq!((layout.tile(5), layout.tile(u32::MAX)), (None, None));
    assert_eq!(Layout::of(1024, 768).unwrap().tile_count(), 4);
}

#[test]
fn the_marker_and_the_tiles_stay_in_their_bars() {
    for (width, height) in SCREENS {
        let what = format!("{width}x{height}");
        let layout = Layout::of(width, height).unwrap();
        assert!(layout.top_bar.contains(layout.marker()), "{what}");
        // The text of the bar is in its rows 8 to 23.
        assert_eq!((layout.marker().y, layout.marker().bottom()), (8, 24));
        assert!(layout.shelf.contains(layout.tiles()), "{what}");
        let count = layout.tile_count();
        assert!(count >= 4, "{what}: {count} tiles");
        for index in 0..count {
            let tile = layout.tile(index).unwrap();
            assert!(layout.tiles().contains(tile), "{what}: tile {index}");
            // The focus mark of a tile stays on the shelf and off the next tile.
            assert!(layout.shelf.contains(tile.outset(3)), "{what}: tile {index}");
            if let Some(next) = layout.tile(index + 1) {
                assert!(!tile.outset(3).overlaps(next.outset(3)), "{what}: tile {index}");
            }
        }
        assert_eq!(layout.tile(count), None);
        // The label of the shelf, 7 cells from the padding, ends before the first mark.
        assert!(layout.tile(0).unwrap().outset(3).x >= PADDING + 7 * 8);
    }
    for (width, height) in [(1, 73), (100, 100), (343, 480), (u32::MAX, u32::MAX)] {
        let layout = Layout::of(width, height).unwrap();
        assert!(layout.tile(layout.tile_count()).is_none());
        assert!(layout.tiles().right() <= width.max(96) && layout.marker().w == 128);
        assert_eq!(layout.tile_count() == 0, width < 96 + 248 + 160, "{width}");
    }
}
