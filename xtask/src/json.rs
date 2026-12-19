//! The little of JSON the provider back end needs (docs/13 D-W-17): `xtask`
//! gains no crate for it. A document is read into nodes that keep the text
//! they had, so that a part of an answer can go back as it came.

/// How deep arrays and objects may stand in each other.
pub const DEPTH_MAX: usize = 64;

#[derive(Clone, Debug, PartialEq)]
enum Kind<'a> {
    Null,
    Truth(bool),
    Number,
    Text(String),
    List(Vec<Node<'a>>),
    Object(Vec<(String, Node<'a>)>),
}

/// One value of a document, with the text it had there.
#[derive(Clone, Debug, PartialEq)]
pub struct Node<'a> {
    raw: &'a str,
    kind: Kind<'a>,
}

impl<'a> Node<'a> {
    /// The text this value had in the document, byte for byte.
    pub fn raw(&self) -> &'a str {
        self.raw
    }

    /// Of an object: the first member of that name.
    pub fn get(&self, key: &str) -> Option<&Node<'a>> {
        match &self.kind {
            Kind::Object(members) => members.iter().find(|(name, _)| name == key).map(|(_, node)| node),
            _ => None,
        }
    }

    /// The values of an array; of anything else, none.
    pub fn items(&self) -> &[Node<'a>] {
        match &self.kind {
            Kind::List(items) => items,
            _ => &[],
        }
    }

    pub fn is_list(&self) -> bool {
        matches!(self.kind, Kind::List(_))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn at(&self, index: usize) -> Option<&Node<'a>> {
        self.items().get(index)
    }

    /// The text of a string, its escapes read.
    pub fn text(&self) -> Option<&str> {
        match &self.kind {
            Kind::Text(text) => Some(text),
            _ => None,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn truth(&self) -> Option<bool> {
        match self.kind {
            Kind::Truth(truth) => Some(truth),
            _ => None,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_null(&self) -> bool {
        matches!(self.kind, Kind::Null)
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn fail<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("byte {}: {what}", self.at))
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Node<'a>, String> {
        let start = self.at;
        let kind = match self.peek() {
            Some(b'{') => self.object(depth)?,
            Some(b'[') => self.list(depth)?,
            Some(b'"') => Kind::Text(self.string()?),
            Some(b't') => self.word("true", Kind::Truth(true))?,
            Some(b'f') => self.word("false", Kind::Truth(false))?,
            Some(b'n') => self.word("null", Kind::Null)?,
            Some(b'-' | b'0'..=b'9') => self.number()?,
            _ => return self.fail("a value was expected"),
        };
        Ok(Node { raw: &self.text[start..self.at], kind })
    }

    fn word(&mut self, word: &str, kind: Kind<'a>) -> Result<Kind<'a>, String> {
        if !self.text[self.at..].starts_with(word) {
            return self.fail("a value was expected");
        }
        self.at += word.len();
        Ok(kind)
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - start
    }

    fn number(&mut self) -> Result<Kind<'a>, String> {
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        // No digit stands after a first `0`.
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return self.fail("a digit was expected"),
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if self.digits() == 0 {
                return self.fail("a digit was expected");
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                return self.fail("a digit was expected");
            }
        }
        Ok(Kind::Number)
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let digits = self.text.as_bytes().get(self.at..self.at + 4);
        let Some(digits) = digits.filter(|digits| digits.iter().all(u8::is_ascii_hexdigit)) else {
            return self.fail("four hexadecimal digits were expected");
        };
        self.at += 4;
        Ok(digits.iter().fold(0, |code, &digit| code * 16 + char::from(digit).to_digit(16).unwrap_or(0)))
    }

    /// What stands after a backslash.
    fn escape(&mut self) -> Result<char, String> {
        let Some(byte) = self.peek() else { return self.fail("a string has no end") };
        let plain = match byte {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => '\0',
            _ => return self.fail("an escape that is none"),
        };
        self.at += 1;
        if byte != b'u' {
            return Ok(plain);
        }
        let code = match self.hex4()? {
            first @ 0xD800..=0xDBFF => {
                if !self.text[self.at..].starts_with("\\u") {
                    return self.fail("half a surrogate pair");
                }
                self.at += 2;
                let second = self.hex4()?;
                if !(0xDC00..=0xDFFF).contains(&second) {
                    return self.fail("half a surrogate pair");
                }
                0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
            }
            0xDC00..=0xDFFF => return self.fail("half a surrogate pair"),
            code => code,
        };
        match char::from_u32(code) {
            Some(letter) => Ok(letter),
            None => self.fail("no character has this code"),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(letter) = self.text[self.at..].chars().next() else { return self.fail("a string has no end") };
            self.at += letter.len_utf8();
            match letter {
                '"' => return Ok(out),
                '\\' => out.push(self.escape()?),
                letter if u32::from(letter) < 0x20 => return self.fail("a control character in a string"),
                letter => out.push(letter),
            }
        }
    }

    fn list(&mut self, depth: usize) -> Result<Kind<'a>, String> {
        if depth >= DEPTH_MAX {
            return self.fail("too deep");
        }
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Kind::List(items));
        }
        loop {
            self.space();
            items.push(self.value(depth + 1)?);
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Kind::List(items));
                }
                _ => return self.fail("`,` or `]` was expected"),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Kind<'a>, String> {
        if depth >= DEPTH_MAX {
            return self.fail("too deep");
        }
        self.at += 1;
        let mut members = Vec::new();
        self.space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Kind::Object(members));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return self.fail("a name was expected");
            }
            let name = self.string()?;
            self.space();
            if self.peek() != Some(b':') {
                return self.fail("`:` was expected");
            }
            self.at += 1;
            self.space();
            members.push((name, self.value(depth + 1)?));
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Kind::Object(members));
                }
                _ => return self.fail("`,` or `}` was expected"),
            }
        }
    }
}

/// Reads one document: a value, with nothing but space around it.
pub fn parse(text: &str) -> Result<Node<'_>, String> {
    let mut reader = Reader { text, at: 0 };
    reader.space();
    let node = reader.value(0)?;
    reader.space();
    if reader.at != text.len() {
        return reader.fail("text after the document");
    }
    Ok(node)
}

/// A text as a string of a document, with its quotes. No control character
/// is written as it is, so what is written is one line.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for letter in text.chars() {
        match letter {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            letter if u32::from(letter) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(letter))),
            letter => out.push(letter),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_read_and_each_part_keeps_the_text_it_had() {
        let text = " {\"a\": [1, -2.5e3, true, false, null],\n\t\"b\": {\"c\": \"d\"}, \"e\": \"\" } \r\n";
        let node = parse(text).unwrap();
        assert_eq!(node.raw(), text.trim());
        let a = node.get("a").unwrap();
        assert_eq!(a.raw(), "[1, -2.5e3, true, false, null]");
        assert_eq!(a.items().len(), 5);
        assert_eq!((a.at(0).unwrap().raw(), a.at(1).unwrap().raw()), ("1", "-2.5e3"));
        assert_eq!((a.at(2).unwrap().truth(), a.at(3).unwrap().truth()), (Some(true), Some(false)));
        assert!(a.at(4).unwrap().is_null() && a.at(5).is_none());
        let b = node.get("b").unwrap();
        assert_eq!((b.raw(), b.get("c").unwrap().text()), ("{\"c\": \"d\"}", Some("d")));
        assert_eq!(node.get("e").unwrap().text(), Some(""));
        // Asking a value for what it is not gives nothing.
        assert!(node.get("f").is_none() && a.get("a").is_none() && node.at(0).is_none());
        assert!(node.items().is_empty() && node.text().is_none() && node.truth().is_none() && !node.is_null());
        assert!(a.at(0).unwrap().text().is_none());
    }

    #[test]
    fn a_value_alone_is_a_document() {
        assert_eq!(parse("\"x\"").unwrap().text(), Some("x"));
        assert_eq!(parse(" 0 ").unwrap().raw(), "0");
        assert!(parse("null").unwrap().is_null());
        assert!(parse("[]").unwrap().items().is_empty());
        assert!(parse("{}").unwrap().get("").is_none());
        for number in ["0", "-0", "7", "120", "0.5", "-1.25", "1e9", "1E+9", "2.5e-3"] {
            assert_eq!(parse(number).unwrap().raw(), number);
        }
    }

    #[test]
    fn a_string_is_read_with_its_escapes() {
        let node = parse(r#""a\"b\\c\/d\b\f\n\r\t\u00e9\u00E9\ud83d\ude00 é😀""#).unwrap();
        assert_eq!(node.text(), Some("a\"b\\c/d\u{8}\u{c}\n\r\t\u{e9}\u{e9}\u{1F600} é😀"));
        assert_eq!(parse(r#"{"k\n":"v"}"#).unwrap().get("k\n").unwrap().text(), Some("v"));
        assert_eq!(parse(r#""\u0000""#).unwrap().text(), Some("\0"));
    }

    #[test]
    fn the_first_member_of_a_name_is_the_one() {
        let node = parse(r#"{"a":1,"a":2}"#).unwrap();
        assert_eq!(node.get("a").unwrap().raw(), "1");
    }

    #[test]
    fn what_is_no_document_is_refused() {
        let bad = [
            "",
            "  ",
            "{} x",
            "[1,]",
            "[1 2]",
            "[",
            "{\"a\" 1}",
            "{\"a\":1,}",
            "{\"a\":}",
            "{a:1}",
            "{\"a\":1",
            "01",
            "1.",
            ".5",
            "+1",
            "1e",
            "-",
            "tru",
            "nul",
            "True",
            "'a'",
            "\"a",
            "\"a\\\"",
            "\"\\x41\"",
            "\"\\u12\"",
            "\"\\u12G4\"",
            "\"\\ud83d\"",
            "\"\\ud83d\\u0041\"",
            "\"\\ude00\"",
            "\"a\nb\"",
            "\"a\tb\"",
        ];
        for text in bad {
            assert!(parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn a_document_is_at_most_sixty_four_deep() {
        assert_eq!(DEPTH_MAX, 64);
        let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(parse(&deep(64)).is_ok());
        assert!(parse(&deep(65)).is_err());
        assert!(parse(&"[".repeat(100_000)).is_err(), "and no stack is spent on more");
        let objects = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
        assert!(parse(&objects(64)).is_ok());
        assert!(parse(&objects(65)).is_err());
    }

    #[test]
    fn a_text_is_written_as_a_string_that_reads_back() {
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote("a\"b\\c\n\r\t\u{1}\u{1f}é😀/"), "\"a\\\"b\\\\c\\n\\r\\t\\u0001\\u001fé😀/\"");
        let mut all = String::new();
        for code in 0..0x250u32 {
            all.push(char::from_u32(code).unwrap());
        }
        all.push_str("\u{2028}\u{2029}\u{FFFD}\u{1F600}");
        let written = quote(&all);
        assert!(written.bytes().all(|b| b >= 0x20), "no control character is written as it is");
        assert_eq!(parse(&written).unwrap().text(), Some(all.as_str()));
        assert_eq!(parse(&written).unwrap().raw(), written);
    }
}
