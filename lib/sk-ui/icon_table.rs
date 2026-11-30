// Reads an icon from its text (docs/12 section 5). `build.rs` and the tests
// both use this file.

/// The rows of an icon of `width` columns by `rows` rows from its text, in
/// which `.` is a pixel that is off and `#` one that is on. The left pixel
/// of a row is its bit 15. A text of any other shape is refused.
pub fn parse(text: &str, width: usize, rows: usize) -> Result<Vec<u16>, String> {
    if width == 0 || width > 16 {
        return Err(format!("an icon is 1 to 16 columns wide, not {width}"));
    }
    let lines: Vec<&str> = text.lines().map(|line| line.trim_end_matches('\r')).collect();
    if lines.len() != rows {
        return Err(format!("{} rows, not {rows}", lines.len()));
    }
    let mut table = Vec::with_capacity(rows);
    for (number, line) in lines.iter().enumerate() {
        if line.chars().count() != width {
            return Err(format!("row {}: {} columns, not {width}", number + 1, line.chars().count()));
        }
        let mut bits = 0u16;
        for (column, ch) in line.chars().enumerate() {
            match ch {
                '#' => bits |= 0x8000 >> column,
                '.' => {}
                other => return Err(format!("row {}: {other:?} is neither '.' nor '#'", number + 1)),
            }
        }
        table.push(bits);
    }
    Ok(table)
}
