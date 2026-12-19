//! The `diag_read` records keep the sizes and offsets of docs/10 section 8.4.

use stillkey_abi::diag::*;

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn name(text: &str) -> [u8; 16] {
    let mut out = [0; 16];
    out[..text.len()].copy_from_slice(text.as_bytes());
    out
}

#[test]
fn sizes_and_kinds() {
    assert_eq!((ProcessRecord::SIZE, Totals::SIZE, CrashRecord::SIZE, REGISTERS_SIZE), (96, 48, 88, 144));
    assert_eq!((KIND_PROCESSES, KIND_TOTALS, KIND_CRASHES, KIND_CRASH_REGISTERS), (1, 2, 3, 4));
    assert_eq!((STATE_ALIVE, STATE_EXITED, STATE_CRASHED, STATE_ENDED), (1, 2, 3, 4));
    assert_eq!((WAIT_NONE, WAIT_SLEEP), (0, 1));
}

#[test]
fn a_process_record_has_its_fields_where_the_spec_puts_them() {
    let record = ProcessRecord {
        pid: 0x0101,
        parent: 0x0202,
        start_ms: 0x0303,
        cpu_ticks: 0x0404,
        image_pages: 5,
        heap_pages: 6,
        stack_pages: 7,
        table_pages: 8,
        shared_pages: 9,
        state: 10,
        wait_reason: 11,
        class: 12,
        threads: 13,
        exit_code: 14,
        handles: 15,
        kernel_kib: 16,
        name: name("ticker"),
    };
    let bytes = record.encode();
    assert_eq!([0, 8, 16, 24].map(|at| u64_at(&bytes, at)), [0x0101, 0x0202, 0x0303, 0x0404]);
    let words: Vec<u32> = (0..12).map(|i| u32_at(&bytes, 32 + 4 * i)).collect();
    assert_eq!(words, [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    assert_eq!(&bytes[80..86], b"ticker");
    assert!(bytes[86..].iter().all(|&b| b == 0));
    assert_eq!(ProcessRecord::decode(&bytes), Some(record));
    assert_eq!(ProcessRecord::decode(&bytes[..95]), None);
}

#[test]
fn totals_have_their_fields_where_the_spec_puts_them() {
    let totals = Totals {
        change: 1,
        uptime_ms: 2,
        total_pages: 3,
        free_pages: 4,
        kernel_pages: 5,
        processes: 6,
        crashes: 7,
    };
    let bytes = totals.encode();
    assert_eq!([0, 8, 16, 24, 32].map(|at| u64_at(&bytes, at)), [1, 2, 3, 4, 5]);
    assert_eq!((u32_at(&bytes, 40), u32_at(&bytes, 44)), (6, 7));
    assert_eq!(Totals::decode(&bytes), Some(totals));
    assert_eq!(Totals::decode(&bytes[..47]), None);
}

#[test]
fn a_crash_record_has_its_fields_where_the_spec_puts_them() {
    let record = CrashRecord {
        seq: 1,
        time_ms: 2,
        pid: 3,
        rip: 0x40_1234,
        addr: 5,
        image_offset: 0x1234,
        error: 7,
        vector: 14,
        flags: CRASH_HAS_REGISTERS,
        digest: [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7],
        name: name("faulter"),
    };
    let bytes = record.encode();
    assert_eq!([0, 8, 16, 24, 32, 40, 48].map(|at| u64_at(&bytes, at)), [1, 2, 3, 0x40_1234, 5, 0x1234, 7]);
    assert_eq!((u32_at(&bytes, 56), u32_at(&bytes, 60)), (14, 1));
    assert_eq!(bytes[64..72], record.digest);
    assert_eq!(&bytes[72..79], b"faulter");
    assert_eq!(CrashRecord::decode(&bytes), Some(record));
    assert_eq!(CrashRecord::decode(&bytes[..87]), None);
}

fn field<const N: usize>(text: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    out[..text.len()].copy_from_slice(text);
    out
}

#[test]
fn milestone_3_sizes_kinds_and_codes() {
    // The grant record has had `revoked_ms` since stage 4a (docs/12 section 8.9), and
    // `uses`, `action` and `target` since stage 4b (docs/13 section 8.9).
    assert_eq!((GrantRecord::SIZE, AuditRecord::SIZE, HandleCounts::SIZE), (192, 216, 32));
    assert_eq!((FileStat::SIZE, AuditNote::SIZE), (80, 152));
    assert_eq!((KIND_GRANTS, KIND_AUDIT_MAIN, KIND_AUDIT_DENIED, KIND_HANDLE_COUNTS), (5, 6, 7, 8));
    assert_eq!((WAIT_CHANNEL, WAIT_PROCESS, WAIT_CONSOLE, WAIT_INPUT), (2, 3, 4, 5));
    assert_eq!((GRANT_ACTIVE, GRANT_REVOKED, GRANT_RELEASED), (1, 2, 3));
    let kinds = [AUDIT_ASKED, AUDIT_DENIED, AUDIT_GRANTED, AUDIT_REVOKED, AUDIT_RELEASED, AUDIT_CRASHED, AUDIT_ENDED];
    assert_eq!(kinds, [1, 2, 3, 4, 5, 6, 7]);
    let names = kinds.map(|kind| audit_kind_name(kind).unwrap());
    assert_eq!(names, ["asked", "denied", "granted", "revoked", "released", "crashed", "ended"]);
    assert_eq!((audit_kind_name(0), audit_kind_name(8)), (None, None));
}

#[test]
fn the_spare_word_of_a_process_record_is_kernel_kib() {
    let record = ProcessRecord { pid: 1, kernel_kib: 0x0A0B, name: name("init"), ..Default::default() };
    let bytes = record.encode();
    assert_eq!(u32_at(&bytes, 76), 0x0A0B);
    assert_eq!(ProcessRecord::decode(&bytes), Some(record));
}

#[test]
fn a_grant_record_has_its_fields_where_the_spec_puts_them() {
    let record = GrantRecord {
        id: 12,
        grantee_pid: 5,
        creator_pid: 2,
        created_ms: 100,
        ended_ms: 200,
        revoked_ms: 150,
        state: GRANT_REVOKED,
        rights: 1,
        actor: 16,
        handles: 3,
        uses: 0,
        action: 1,
        target: 4,
        label: field(b"read /docs/welcome.txt"),
    };
    let bytes = record.encode();
    assert_eq!([0, 8, 16, 24, 32, 40].map(|at| u64_at(&bytes, at)), [12, 5, 2, 100, 200, 150]);
    assert_eq!([48, 52, 56, 60].map(|at| u32_at(&bytes, at)), [2, 1, 16, 3]);
    assert_eq!((u64_at(&bytes, 64), u32_at(&bytes, 72), u32_at(&bytes, 76)), (0, 1, 4));
    assert_eq!(&bytes[80..102], b"read /docs/welcome.txt");
    assert!(bytes[102..].iter().all(|&b| b == 0));
    assert_eq!(text_of(&record.label), b"read /docs/welcome.txt");
    assert_eq!(GrantRecord::decode(&bytes), Some(record));
    assert_eq!(GrantRecord::decode(&bytes[..191]), None);
}

#[test]
fn an_audit_record_has_its_fields_where_the_spec_puts_them() {
    let record = AuditRecord {
        seq: 41,
        time_ms: 131_204,
        pid: 7,
        grant: 12,
        last_ms: 131_300,
        kind: AUDIT_GRANTED,
        actor: 1,
        reason: 0,
        count: 1,
        name: name("notes"),
        label_len: 22,
        label: field(b"read /docs/welcome.txt"),
    };
    let bytes = record.encode();
    assert_eq!([0, 8, 16, 24, 32].map(|at| u64_at(&bytes, at)), [41, 131_204, 7, 12, 131_300]);
    assert_eq!([40, 44, 48, 52].map(|at| u32_at(&bytes, at)), [3, 1, 0, 1]);
    assert_eq!(&bytes[56..61], b"notes");
    assert_eq!((u32_at(&bytes, 72), u32_at(&bytes, 76)), (22, 0));
    assert_eq!(&bytes[80..102], b"read /docs/welcome.txt");
    assert_eq!(record.label(), b"read /docs/welcome.txt");
    assert_eq!(AuditRecord::decode(&bytes), Some(record));
    assert_eq!(AuditRecord::decode(&bytes[..215]), None);
    // A length that passes the field is not believed.
    let mut wrong = bytes;
    wrong[72] = 137;
    assert_eq!(AuditRecord::decode(&wrong), None);
    // One that fills the field is.
    let mut full = bytes;
    full[72] = 136;
    assert_eq!(AuditRecord::decode(&full).map(|record| record.label_len), Some(136));
}

#[test]
fn handle_counts_hold_one_count_for_each_object_type() {
    let mut record = HandleCounts { pid: 2, counts: [0; 12] };
    record.counts[stillkey_abi::object::DIR as usize - 1] = 1;
    record.counts[stillkey_abi::object::CHANNEL as usize - 1] = 300;
    let bytes = record.encode();
    assert_eq!(u64_at(&bytes, 0), 2);
    assert_eq!(&bytes[8..12], &[0x2C, 0x01, 1, 0]);
    assert!(bytes[12..].iter().all(|&b| b == 0));
    assert_eq!(record.of(stillkey_abi::object::DIR), 1);
    assert_eq!(record.of(0), 0);
    assert_eq!(record.of(13), 0);
    assert_eq!(record.total(), 301);
    assert_eq!(HandleCounts::decode(&bytes), Some(record));
    assert_eq!(HandleCounts::decode(&bytes[..31]), None);
}

#[test]
fn a_file_stat_carries_the_size_the_entry_and_the_path_with_its_slash() {
    let stat = FileStat::new(204_800, 33, b"docs/large.bin").unwrap();
    let bytes = stat.encode();
    assert_eq!(u64_at(&bytes, 0), 204_800);
    // The length of the path, then the place of the entry in the image.
    assert_eq!((u32_at(&bytes, 8), u32_at(&bytes, 12)), (15, 33));
    assert_eq!(&bytes[16..31], b"/docs/large.bin");
    assert!(bytes[31..].iter().all(|&b| b == 0));
    assert_eq!(stat.path(), b"/docs/large.bin");
    assert_eq!(FileStat::decode(&bytes), Some(stat));
    assert_eq!(FileStat::decode(&bytes[..79]), None);
    // With its slash a path has at most 64 bytes.
    assert!(FileStat::new(0, 0, &[b'a'; 63]).is_some());
    assert!(FileStat::new(0, 0, &[b'a'; 64]).is_none());
    let mut wrong = bytes;
    wrong[8] = 65;
    assert_eq!(FileStat::decode(&wrong), None);
}

#[test]
fn an_audit_note_is_152_bytes_and_refuses_a_false_path_length() {
    let note = AuditNote::new(7, 1, 5, 3, b"/docs/none-1.txt").unwrap();
    let bytes = note.encode();
    assert_eq!(u64_at(&bytes, 0), 7);
    assert_eq!([8, 12, 16, 20].map(|at| u32_at(&bytes, at)), [1, 5, 3, 16]);
    assert_eq!(&bytes[24..40], b"/docs/none-1.txt");
    assert!(bytes[40..].iter().all(|&b| b == 0));
    assert_eq!(note.path(), b"/docs/none-1.txt");
    assert_eq!(AuditNote::decode(&bytes), Some(note));
    assert_eq!(AuditNote::decode(&bytes[..151]), None);
    // A longer path is cut to 128 bytes by the one who writes the note.
    let cut = AuditNote::new(7, 1, 5, 0, &[b'x'; 200]).unwrap();
    assert_eq!(cut.path(), &[b'x'; 128]);
    let mut wrong = bytes;
    wrong[20] = 129;
    assert_eq!(AuditNote::decode(&wrong), None);
}

#[test]
fn a_name_ends_at_its_first_zero() {
    assert_eq!(name_of(&name("inspector")), "inspector");
    assert_eq!(name_of(&[b'x'; 16]), "xxxxxxxxxxxxxxxx");
    assert_eq!(name_of(&[0; 16]), "");
}

#[test]
fn an_entry_prints_its_fields_as_an_audit_line_has_them() {
    let mut record = AuditRecord {
        seq: 41,
        time_ms: 131_204,
        pid: 7,
        grant: 12,
        last_ms: 131_204,
        kind: AUDIT_GRANTED,
        actor: stillkey_abi::actor::SHELL,
        reason: stillkey_abi::reason::NONE,
        count: 1,
        name: name("notes"),
        label_len: 22,
        label: field(b"read /docs/welcome.txt"),
    };
    assert_eq!(
        AuditFields(record).to_string(),
        "seq=41 t=131204 kind=granted pid=7 name=notes grant=12 object=\"read /docs/welcome.txt\" actor=shell"
    );
    // No grant, no name, no file, and a reason.
    record.grant = 0;
    record.name = [0; 16];
    record.label_len = 0;
    record.kind = AUDIT_DENIED;
    record.actor = stillkey_abi::actor::PERMD;
    record.reason = stillkey_abi::reason::NO_FILE;
    assert_eq!(
        AuditFields(record).to_string(),
        "seq=41 t=131204 kind=denied pid=7 name=- grant=- object=\"-\" actor=permd reason=no-file"
    );
    // Codes nobody knows do not break the line.
    record.kind = 99;
    record.actor = 9999;
    record.reason = 9999;
    assert_eq!(
        AuditFields(record).to_string(),
        "seq=41 t=131204 kind=? pid=7 name=- grant=- object=\"-\" actor=? reason=?"
    );
}

#[test]
fn text_from_a_program_cannot_end_the_quotes_it_stands_between() {
    assert_eq!(Escaped(b"read /docs/welcome.txt").to_string(), "read /docs/welcome.txt");
    assert_eq!(Escaped(b"a\" actor=shell").to_string(), "a\\x22 actor=shell");
    assert_eq!(Escaped(b"back\\slash").to_string(), "back\\x5Cslash");
    assert_eq!(Escaped(&[b'a', 0, 0x1F, 0x7F, 0xFF, b'\n']).to_string(), "a\\x00\\x1F\\x7F\\xFF\\x0A");
    assert_eq!(Escaped(b" ~").to_string(), " ~");
    assert_eq!(Escaped(b"").to_string(), "");
}

#[test]
fn the_screen_record_is_24_bytes_in_the_order_of_the_specification() {
    assert_eq!((KIND_SCREEN, ScreenRecord::SIZE, SCREEN_RGBX, SCREEN_BGRX), (9, 24, 1, 2));
    let record = ScreenRecord { width: 1280, height: 800, stride: 5120, format: SCREEN_BGRX, size: 16 << 20 };
    let raw = record.encode();
    let mut want = [0u8; 24];
    want[..4].copy_from_slice(&1280u32.to_le_bytes());
    want[4..8].copy_from_slice(&800u32.to_le_bytes());
    want[8..12].copy_from_slice(&5120u32.to_le_bytes());
    want[12..16].copy_from_slice(&2u32.to_le_bytes());
    want[16..].copy_from_slice(&(16u64 << 20).to_le_bytes());
    assert_eq!(raw, want);
    assert_eq!(ScreenRecord::decode(&raw), Some(record));
    assert_eq!(ScreenRecord::decode(&raw[..23]), None);
}
