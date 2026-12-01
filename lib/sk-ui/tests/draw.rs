//! Drawing (docs/12 sections 3 and 8.8): rectangles, the clip, outlines,
//! the panel gradient, text, and the copy from another picture.

mod common;

use common::{GROUND, INK, art, channels, count, picture, untouched_outside};
use sk_ui::font::{self, Size};
use sk_ui::tokens::{DIM, PANEL_BOTTOM, PANEL_TOP, Theme};
use sk_ui::{Canvas, PIXEL, Rect};

#[test]
fn rectangles_meet_join_grow_and_shrink() {
    let a = Rect::new(0, 0, 4, 4);
    assert_eq!(a.intersect(Rect::new(2, 2, 4, 4)), Some(Rect::new(2, 2, 2, 2)));
    assert_eq!(a.intersect(Rect::new(4, 0, 4, 4)), None, "rectangles that only touch share no pixel");
    assert_eq!(a.intersect(Rect::new(1, 1, 0, 2)), None);
    assert_eq!(a.intersect(Rect::new(3, 3, u32::MAX, u32::MAX)), Some(Rect::new(3, 3, 1, 1)));
    assert!(a.overlaps(Rect::new(3, 3, 9, 9)) && !a.overlaps(Rect::new(0, 4, 4, 1)));

    assert_eq!(Rect::new(0, 0, 2, 2).union(Rect::new(4, 5, 2, 2)), Rect::new(0, 0, 6, 7));
    assert_eq!(Rect::default().union(Rect::new(4, 5, 2, 2)), Rect::new(4, 5, 2, 2));
    assert_eq!(Rect::new(4, 5, 2, 2).union(Rect::new(9, 9, 0, 3)), Rect::new(4, 5, 2, 2));

    assert_eq!(Rect::new(10, 10, 20, 10).inset(2), Rect::new(12, 12, 16, 6));
    assert!(Rect::new(10, 10, 20, 10).inset(5).is_empty());
    // Nothing is left of a side: no width and no height, where the inner corner would be.
    assert_eq!(Rect::new(10, 10, 20, 10).inset(5), Rect::new(15, 15, 0, 0));
    assert_eq!(Rect::new(10, 10, 10, 20).inset(5), Rect::new(15, 15, 0, 0));
    assert!(Rect::new(10, 10, 20, 10).inset(u32::MAX).is_empty());
    assert_eq!(Rect::new(10, 10, 4, 4).outset(3), Rect::new(7, 7, 10, 10));
    assert_eq!(Rect::new(1, 1, 2, 2).outset(3), Rect::new(0, 0, 6, 6), "there is no column left of the first");

    assert!(a.contains(Rect::new(1, 1, 3, 3)) && a.contains(a));
    assert!(!a.contains(Rect::new(1, 1, 4, 3)));
    assert_eq!((Rect::new(3, 4, 5, 6).right(), Rect::new(3, 4, 5, 6).bottom()), (8, 10));
    assert_eq!(Rect::new(u32::MAX, u32::MAX, 5, 5).right(), u32::MAX);
    assert!(Rect::new(1, 1, 0, 5).is_empty() && Rect::new(1, 1, 5, 0).is_empty() && !a.is_empty());
}

/// Every call that draws, each made as large as the picture and larger.
fn every_call() -> Vec<(&'static str, Box<dyn Fn(&mut Canvas)>)> {
    let all = Rect::new(0, 0, 400, 400);
    let source = picture(40, 40, INK);
    let dimmed = source.clone();
    vec![
        ("fill", Box::new(move |canvas: &mut Canvas| canvas.fill(all, INK))),
        ("frame", Box::new(move |canvas: &mut Canvas| canvas.frame(Rect::new(0, 0, 40, 40), 12, INK))),
        (
            "dashes",
            Box::new(|canvas: &mut Canvas| {
                for at in 0..20 {
                    canvas.dashes(Rect::new(at, at, 40 - 2 * at, 40 - 2 * at), INK);
                }
            }),
        ),
        ("gradient", Box::new(move |canvas: &mut Canvas| canvas.gradient(all, INK, 0x808080))),
        (
            "bits",
            Box::new(|canvas: &mut Canvas| {
                for y in (0..40).step_by(2) {
                    canvas.bits(0, y, &[0xFFFF, 0xFFFF], 16, INK);
                    canvas.bits(16, y, &[0xFFFF, 0xFFFF], 16, INK);
                    canvas.bits(32, y, &[0xFFFF, 0xFFFF], 16, INK);
                }
            }),
        ),
        (
            "text",
            Box::new(|canvas: &mut Canvas| {
                for y in [0, 32] {
                    canvas.text(0, y, Size::Title, INK, "W#@");
                    canvas.text_end(40, y, Size::Title, INK, "W#@");
                }
            }),
        ),
        ("blit", Box::new(move |canvas: &mut Canvas| canvas.blit(all, &source, 40, 40, None))),
        ("blit dimmed", Box::new(move |canvas: &mut Canvas| canvas.blit(all, &dimmed, 40, 40, Some(Theme::Normal)))),
        ("dim", Box::new(move |canvas: &mut Canvas| canvas.dim(all, Theme::Contrast))),
    ]
}

#[test]
fn every_drawing_call_stays_inside_the_clip() {
    let clip = Rect::new(8, 9, 20, 17);
    for (name, call) in every_call() {
        let mut bytes = picture(40, 40, GROUND);
        let mut canvas = Canvas::new(&mut bytes, 40, 40).unwrap();
        canvas.set_clip(clip);
        assert_eq!(canvas.clip(), clip);
        call(&mut canvas);
        assert!(untouched_outside(&canvas, clip, GROUND), "{name} drew outside the clip");
        assert!(count(&canvas, GROUND) < 40 * 40, "{name} drew nothing at all");
    }
}

#[test]
fn a_clip_is_cut_to_the_picture_and_an_empty_one_lets_nothing_be_drawn() {
    let mut bytes = picture(40, 40, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 40, 40).unwrap();
    assert_eq!((canvas.clip(), canvas.bounds()), (Rect::new(0, 0, 40, 40), Rect::new(0, 0, 40, 40)));
    canvas.set_clip(Rect::new(30, 35, 100, 100));
    assert_eq!(canvas.clip(), Rect::new(30, 35, 10, 5));
    for outside in [Rect::new(40, 0, 5, 5), Rect::new(0, 0, 0, 9), Rect::new(u32::MAX, u32::MAX, 9, 9)] {
        canvas.set_clip(outside);
        assert!(canvas.clip().is_empty());
        for (name, call) in every_call() {
            call(&mut canvas);
            assert_eq!(count(&canvas, GROUND), 40 * 40, "{name} drew with an empty clip");
        }
    }
    canvas.reset_clip();
    canvas.fill(Rect::new(0, 0, 40, 40), INK);
    assert_eq!(count(&canvas, INK), 40 * 40);
}

#[test]
fn the_pixel_at_a_place_is_read_as_a_colour() {
    let mut bytes = picture(3, 2, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 3, 2).unwrap();
    canvas.fill(Rect::new(2, 1, 1, 1), 0xA1B2C3);
    assert_eq!((canvas.at(2, 1), canvas.at(0, 0)), (Some(0xA1B2C3), Some(GROUND)));
    assert_eq!((canvas.at(3, 0), canvas.at(0, 2), canvas.at(u32::MAX, u32::MAX)), (None, None, None));
}

#[test]
fn a_frame_is_as_thick_as_asked_and_inside_its_rectangle() {
    let mut bytes = picture(12, 10, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 12, 10).unwrap();
    canvas.frame(Rect::new(1, 1, 10, 8), 2, INK);
    let want = [
        "............",
        ".##########.",
        ".##########.",
        ".##......##.",
        ".##......##.",
        ".##......##.",
        ".##......##.",
        ".##########.",
        ".##########.",
        "............",
    ];
    assert_eq!(art(&canvas, canvas.bounds(), INK), want);
    // No thickness, no rectangle: nothing.
    canvas.frame(Rect::new(4, 4, 3, 3), 0, 0xFFFFFF);
    canvas.frame(Rect::new(4, 4, 0, 3), 1, 0xFFFFFF);
    assert_eq!(count(&canvas, 0xFFFFFF), 0);
    // A rectangle its outline leaves nothing of is filled.
    canvas.frame(Rect::new(4, 4, 4, 3), 2, 0xFFFFFF);
    assert_eq!(count(&canvas, 0xFFFFFF), 12);
    canvas.frame(Rect::new(0, 0, 2, 2), u32::MAX, 0xFFFFFF);
    assert_eq!(count(&canvas, 0xFFFFFF), 16);
}

#[test]
fn dashes_are_four_pixels_on_and_four_off_along_each_side() {
    let mut bytes = picture(18, 6, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 18, 6).unwrap();
    canvas.dashes(Rect::new(1, 1, 16, 4), INK);
    let want = [
        "..................",
        ".####....####...#.",
        ".#..............#.",
        ".#..............#.",
        ".####....####...#.",
        "..................",
    ];
    assert_eq!(art(&canvas, canvas.bounds(), INK), want);
}

#[test]
fn the_gradient_has_its_first_colour_in_the_first_row_and_its_last_in_the_last() {
    let mut bytes = picture(16, 11, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 16, 11).unwrap();
    let rect = Rect::new(0, 1, 16, 9);
    canvas.gradient(rect, PANEL_TOP, PANEL_BOTTOM);
    assert!(untouched_outside(&canvas, rect, GROUND));
    let (top, bottom) = (channels(PANEL_TOP), channels(PANEL_BOTTOM));
    for x in 0..16 {
        assert_eq!(canvas.at(x, 1), Some(PANEL_TOP), "first row, column {x}");
        assert_eq!(canvas.at(x, 9), Some(PANEL_BOTTOM), "last row, column {x}");
        for y in 1..10 {
            let pixel = channels(canvas.at(x, y).unwrap());
            for channel in 0..3 {
                let (low, high) = (top[channel].min(bottom[channel]), top[channel].max(bottom[channel]));
                assert!((low..=high).contains(&pixel[channel]), "pixel {x},{y} channel {channel}");
            }
        }
    }
    // Every fourth byte is zero, as everywhere in a canvas.
    assert!(canvas.bytes().chunks_exact(PIXEL).all(|pixel| pixel[3] == 0));
}

#[test]
fn between_its_rows_the_gradient_is_dithered_four_by_four() {
    let mut bytes = picture(8, 9, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 8, 9).unwrap();
    canvas.gradient(Rect::new(0, 0, 8, 9), PANEL_TOP, PANEL_BOTTOM);
    // Half way red is 16.5: the thresholds 0, 8, 2, 10 of the picture's row
    // 4 round it down, up, down, up, and the pattern repeats.
    let red: Vec<u32> = (0..8).map(|x| canvas.at(x, 4).unwrap() >> 16).collect();
    assert_eq!(red, [16, 17, 16, 17, 16, 17, 16, 17]);
    // Row 5 has the thresholds 12, 4, 14, 6 and red 15.875.
    let red: Vec<u32> = (0..4).map(|x| canvas.at(x, 5).unwrap() >> 16).collect();
    assert_eq!(red, [16, 16, 16, 16]);
    // Row 6: 15.25 with 3, 11, 1, 9.
    let red: Vec<u32> = (0..4).map(|x| canvas.at(x, 6).unwrap() >> 16).collect();
    assert_eq!(red, [15, 15, 15, 15]);
    // Row 7: 14.625 with 15, 7, 13, 5.
    let red: Vec<u32> = (0..4).map(|x| canvas.at(x, 7).unwrap() >> 16).collect();
    assert_eq!(red, [15, 15, 15, 14]);
}

#[test]
fn a_gradient_cut_by_the_clip_keeps_the_rows_of_the_whole() {
    let mut whole_bytes = picture(8, 9, GROUND);
    let mut whole = Canvas::new(&mut whole_bytes, 8, 9).unwrap();
    whole.gradient(Rect::new(0, 0, 8, 9), PANEL_TOP, PANEL_BOTTOM);
    let mut bytes = picture(8, 9, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 8, 9).unwrap();
    let clip = Rect::new(3, 5, 4, 4);
    canvas.set_clip(clip);
    canvas.gradient(Rect::new(0, 0, 8, 9), PANEL_TOP, PANEL_BOTTOM);
    for y in 5..9 {
        for x in 3..7 {
            assert_eq!(canvas.at(x, y), whole.at(x, y), "pixel {x},{y}");
        }
    }
    // One row is the first colour; no rows are nothing.
    canvas.reset_clip();
    canvas.gradient(Rect::new(0, 0, 8, 1), 0x445566, 0x112233);
    assert_eq!(count(&canvas, 0x445566), 8);
    canvas.gradient(Rect::new(0, 0, 8, 0), 0xFFFFFF, 0xFFFFFF);
    assert_eq!(count(&canvas, 0xFFFFFF), 0);
}

/// The `A` of Spleen 8x16.
const BODY_A: [&str; 16] = [
    "........", "........", ".#####..", "##...##.", "##...##.", "##...##.", "#######.", "##...##.", "##...##.",
    "##...##.", "##...##.", "##...##.", "........", "........", "........", "........",
];

/// The filled circle of Spleen 12x24.
const HEADING_CIRCLE: [&str; 24] = [
    "............",
    "............",
    "............",
    "............",
    "............",
    "............",
    "............",
    "............",
    "....####....",
    "...######...",
    "..########..",
    "..########..",
    "..########..",
    "..########..",
    "...######...",
    "....####....",
    "............",
    "............",
    "............",
    "............",
    "............",
    "............",
    "............",
    "............",
];

#[test]
fn a_glyph_is_drawn_pixel_by_pixel() {
    let mut bytes = picture(12, 19, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 12, 19).unwrap();
    assert_eq!(canvas.text(2, 1, Size::Body, INK, "A"), 10);
    assert_eq!(art(&canvas, Rect::new(2, 1, 8, 16), INK), BODY_A);
    let set: usize = BODY_A.iter().map(|row| row.matches('#').count()).sum();
    assert_eq!(count(&canvas, INK), set);
    assert_eq!(count(&canvas, GROUND), 12 * 19 - set, "a pixel that is off is left as it was");

    let mut bytes = picture(12, 24, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 12, 24).unwrap();
    assert_eq!(canvas.text(0, 0, Size::Heading, INK, "\u{25cf}"), 12);
    assert_eq!(art(&canvas, canvas.bounds(), INK), HEADING_CIRCLE);
}

/// What `text` draws at the top left of a picture of 48 by 32.
fn drawn(size: Size, text: &str) -> Vec<u8> {
    let mut bytes = picture(48, 32, GROUND);
    Canvas::new(&mut bytes, 48, 32).unwrap().text(0, 0, size, INK, text);
    bytes
}

#[test]
fn a_cell_has_the_size_of_its_name_and_a_glyph_stays_in_its_cell() {
    let sizes = [(Size::Body, 8, 16), (Size::Heading, 12, 24), (Size::Title, 16, 32)];
    for (size, width, height) in sizes {
        assert_eq!((size.width(), size.height()), (width, height));
        for ch in (' '..='~').chain("\u{b7}\u{2013}\u{25cf}\u{d7}".chars()) {
            let glyph = font::glyph(size, ch);
            assert_eq!(glyph.len(), height as usize, "{ch:?}");
            let beyond = u16::MAX.checked_shr(width).unwrap_or(0);
            assert!(glyph.iter().all(|row| row & beyond == 0), "{ch:?} has a pixel right of its cell");
        }
        // A letter has ink, a space has none, and the sizes are three faces.
        assert!(font::glyph(size, 'W').iter().any(|&row| row != 0));
        assert!(font::glyph(size, ' ').iter().all(|&row| row == 0));
    }
    assert_ne!(drawn(Size::Body, "W"), drawn(Size::Heading, "W"));
    assert_ne!(drawn(Size::Heading, "W"), drawn(Size::Title, "W"));
}

#[test]
fn a_character_without_a_glyph_is_drawn_as_a_question_mark() {
    for ch in ['\u{7f}', '\n', '\u{e9}', '\u{2014}', '\u{1f600}', '\0'] {
        assert!(!font::has(ch), "{ch:?}");
        for size in [Size::Body, Size::Heading, Size::Title] {
            assert_eq!(font::glyph(size, ch), font::glyph(size, '?'), "{ch:?}");
            let mut text = String::from("a");
            text.push(ch);
            assert_eq!(drawn(size, &text), drawn(size, "a?"), "{ch:?}");
        }
    }
    assert!(font::has(' ') && font::has('~') && font::has('?'));
}

#[test]
fn the_four_characters_beyond_ascii_have_glyphs_of_their_own() {
    let four = ['\u{b7}', '\u{2013}', '\u{25cf}', '\u{d7}'];
    for size in [Size::Body, Size::Heading, Size::Title] {
        for (at, ch) in four.iter().enumerate() {
            assert!(font::has(*ch));
            assert_ne!(font::glyph(size, *ch), font::glyph(size, '?'), "{ch:?}");
            assert!(font::glyph(size, *ch).iter().any(|&row| row != 0), "{ch:?}");
            for other in &four[at + 1..] {
                assert_ne!(font::glyph(size, *ch), font::glyph(size, *other), "{ch:?} and {other:?}");
            }
        }
    }
}

#[test]
fn text_takes_one_cell_for_each_character_and_says_where_it_ended() {
    assert_eq!((Size::Body.of("abc"), Size::Heading.of("abc"), Size::Title.of("abc")), (24, 36, 48));
    assert_eq!((Size::Body.of(""), Size::Body.of("\u{b7}\u{1f600}")), (0, 16), "characters, not bytes");

    let mut bytes = picture(48, 32, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 48, 32).unwrap();
    assert_eq!(canvas.text(3, 5, Size::Body, INK, "a\u{b7}g"), 27);
    assert_eq!(canvas.text(3, 5, Size::Body, INK, ""), 3);
    // The same three glyphs, each drawn alone in its cell.
    let mut alone_bytes = picture(48, 32, GROUND);
    let mut alone = Canvas::new(&mut alone_bytes, 48, 32).unwrap();
    for (cell, ch) in ["a", "\u{b7}", "g"].iter().enumerate() {
        alone.text(3 + 8 * cell as u32, 5, Size::Body, INK, ch);
    }
    assert_eq!(canvas.bytes(), alone.bytes());
    // Text that runs off the picture is cut and still says where it would end.
    assert_eq!(canvas.text(40, 0, Size::Title, INK, "WWWW"), 104);
    assert_eq!(canvas.text(u32::MAX - 4, 0, Size::Title, INK, "WW"), u32::MAX);
}

#[test]
fn text_can_end_at_a_column() {
    let mut bytes = picture(48, 32, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 48, 32).unwrap();
    assert_eq!(canvas.text_end(40, 2, Size::Body, INK, "abc"), 16);
    let mut same_bytes = picture(48, 32, GROUND);
    let mut same = Canvas::new(&mut same_bytes, 48, 32).unwrap();
    same.text(16, 2, Size::Body, INK, "abc");
    assert_eq!(canvas.bytes(), same.bytes());
    // Wider than the room before the column: it starts at the first column.
    assert_eq!(canvas.text_end(8, 2, Size::Body, INK, "abc"), 0);
}

#[test]
fn bits_are_drawn_from_the_highest_and_at_most_sixteen_of_them() {
    let mut bytes = picture(20, 4, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 20, 4).unwrap();
    canvas.bits(1, 1, &[0b1010_0000_0000_0001, 0xFFFF], 3, INK);
    assert_eq!(
        art(&canvas, canvas.bounds(), INK),
        [".".repeat(20), format!(".#.#{}", ".".repeat(16)), format!(".###{}", ".".repeat(16)), ".".repeat(20)]
    );
    // A width above sixteen is sixteen.
    canvas.bits(2, 3, &[0xFFFF], 400, 0xFFFFFF);
    assert_eq!(count(&canvas, 0xFFFFFF), 16);
    // Off the right edge: the part inside.
    canvas.bits(18, 0, &[0xFFFF], 16, 0xABCDEF);
    assert_eq!(count(&canvas, 0xABCDEF), 2);
    canvas.bits(u32::MAX, u32::MAX, &[0xFFFF; 4], 16, 0x123456);
    canvas.bits(0, 0, &[], 16, 0x123456);
    assert_eq!(count(&canvas, 0x123456), 0);
}

/// A picture of 4 by 3 whose pixel at `x`, `y` is red `x * 40`, green
/// `y * 50`, blue 200, and whose fourth bytes are not zero.
fn source() -> Vec<u8> {
    let mut bytes = Vec::new();
    for y in 0..3u8 {
        for x in 0..4u8 {
            bytes.extend([x * 40, y * 50, 200, 0xFF]);
        }
    }
    bytes
}

fn source_at(x: u32, y: u32) -> u32 {
    (x * 40) << 16 | (y * 50) << 8 | 200
}

#[test]
fn a_picture_is_copied_where_it_and_its_place_and_the_canvas_meet() {
    let mut bytes = picture(8, 6, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 8, 6).unwrap();
    // A place narrower than the picture and higher than it.
    let place = Rect::new(2, 1, 3, 10);
    canvas.blit(place, &source(), 4, 3, None);
    for y in 0..6 {
        for x in 0..8 {
            let inside = (2..5).contains(&x) && (1..4).contains(&y);
            let want = if inside { source_at(x - 2, y - 1) } else { GROUND };
            assert_eq!(canvas.at(x, y), Some(want), "pixel {x},{y}");
        }
    }
    assert!(canvas.bytes().chunks_exact(PIXEL).all(|pixel| pixel[3] == 0), "the fourth byte is not copied");

    // A place that reaches over the canvas's edge: the part inside.
    let mut bytes = picture(8, 6, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 8, 6).unwrap();
    canvas.blit(Rect::new(6, 4, 100, 100), &source(), 4, 3, None);
    assert_eq!((canvas.at(6, 4), canvas.at(7, 5)), (Some(source_at(0, 0)), Some(source_at(1, 1))));
    assert!(untouched_outside(&canvas, Rect::new(6, 4, 2, 2), GROUND));
}

#[test]
fn a_picture_that_is_not_what_its_size_says_is_not_drawn() {
    let mut bytes = picture(8, 6, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 8, 6).unwrap();
    let all = Rect::new(0, 0, 8, 6);
    let source = source();
    canvas.blit(all, &source[..source.len() - 1], 4, 3, None);
    canvas.blit(all, &source, 4, 4, None);
    canvas.blit(all, &source, u32::MAX, u32::MAX, None);
    canvas.blit(all, &source, 0, 3, None);
    canvas.blit(all, &[], 4, 3, Some(Theme::Contrast));
    canvas.blit(Rect::new(0, 0, 0, 6), &source, 4, 3, None);
    assert_eq!(count(&canvas, GROUND), 8 * 6);
    // More bytes than the size says are not part of the picture.
    let mut longer = source.clone();
    longer.extend([9; 40]);
    canvas.blit(all, &longer, 4, 3, None);
    assert_eq!(count(&canvas, GROUND), 8 * 6 - 4 * 3);
}

#[test]
fn a_picture_under_a_sheet_goes_through_the_dim_table_or_is_black() {
    let mut bytes = picture(8, 6, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 8, 6).unwrap();
    canvas.blit(Rect::new(1, 1, 4, 3), &source(), 4, 3, Some(Theme::Normal));
    for y in 0..3 {
        for x in 0..4 {
            let [r, g, b] = channels(source_at(x, y));
            let want = u32::from(DIM[r as usize]) << 16 | u32::from(DIM[g as usize]) << 8 | u32::from(DIM[b as usize]);
            assert_eq!(canvas.at(x + 1, y + 1), Some(want), "pixel {x},{y}");
            assert_eq!(Some(Theme::Normal.dimmed(source_at(x, y))), canvas.at(x + 1, y + 1));
        }
    }
    canvas.blit(Rect::new(1, 1, 4, 3), &source(), 4, 3, Some(Theme::Contrast));
    assert_eq!(count(&canvas, 0), 4 * 3);
    assert!(untouched_outside(&canvas, Rect::new(1, 1, 4, 3), GROUND));
}

#[test]
fn what_is_drawn_already_is_dimmed_in_its_rectangle() {
    let mut bytes = picture(6, 5, 0xE9EEF5);
    let mut canvas = Canvas::new(&mut bytes, 6, 5).unwrap();
    canvas.dim(Rect::new(1, 1, 3, 2), Theme::Normal);
    assert_eq!(count(&canvas, 0x696B6E), 3 * 2);
    assert!(untouched_outside(&canvas, Rect::new(1, 1, 3, 2), 0xE9EEF5));
    canvas.dim(Rect::new(0, 0, 100, 100), Theme::Contrast);
    assert_eq!(count(&canvas, 0), 6 * 5);
}
