//! The tokens of docs/05 section 2.1 in the two themes, and the dim table
//! of section 2.3.

use sk_ui::tokens::{DIM, HIGHLIGHT, PANEL_BOTTOM, PANEL_TOP, SHADOW, TOKENS, Theme, Token, dim};
use sk_ui::{Canvas, Rect};

/// The table of docs/05, written out again.
const NORMAL: [(Token, u32); 16] = [
    (Token::Void, 0x06080C),
    (Token::Base, 0x0A0D12),
    (Token::Panel, 0x10151D),
    (Token::Raised, 0x18202B),
    (Token::Select, 0x1B2A38),
    (Token::Text, 0xE9EEF5),
    (Token::Text2, 0xAAB6C5),
    (Token::Muted, 0x8492A6),
    (Token::Cyan, 0x3DDCFF),
    (Token::CyanDeep, 0x12A5CC),
    (Token::Red, 0xFF6B74),
    (Token::Amber, 0xFFB938),
    (Token::Border, 0x2A3646),
    (Token::BorderStrong, 0x6B7F99),
    (Token::DangerBg, 0x2A1216),
    (Token::WarnBg, 0x2A2010),
];

/// What Contrast+ changes: five grounds are black, text is white, the two
/// lesser texts are one colour, and every boundary is `border-strong`.
const CONTRAST: [(Token, u32); 9] = [
    (Token::Panel, 0x000000),
    (Token::Raised, 0x000000),
    (Token::Select, 0x000000),
    (Token::DangerBg, 0x000000),
    (Token::WarnBg, 0x000000),
    (Token::Text, 0xFFFFFF),
    (Token::Text2, 0xAAB6C5),
    (Token::Muted, 0xAAB6C5),
    (Token::Border, 0x6B7F99),
];

/// The bytes a fill in `rgb` leaves in a canvas.
fn drawn(rgb: u32) -> [u8; 4] {
    let mut one = [0xEEu8; 4];
    let mut canvas = Canvas::new(&mut one, 1, 1).unwrap();
    canvas.fill(Rect::new(0, 0, 1, 1), rgb);
    one
}

#[test]
fn each_token_is_these_bytes_in_the_normal_theme() {
    for (token, rgb) in NORMAL {
        assert_eq!(Theme::Normal.rgb(token), rgb, "{token:?}");
        assert_eq!(drawn(Theme::Normal.rgb(token)), [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0], "{token:?}");
    }
}

#[test]
fn contrast_changes_these_nine_tokens_and_no_other() {
    for (token, normal) in NORMAL {
        let changed = CONTRAST.iter().find(|(changed, _)| *changed == token);
        let rgb = changed.map_or(normal, |&(_, rgb)| rgb);
        assert_eq!(Theme::Contrast.rgb(token), rgb, "{token:?}");
        assert_eq!(drawn(Theme::Contrast.rgb(token)), [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0], "{token:?}");
    }
}

#[test]
fn the_list_of_tokens_has_each_of_them_once_in_the_order_of_the_table() {
    assert_eq!(TOKENS.to_vec(), NORMAL.iter().map(|&(token, _)| token).collect::<Vec<_>>());
}

#[test]
fn the_dim_table_is_45_hundredths_rounded() {
    for value in 0..=255u32 {
        assert_eq!(u32::from(DIM[value as usize]), (value * 45 + 50) / 100, "{value}");
        assert_eq!(dim(value as u8), DIM[value as usize]);
    }
    assert_eq!([DIM[0], DIM[1], DIM[2], DIM[0xE9], DIM[255]], [0, 0, 1, 105, 115]);
}

#[test]
fn under_a_sheet_a_colour_is_dimmed_by_channel_or_is_black() {
    assert_eq!(Theme::Normal.dimmed(0xE9EEF5), 0x696B6E);
    assert_eq!(Theme::Normal.dimmed(0x000000), 0x000000);
    assert_eq!(Theme::Normal.dimmed(0xFF00FF), 0x730073);
    for (_, rgb) in NORMAL {
        assert_eq!(Theme::Contrast.dimmed(rgb), 0);
    }
}

#[test]
fn a_theme_has_the_word_the_text_copies_use() {
    assert_eq!((Theme::Normal.name(), Theme::Contrast.name()), ("normal", "contrast"));
}

#[test]
fn the_panel_of_stage_one_has_these_four_colours() {
    assert_eq!([PANEL_TOP, PANEL_BOTTOM, HIGHLIGHT, SHADOW], [0x131924, 0x0E131A, 0x2C3A4C, 0x04060A]);
}
