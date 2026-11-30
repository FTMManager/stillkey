//! Turns the icons of `assets/icons` into the tables of `sk_ui::icons`
//! (docs/12 section 5), and refuses a file that is not an icon of the shape
//! this library draws.

use std::path::PathBuf;
use std::{env, fs};

#[path = "icon_table.rs"]
mod icon_table;

/// Each icon: its file, the name of its table, its columns and its rows.
const ICONS: [(&str, &str, usize, usize); 8] = [
    ("key.txt", "KEY", 8, 16),
    ("key-slash.txt", "KEY_SLASH", 8, 16),
    ("key-outline.txt", "KEY_OUTLINE", 8, 16),
    ("shield.txt", "SHIELD", 8, 16),
    ("warning.txt", "WARNING", 8, 16),
    ("square.txt", "SQUARE", 8, 16),
    ("barred-circle.txt", "BARRED_CIRCLE", 8, 16),
    ("key-12x24.txt", "KEY_LARGE", 12, 24),
];

fn main() {
    let here = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let icons = here.join("..").join("..").join("assets").join("icons");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=icon_table.rs");
    println!("cargo::rerun-if-changed={}", icons.display());

    let mut found: Vec<String> = fs::read_dir(&icons)
        .unwrap_or_else(|e| panic!("{}: {e}", icons.display()))
        .map(|entry| entry.expect("an entry of assets/icons").file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    for name in &found {
        assert!(ICONS.iter().any(|(file, ..)| file == name), "assets/icons/{name}: not an icon this library draws");
    }

    let mut out = String::new();
    for (file, name, width, rows) in ICONS {
        let path = icons.join(file);
        let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let table = icon_table::parse(&text, width, rows).unwrap_or_else(|e| panic!("assets/icons/{file}: {e}"));
        let values: Vec<String> = table.iter().map(|row| format!("{row:#06x}")).collect();
        out.push_str(&format!("/// `assets/icons/{file}`, {width} by {rows}.\n"));
        out.push_str(&format!("pub const {name}: [u16; {rows}] = [{}];\n", values.join(", ")));
    }
    let table = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("icons.rs");
    fs::write(&table, out).unwrap_or_else(|e| panic!("{}: {e}", table.display()));
}
