//! What the Milestone 3 tests read from a run (docs/11 section 10). So far:
//! the `AUDIT` lines of the kernel's log.

use stillkey_abi::diag::audit_kind_name;
use stillkey_abi::{actor, reason};

/// One `AUDIT` line (docs/04 section 8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditLine {
    pub seq: u64,
    pub t: u64,
    pub kind: String,
    pub pid: u64,
    /// `-` for a subject nobody knows.
    pub name: String,
    pub grant: Option<u64>,
    /// As printed, escapes included; `-` for an entry about no file.
    pub object: String,
    pub actor: String,
    pub reason: Option<String>,
}

/// A number as the kernel prints one: digits and nothing else.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Whether `text` can stand between the quotes of a line: printable ASCII,
/// no quote, and a backslash only as the start of `\xNN`.
fn escaped(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => return false,
            b'\\' => {
                let digit = |byte: &u8| byte.is_ascii_digit() || (b'A'..=b'F').contains(byte);
                let digits = bytes.get(at + 2..at + 4);
                if bytes.get(at + 1) != Some(&b'x') || !digits.is_some_and(|digits| digits.iter().all(digit)) {
                    return false;
                }
                at += 4;
            }
            0x20..=0x7E => at += 1,
            _ => return false,
        }
    }
    true
}

impl AuditLine {
    /// The line, if it has exactly the form the kernel prints: every field,
    /// in order, with a word the kernel knows where a word is expected. A
    /// line a program managed to forge would have to pass this.
    pub fn parse(line: &str) -> Option<AuditLine> {
        let rest = line.strip_prefix("AUDIT seq=")?;
        let (seq, rest) = rest.split_once(" t=")?;
        let (t, rest) = rest.split_once(" kind=")?;
        let (kind, rest) = rest.split_once(" pid=")?;
        let (pid, rest) = rest.split_once(" name=")?;
        let (name, rest) = rest.split_once(" grant=")?;
        let (grant, rest) = rest.split_once(" object=\"")?;
        // The text between the quotes holds no quote, so the first one ends it.
        let (object, rest) = rest.split_once("\" actor=")?;
        let (who, why) = match rest.split_once(" reason=") {
            Some((who, why)) => (who, Some(why)),
            None => (rest, None),
        };

        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
        let known = (1..=16).any(|code| audit_kind_name(code) == Some(kind))
            && (0..=64).any(|code| actor::name(code) == Some(who))
            && why.is_none_or(|why| (1..=32).any(|code| reason::name(code) == Some(why)))
            && !name.is_empty()
            && name.bytes().all(word)
            && !object.is_empty()
            && escaped(object);
        let grant = match grant {
            "-" => None,
            id => Some(number(id).filter(|&id| id != 0)?),
        };
        known.then_some(AuditLine {
            seq: number(seq)?,
            t: number(t)?,
            kind: kind.to_string(),
            pid: number(pid)?,
            name: name.to_string(),
            grant,
            object: object.to_string(),
            actor: who.to_string(),
            reason: why.map(str::to_string),
        })
    }
}

/// The audit lines of a log, in order. Every line that begins with `AUDIT`
/// must be one; their numbers rise by one from 1, and their times never
/// fall (docs/11 section 8.7).
pub fn audit_lines(log: &str) -> Result<Vec<AuditLine>, String> {
    let mut entries: Vec<AuditLine> = Vec::new();
    for line in log.lines().filter(|line| line.starts_with("AUDIT")) {
        let entry = AuditLine::parse(line).ok_or_else(|| format!("not an audit line: {line}"))?;
        if entry.seq != entries.len() as u64 + 1 {
            return Err(format!("audit entry {} has seq={}: {line}", entries.len() + 1, entry.seq));
        }
        if entries.last().is_some_and(|before| before.t > entry.t) {
            return Err(format!("the time of an audit entry falls: {line}"));
        }
        entries.push(entry);
    }
    Ok(entries)
}

/// Every `CRASH` line has its `crashed` entry as the next line, about the
/// same process, and no `crashed` entry stands without its `CRASH` line.
pub fn crashes_audited(log: &str) -> Result<(), String> {
    let lines: Vec<&str> = log.lines().collect();
    for (at, line) in lines.iter().enumerate() {
        if let Some(crash) = line.strip_prefix("SK:KERNEL:CRASH ") {
            // The harness ends the VM at any moment: after the last whole
            // line of a log the entry may not have been written yet.
            let Some(next) = lines.get(at + 1) else {
                continue;
            };
            let entry = AuditLine::parse(next)
                .filter(|entry| entry.kind == "crashed")
                .ok_or_else(|| format!("no `crashed` audit line after: {line}"))?;
            let subject = format!("pid={} name={} ", entry.pid, entry.name);
            let plain =
                entry.grant.is_none() && entry.object == "-" && entry.actor == "kernel" && entry.reason.is_none();
            if !crash.starts_with(&subject) || !plain {
                return Err(format!("the audit line after `{line}` is: {next}"));
            }
        } else if AuditLine::parse(line).is_some_and(|entry| entry.kind == "crashed") {
            let after_crash = at.checked_sub(1).is_some_and(|before| lines[before].starts_with("SK:KERNEL:CRASH "));
            if !after_crash {
                return Err(format!("a `crashed` audit line without its CRASH line: {line}"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRANTED: &str =
        "AUDIT seq=41 t=131204 kind=granted pid=7 name=notes grant=12 object=\"read /docs/welcome.txt\" actor=prompt";
    const CRASH: &str = "SK:KERNEL:CRASH pid=3 name=faulter vector=14 addr=0x0 rip=0x401000 error=0x6";
    const CRASHED: &str = "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=kernel";

    #[test]
    fn the_example_of_docs_04_is_read() {
        let entry = AuditLine::parse(GRANTED).unwrap();
        assert_eq!((entry.seq, entry.t, entry.pid, entry.grant), (41, 131204, 7, Some(12)));
        assert_eq!((entry.kind.as_str(), entry.name.as_str()), ("granted", "notes"));
        assert_eq!((entry.object.as_str(), entry.actor.as_str()), ("read /docs/welcome.txt", "prompt"));
        assert_eq!(entry.reason, None);
    }

    #[test]
    fn dashes_a_reason_and_a_policy_are_read() {
        let entry = AuditLine::parse(CRASHED).unwrap();
        assert_eq!((entry.grant, entry.object.as_str(), entry.actor.as_str()), (None, "-", "kernel"));
        let line =
            "AUDIT seq=9 t=5 kind=revoked pid=0 name=- grant=3 object=\"read /a\" actor=kernel reason=broker-exit";
        let entry = AuditLine::parse(line).unwrap();
        assert_eq!((entry.pid, entry.name.as_str(), entry.reason.as_deref()), (0, "-", Some("broker-exit")));
        let line = "AUDIT seq=9 t=5 kind=granted pid=5 name=notes grant=3 object=\"read /a\" actor=policy:m3-dup";
        assert_eq!(AuditLine::parse(line).unwrap().actor, "policy:m3-dup");
    }

    #[test]
    fn an_escaped_path_is_read_as_printed() {
        let line = r#"AUDIT seq=2 t=5 kind=denied pid=9 name=ask-flood grant=- object="read /a\x22 actor=init\x5C" actor=permd reason=bad-path"#;
        let entry = AuditLine::parse(line).unwrap();
        assert_eq!(entry.object, r"read /a\x22 actor=init\x5C");
        assert_eq!((entry.actor.as_str(), entry.reason.as_deref()), ("permd", Some("bad-path")));
    }

    #[test]
    fn a_line_that_is_not_exactly_the_kernels_is_refused() {
        for bad in [
            "AUDIT seq=1",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"-\"",
            // A field out of place, missing or empty.
            "AUDIT t=20 seq=1 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=kernel",
            "AUDIT seq=1 t=20 kind=crashed pid=3 grant=- object=\"-\" actor=kernel",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name= grant=- object=\"-\" actor=kernel",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"\" actor=kernel",
            // Numbers that are none.
            "AUDIT seq=+1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=kernel",
            "AUDIT seq=1 t=0x14 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=kernel",
            "AUDIT seq=1 t=20 kind=crashed pid=-3 name=faulter grant=- object=\"-\" actor=kernel",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=0 object=\"-\" actor=kernel",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=x object=\"-\" actor=kernel",
            // Words the kernel does not know.
            "AUDIT seq=1 t=20 kind=exploded pid=3 name=faulter grant=- object=\"-\" actor=kernel",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=nobody",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=kernel reason=",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=kernel reason=whim",
            "AUDIT seq=1 t=20 kind=crashed pid=3 name=fau lter grant=- object=\"-\" actor=kernel",
            // Text the kernel would have escaped.
            "AUDIT seq=1 t=20 kind=denied pid=3 name=a grant=- object=\"read /a\"b\" actor=permd",
            "AUDIT seq=1 t=20 kind=denied pid=3 name=a grant=- object=\"read /a\\b\" actor=permd",
            "AUDIT seq=1 t=20 kind=denied pid=3 name=a grant=- object=\"read /a\\x2\" actor=permd",
            "AUDIT seq=1 t=20 kind=denied pid=3 name=a grant=- object=\"read /a\\x2g\" actor=permd",
            "AUDIT seq=1 t=20 kind=denied pid=3 name=a grant=- object=\"read /\u{e9}\" actor=permd",
            " AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=kernel",
        ] {
            assert_eq!(AuditLine::parse(bad), None, "{bad}");
        }
    }

    fn log(lines: &[&str]) -> String {
        lines.join("\r\n") + "\r\n"
    }

    #[test]
    fn audit_lines_count_from_1_without_a_gap_and_their_time_never_falls() {
        let second = "AUDIT seq=2 t=20 kind=crashed pid=4 name=b grant=- object=\"-\" actor=kernel";
        let entries = audit_lines(&log(&["SK:KERNEL:INIT pid=1", CRASHED, "SK:X", second])).unwrap();
        assert_eq!(entries.iter().map(|entry| entry.pid).collect::<Vec<u64>>(), [3, 4]);
        assert_eq!(audit_lines(&log(&["SK:A", "SK:B"])), Ok(Vec::new()));

        let gap = second.replace("seq=2", "seq=3");
        assert!(audit_lines(&log(&[CRASHED, &gap])).unwrap_err().contains("has seq=3"));
        assert!(audit_lines(&log(&[second])).unwrap_err().contains("has seq=2"));
        let twice = audit_lines(&log(&[CRASHED, CRASHED])).unwrap_err();
        assert!(twice.contains("has seq=1"), "{twice}");
        let earlier = second.replace("t=20", "t=19");
        assert!(audit_lines(&log(&[CRASHED, &earlier])).unwrap_err().contains("falls"));
        assert!(audit_lines(&log(&["AUDIT seq=1"])).unwrap_err().contains("not an audit line"));
    }

    #[test]
    fn a_crash_line_has_its_entry_next_to_it() {
        assert_eq!(crashes_audited(&log(&["SK:A", CRASH, CRASHED, "SK:KERNEL:REAPED pid=3 frames=9"])), Ok(()));
        assert_eq!(crashes_audited(&log(&["SK:A", "SK:B"])), Ok(()));
        // The harness may end the VM between the two lines.
        assert_eq!(crashes_audited(&log(&["SK:A", CRASH])), Ok(()));

        let none = crashes_audited(&log(&[CRASH, "SK:KERNEL:REAPED pid=3 frames=9", CRASHED])).unwrap_err();
        assert!(none.contains("no `crashed` audit line after"), "{none}");
        for other in [
            CRASHED.replace("pid=3", "pid=4"),
            CRASHED.replace("name=faulter", "name=fault"),
            CRASHED.replace("grant=-", "grant=1"),
            CRASHED.replace("actor=kernel", "actor=init"),
            CRASHED.replace("object=\"-\"", "object=\"read /a\""),
            CRASHED.to_string() + " reason=broker-exit",
        ] {
            let wrong = crashes_audited(&log(&[CRASH, &other])).unwrap_err();
            assert!(wrong.contains("the audit line after"), "{other}: {wrong}");
        }
        let ended = CRASHED.replace("kind=crashed", "kind=ended");
        assert!(crashes_audited(&log(&[CRASH, &ended])).unwrap_err().contains("no `crashed` audit line after"));
    }

    #[test]
    fn a_crashed_entry_needs_its_crash_line() {
        let alone = crashes_audited(&log(&["SK:A", CRASHED])).unwrap_err();
        assert!(alone.contains("without its CRASH line"), "{alone}");
        assert!(crashes_audited(&log(&[CRASHED])).unwrap_err().contains("without its CRASH line"));
        // Another kind of entry is not this check's business.
        assert_eq!(crashes_audited(&log(&["SK:A", GRANTED])), Ok(()));
    }
}
