//! The audit log (docs/04 section 8; docs/11 section 8.7): two rings, one
//! sequence of numbers, and the line each entry is mirrored as. Refusals have
//! a ring of their own and a limit per process (D-S-6), so that nothing a
//! program causes can push out the record of a grant, a revocation or a
//! crash.

use core::fmt;

use stillkey_abi::diag::{AUDIT_DENIED, AuditRecord, audit_kind_name, name_of};
use stillkey_abi::{AUDIT_DENIED_ENTRIES, AUDIT_MAIN_ENTRIES, AUDIT_PATH_MAX, DENIED_PER_SECOND, actor, reason};

use crate::MAX_PROCESSES;

/// Bytes of a label in an entry.
pub const LABEL_MAX: usize = 136;

/// What an entry is about: the action word, a space, and the path as it was
/// given, cut to [`AUDIT_PATH_MAX`] bytes. It is stored as it is and escaped
/// when a line is printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label {
    bytes: [u8; LABEL_MAX],
    len: usize,
}

impl Label {
    pub fn of(action: &str, path: &[u8]) -> Label {
        let path = &path[..path.len().min(AUDIT_PATH_MAX)];
        let mut label = Label { bytes: [0; LABEL_MAX], len: 0 };
        let text = action.bytes().chain(*b" ").chain(path.iter().copied());
        for (slot, byte) in label.bytes.iter_mut().zip(text) {
            *slot = byte;
            label.len += 1;
        }
        label
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// An entry as its writer gives it. The log adds the number.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub time_ms: u64,
    /// `stillkey_abi::diag::AUDIT_*`.
    pub kind: u32,
    /// The subject: who asked, the grantee, the process that crashed or was
    /// ended. 0 with an empty name when there is none.
    pub pid: u64,
    pub name: [u8; 16],
    /// 0: the entry concerns no grant.
    pub grant: u64,
    pub actor: u32,
    pub reason: u32,
    /// Empty: the entry concerns no file. Cut to [`LABEL_MAX`] bytes.
    pub label: &'a [u8],
}

/// The last `N` entries of one ring.
pub struct Ring<const N: usize> {
    records: [Option<AuditRecord>; N],
    /// Where the next entry goes; the oldest kept one when the ring is full.
    next: usize,
}

impl<const N: usize> Ring<N> {
    const fn new() -> Ring<N> {
        Ring { records: [None; N], next: 0 }
    }

    /// An entry that leaves the ring is simply gone.
    fn push(&mut self, record: AuditRecord) {
        self.records[self.next] = Some(record);
        self.next = (self.next + 1) % N;
    }

    /// The kept entries whose number is at least `seq`, oldest first.
    pub fn from(&self, seq: u64) -> impl Iterator<Item = &AuditRecord> {
        (0..N).filter_map(move |i| self.records[(self.next + i) % N].as_ref()).filter(move |record| record.seq >= seq)
    }

    pub fn len(&self) -> usize {
        self.records.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The newest kept entry that `wanted` accepts.
    fn newest_mut(&mut self, wanted: impl Fn(&AuditRecord) -> bool) -> Option<&mut AuditRecord> {
        self.records.iter_mut().flatten().filter(|record| wanted(record)).max_by_key(|record| record.seq)
    }
}

/// The second in which a process's refusals are counted.
#[derive(Clone, Copy)]
struct Window {
    start_ms: u64,
    /// Refusals in it that made an entry; 0 before the first refusal.
    entries: u32,
}

pub struct Log {
    main: Ring<AUDIT_MAIN_ENTRIES>,
    denied: Ring<AUDIT_DENIED_ENTRIES>,
    last_seq: u64,
    /// One for each PID there can be, and one for every other number.
    windows: [Window; MAX_PROCESSES + 1],
}

impl Default for Log {
    fn default() -> Self {
        Log::new()
    }
}

impl Log {
    pub const fn new() -> Log {
        Log {
            main: Ring::new(),
            denied: Ring::new(),
            last_seq: 0,
            windows: [Window { start_ms: 0, entries: 0 }; MAX_PROCESSES + 1],
        }
    }

    /// The ring of everything but refusals.
    pub fn main(&self) -> &Ring<AUDIT_MAIN_ENTRIES> {
        &self.main
    }

    pub fn denied(&self) -> &Ring<AUDIT_DENIED_ENTRIES> {
        &self.denied
    }

    /// Records `entry`. Returns the line to mirror, or `None` for a refusal
    /// over the limit, which is counted in an entry that exists.
    pub fn push(&mut self, entry: Entry<'_>) -> Option<Line> {
        if entry.kind == AUDIT_DENIED && self.over_the_limit(&entry) {
            let (pid, why) = (entry.pid, entry.reason);
            // The newest entry of the process with the same reason, or else
            // its newest (D-S-6). If its entries have all left the ring, the
            // refusal has to make a new one after all.
            let same = self.denied.newest_mut(|record| record.pid == pid && record.reason == why).is_some();
            let earlier = self.denied.newest_mut(|record| record.pid == pid && (!same || record.reason == why));
            if let Some(record) = earlier {
                record.count = record.count.saturating_add(1);
                record.last_ms = entry.time_ms;
                return None;
            }
        }
        self.last_seq += 1;
        let mut label = [0; LABEL_MAX];
        let kept = &entry.label[..entry.label.len().min(LABEL_MAX)];
        label[..kept.len()].copy_from_slice(kept);
        let record = AuditRecord {
            seq: self.last_seq,
            time_ms: entry.time_ms,
            pid: entry.pid,
            grant: entry.grant,
            last_ms: entry.time_ms,
            kind: entry.kind,
            actor: entry.actor,
            reason: entry.reason,
            count: 1,
            name: entry.name,
            label_len: kept.len() as u32,
            label,
        };
        if entry.kind == AUDIT_DENIED {
            self.denied.push(record);
        } else {
            self.main.push(record);
        }
        Some(Line(record))
    }

    /// Counts a refusal in the second of its process, which begins with the
    /// process's first refusal and with the first after a second has ended.
    /// The first [`DENIED_PER_SECOND`] of a second are within the limit.
    fn over_the_limit(&mut self, entry: &Entry<'_>) -> bool {
        let index =
            entry.pid.checked_sub(1).filter(|&index| index < MAX_PROCESSES as u64).unwrap_or(MAX_PROCESSES as u64);
        let window = &mut self.windows[index as usize];
        if window.entries == 0 || entry.time_ms.saturating_sub(window.start_ms) >= 1000 {
            *window = Window { start_ms: entry.time_ms, entries: 0 };
        }
        if window.entries >= DENIED_PER_SECOND {
            return true;
        }
        window.entries += 1;
        false
    }
}

/// Text that came from a program, as it stands between the quotes of a
/// line: every byte outside 0x20 to 0x7E, the backslash and the double
/// quote as `\xNN` (docs/04 section 8).
struct Escaped<'a>(&'a [u8]);

impl fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &byte in self.0 {
            if (0x20..=0x7E).contains(&byte) && byte != b'\\' && byte != b'"' {
                f.write_str(core::str::from_utf8(&[byte]).unwrap_or("?"))?;
            } else {
                write!(f, "\\x{byte:02X}")?;
            }
        }
        Ok(())
    }
}

/// An entry as the one line it is mirrored as:
/// `AUDIT seq= t= kind= pid= name= grant= object="" actor= [reason=]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line(pub AuditRecord);

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entry = &self.0;
        let kind = audit_kind_name(entry.kind).unwrap_or("?");
        write!(f, "AUDIT seq={} t={} kind={} pid={} name=", entry.seq, entry.time_ms, kind, entry.pid)?;
        match name_of(&entry.name) {
            "" => f.write_str("-")?,
            name => f.write_str(name)?,
        }
        match entry.grant {
            0 => f.write_str(" grant=-")?,
            id => write!(f, " grant={id}")?,
        }
        match entry.label() {
            [] => f.write_str(" object=\"-\"")?,
            label => write!(f, " object=\"{}\"", Escaped(label))?,
        }
        write!(f, " actor={}", actor::name(entry.actor).unwrap_or("?"))?;
        match reason::name(entry.reason) {
            Some("") => Ok(()),
            why => write!(f, " reason={}", why.unwrap_or("?")),
        }
    }
}

#[cfg(test)]
mod tests {
    use stillkey_abi::diag::{AUDIT_ASKED, AUDIT_CRASHED, AUDIT_GRANTED, AUDIT_REVOKED};
    use stillkey_abi::{AUDIT_DENIED_ENTRIES, AUDIT_MAIN_ENTRIES};

    use super::*;

    fn name(text: &str) -> [u8; 16] {
        let mut name = [0; 16];
        name[..text.len()].copy_from_slice(text.as_bytes());
        name
    }

    fn asked(time_ms: u64, pid: u64) -> Entry<'static> {
        Entry {
            time_ms,
            kind: AUDIT_ASKED,
            pid,
            name: name("notes"),
            grant: 0,
            actor: actor::PERMD,
            reason: reason::NONE,
            label: b"read /docs/welcome.txt",
        }
    }

    fn refused(time_ms: u64, pid: u64, why: u32) -> Entry<'static> {
        Entry {
            kind: AUDIT_DENIED,
            name: name("ask-flood"),
            reason: why,
            label: b"read /docs/secret.txt",
            ..asked(time_ms, pid)
        }
    }

    fn seqs<'a>(records: impl Iterator<Item = &'a AuditRecord>) -> Vec<u64> {
        records.map(|record| record.seq).collect()
    }

    fn counts(log: &Log) -> Vec<u32> {
        log.denied().from(0).map(|record| record.count).collect()
    }

    #[test]
    fn the_257th_entry_drops_the_first() {
        let mut log = Log::new();
        for i in 0..AUDIT_MAIN_ENTRIES as u64 + 1 {
            assert!(log.push(asked(i, 5)).is_some(), "every entry of the main ring has its line");
        }
        assert_eq!(log.main().len(), 256);
        assert_eq!(seqs(log.main().from(0)), (2..=257).collect::<Vec<u64>>());
        assert_eq!(seqs(log.main().from(250)), (250..=257).collect::<Vec<u64>>());
        assert!(log.denied().is_empty());
    }

    #[test]
    fn one_sequence_counts_the_entries_of_both_rings() {
        let mut log = Log::new();
        log.push(asked(10, 5));
        log.push(refused(11, 5, reason::NONE));
        log.push(asked(12, 5));
        assert_eq!(seqs(log.main().from(0)), [1, 3]);
        assert_eq!(seqs(log.denied().from(0)), [2]);
        let kept = *log.denied().from(0).next().unwrap();
        assert_eq!((kept.count, kept.time_ms, kept.last_ms), (1, 11, 11));
        assert_eq!(kept.label(), b"read /docs/secret.txt");
    }

    #[test]
    fn a_thousand_refusals_in_one_second_give_8_lines_and_one_entry_that_holds_the_rest() {
        let mut log = Log::new();
        let lines = (0..1000).filter(|&i| log.push(refused(5000 + i, 9, reason::BUSY)).is_some()).count();
        assert_eq!(lines, 8);
        assert_eq!(counts(&log), [1, 1, 1, 1, 1, 1, 1, 993]);
        let newest = *log.denied().from(8).next().unwrap();
        assert_eq!((newest.seq, newest.time_ms, newest.last_ms), (8, 5007, 5999));
        // A repeat takes no number.
        let line = log.push(asked(6000, 5)).unwrap();
        assert_eq!(line.0.seq, 9);
    }

    #[test]
    fn the_second_is_counted_per_process_from_its_first_refusal() {
        let mut log = Log::new();
        for i in 0..8 {
            assert!(log.push(refused(5300 + i, 9, reason::BUSY)).is_some());
        }
        assert!(log.push(refused(6299, 9, reason::BUSY)).is_none(), "still the second that began at 5300");
        // Another process has its own second.
        assert!(log.push(refused(5400, 10, reason::BUSY)).is_some());
        assert!(log.push(refused(6300, 9, reason::BUSY)).is_some(), "a new second");
        for i in 1..8 {
            assert!(log.push(refused(6300 + i, 9, reason::BUSY)).is_some());
        }
        assert!(log.push(refused(6400, 9, reason::BUSY)).is_none());
    }

    #[test]
    fn a_further_refusal_joins_the_newest_entry_with_its_reason_or_else_the_newest() {
        let mut log = Log::new();
        for i in 0..7 {
            log.push(refused(100 + i, 9, reason::BUSY));
        }
        log.push(refused(107, 9, reason::BAD_PATH));
        // An entry of another process, newer than all of them.
        log.push(refused(108, 10, reason::BUSY));
        assert!(log.push(refused(200, 9, reason::BUSY)).is_none());
        assert_eq!(counts(&log), [1, 1, 1, 1, 1, 1, 2, 1, 1]);
        // No entry of the process has this reason: its newest takes it.
        assert!(log.push(refused(300, 9, reason::NO_FILE)).is_none());
        assert_eq!(counts(&log), [1, 1, 1, 1, 1, 1, 2, 2, 1]);
        let records: Vec<AuditRecord> = log.denied().from(0).copied().collect();
        assert_eq!((records[6].last_ms, records[7].last_ms, records[7].reason), (200, 300, reason::BAD_PATH));
    }

    #[test]
    fn a_further_refusal_whose_entries_have_left_the_ring_makes_a_new_entry() {
        let mut log = Log::new();
        for i in 0..8 {
            log.push(refused(100 + i, 9, reason::BUSY));
        }
        // Eight other processes fill the ring.
        for pid in 10..18 {
            for i in 0..8 {
                assert!(log.push(refused(200 + i, pid, reason::BUSY)).is_some());
            }
        }
        assert!(log.denied().from(0).all(|record| record.pid != 9));
        assert!(log.push(refused(300, 9, reason::BUSY)).is_some());
        assert!(log.push(refused(301, 9, reason::BUSY)).is_none());
        let newest = *log.denied().from(0).last().unwrap();
        assert_eq!((newest.pid, newest.count, newest.last_ms), (9, 2, 301));
    }

    #[test]
    fn refusals_never_displace_an_entry_of_the_main_ring() {
        let mut log = Log::new();
        for i in 0..3 {
            log.push(asked(i, 5));
        }
        // Twenty processes refuse as fast as they are let, for five seconds.
        for second in 0..5 {
            for pid in 20..40 {
                for i in 0..100 {
                    log.push(refused(1000 * second + i, pid, reason::BUSY));
                }
            }
        }
        assert_eq!(seqs(log.main().from(0)), [1, 2, 3]);
        assert_eq!(log.denied().len(), AUDIT_DENIED_ENTRIES);
    }

    #[test]
    fn a_process_the_table_cannot_hold_is_limited_too() {
        let mut log = Log::new();
        for pid in [0, 65, u64::MAX] {
            let lines = (0..30).filter(|&i| log.push(refused(i, pid, reason::BUSY)).is_some()).count();
            assert!(lines <= 8, "{lines} lines for pid {pid}");
        }
        // They share one second: eight entries for the first of them, and one
        // each for the others, which had no entry to be counted in.
        assert_eq!(log.denied().len(), 10);
    }

    fn line(entry: Entry<'_>) -> String {
        Log::new().push(entry).unwrap().to_string()
    }

    #[test]
    fn a_line_has_the_form_of_docs_04() {
        let granted = Entry { kind: AUDIT_GRANTED, grant: 12, actor: actor::PROMPT, pid: 7, ..asked(131204, 7) };
        let mut log = Log::new();
        for i in 0..40 {
            log.push(asked(i, 5));
        }
        assert_eq!(
            log.push(granted).unwrap().to_string(),
            "AUDIT seq=41 t=131204 kind=granted pid=7 name=notes grant=12 object=\"read /docs/welcome.txt\" actor=prompt"
        );
    }

    #[test]
    fn an_entry_about_no_file_shows_dashes() {
        let crashed =
            Entry { kind: AUDIT_CRASHED, name: name("faulter"), actor: actor::KERNEL, label: b"", ..asked(20, 3) };
        assert_eq!(line(crashed), "AUDIT seq=1 t=20 kind=crashed pid=3 name=faulter grant=- object=\"-\" actor=kernel");
    }

    #[test]
    fn a_reason_follows_the_actor_and_a_subject_nobody_knows_is_a_dash() {
        let revoked = Entry {
            kind: AUDIT_REVOKED,
            pid: 0,
            name: [0; 16],
            grant: 3,
            actor: actor::KERNEL,
            reason: reason::BROKER_EXIT,
            ..asked(77, 0)
        };
        assert_eq!(
            line(revoked),
            "AUDIT seq=1 t=77 kind=revoked pid=0 name=- grant=3 object=\"read /docs/welcome.txt\" actor=kernel reason=broker-exit"
        );
        let denied = line(refused(5, 9, reason::BAD_PATH));
        assert!(denied.ends_with(" actor=permd reason=bad-path"), "{denied}");
        assert!(line(Entry { actor: actor::POLICY_M3_DUP, ..asked(1, 5) }).ends_with(" actor=policy:m3-dup"));
    }

    #[test]
    fn a_quote_a_backslash_and_every_byte_outside_printable_ascii_come_out_escaped() {
        let label = Label::of("read", b"/a\"b\\c\x7F\x80\n d\x1F~");
        let text = line(Entry { label: label.bytes(), ..asked(1, 5) });
        assert!(text.contains(r#" object="read /a\x22b\x5Cc\x7F\x80\x0A d\x1F~" actor="#), "{text}");
        // Nothing in the path ends the field or the line.
        assert_eq!(text.matches('"').count(), 2);
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn a_path_of_200_bytes_is_cut_to_128_before_it_is_escaped() {
        let label = Label::of("read", &[b'"'; 200]);
        assert_eq!(label.bytes().len(), "read ".len() + 128);
        let text = line(Entry { label: label.bytes(), ..asked(1, 5) });
        assert_eq!(text.matches(r"\x22").count(), 128);
    }

    #[test]
    fn a_code_nobody_knows_does_not_break_the_line() {
        let text = line(Entry { kind: 99, actor: 99, reason: 99, ..asked(1, 5) });
        assert!(text.contains(" kind=? ") && text.ends_with(" actor=? reason=?"), "{text}");
    }
}
