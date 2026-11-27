//! Where the desktop's bands are (docs/05 section 3.1, docs/12 section 8.8).

use sk_desk::layout::{Layout, SHELF_ROWS, TOP_BAR_ROWS};
use sk_ui::Rect;

#[test]
fn the_figures_of_the_design_at_1280_by_800() {
    let layout = Layout::of(1280, 800).unwrap();
    assert_eq!((TOP_BAR_ROWS, SHELF_ROWS), (32, 40));
    assert_eq!(layout.screen, Rect::new(0, 0, 1280, 800));
    assert_eq!(layout.top_bar, Rect::new(0, 0, 1280, 32));
    assert_eq!(layout.app, Rect::new(0, 32, 1280, 728));
    assert_eq!(layout.shelf, Rect::new(0, 760, 1280, 40));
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
    }
}

#[test]
fn a_screen_without_room_for_an_app_has_no_layout() {
    assert_eq!(Layout::of(1280, 72), None);
    assert_eq!(Layout::of(1280, 0), None);
    assert_eq!(Layout::of(0, 800), None);
}
