//! What the Milestone 3 tests read from a run (docs/11 section 10): the
//! `AUDIT` lines of the kernel's log, and the runs `test=m3` and
//! `test=m3-dup`.

use std::fs;

use stillkey_abi::diag::audit_kind_name;
use stillkey_abi::{actor, reason};

use crate::bootfs;
use crate::build::Artifacts;
use crate::m2::{self, AppLine, app_lines, ticks, ticks_after};
use crate::tests::TestOpts;
use crate::util::{sha256_hex, workspace_root};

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

// ---- The runs `test=m3` and `test=m3-dup` ------------------------------------

/// `notes` is the fifth process of these runs (docs/11 section 7).
const NOTES_PID: u64 = 5;
const WELCOME: &str = "read /docs/welcome.txt";
const SECRET: &str = "read /docs/secret.txt";
const ABSENT: &str = "read /docs/absent.txt";
const LARGE: &str = "read /docs/large.bin";

/// The `permd` that `init` starts first, and the one it starts when that one
/// was ended: the sixth process of the run.
const PERMD_PID: u64 = 2;
const SECOND_PERMD_PID: u64 = 6;

/// Which of the runs: the scenario's name, which is also the policy's,
/// whether grants carry `DUPLICATE`, and whether `notes` has `permd` ended
/// in the middle of the run (`m3-brokerkill`).
#[derive(Clone, Copy)]
pub struct Variant {
    pub scenario: &'static str,
    pub duplicate: bool,
    pub restart: bool,
}

pub const M3: Variant = Variant { scenario: "m3", duplicate: false, restart: false };
pub const M3_DUP: Variant = Variant { scenario: "m3-dup", duplicate: true, restart: false };
pub const M3_BROKERKILL: Variant = Variant { scenario: "m3-brokerkill", duplicate: false, restart: true };

/// The files of the image that the run reads or must not show.
pub struct Files {
    pub welcome: Vec<u8>,
    pub secret: Vec<u8>,
    pub large: Vec<u8>,
}

impl Files {
    pub fn of_workspace() -> Result<Files, String> {
        let docs = workspace_root().join("bootfs").join("docs");
        let read = |name: &str| fs::read(docs.join(name)).map_err(|e| format!("{}: {e}", docs.join(name).display()));
        Ok(Files { welcome: read("welcome.txt")?, secret: read("secret.txt")?, large: bootfs::large_bin() })
    }
}

/// What `notes` prints under its self-test (docs/11 section 9), line by line.
fn notes_lines(v: &Variant, files: &Files) -> Vec<String> {
    let wrongtype = "dir_open=WRONG_TYPE process_spawn=WRONG_TYPE grant_create=WRONG_TYPE";
    let (delegate, revoked) = if v.duplicate {
        (
            "N08 duplicate wide=INVALID_ARGS narrow=OK read=OK send=ACCESS_DENIED",
            "N12 revoked stat=REVOKED read=REVOKED dup=REVOKED",
        )
    } else {
        ("N08 delegate duplicate=ACCESS_DENIED send=ACCESS_DENIED read=OK", "N12 revoked stat=REVOKED read=REVOKED")
    };
    let mut lines = vec![
        "N01 guess held=2 wrong_type=2 bad_handle=12286 ok=0 other=0".to_string(),
        "N02 reuse closed=BAD_HANDLE,BAD_HANDLE new=0x2002,0x2003".to_string(),
        format!("N03 wrongtype {wrongtype} handles=2"),
        "N04 request status=OK".to_string(),
        format!("N05 read bytes={} sha256={}", files.welcome.len(), sha256_hex(&files.welcome)),
        "N06 guess held=3 wrong_type=2 bad_handle=12286 ok=1 other=0".to_string(),
        format!("N07 wrongtype {wrongtype} handles=3"),
        delegate.to_string(),
        "N09 request status=ACCESS_DENIED".to_string(),
        "N10 request status=ACCESS_DENIED".to_string(),
        format!("N11 large first=65536 bytes={} sha256={}", files.large.len(), sha256_hex(&files.large)),
        revoked.to_string(),
        "N13 request status=OK".to_string(),
        "N14 again old=REVOKED new=OK".to_string(),
        "NOTES_DONE checks=14".to_string(),
    ];
    if v.restart {
        // After N05 the broker is ended, and the run goes another way.
        lines.truncate(5);
        let rest = [
            "N20 broker read=REVOKED channel=PEER_CLOSED",
            "N21 request status=OK",
            "N22 read=OK",
            "NOTES_DONE checks=8",
        ];
        lines.extend(rest.map(str::to_string));
    }
    lines
}

/// The lines the three services print, each with the PID it came from. A
/// line that looks like one is accepted only from the System-class process
/// of that name (docs/11 section 7); from any other process it fails the run.
fn service_lines<'a>(lines: &'a [String], apps: &[AppLine<'a>]) -> Result<Vec<(u64, &'a str)>, String> {
    let mut found = Vec::new();
    for app in apps.iter().filter(|app| app.text.starts_with("SK:")) {
        let service = [("SK:INIT:", "init"), ("SK:PERMD:", "permd"), ("SK:SHELL:", "shell")]
            .into_iter()
            .find(|(prefix, _)| app.text.starts_with(prefix))
            .map(|(_, name)| name);
        let spawn = format!("SK:KERNEL:SPAWN pid={} name={} class=System ", app.pid, app.name);
        let system = lines.iter().any(|line| line.starts_with(&spawn));
        if service != Some(app.name) || !system {
            return Err(format!("a service line from pid {} ({}): {}", app.pid, app.name, app.text));
        }
        found.push((app.pid, app.text));
    }
    Ok(found)
}

/// One audit entry a run must have.
struct Want {
    kind: &'static str,
    object: &'static str,
    actor: String,
    reason: Option<&'static str>,
    /// `None`: no grant. `Some(n)`: the run's `n`th grant; its id is learnt
    /// where the grant is first named, and must be new there.
    grant: Option<usize>,
}

fn want(
    kind: &'static str,
    object: &'static str,
    actor: &str,
    reason: Option<&'static str>,
    grant: Option<usize>,
) -> Want {
    Want { kind, object, actor: actor.to_string(), reason, grant }
}

/// Checks `entries` against `wanted`, in order, for the process `pid`.
/// Returns the grant ids in the order the run made them.
fn audit_sequence(entries: &[AuditLine], wanted: &[Want], pid: u64, name: &str) -> Result<Vec<u64>, String> {
    let mut ids: Vec<u64> = Vec::new();
    for (place, wanted) in wanted.iter().enumerate() {
        let entry = entries.get(place).ok_or_else(|| {
            format!("audit entry {} is missing: kind={} object=\"{}\"", place + 1, wanted.kind, wanted.object)
        })?;
        let wrong = |what: &str| {
            Err(format!(
                "audit entry seq={}: {what}; expected kind={} object=\"{}\" actor={} reason={}",
                entry.seq,
                wanted.kind,
                wanted.object,
                wanted.actor,
                wanted.reason.unwrap_or("-")
            ))
        };
        if entry.kind != wanted.kind || entry.object != wanted.object {
            return wrong(&format!("it is kind={} object=\"{}\"", entry.kind, entry.object));
        }
        if entry.pid != pid || entry.name != name {
            return wrong(&format!("its subject is pid={} name={}", entry.pid, entry.name));
        }
        if entry.actor != wanted.actor || entry.reason.as_deref() != wanted.reason {
            return wrong(&format!("it has actor={} reason={}", entry.actor, entry.reason.as_deref().unwrap_or("-")));
        }
        match (wanted.grant, entry.grant) {
            (None, None) => {}
            (Some(nth), Some(id)) if nth < ids.len() => {
                if ids[nth] != id {
                    return wrong(&format!("it names grant {id}, not grant {}", ids[nth]));
                }
            }
            (Some(_), Some(id)) => {
                if ids.contains(&id) {
                    return wrong(&format!("grant id {id} was used before"));
                }
                ids.push(id);
            }
            (_, got) => return wrong(&format!("it has grant={got:?}")),
        }
    }
    Ok(ids)
}

/// Everything section 10 asks of a run of `test=m3` or `test=m3-dup`, from
/// its `SK:` lines and its whole log.
pub fn check_grant_run(lines: &[String], log: &str, v: &Variant, files: &Files) -> Result<(), String> {
    let apps = app_lines(lines);

    // Whether `permd` was ended and started again, each once or not at all.
    let killed: Vec<&String> = lines.iter().filter(|line| line.starts_with("SK:KERNEL:KILLED ")).collect();
    let second = format!("SK:KERNEL:SPAWN pid={SECOND_PERMD_PID} name=permd class=System ");
    if v.restart {
        if killed != [&format!("SK:KERNEL:KILLED pid={PERMD_PID} name=permd")] {
            return Err(format!("the KILLED lines are {killed:?}, expected one, for permd"));
        }
        if !lines.iter().any(|line| line.starts_with(&second)) {
            return Err("no second SPAWN of permd".to_string());
        }
    } else if let Some(line) = killed.first() {
        return Err(format!("a line the run should not have: {line}"));
    }

    // What `notes` printed: these lines, and no other.
    let printed: Vec<&str> = apps.iter().filter(|app| app.name == "notes").map(|app| app.text).collect();
    let expected = notes_lines(v, files);
    for (place, want) in expected.iter().enumerate() {
        match printed.get(place) {
            Some(got) if got == want => {}
            Some(got) => return Err(format!("notes printed `{got}`, expected `{want}`")),
            None => return Err(format!("notes did not print `{want}`")),
        }
    }
    if let Some(extra) = printed.get(expected.len()) {
        return Err(format!("notes printed a line too many: `{extra}`"));
    }
    if apps.iter().any(|app| app.name == "notes" && app.pid != NOTES_PID) {
        return Err(format!("a line of notes that is not from pid {NOTES_PID}"));
    }

    // The audit log, entry by entry. All entries are about `notes`, but for
    // the end of `permd` where the run has one.
    let (entries, others): (Vec<AuditLine>, Vec<AuditLine>) =
        audit_lines(log)?.into_iter().partition(|entry| entry.pid == NOTES_PID);
    let ended = others.iter().find(|entry| {
        v.restart
            && entry.kind == "ended"
            && (entry.pid, entry.name.as_str()) == (PERMD_PID, "permd")
            && (entry.grant, entry.object.as_str()) == (None, "-")
            && (entry.actor.as_str(), entry.reason.as_deref()) == ("init", None)
    });
    if let Some(other) = others.iter().find(|other| ended.is_none_or(|ended| ended.seq != other.seq)) {
        return Err(format!("an audit entry that the run should not have: seq={} kind={}", other.seq, other.kind));
    }
    let policy = format!("policy:{}", v.scenario);
    let wanted = if v.restart {
        vec![
            want("asked", WELCOME, "permd", None, None),
            want("granted", WELCOME, &policy, None, Some(0)),
            // The control handle closed with the `permd` that held it.
            want("revoked", WELCOME, "kernel", Some("broker-exit"), Some(0)),
            want("asked", WELCOME, "permd", None, None),
            want("granted", WELCOME, &policy, None, Some(1)),
        ]
    } else {
        vec![
            want("asked", WELCOME, "permd", None, None),
            want("granted", WELCOME, &policy, None, Some(0)),
            want("asked", SECRET, "permd", None, None),
            want("denied", SECRET, &policy, None, None),
            want("asked", ABSENT, "permd", None, None),
            want("denied", ABSENT, "permd", Some("no-file"), None),
            want("asked", LARGE, "permd", None, None),
            want("granted", LARGE, &policy, None, Some(1)),
            want("revoked", WELCOME, &policy, None, Some(0)),
            want("asked", WELCOME, "permd", None, None),
            want("granted", WELCOME, &policy, None, Some(2)),
        ]
    };
    let ids = audit_sequence(&entries, &wanted, NOTES_PID, "notes")?;
    // Then, when `notes` has ended, one `released` for each of its grants,
    // the revoked one included, in the order its handles closed.
    let released = &entries[wanted.len()..];
    let mut left: Vec<(u64, &str)> = if v.restart {
        vec![(ids[0], WELCOME), (ids[1], WELCOME)]
    } else {
        vec![(ids[0], WELCOME), (ids[1], LARGE), (ids[2], WELCOME)]
    };
    for entry in released {
        let plain = entry.kind == "released"
            && (entry.pid, entry.name.as_str()) == (NOTES_PID, "notes")
            && entry.actor == "kernel"
            && entry.reason.is_none();
        let found = left.iter().position(|&(id, object)| plain && entry.grant == Some(id) && entry.object == object);
        match found {
            Some(at) => _ = left.remove(at),
            None => {
                return Err(format!(
                    "an audit entry that the run should not have: seq={} kind={}",
                    entry.seq, entry.kind
                ));
            }
        }
    }
    if let Some((id, _)) = left.first() {
        return Err(format!("no `released` audit entry for grant {id}"));
    }

    // Where the lines stand to each other in the log.
    let log_lines: Vec<&str> = log.lines().collect();
    let place = |what: &str, found: Option<usize>| found.ok_or_else(|| format!("no {what} line"));
    let first_audit = place("AUDIT", log_lines.iter().position(|line| line.starts_with("AUDIT ")))?;
    let policy_text = format!("SK:PERMD:POLICY name={}", v.scenario);
    let policy_line = format!("SK:APP:OUT pid={PERMD_PID} name=permd | {policy_text}");
    let policy_at = place("SK:PERMD:POLICY", log_lines.iter().position(|line| *line == policy_line))?;
    if policy_at > first_audit {
        return Err("the first AUDIT line comes before the SK:PERMD:POLICY line".to_string());
    }
    if v.restart {
        // The end of `permd` and what it took with it are one step of the
        // kernel; the new `permd` has its policy before it answers.
        let ended = ended.ok_or("no `ended` audit entry for permd")?;
        if ended.seq + 1 != entries[2].seq {
            return Err(format!(
                "the `ended` entry of permd (seq={}) is not directly before the revocation",
                ended.seq
            ));
        }
        let audit_at =
            |seq: u64| log_lines.iter().position(|line| AuditLine::parse(line).is_some_and(|e| e.seq == seq));
        let second_line = format!("SK:APP:OUT pid={SECOND_PERMD_PID} name=permd | {policy_text}");
        let second_at = place("second SK:PERMD:POLICY", log_lines.iter().position(|line| *line == second_line))?;
        if audit_at(ended.seq) > Some(second_at) || audit_at(entries[3].seq) < Some(second_at) {
            return Err(
                "the second SK:PERMD:POLICY line is not between the end of permd and the next request".to_string()
            );
        }
    }
    let exit = format!("SK:KERNEL:EXIT pid={NOTES_PID} name=notes code=0");
    let exit_at = place("EXIT line of notes", log_lines.iter().position(|line| *line == exit))?;
    for (at, line) in log_lines.iter().enumerate() {
        if let Some(entry) = AuditLine::parse(line) {
            if (entry.kind == "released") != (at > exit_at) {
                return Err(format!("on the wrong side of the EXIT line of notes: {line}"));
            }
        }
    }

    // What the services printed: `permd` its policy and its one revocation.
    let services = service_lines(lines, &apps)?;
    // With a restart, each `permd` printed its policy and nothing else.
    let permd: Vec<(u64, &str)> = services.iter().filter(|(_, text)| text.starts_with("SK:PERMD:")).copied().collect();
    let revoke = format!("SK:PERMD:REVOKE grant={} first=OK second=OK", ids[0]);
    let expected = if v.restart {
        [(PERMD_PID, policy_text.as_str()), (SECOND_PERMD_PID, policy_text.as_str())]
    } else {
        [(PERMD_PID, policy_text.as_str()), (PERMD_PID, revoke.as_str())]
    };
    if permd != expected {
        return Err(format!("permd printed {permd:?}, expected {expected:?}"));
    }

    // The file nobody was allowed to read is nowhere in the log.
    for secret in String::from_utf8_lossy(&files.secret).lines().filter(|line| line.len() >= 8) {
        if log.contains(secret) {
            return Err("the text of secret.txt is in the log".to_string());
        }
    }

    // The ticker ran through all of it, without a gap.
    if ticks(&apps)?.is_empty() {
        return Err("the ticker printed nothing".to_string());
    }
    Ok(())
}

fn grant_run(o: &TestOpts, art: &Artifacts, round: u32, v: &'static Variant) -> Result<(), String> {
    let files = Files::of_workspace()?;
    // `notes` has ended and been cleaned up, and the ticker has gone on.
    let reaped = format!("SK:KERNEL:REAPED pid={NOTES_PID} ");
    let enough = |lines: &[String]| {
        lines
            .iter()
            .position(|line| line.starts_with(&reaped))
            .is_some_and(|at| ticks_after(&app_lines(lines), at).is_ok_and(|more| more >= 2))
    };
    let check = |_: &[String], strays: &[String]| match strays.first() {
        Some(stray) => Err(format!("a line that is neither the kernel's nor an audit line: {stray}")),
        None => Ok(()),
    };
    let audit = |lines: &[String], log: &str| check_grant_run(lines, log, v, &files);
    m2::scenario(o, art, round, v.scenario, &enough, &check, &audit)
}

/// `m3-grant`: the run `test=m3` (docs/11 section 10, test `m3`).
pub fn grant_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    grant_run(o, art, round, &M3)
}

/// `m3-dup`: the same with grants that can be duplicated.
pub fn dup_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    grant_run(o, art, round, &M3_DUP)
}

/// `m3-brokerkill`: `permd` is ended while `notes` holds a grant, and the
/// `permd` that `init` starts in its place serves the next request.
pub fn brokerkill_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    grant_run(o, art, round, &M3_BROKERKILL)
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

#[cfg(test)]
mod run_tests {
    use super::*;

    /// One way a run can be wrong.
    #[derive(Clone, Copy, PartialEq)]
    enum Flaw {
        None,
        NotesLineWrong,
        NotesLineExtra,
        GrantIdReused,
        DenialWithReason,
        NoFileWithoutReason,
        GrantedByPermd,
        RevokedTwice,
        RevokedOtherGrant,
        ReleasedMissing,
        ReleasedTwice,
        ReleasedBeforeExit,
        PolicyLineLate,
        ServiceLineFromApp,
        RevokeLineOtherGrant,
        SecretInLog,
        TickerGap,
        CrashedEntry,
    }

    fn files() -> Files {
        Files {
            welcome: b"Welcome to Stillkey.\nMore.\n".to_vec(),
            secret: b"The heron keeps its own counsel.\n".to_vec(),
            large: vec![7; 300],
        }
    }

    /// A log under construction: audit lines number themselves.
    struct Log {
        lines: Vec<String>,
        seq: u64,
    }

    impl Log {
        fn sk(&mut self, line: &str) {
            self.lines.push(line.to_string());
        }

        fn notes(&mut self, text: &str) {
            self.lines.push(format!("SK:APP:OUT pid=5 name=notes | {text}"));
        }

        fn audit(&mut self, kind: &str, grant: Option<u64>, object: &str, actor: &str, reason: Option<&str>) {
            self.seq += 1;
            let grant = grant.map_or("-".to_string(), |id| id.to_string());
            let reason = reason.map_or(String::new(), |why| format!(" reason={why}"));
            self.lines.push(format!(
                "AUDIT seq={} t={} kind={kind} pid=5 name=notes grant={grant} object=\"{object}\" actor={actor}{reason}",
                self.seq,
                3000 + 10 * self.seq
            ));
        }
    }

    /// A run of `v` as the serial log holds it, with one flaw or none.
    fn run(v: &Variant, flaw: Flaw) -> (Vec<String>, String) {
        let policy = format!("policy:{}", v.scenario);
        let policy_line = format!("SK:APP:OUT pid=2 name=permd | SK:PERMD:POLICY name={}", v.scenario);
        let expected = notes_lines(v, &files());
        let mut log = Log { lines: Vec::new(), seq: 0 };
        let third = if flaw == Flaw::GrantIdReused { 1 } else { 3 };

        log.sk("SK:KERNEL:SPAWN pid=1 name=init class=System handles=1");
        log.sk("SK:KERNEL:INIT pid=1");
        log.sk("SK:KERNEL:SPAWN pid=2 name=permd class=System handles=1");
        log.sk("SK:KERNEL:SPAWN pid=3 name=shell class=System handles=1");
        log.sk("SK:KERNEL:SPAWN pid=4 name=ticker class=App handles=1");
        log.sk("SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1");
        log.sk("SK:APP:OUT pid=1 name=init | SK:INIT:RUNNING");
        if flaw != Flaw::PolicyLineLate {
            log.sk(&policy_line);
        }
        log.sk("SK:APP:OUT pid=3 name=shell | SK:SHELL:READY");
        for line in &expected[..3] {
            log.notes(line);
        }
        log.audit("asked", None, WELCOME, "permd", None);
        if flaw == Flaw::PolicyLineLate {
            log.sk(&policy_line);
        }
        log.audit("granted", Some(1), WELCOME, if flaw == Flaw::GrantedByPermd { "permd" } else { &policy }, None);
        for line in &expected[3..7] {
            log.notes(line);
        }
        log.notes(if flaw == Flaw::NotesLineWrong {
            "N08 delegate duplicate=OK send=OK read=OK"
        } else {
            &expected[7]
        });
        log.sk("SK:APP:OUT pid=4 name=ticker | tick 1");
        log.audit("asked", None, SECRET, "permd", None);
        match flaw {
            Flaw::DenialWithReason => log.audit("denied", None, SECRET, "permd", Some("no-file")),
            _ => log.audit("denied", None, SECRET, &policy, None),
        }
        log.notes(&expected[8]);
        log.audit("asked", None, ABSENT, "permd", None);
        log.audit("denied", None, ABSENT, "permd", (flaw != Flaw::NoFileWithoutReason).then_some("no-file"));
        log.notes(&expected[9]);
        log.audit("asked", None, LARGE, "permd", None);
        log.audit("granted", Some(2), LARGE, &policy, None);
        log.notes(&expected[10]);
        match flaw {
            Flaw::RevokedOtherGrant => log.audit("revoked", Some(2), LARGE, &policy, None),
            _ => log.audit("revoked", Some(1), WELCOME, &policy, None),
        }
        if flaw == Flaw::RevokedTwice {
            log.audit("revoked", Some(1), WELCOME, &policy, None);
        }
        let revoked = if flaw == Flaw::RevokeLineOtherGrant { 2 } else { 1 };
        let revoker = if flaw == Flaw::ServiceLineFromApp { "pid=4 name=ticker" } else { "pid=2 name=permd" };
        log.sk(&format!("SK:APP:OUT {revoker} | SK:PERMD:REVOKE grant={revoked} first=OK second=OK"));
        log.notes(&expected[11]);
        log.audit("asked", None, WELCOME, "permd", None);
        log.audit("granted", Some(third), WELCOME, &policy, None);
        for line in &expected[12..] {
            log.notes(line);
        }
        if flaw == Flaw::NotesLineExtra {
            log.notes("N15 more");
        }
        if flaw == Flaw::SecretInLog {
            log.sk("SK:KERNEL:NOTE The heron keeps its own counsel.");
        }
        if flaw == Flaw::CrashedEntry {
            log.audit("crashed", None, "-", "kernel", None);
        }
        log.sk(if flaw == Flaw::TickerGap {
            "SK:APP:OUT pid=4 name=ticker | tick 3"
        } else {
            "SK:APP:OUT pid=4 name=ticker | tick 2"
        });
        if flaw == Flaw::ReleasedBeforeExit {
            log.audit("released", Some(1), WELCOME, "kernel", None);
        }
        log.sk("SK:KERNEL:EXIT pid=5 name=notes code=0");
        if flaw != Flaw::ReleasedBeforeExit {
            log.audit("released", Some(1), WELCOME, "kernel", None);
        }
        log.audit("released", Some(2), LARGE, "kernel", None);
        if flaw != Flaw::ReleasedMissing {
            log.audit("released", Some(third), WELCOME, "kernel", None);
        }
        if flaw == Flaw::ReleasedTwice {
            log.audit("released", Some(2), LARGE, "kernel", None);
        }
        log.sk("SK:KERNEL:REAPED pid=5 frames=40");
        let sk = log.lines.iter().filter(|line| line.starts_with("SK:")).cloned().collect();
        (sk, log.lines.join("\r\n") + "\r\n")
    }

    fn verdict(v: &Variant, flaw: Flaw) -> Result<(), String> {
        let (lines, log) = run(v, flaw);
        check_grant_run(&lines, &log, v, &files())
    }

    #[test]
    fn a_run_as_the_specification_describes_it_passes() {
        assert_eq!(verdict(&M3, Flaw::None), Ok(()));
        assert_eq!(verdict(&M3_DUP, Flaw::None), Ok(()));
    }

    #[test]
    fn the_two_runs_are_not_taken_for_each_other() {
        let (lines, log) = run(&M3, Flaw::None);
        assert!(check_grant_run(&lines, &log, &M3_DUP, &files()).is_err());
        let (lines, log) = run(&M3_DUP, Flaw::None);
        assert!(check_grant_run(&lines, &log, &M3, &files()).is_err());
    }

    #[test]
    fn each_flaw_fails_the_run_for_its_own_reason() {
        let flaws = [
            (Flaw::NotesLineWrong, "notes printed `N08 delegate duplicate=OK"),
            (Flaw::NotesLineExtra, "a line too many"),
            (Flaw::GrantIdReused, "grant id 1 was used before"),
            (Flaw::DenialWithReason, "it has actor=permd reason=no-file"),
            (Flaw::NoFileWithoutReason, "it has actor=permd reason=-"),
            (Flaw::GrantedByPermd, "it has actor=permd"),
            (Flaw::RevokedTwice, "it is kind=revoked"),
            (Flaw::RevokedOtherGrant, "it is kind=revoked object=\"read /docs/large.bin\""),
            (Flaw::ReleasedMissing, "no `released` audit entry for grant 3"),
            (Flaw::ReleasedTwice, "should not have: seq=15 kind=released"),
            (Flaw::ReleasedBeforeExit, "on the wrong side of the EXIT line"),
            (Flaw::PolicyLineLate, "before the SK:PERMD:POLICY line"),
            (Flaw::ServiceLineFromApp, "a service line from pid 4 (ticker)"),
            (Flaw::RevokeLineOtherGrant, "permd printed"),
            (Flaw::SecretInLog, "secret.txt is in the log"),
            (Flaw::TickerGap, "expected `tick 2`"),
            (Flaw::CrashedEntry, "should not have: seq=12 kind=crashed"),
        ];
        for (flaw, why) in flaws {
            for v in [&M3, &M3_DUP] {
                let error = verdict(v, flaw).expect_err(why);
                assert!(error.contains(why), "expected `{why}`, got `{error}`");
            }
        }
    }

    /// One way a run of `m3-brokerkill` can be wrong.
    #[derive(Clone, Copy, PartialEq)]
    enum Broken {
        None,
        NotKilled,
        KilledTwice,
        NotStartedAgain,
        EndedMissing,
        EndedByKernel,
        EndedLate,
        RevokedByPolicy,
        NotRevoked,
        GrantIdReused,
        OldHandleReads,
        SecondPolicyFromFirst,
        SecondPolicyLate,
        RevokeLine,
    }

    /// A run of `m3-brokerkill` as the serial log holds it, with one flaw or
    /// none.
    fn restart_run(flaw: Broken) -> (Vec<String>, String) {
        let v = &M3_BROKERKILL;
        let policy = "policy:m3-brokerkill";
        let policy_text = "SK:PERMD:POLICY name=m3-brokerkill";
        let expected = notes_lines(v, &files());
        let mut log = Log { lines: Vec::new(), seq: 0 };
        let ended = |log: &mut Log, actor: &str| {
            log.seq += 1;
            log.lines.push(format!(
                "AUDIT seq={} t={} kind=ended pid=2 name=permd grant=- object=\"-\" actor={actor}",
                log.seq,
                3000 + 10 * log.seq
            ));
        };

        log.sk("SK:KERNEL:SPAWN pid=1 name=init class=System handles=1");
        log.sk("SK:KERNEL:INIT pid=1");
        log.sk("SK:KERNEL:SPAWN pid=2 name=permd class=System handles=1");
        log.sk("SK:KERNEL:SPAWN pid=3 name=shell class=System handles=1");
        log.sk("SK:KERNEL:SPAWN pid=4 name=ticker class=App handles=1");
        log.sk("SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1");
        log.sk("SK:APP:OUT pid=1 name=init | SK:INIT:RUNNING");
        log.sk(&format!("SK:APP:OUT pid=2 name=permd | {policy_text}"));
        log.sk("SK:APP:OUT pid=3 name=shell | SK:SHELL:READY");
        for line in &expected[..3] {
            log.notes(line);
        }
        log.audit("asked", None, WELCOME, "permd", None);
        log.audit("granted", Some(1), WELCOME, policy, None);
        log.notes(&expected[3]);
        log.notes(&expected[4]);
        log.sk("SK:APP:OUT pid=4 name=ticker | tick 1");
        if flaw != Broken::NotKilled {
            log.sk("SK:KERNEL:KILLED pid=2 name=permd");
        }
        if flaw == Broken::KilledTwice {
            log.sk("SK:KERNEL:KILLED pid=3 name=shell");
        }
        match flaw {
            Broken::EndedMissing | Broken::EndedLate => {}
            Broken::EndedByKernel => ended(&mut log, "kernel"),
            _ => ended(&mut log, "init"),
        }
        match flaw {
            Broken::RevokedByPolicy => log.audit("revoked", Some(1), WELCOME, policy, None),
            Broken::NotRevoked => {}
            _ => log.audit("revoked", Some(1), WELCOME, "kernel", Some("broker-exit")),
        }
        if flaw == Broken::EndedLate {
            ended(&mut log, "init");
        }
        log.sk("SK:KERNEL:REAPED pid=2 frames=30");
        if flaw != Broken::NotStartedAgain {
            log.sk("SK:KERNEL:SPAWN pid=6 name=permd class=System handles=1");
        }
        let second = match flaw {
            Broken::SecondPolicyFromFirst => format!("SK:APP:OUT pid=2 name=permd | {policy_text}"),
            _ => format!("SK:APP:OUT pid=6 name=permd | {policy_text}"),
        };
        if flaw != Broken::SecondPolicyLate {
            log.sk(&second);
        }
        log.notes(if flaw == Broken::OldHandleReads { "N20 broker read=OK channel=PEER_CLOSED" } else { &expected[5] });
        log.audit("asked", None, WELCOME, "permd", None);
        if flaw == Broken::SecondPolicyLate {
            log.sk(&second);
        }
        let again = if flaw == Broken::GrantIdReused { 1 } else { 2 };
        log.audit("granted", Some(again), WELCOME, policy, None);
        if flaw == Broken::RevokeLine {
            log.sk("SK:APP:OUT pid=6 name=permd | SK:PERMD:REVOKE grant=2 first=OK second=OK");
        }
        for line in &expected[6..] {
            log.notes(line);
        }
        log.sk("SK:APP:OUT pid=4 name=ticker | tick 2");
        log.sk("SK:KERNEL:EXIT pid=5 name=notes code=0");
        log.audit("released", Some(1), WELCOME, "kernel", None);
        log.audit("released", Some(again), WELCOME, "kernel", None);
        log.sk("SK:KERNEL:REAPED pid=5 frames=40");
        let sk = log.lines.iter().filter(|line| line.starts_with("SK:")).cloned().collect();
        (sk, log.lines.join("\r\n") + "\r\n")
    }

    #[test]
    fn a_run_in_which_the_broker_is_ended_and_started_again_passes() {
        let (lines, log) = restart_run(Broken::None);
        assert_eq!(check_grant_run(&lines, &log, &M3_BROKERKILL, &files()), Ok(()));
        // It is no run of `m3`, and a run of `m3` is no run of it.
        assert!(check_grant_run(&lines, &log, &M3, &files()).is_err());
        let (lines, log) = run(&M3, Flaw::None);
        assert!(check_grant_run(&lines, &log, &M3_BROKERKILL, &files()).is_err());
    }

    #[test]
    fn each_flaw_of_the_restart_fails_the_run_for_its_own_reason() {
        let flaws = [
            (Broken::NotKilled, "the KILLED lines are []"),
            (Broken::KilledTwice, "the KILLED lines are ["),
            (Broken::NotStartedAgain, "no second SPAWN of permd"),
            (Broken::EndedMissing, "no `ended` audit entry for permd"),
            (Broken::EndedByKernel, "should not have: seq=3 kind=ended"),
            (Broken::EndedLate, "is not directly before the revocation"),
            (Broken::RevokedByPolicy, "it has actor=policy:m3-brokerkill reason=-"),
            (Broken::NotRevoked, "it is kind=asked"),
            (Broken::GrantIdReused, "grant id 1 was used before"),
            (Broken::OldHandleReads, "notes printed `N20 broker read=OK"),
            (Broken::SecondPolicyFromFirst, "no second SK:PERMD:POLICY line"),
            (Broken::SecondPolicyLate, "is not between the end of permd and the next request"),
            (Broken::RevokeLine, "permd printed"),
        ];
        for (flaw, why) in flaws {
            let (lines, log) = restart_run(flaw);
            let error = check_grant_run(&lines, &log, &M3_BROKERKILL, &files()).expect_err(why);
            assert!(error.contains(why), "expected `{why}`, got `{error}`");
        }
    }

    #[test]
    fn a_grant_run_with_a_killed_process_fails() {
        let (mut lines, log) = run(&M3, Flaw::None);
        lines.push("SK:KERNEL:KILLED pid=2 name=permd".to_string());
        let error = check_grant_run(&lines, &log, &M3, &files()).unwrap_err();
        assert!(error.contains("a line the run should not have"), "{error}");
    }

    #[test]
    fn the_restart_run_prints_eight_checks() {
        let lines = notes_lines(&M3_BROKERKILL, &files());
        assert_eq!(lines.len(), 9);
        assert_eq!(lines[..5], notes_lines(&M3, &files())[..5]);
        assert_eq!(lines[5], "N20 broker read=REVOKED channel=PEER_CLOSED");
        assert_eq!(lines[8], "NOTES_DONE checks=8");
    }

    #[test]
    fn the_duplicate_run_prints_its_own_two_lines() {
        let plain = notes_lines(&M3, &files());
        let dup = notes_lines(&M3_DUP, &files());
        assert_eq!(plain.len(), 15);
        let differ: Vec<usize> = (0..15).filter(|&at| plain[at] != dup[at]).collect();
        assert_eq!(differ, [7, 11]);
        assert_eq!(dup[7], "N08 duplicate wide=INVALID_ARGS narrow=OK read=OK send=ACCESS_DENIED");
        assert_eq!(dup[11], "N12 revoked stat=REVOKED read=REVOKED dup=REVOKED");
        assert!(plain[4].starts_with("N05 read bytes=27 sha256="));
        assert_eq!(plain[4].len(), "N05 read bytes=27 sha256=".len() + 64);
    }
}
