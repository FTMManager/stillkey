//! The icons of docs/05 section 2.4: how a file of `assets/icons` is read,
//! and that each table is its file.

mod common;

#[path = "../icon_table.rs"]
mod icon_table;

use common::{GROUND, INK, art, picture};
use icon_table::parse;
use sk_ui::{Canvas, icons};

#[test]
fn an_icon_is_rows_of_dots_and_hashes_with_the_left_pixel_in_the_highest_bit() {
    assert_eq!(parse("#.\n.#\n", 2, 2), Ok(vec![0x8000, 0x4000]));
    assert_eq!(parse("#......#\n", 8, 1), Ok(vec![0x8100]));
    assert_eq!(parse("################", 16, 1), Ok(vec![0xFFFF]), "the last line may end without a newline");
    assert_eq!(parse("#.\r\n.#\r\n", 2, 2), Ok(vec![0x8000, 0x4000]), "a checkout with CRLF is the same icon");
}

#[test]
fn a_file_of_another_shape_is_refused() {
    let good = "#...\n.#..\n..#.\n";
    assert!(parse(good, 4, 3).is_ok());
    assert_eq!(parse(good, 4, 4), Err("3 rows, not 4".to_string()));
    assert_eq!(parse(good, 4, 2), Err("3 rows, not 2".to_string()));
    assert_eq!(parse("#...\n.#..\n\n", 4, 3), Err("row 3: 0 columns, not 4".to_string()));
    assert_eq!(parse("#...\n.#.\n..#.\n", 4, 3), Err("row 2: 3 columns, not 4".to_string()));
    assert_eq!(parse("#...\n.#...\n..#.\n", 4, 3), Err("row 2: 5 columns, not 4".to_string()));
    assert_eq!(parse("#...\n.#..\n..X.\n", 4, 3), Err("row 3: 'X' is neither '.' nor '#'".to_string()));
    assert_eq!(parse("#...\n.#..\n.. .\n", 4, 3), Err("row 3: ' ' is neither '.' nor '#'".to_string()));
    assert_eq!(parse("", 4, 0), Ok(vec![]));
    assert!(parse("", 0, 0).unwrap_err().contains("1 to 16 columns"));
    assert!(parse(&".".repeat(17), 17, 1).unwrap_err().contains("1 to 16 columns"));
}

macro_rules! icon_file {
    ($name:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/icons/", $name))
    };
}

#[test]
fn each_table_is_its_file() {
    let small: [(&str, &[u16; 16], &str); 7] = [
        ("key", &icons::KEY, icon_file!("key.txt")),
        ("key-slash", &icons::KEY_SLASH, icon_file!("key-slash.txt")),
        ("key-outline", &icons::KEY_OUTLINE, icon_file!("key-outline.txt")),
        ("shield", &icons::SHIELD, icon_file!("shield.txt")),
        ("warning", &icons::WARNING, icon_file!("warning.txt")),
        ("square", &icons::SQUARE, icon_file!("square.txt")),
        ("barred-circle", &icons::BARRED_CIRCLE, icon_file!("barred-circle.txt")),
    ];
    for (name, table, text) in small {
        assert_eq!(parse(text, 8, 16).as_deref(), Ok(&table[..]), "{name}");
        assert!(table.iter().any(|&row| row != 0), "{name} is empty");
        assert!(table.iter().all(|&row| row & 0x00FF == 0), "{name} is wider than its cell");
    }
    // No two of them are the same picture.
    for (at, (name, table, _)) in small.iter().enumerate() {
        for (other, other_table, _) in &small[at + 1..] {
            assert_ne!(table, other_table, "{name} and {other}");
        }
    }
    assert_eq!(parse(icon_file!("key-12x24.txt"), 12, 24).as_deref(), Ok(&icons::KEY_LARGE[..]));
    assert!(icons::KEY_LARGE.iter().all(|&row| row & 0x000F == 0));
    assert_eq!((icons::WIDTH, icons::LARGE_WIDTH), (8, 12));
}

#[test]
fn the_key_is_drawn_pixel_by_pixel() {
    let mut bytes = picture(10, 18, GROUND);
    let mut canvas = Canvas::new(&mut bytes, 10, 18).unwrap();
    canvas.bits(1, 1, &icons::KEY, icons::WIDTH, INK);
    let want = [
        "..........",
        "..........",
        "..........",
        "...###....",
        "..#####...",
        "..##.##...",
        "..#####...",
        "...###....",
        "...##.....",
        "...##.....",
        "...####...",
        "...##.....",
        "...####...",
        "..........",
        "..........",
        "..........",
        "..........",
        "..........",
    ];
    assert_eq!(art(&canvas, canvas.bounds(), INK), want);
}
