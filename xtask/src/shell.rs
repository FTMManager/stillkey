//! `m3-shell` (docs/11 section 10): the harness is the operator. It types
//! on the serial console what a person would, and the run is checked from
//! what `shell`, `notes` and the kernel's audit log then say.

use crate::build::Artifacts;
use crate::m2::{self, Boot, app_lines, ticks, ticks_after};
use crate::m3::{AuditLine, audit_lines, audit_sequence, one_handle_each, service_lines, want};
use crate::script::{Step, step};
use crate::tests::TestOpts;

/// The file `notes` asks for, as an audit entry names it.
const WELCOME: &str = "read /docs/welcome.txt";
const SHELL_PID: u64 = 3;
const NOTES_PID: u64 = 5;

/// What the operator types, and after which line.
pub const SCRIPT: [Step; 7] = [
    step(
        "SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=1 pid=5 name=notes path=\"/docs/welcome.txt\" action=read",
        "grants",
    ),
    step("SK:APP:OUT pid=3 name=shell | SK:SHELL:GRANTS count=0", "grant 1"),
    step("SK:APP:OUT pid=5 name=notes | NOTES line=\"Welcome to Stillkey.\"", "grants"),
    Step { after: "SK:APP:OUT pid=3 name=shell | SK:SHELL:GRANT id=", text: "revoke {}", key: Some("id") },
    step("SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=2 ", "deny"),
    step("SK:APP:OUT pid=5 name=notes | NOTES denied", "audit"),
    // Typed while `shell` still prints the entries: the kernel keeps it.
    step("SK:APP:OUT pid=3 name=shell | SK:SHELL:CMD text=\"audit\"", "ps"),
];

/// The processes of a boot without `test=`, in the order of their PIDs.
const PROCESSES: [(&str, &str); 5] =
    [("init", "System"), ("permd", "System"), ("shell", "System"), ("ticker", "App"), ("notes", "App")];

/// The last line `ps` prints in this run.
const LAST_PS: &str = "SK:APP:OUT pid=3 name=shell | SK:SHELL:PS pid=5 ";

/// Everything section 10 asks of the run, from its `SK:` lines and its
/// whole log.
pub fn check_shell_run(lines: &[String], log: &str) -> Result<(), String> {
    let apps = app_lines(lines);
    one_handle_each(lines)?;
    if let Some(line) = lines.iter().find(|line| line.contains("SK:PERMD:POLICY")) {
        return Err(format!("a boot without `test=` has no policy: {line}"));
    }

    // The audit log: six entries, all about `notes`, and every decision is
    // the operator's.
    let entries = audit_lines(log)?;
    let wanted = [
        want("asked", WELCOME, "permd", None, None),
        want("granted", WELCOME, "shell", None, Some(0)),
        want("revoked", WELCOME, "shell", None, Some(0)),
        // `notes` closes the grant it can no longer read.
        want("released", WELCOME, "kernel", None, Some(0)),
        want("asked", WELCOME, "permd", None, None),
        want("denied", WELCOME, "shell", None, None),
    ];
    let grant = audit_sequence(&entries, &wanted, NOTES_PID, "notes")?[0];
    if let Some(extra) = entries.get(wanted.len()) {
        return Err(format!("an audit entry that the run should not have: seq={} kind={}", extra.seq, extra.kind));
    }

    // What `notes` printed: these lines, and no other.
    let printed: Vec<&str> = apps.iter().filter(|app| app.name == "notes").map(|app| app.text).collect();
    let expected = ["NOTES line=\"Welcome to Stillkey.\"", "NOTES read=REVOKED", "NOTES denied"];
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

    // What `shell` printed, apart from the answers of `audit` and `ps`.
    let services = service_lines(lines, &apps)?;
    let said: Vec<&str> = services.iter().filter(|(pid, _)| *pid == SHELL_PID).map(|(_, text)| *text).collect();
    let table = |text: &&str| text.starts_with("SK:SHELL:AUDIT ") || text.starts_with("SK:SHELL:PS ");
    let talk: Vec<&str> = said.iter().copied().filter(|text| !table(text)).collect();
    let ask =
        |id: u64| format!("SK:SHELL:ASK id={id} pid={NOTES_PID} name=notes path=\"/docs/welcome.txt\" action=read");
    let expected = [
        "SK:SHELL:READY".to_string(),
        ask(1),
        "SK:SHELL:CMD text=\"grants\"".to_string(),
        "SK:SHELL:GRANTS count=0".to_string(),
        "SK:SHELL:CMD text=\"grant 1\"".to_string(),
        "SK:SHELL:CMD text=\"grants\"".to_string(),
        "SK:SHELL:GRANTS count=1".to_string(),
        format!("SK:SHELL:GRANT id={grant} pid={NOTES_PID} path=\"/docs/welcome.txt\""),
        format!("SK:SHELL:CMD text=\"revoke {grant}\""),
        ask(2),
        "SK:SHELL:CMD text=\"deny\"".to_string(),
        "SK:SHELL:CMD text=\"audit\"".to_string(),
        "SK:SHELL:CMD text=\"ps\"".to_string(),
    ];
    for (place, want) in expected.iter().enumerate() {
        match talk.get(place) {
            Some(got) if got == want => {}
            Some(got) => return Err(format!("shell printed `{got}`, expected `{want}`")),
            None => return Err(format!("shell did not print `{want}`")),
        }
    }
    if let Some(extra) = talk.get(expected.len()) {
        return Err(format!("shell printed a line too many: `{extra}`"));
    }

    // Each decision follows the command that made it, and `notes` sees it
    // after the kernel has recorded it.
    let log_lines: Vec<&str> = log.lines().collect();
    let place = |what: &str| {
        log_lines.iter().position(|line| line.ends_with(what)).ok_or_else(|| format!("no line `{what}` in the log"))
    };
    let entry_at = |seq: u64| {
        log_lines
            .iter()
            .position(|line| AuditLine::parse(line).is_some_and(|entry| entry.seq == seq))
            .ok_or_else(|| format!("no audit line seq={seq} in the log"))
    };
    let revoke = format!("SK:SHELL:CMD text=\"revoke {grant}\"");
    let steps = [
        ("SK:SHELL:CMD text=\"grant 1\"", 1, "NOTES line=\"Welcome to Stillkey.\""),
        (revoke.as_str(), 2, "NOTES read=REVOKED"),
        ("SK:SHELL:CMD text=\"deny\"", 5, "NOTES denied"),
    ];
    for (command, entry, seen) in steps {
        let (typed, recorded, shown) = (place(command)?, entry_at(entries[entry].seq)?, place(seen)?);
        if typed > recorded {
            return Err(format!("the `{}` entry stands before `{command}`", entries[entry].kind));
        }
        if recorded > shown {
            return Err(format!("`{seen}` stands before the `{}` entry", entries[entry].kind));
        }
    }

    // `audit`: every entry of the log, as the kernel wrote it, once each.
    let shown: Vec<&str> = said.iter().filter_map(|text| text.strip_prefix("SK:SHELL:AUDIT ")).collect();
    if shown.len() != entries.len() {
        return Err(format!("`audit` printed {} entries, the log has {}", shown.len(), entries.len()));
    }
    for text in &shown {
        let entry = text
            .rsplit_once(" count=")
            .and_then(|(fields, count)| (count == "1").then(|| AuditLine::parse(&format!("AUDIT {fields}"))).flatten());
        let known = entry.as_ref().is_some_and(|entry| entries.contains(entry));
        if !known {
            return Err(format!("`SK:SHELL:AUDIT {text}` is not an entry of the log with count=1"));
        }
    }
    let mut numbers: Vec<&str> = shown.iter().filter_map(|text| text.split(' ').next()).collect();
    numbers.sort_unstable();
    numbers.dedup();
    if numbers.len() != shown.len() {
        return Err("`audit` printed an entry twice".to_string());
    }

    // `ps`: the five processes, and who holds a directory.
    let rows: Vec<&str> = said.iter().filter_map(|text| text.strip_prefix("SK:SHELL:PS ")).collect();
    if rows.len() != PROCESSES.len() {
        return Err(format!("`ps` printed {} lines, expected {}", rows.len(), PROCESSES.len()));
    }
    for (place, (row, (name, class))) in rows.iter().zip(PROCESSES).enumerate() {
        let dir = if matches!(name, "init" | "permd") { 1 } else { 0 };
        let words: Vec<&str> = row.split(' ').collect();
        let keys = ["pid", "name", "class", "state", "handles", "dir", "chan", "grant", "kernel_kib"];
        let value = |at: usize| words.get(at).and_then(|word| word.strip_prefix(keys[at])?.strip_prefix('='));
        let number = |at: usize| value(at).and_then(|text| text.parse::<u64>().ok());
        let formed = words.len() == keys.len()
            && value(3).is_some_and(|state| !state.is_empty())
            && [4, 6, 7, 8].into_iter().all(|at| number(at).is_some());
        let right = number(0) == Some(place as u64 + 1) && value(1) == Some(name) && value(2) == Some(class);
        if !formed || !right {
            return Err(format!("line {} of `ps` is not that of {name}: `{row}`", place + 1));
        }
        if number(5) != Some(dir) {
            return Err(format!("`ps` must show dir={dir} for {name}: `{row}`"));
        }
    }

    // The ticker ran through all of it, without a gap.
    if ticks(&apps)?.is_empty() {
        return Err("the ticker printed nothing".to_string());
    }
    Ok(())
}

/// `m3-shell`: a boot without `test=`, in which nothing is decided until
/// the operator decides it.
pub fn shell_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    // `ps` has printed its last line, and the ticker has gone on.
    let enough = |lines: &[String]| {
        lines
            .iter()
            .position(|line| line.starts_with(LAST_PS))
            .is_some_and(|at| ticks_after(&app_lines(lines), at).is_ok_and(|more| more >= 2))
    };
    let check = |_: &[String], strays: &[String]| match strays.first() {
        Some(stray) => Err(format!("a line that is neither the kernel's nor an audit line: {stray}")),
        None => Ok(()),
    };
    let boot = Boot { name: "m3-shell", cmdline: "qemu_exit=on test=m3-shell", script: &SCRIPT, link: false };
    m2::scenario_of(o, art, round, &boot, &enough, &check, &check_shell_run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::Runner;

    /// One way a run can be wrong.
    #[derive(Clone, Copy, PartialEq)]
    enum Flaw {
        None,
        PolicyLine,
        GrantedByPolicy,
        GrantedBeforeTheCommand,
        GrantsNotEmptyAtFirst,
        GrantLineOtherId,
        GrantLineTwice,
        RevokedByKernel,
        ReadGoesOn,
        DeniedByPermd,
        DeniedMissing,
        NotesLineExtra,
        ShellLineFromTheTicker,
        ShellLineExtra,
        AuditLineMissing,
        AuditLineDiffers,
        AuditCountWrong,
        PsShellHoldsADir,
        PsBrokerHoldsNoDir,
        PsLineMissing,
        PsLineOfAStranger,
        PsFieldNotANumber,
        PsWrongClass,
        PsWordTooMany,
        NotesTwelveHandles,
        TickerGap,
    }

    struct Log {
        lines: Vec<String>,
        seq: u64,
    }

    impl Log {
        fn sk(&mut self, line: &str) {
            self.lines.push(line.to_string());
        }

        fn shell(&mut self, text: &str) {
            self.lines.push(format!("SK:APP:OUT pid=3 name=shell | {text}"));
        }

        fn notes(&mut self, text: &str) {
            self.lines.push(format!("SK:APP:OUT pid=5 name=notes | {text}"));
        }

        /// An entry about `notes`; returns it as `audit` prints it.
        fn audit(&mut self, kind: &str, grant: Option<u64>, actor: &str) -> String {
            self.seq += 1;
            let grant = grant.map_or("-".to_string(), |id| id.to_string());
            let fields = format!(
                "seq={} t={} kind={kind} pid=5 name=notes grant={grant} object=\"{WELCOME}\" actor={actor}",
                self.seq,
                3000 + 400 * self.seq
            );
            self.lines.push(format!("AUDIT {fields}"));
            fields
        }
    }

    /// The run as the serial log holds it, with one flaw or none.
    fn run(flaw: Flaw) -> (Vec<String>, String) {
        let mut log = Log { lines: Vec::new(), seq: 0 };
        let ask = |id: u64| format!("SK:SHELL:ASK id={id} pid=5 name=notes path=\"/docs/welcome.txt\" action=read");
        let mut printed = Vec::new();

        log.sk("SK:KERNEL:SPAWN pid=1 name=init class=System handles=1");
        log.sk("SK:KERNEL:INIT pid=1");
        log.sk("SK:KERNEL:SPAWN pid=2 name=permd class=System handles=1");
        log.sk("SK:KERNEL:SPAWN pid=3 name=shell class=System handles=1");
        log.sk("SK:KERNEL:SPAWN pid=4 name=ticker class=App handles=1");
        log.sk(if flaw == Flaw::NotesTwelveHandles {
            "SK:KERNEL:SPAWN pid=5 name=notes class=App handles=12"
        } else {
            "SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1"
        });
        if flaw == Flaw::PolicyLine {
            log.sk("SK:APP:OUT pid=2 name=permd | SK:PERMD:POLICY name=m3");
        }
        log.shell("SK:SHELL:READY");
        printed.push(log.audit("asked", None, "permd"));
        log.shell(&ask(1));
        log.shell("SK:SHELL:CMD text=\"grants\"");
        log.shell(if flaw == Flaw::GrantsNotEmptyAtFirst {
            "SK:SHELL:GRANTS count=1"
        } else {
            "SK:SHELL:GRANTS count=0"
        });
        if flaw == Flaw::GrantedBeforeTheCommand {
            printed.push(log.audit("granted", Some(7), "shell"));
        }
        log.shell("SK:SHELL:CMD text=\"grant 1\"");
        if flaw != Flaw::GrantedBeforeTheCommand {
            printed.push(log.audit(
                "granted",
                Some(7),
                if flaw == Flaw::GrantedByPolicy { "policy:m3" } else { "shell" },
            ));
        }
        log.notes("NOTES line=\"Welcome to Stillkey.\"");
        log.sk("SK:APP:OUT pid=4 name=ticker | tick 1");
        log.shell("SK:SHELL:CMD text=\"grants\"");
        log.shell("SK:SHELL:GRANTS count=1");
        let listed = if flaw == Flaw::GrantLineOtherId { 8 } else { 7 };
        log.shell(&format!("SK:SHELL:GRANT id={listed} pid=5 path=\"/docs/welcome.txt\""));
        if flaw == Flaw::GrantLineTwice {
            log.shell("SK:SHELL:GRANT id=7 pid=5 path=\"/docs/welcome.txt\"");
        }
        log.shell(&format!("SK:SHELL:CMD text=\"revoke {listed}\""));
        match flaw {
            Flaw::RevokedByKernel => {
                printed.push(log.audit("revoked", Some(7), "kernel reason=control-closed"));
            }
            _ => printed.push(log.audit("revoked", Some(7), "shell")),
        }
        log.notes(if flaw == Flaw::ReadGoesOn { "NOTES read=OK" } else { "NOTES read=REVOKED" });
        printed.push(log.audit("released", Some(7), "kernel"));
        printed.push(log.audit("asked", None, "permd"));
        log.shell(&ask(2));
        log.shell("SK:SHELL:CMD text=\"deny\"");
        match flaw {
            Flaw::DeniedMissing => {}
            Flaw::DeniedByPermd => printed.push(log.audit("denied", None, "permd reason=busy")),
            _ => printed.push(log.audit("denied", None, "shell")),
        }
        log.notes("NOTES denied");
        if flaw == Flaw::NotesLineExtra {
            log.notes("NOTES line=\"Welcome to Stillkey.\"");
        }
        if flaw == Flaw::ShellLineFromTheTicker {
            log.sk("SK:APP:OUT pid=4 name=ticker | SK:SHELL:GRANTS count=0");
        }
        log.shell("SK:SHELL:CMD text=\"audit\"");
        for (place, fields) in printed.iter().enumerate() {
            match flaw {
                Flaw::AuditLineMissing if place == 2 => {}
                Flaw::AuditLineDiffers if place == 2 => {
                    log.shell(&format!("SK:SHELL:AUDIT {} count=1", fields.replace("actor=shell", "actor=permd")));
                }
                Flaw::AuditCountWrong if place == 2 => log.shell(&format!("SK:SHELL:AUDIT {fields} count=2")),
                _ => log.shell(&format!("SK:SHELL:AUDIT {fields} count=1")),
            }
        }
        log.shell("SK:SHELL:CMD text=\"ps\"");
        for (place, (name, class)) in PROCESSES.iter().enumerate() {
            let pid = place + 1;
            let dir = match (flaw, *name) {
                (Flaw::PsShellHoldsADir, "shell") => 1,
                (Flaw::PsBrokerHoldsNoDir, "permd") => 0,
                (_, "init" | "permd") => 1,
                _ => 0,
            };
            if flaw == Flaw::PsLineMissing && *name == "ticker" {
                continue;
            }
            // Three rows that are wrong in one thing each: a field that is no
            // number, a class that is not the program's, a word too many.
            let chan = if flaw == Flaw::PsFieldNotANumber && *name == "ticker" { "x" } else { "3" };
            let class = if flaw == Flaw::PsWrongClass && *name == "notes" { "System" } else { *class };
            let more = if flaw == Flaw::PsWordTooMany && *name == "shell" { " more=1" } else { "" };
            log.shell(&format!(
                "SK:SHELL:PS pid={pid} name={name} class={class} state=waiting handles={} dir={dir} chan={chan} \
                 grant=0 kernel_kib=52{more}",
                4 + dir
            ));
        }
        if flaw == Flaw::PsLineOfAStranger {
            log.shell(
                "SK:SHELL:PS pid=6 name=hello class=App state=ready handles=1 dir=0 chan=1 grant=0 kernel_kib=40",
            );
        }
        if flaw == Flaw::ShellLineExtra {
            log.shell("SK:SHELL:ERROR text=\"unknown command\"");
        }
        log.sk(if flaw == Flaw::TickerGap {
            "SK:APP:OUT pid=4 name=ticker | tick 3"
        } else {
            "SK:APP:OUT pid=4 name=ticker | tick 2"
        });
        let sk = log.lines.iter().filter(|line| line.starts_with("SK:")).cloned().collect();
        (sk, log.lines.join("\r\n") + "\r\n")
    }

    fn verdict(flaw: Flaw) -> Result<(), String> {
        let (lines, log) = run(flaw);
        check_shell_run(&lines, &log)
    }

    #[test]
    fn a_run_as_the_specification_describes_it_passes() {
        assert_eq!(verdict(Flaw::None), Ok(()));
    }

    #[test]
    fn each_flaw_fails_the_run_for_its_own_reason() {
        let cases = [
            (Flaw::PolicyLine, "SK:PERMD:POLICY"),
            (Flaw::GrantedByPolicy, "actor=policy:m3"),
            (Flaw::GrantedBeforeTheCommand, "before"),
            (Flaw::GrantsNotEmptyAtFirst, "SK:SHELL:GRANTS count=1"),
            (Flaw::GrantLineOtherId, "SK:SHELL:GRANT id=8"),
            (Flaw::GrantLineTwice, "SK:SHELL:GRANT id=7"),
            (Flaw::RevokedByKernel, "actor=kernel"),
            (Flaw::ReadGoesOn, "NOTES read=OK"),
            (Flaw::DeniedByPermd, "actor=permd"),
            (Flaw::DeniedMissing, "audit entry 6 is missing"),
            (Flaw::NotesLineExtra, "a line too many"),
            (Flaw::ShellLineFromTheTicker, "a service line from pid 4"),
            (Flaw::ShellLineExtra, "SK:SHELL:ERROR"),
            (Flaw::AuditLineMissing, "`audit` printed 5"),
            (Flaw::AuditLineDiffers, "is not an entry of the log"),
            (Flaw::AuditCountWrong, "count=2"),
            (Flaw::PsShellHoldsADir, "shell"),
            (Flaw::PsBrokerHoldsNoDir, "permd"),
            (Flaw::PsLineMissing, "`ps` printed 4"),
            (Flaw::PsLineOfAStranger, "`ps` printed 6"),
            (Flaw::PsFieldNotANumber, "line 4 of `ps` is not that of ticker"),
            (Flaw::PsWrongClass, "line 5 of `ps` is not that of notes"),
            (Flaw::PsWordTooMany, "line 3 of `ps` is not that of shell"),
            (Flaw::NotesTwelveHandles, "other than its one handle: SK:KERNEL:SPAWN pid=5 name=notes"),
            (Flaw::TickerGap, "tick"),
        ];
        for (flaw, part) in cases {
            let failed = verdict(flaw).expect_err(part);
            assert!(failed.contains(part), "`{failed}` does not name `{part}`");
        }
    }

    #[test]
    fn the_script_types_its_seven_lines_into_such_a_run() {
        let (lines, _) = run(Flaw::None);
        let mut runner = Runner::new(&SCRIPT);
        let typed = runner.advance(&lines).unwrap();
        assert_eq!(typed, ["grants", "grant 1", "grants", "revoke 7", "deny", "audit", "ps"]);
        assert_eq!(runner.waits_for(), None);
    }

    #[test]
    fn the_run_is_over_at_the_last_line_of_ps() {
        let (lines, _) = run(Flaw::None);
        assert!(lines.iter().any(|line| line.starts_with(LAST_PS)));
    }
}
