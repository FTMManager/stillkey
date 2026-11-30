//! The shapes of docs/05 sections 2.3 and 6 in the two themes.

mod common;

use common::{GROUND, art, channels, count, picture, untouched_outside};
use sk_ui::font::Size;
use sk_ui::tokens::{HIGHLIGHT, PANEL_BOTTOM, PANEL_TOP, SHADOW, Theme, Token};
use sk_ui::{Canvas, Rect, icons, widgets};

const CYAN: u32 = 0x3DDCFF;
const VOID: u32 = 0x06080C;
const BORDER: u32 = 0x2A3646;
const BORDER_STRONG: u32 = 0x6B7F99;

#[test]
fn a_panel_is_the_gradient_between_a_highlight_and_a_shadow() {
    let mut bytes = picture(20, 12, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 20, 12).unwrap();
    let rect = Rect::new(2, 2, 16, 8);
    widgets::panel(&mut canvas, Theme::Normal, rect);
    assert!(untouched_outside(&canvas, rect, GROUND));
    let (top, bottom) = (channels(PANEL_TOP), channels(PANEL_BOTTOM));
    for x in 2..18 {
        assert_eq!(canvas.at(x, 2), Some(HIGHLIGHT), "column {x}");
        assert_eq!(canvas.at(x, 9), Some(SHADOW), "column {x}");
        for y in 3..9 {
            let pixel = channels(canvas.at(x, y).unwrap());
            for channel in 0..3 {
                assert!((bottom[channel]..=top[channel]).contains(&pixel[channel]), "pixel {x},{y}");
            }
        }
    }
}

#[test]
fn a_panel_in_contrast_is_black_with_an_outline() {
    let mut bytes = picture(20, 12, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 20, 12).unwrap();
    let rect = Rect::new(2, 2, 16, 8);
    widgets::panel(&mut canvas, Theme::Contrast, rect);
    assert!(untouched_outside(&canvas, rect, GROUND));
    assert_eq!(count(&canvas, 0x000000), 14 * 6);
    assert_eq!(count(&canvas, BORDER_STRONG), 16 * 8 - 14 * 6);
    assert_eq!(
        (canvas.at(2, 2), canvas.at(17, 9), canvas.at(3, 3)),
        (Some(BORDER_STRONG), Some(BORDER_STRONG), Some(0))
    );
}

#[test]
fn a_panel_of_one_row_or_none() {
    let mut bytes = picture(8, 4, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 8, 4).unwrap();
    for theme in [Theme::Normal, Theme::Contrast] {
        widgets::panel(&mut canvas, theme, Rect::new(0, 0, 8, 0));
        widgets::panel(&mut canvas, theme, Rect::new(0, 0, 0, 4));
    }
    assert_eq!(count(&canvas, GROUND), 8 * 4);
    widgets::panel(&mut canvas, Theme::Normal, Rect::new(0, 1, 8, 1));
    assert_eq!(count(&canvas, HIGHLIGHT), 8);
}

#[test]
fn a_rule_is_one_row_of_the_border() {
    let mut bytes = picture(8, 3, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 8, 3).unwrap();
    widgets::rule(&mut canvas, Theme::Normal, 1, 1, 6);
    assert_eq!(art(&canvas, canvas.bounds(), BORDER), ["........", ".######.", "........"]);
    widgets::rule(&mut canvas, Theme::Contrast, 1, 1, 6);
    assert_eq!(art(&canvas, canvas.bounds(), BORDER_STRONG), ["........", ".######.", "........"]);
}

#[test]
fn the_focus_mark_is_two_pixels_of_cyan_outside_a_gap_of_one() {
    let mut bytes = picture(20, 14, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 20, 14).unwrap();
    let control = Rect::new(5, 5, 10, 4);
    widgets::focus(&mut canvas, Theme::Normal, control);
    let cyan = [
        "....................",
        "....................",
        "..################..",
        "..################..",
        "..##............##..",
        "..##............##..",
        "..##............##..",
        "..##............##..",
        "..##............##..",
        "..##............##..",
        "..################..",
        "..################..",
        "....................",
        "....................",
    ];
    assert_eq!(art(&canvas, canvas.bounds(), CYAN), cyan);
    let gap = [
        "....................",
        "....................",
        "....................",
        "....................",
        "....############....",
        "....#..........#....",
        "....#..........#....",
        "....#..........#....",
        "....#..........#....",
        "....############....",
        "....................",
        "....................",
        "....................",
        "....................",
    ];
    assert_eq!(art(&canvas, canvas.bounds(), VOID), gap);
    // The control itself is not drawn on.
    assert_eq!(count(&canvas, GROUND), 20 * 14 - (16 * 10 - 10 * 4));
    assert_eq!(widgets::FOCUS_REACH, 3);
}

#[test]
fn a_remembered_focus_is_one_pixel_of_the_strong_border_and_dashed_in_contrast() {
    let control = Rect::new(3, 3, 14, 2);
    let mut bytes = picture(20, 8, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 20, 8).unwrap();
    widgets::remembered(&mut canvas, Theme::Normal, control);
    let whole = [
        "....................",
        "....................",
        "..################..",
        "..#..............#..",
        "..#..............#..",
        "..################..",
        "....................",
        "....................",
    ];
    assert_eq!(art(&canvas, canvas.bounds(), BORDER_STRONG), whole);

    let mut bytes = picture(20, 8, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 20, 8).unwrap();
    widgets::remembered(&mut canvas, Theme::Contrast, control);
    let dashed = [
        "....................",
        "....................",
        "..####....####...#..",
        "..#..............#..",
        "..#..............#..",
        "..####....####...#..",
        "....................",
        "....................",
    ];
    assert_eq!(art(&canvas, canvas.bounds(), BORDER_STRONG), dashed);
    // Between the dashes the outline is `void`, not what was there before.
    assert_eq!((canvas.at(6, 2), canvas.at(16, 5)), (Some(VOID), Some(VOID)));
}

#[test]
fn text_stands_in_the_middle_of_its_row() {
    assert_eq!(widgets::middle(Rect::new(0, 0, 100, 32), Size::Body), 8, "rows 8 to 23 of the top bar");
    assert_eq!(widgets::middle(Rect::new(0, 100, 100, 28), Size::Body), 106);
    assert_eq!(widgets::middle(Rect::new(0, 100, 100, 40), Size::Heading), 108);
    assert_eq!(widgets::middle(Rect::new(0, 100, 100, 10), Size::Title), 100, "a row lower than its text");
}

#[test]
fn a_button_is_a_raised_box_with_its_label_in_the_middle() {
    for theme in [Theme::Normal, Theme::Contrast] {
        let mut bytes = picture(60, 40, GROUND);
        let mut canvas = Canvas::new(&mut bytes, 60, 40).unwrap();
        let rect = Rect::new(8, 8, 44, 24);
        widgets::button(&mut canvas, theme, rect, "Deny", false);
        assert!(untouched_outside(&canvas, rect, GROUND));
        let text = theme.rgb(Token::Text);
        // The label alone, drawn where the middle is: 8 + (44 - 32) / 2, 8 + (24 - 16) / 2.
        let mut label_bytes = picture(60, 40, GROUND);
        let mut label = Canvas::new(&mut label_bytes, 60, 40).unwrap();
        label.text(14, 12, Size::Body, text, "Deny");
        assert_eq!(art(&canvas, canvas.bounds(), text), art(&label, label.bounds(), text));
        assert!(count(&canvas, text) > 0);
        // The outline, and the fill everywhere else.
        assert_eq!(count(&canvas, theme.rgb(Token::BorderStrong)), 44 * 24 - 42 * 22);
        assert_eq!(count(&canvas, theme.rgb(Token::Raised)), 42 * 22 - count(&canvas, text));
        // A label wider than its button is cut at the button's edge.
        widgets::button(&mut canvas, theme, rect, "A label too long for it", true);
        assert!(untouched_outside(&canvas, rect.outset(widgets::FOCUS_REACH), GROUND));
        assert_eq!(count(&canvas, theme.rgb(Token::BorderStrong)), 44 * 24 - 42 * 22);
        assert_eq!(canvas.clip(), canvas.bounds(), "the clip is what it was");
    }
}

#[test]
fn a_button_with_the_focus_has_the_focus_mark_around_it() {
    let rect = Rect::new(8, 8, 44, 24);
    let mut plain_bytes = picture(60, 40, GROUND);
    let mut plain = Canvas::new(&mut plain_bytes, 60, 40).unwrap();
    widgets::button(&mut plain, Theme::Normal, rect, "Keep", false);
    widgets::focus(&mut plain, Theme::Normal, rect);
    let mut bytes = picture(60, 40, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 60, 40).unwrap();
    widgets::button(&mut canvas, Theme::Normal, rect, "Keep", true);
    assert_eq!(canvas.bytes(), plain.bytes());
    assert_eq!((canvas.at(5, 5), canvas.at(7, 7), canvas.at(8, 8)), (Some(CYAN), Some(VOID), Some(BORDER_STRONG)));
}

#[test]
fn the_selected_row_has_its_ground_and_a_bar_of_four_pixels() {
    let row = Rect::new(1, 1, 18, 5);
    let mut bytes = picture(20, 7, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 20, 7).unwrap();
    widgets::selection(&mut canvas, Theme::Normal, row);
    assert!(untouched_outside(&canvas, row, GROUND));
    assert_eq!(art(&canvas, row, CYAN), ["####.............."; 5]);
    assert_eq!(count(&canvas, 0x1B2A38), 14 * 5);

    // Contrast+ adds an outline, so the row is told from one with the focus.
    let mut bytes = picture(20, 7, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 20, 7).unwrap();
    widgets::selection(&mut canvas, Theme::Contrast, row);
    assert!(untouched_outside(&canvas, row, GROUND));
    assert_eq!(art(&canvas, row, CYAN), ["####.............."; 5]);
    let outline =
        ["....##############", ".................#", ".................#", ".................#", "....##############"];
    assert_eq!(art(&canvas, row, BORDER_STRONG), outline);
    assert_eq!(count(&canvas, 0x000000), 13 * 3);
    assert_eq!(widgets::SELECTION_BAR, 4);
}

#[test]
fn the_trusted_band_is_cyan_with_the_key_and_its_text_in_void() {
    // The top bar: 32 rows, body text.
    let mut bytes = picture(200, 32, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 200, 32).unwrap();
    let end = widgets::band(&mut canvas, Theme::Normal, Rect::new(0, 0, 200, 32), Size::Body, "Stillkey asks");
    assert_eq!(end, 16 + 8 + 8 + 13 * 8);
    let mut same_bytes = picture(200, 32, CYAN);
    let mut same = Canvas::new(&mut same_bytes, 200, 32).unwrap();
    same.bits(16, 8, &icons::KEY, 8, VOID);
    same.text(32, 8, Size::Body, VOID, "Stillkey asks");
    assert_eq!(canvas.bytes(), same.bytes());
    assert_eq!(count(&canvas, GROUND), 0);

    // The sheet's own band: heading text and the key of that size.
    let mut bytes = picture(300, 60, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 300, 60).unwrap();
    let rect = Rect::new(10, 10, 280, 40);
    let end = widgets::band(&mut canvas, Theme::Contrast, rect, Size::Heading, "Ab");
    assert_eq!(end, 10 + 16 + 12 + 12 + 2 * 12);
    assert!(untouched_outside(&canvas, rect, GROUND));
    let mut same_bytes = picture(300, 60, GROUND);
    let mut same = Canvas::new(&mut same_bytes, 300, 60).unwrap();
    same.fill(rect, CYAN);
    same.bits(26, 18, &icons::KEY_LARGE, 12, VOID);
    same.text(50, 18, Size::Heading, VOID, "Ab");
    assert_eq!(canvas.bytes(), same.bytes());
    assert_eq!(widgets::PADDING, 16);
}
