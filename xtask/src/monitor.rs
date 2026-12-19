//! A run that is driven through QEMU's monitor (docs/12 section 6). A
//! script is a list of steps: a step sends keys, or none, then waits for
//! lines of the serial log, and may end with a screenshot.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::follow::whole;
use crate::qemu::{self, Vm};
use crate::screen;
use crate::tests::clean;

/// How long a key is held, in milliseconds.
const HOLD_MS: u32 = 20;
/// How often the harness looks at the serial log.
const LOOK: Duration = Duration::from_millis(20);

/// A line a step waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// A line of the kernel: it starts with this text.
    Kernel(&'static str),
    /// A line of the program of this name: the text it printed starts with
    /// the second text.
    Program(&'static str, &'static str),
    /// An entry of the audit log: the line starts with `AUDIT seq=` and has
    /// this text in it.
    Audit(&'static str),
    /// The desktop's `SHOWN` line for the program of this PID, with this
    /// number or a higher one (docs/12 section 8.7).
    Shown(u64, u32),
    /// A line that says what a frame shows, and that frame on the screen:
    /// the program of the first name, which has this PID, printed the
    /// second text, then ` seq=<n> `, then a text that starts with the
    /// third; and the desktop's `SHOWN` line for that PID has that number
    /// or a higher one. The program's own number is whatever it was.
    Frame(&'static str, u64, &'static str, &'static str),
}

/// One step of a script.
pub struct Step {
    /// QEMU's names of the keys, sent in one write.
    pub keys: &'static [&'static str],
    /// The lines that must be in the log after the step's mark.
    pub lines: &'static [Line],
    /// The name of a screenshot taken once the lines are there.
    pub shot: Option<&'static str>,
    /// A name the scripted model waits for (docs/13 section 9.8), released
    /// once the lines are there: the screen is then in the state the reply
    /// must not come before.
    pub release: Option<&'static str>,
}

/// The monitor commands that press and release each key, in order.
pub fn sendkeys(keys: &[&str]) -> String {
    keys.iter().map(|key| format!("sendkey {key} {HOLD_MS}\n")).collect()
}

/// A program the kernel started: its PID, its name and whether its class is
/// System.
type Started<'a> = (&'a str, &'a str, bool);

/// The programs of the `SPAWN` lines.
fn started(lines: &[String]) -> Vec<Started<'_>> {
    lines
        .iter()
        .filter_map(|line| {
            let mut words = line.strip_prefix("SK:KERNEL:SPAWN ")?.split(' ');
            let pid = words.next()?.strip_prefix("pid=")?;
            let name = words.next()?.strip_prefix("name=")?;
            let class = words.next()?.strip_prefix("class=")?;
            Some((pid, name, class == "System"))
        })
        .collect()
}

/// The programs whose word for a line needs the class System: an app that
/// carried one of these names would otherwise speak for the desktop.
const TRUSTED: [&str; 2] = ["desktop", "workbench"];

/// What the program `name` printed in `line`: the text of the kernel's
/// `SK:APP:OUT` line for a PID that a `SPAWN` line gave to that name.
pub fn text_of<'a>(line: &'a str, name: &str, started: &[(&str, &str, bool)]) -> Option<&'a str> {
    let (who, text) = line.strip_prefix("SK:APP:OUT pid=")?.split_once(" | ")?;
    let (pid, said) = who.split_once(" name=")?;
    let known = started.iter().any(|&(p, n, system)| p == pid && n == name && (system || !TRUSTED.contains(&name)));
    (said == name && known).then_some(text)
}

/// The number of the desktop's `SHOWN` line `text`, when it is one for the
/// program `pid`.
fn shown(text: &str, pid: u64) -> Option<u32> {
    let (of, seq) = text.strip_prefix("SK:DESKTOP:SHOWN pid=")?.split_once(" seq=")?;
    if of.parse() != Ok(pid) {
        return None;
    }
    seq.parse().ok()
}

/// Whether `lines` have a text of the program `name` that is `kind`, a
/// number and a text that starts with `rest`, and a `SHOWN` line of the
/// desktop for `pid` with that number or a higher one. The two may come in
/// either order: each program writes when its own budget lets it.
fn framed(lines: &[String], started: &[Started<'_>], name: &str, pid: u64, kind: &str, rest: &str) -> bool {
    let number = |text: &str| -> Option<u32> {
        let (seq, said) = text.strip_prefix(kind)?.strip_prefix(" seq=")?.split_once(' ')?;
        said.starts_with(rest).then(|| seq.parse().ok())?
    };
    let on_screen = lines.iter().filter_map(|line| shown(text_of(line, "desktop", started)?, pid)).max();
    let frames = lines.iter().filter_map(|line| number(text_of(line, name, started)?));
    frames.min().is_some_and(|seq| on_screen.is_some_and(|shown| shown >= seq))
}

/// The mark of a step: the end of the log when its keys are written. A step
/// without keys looks from the mark of the step before it, so that a line it
/// waits for may have come while that step's screenshot was taken.
pub fn mark_of(before: usize, keys: &[&str], end: usize) -> usize {
    if keys.is_empty() { before } else { end }
}

/// The lines of `wanted` that are not in `lines` at or after `mark`.
pub fn missing(lines: &[String], mark: usize, wanted: &[Line]) -> Vec<Line> {
    let started = started(lines);
    let after = lines.get(mark..).unwrap_or(&[]);
    wanted
        .iter()
        .copied()
        .filter(|want| {
            if let Line::Frame(name, pid, kind, rest) = *want {
                return !framed(after, &started, name, pid, kind, rest);
            }
            !after.iter().any(|line| match *want {
                Line::Kernel(start) => line.starts_with(start),
                Line::Program(name, start) => text_of(line, name, &started).is_some_and(|text| text.starts_with(start)),
                Line::Audit(part) => line.starts_with("AUDIT seq=") && line.contains(part),
                Line::Shown(pid, seq) => {
                    text_of(line, "desktop", &started).and_then(|text| shown(text, pid)).is_some_and(|n| n >= seq)
                }
                // Looked for in the whole of `after`, below.
                Line::Frame(..) => false,
            })
        })
        .collect()
}

/// Every text the program `name` printed, in order, each with the place of
/// its line in `lines`.
pub fn placed<'a>(lines: &'a [String], name: &str) -> Vec<(usize, &'a str)> {
    let started = started(lines);
    lines.iter().enumerate().filter_map(|(at, line)| Some((at, text_of(line, name, &started)?))).collect()
}

/// Every text the program `name` printed, in order.
pub fn texts_of<'a>(lines: &'a [String], name: &str) -> Vec<&'a str> {
    placed(lines, name).into_iter().map(|(_, text)| text).collect()
}

/// The whole lines of a serial log that a step can wait for: the `SK:` lines
/// and the entries of the audit log, in their order.
pub fn log_lines(raw: &[u8]) -> Vec<String> {
    let text = clean(whole(raw));
    let wanted = |line: &&str| line.starts_with("SK:") || line.starts_with("AUDIT seq=");
    text.split('\n').filter(wanted).map(str::to_string).collect()
}

/// What a run left.
pub struct Run {
    /// QEMU's exit status: 0 after `quit`.
    pub status: i32,
    /// The first wait that did not end, and what it still waited for.
    pub failure: Option<String>,
    /// The screenshots: the name of each and its PPM file.
    pub shots: Vec<(String, PathBuf)>,
}

/// Runs the script. The VM is ended through the monitor when the script is
/// through, or when a wait can no longer end: the VM is gone, at its time
/// limit or by itself.
///
/// `vm` must have a time limit, the serial port in a file and the monitor
/// on. The screenshots are written into `shots`, numbered in their order.
/// `release` is told the name a step releases, when its lines are there.
pub fn run(vm: &Vm, steps: &[Step], shots: &Path, release: &dyn Fn(&str)) -> Result<Run, String> {
    let mut child = qemu::spawn_monitored(vm)?;
    let mut monitor = child.stdin.take().ok_or("QEMU has no standard input")?;
    let serial_log = vm.dir.join("serial.log");
    let lines = || log_lines(&fs::read(&serial_log).unwrap_or_default());
    let say = |monitor: &mut std::process::ChildStdin, text: &str| {
        monitor.write_all(text.as_bytes()).and_then(|_| monitor.flush()).map_err(|e| format!("QEMU monitor: {e}"))
    };

    let mut run = Run { status: -1, failure: None, shots: Vec::new() };
    let mut mark = 0;
    'script: for (index, step) in steps.iter().enumerate() {
        let number = index + 1;
        mark = mark_of(mark, step.keys, lines().len());
        if !step.keys.is_empty() && say(&mut monitor, &sendkeys(step.keys)).is_err() {
            run.failure = Some(format!("step {number}: the VM was gone before its keys were sent"));
            break;
        }
        loop {
            let still = missing(&lines(), mark, step.lines);
            if still.is_empty() {
                break;
            }
            if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                run.failure = Some(format!("step {number}: the run ended while these were missing: {still:?}"));
                break 'script;
            }
            std::thread::sleep(LOOK);
        }
        if let Some(name) = step.release {
            release(name);
        }
        if let Some(name) = step.shot {
            let ppm = shots.join(format!("{:02}-{name}.ppm", run.shots.len() + 1));
            let _ = fs::remove_file(&ppm);
            let path = ppm.to_str().ok_or("path is not UTF-8")?;
            let asked = say(&mut monitor, &format!("screendump {path}\n")).is_ok();
            // The monitor writes the file while the guest runs on: it is
            // there when it reads as a whole picture.
            while asked && !fs::read(&ppm).is_ok_and(|file| screen::parse_ppm(&file).is_ok()) {
                if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                    break;
                }
                std::thread::sleep(LOOK);
            }
            if !fs::read(&ppm).is_ok_and(|file| screen::parse_ppm(&file).is_ok()) {
                run.failure = Some(format!("step {number}: no screenshot `{name}`"));
                break;
            }
            run.shots.push((name.to_string(), ppm));
        }
    }
    let _ = say(&mut monitor, "quit\n");
    drop(monitor);
    run.status = child.wait().map_err(|e| e.to_string())?.code().unwrap_or(-1);
    Ok(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    const BOOT: [&str; 4] = [
        "SK:KERNEL:SPAWN pid=1 name=init class=System handles=1",
        "SK:KERNEL:SPAWN pid=3 name=desktop class=System handles=1",
        "SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1",
        "SK:APP:OUT pid=3 name=desktop | SK:DESKTOP:READY mode=1280x800 theme=normal debug=0",
    ];

    #[test]
    fn keys_are_one_command_each_in_their_order() {
        assert_eq!(sendkeys(&[]), "");
        assert_eq!(
            sendkeys(&["down", "ret", "ctrl-shift-x"]),
            "sendkey down 20\nsendkey ret 20\nsendkey ctrl-shift-x 20\n"
        );
    }

    #[test]
    fn a_step_without_keys_looks_from_the_mark_of_the_step_before() {
        assert_eq!(mark_of(3, &["ret"], 9), 9);
        assert_eq!(mark_of(3, &[], 9), 3);
        // The first step of a script looks at the whole log.
        assert_eq!(mark_of(0, &[], 9), 0);
    }

    #[test]
    fn a_line_is_looked_for_from_the_mark_onwards() {
        let lines = log(&BOOT);
        let ready = [Line::Program("desktop", "SK:DESKTOP:READY mode=1280x800")];
        assert_eq!(missing(&lines, 0, &ready), []);
        assert_eq!(missing(&lines, 3, &ready), []);
        assert_eq!(missing(&lines, 4, &ready), ready);
        // A mark behind the end of the log: nothing is there yet.
        assert_eq!(missing(&lines, 9, &ready), ready);
        let spawn = [Line::Kernel("SK:KERNEL:SPAWN pid=5 name=notes"), Line::Kernel("SK:KERNEL:CRASH")];
        assert_eq!(missing(&lines, 0, &spawn), [Line::Kernel("SK:KERNEL:CRASH")]);
        assert_eq!(missing(&lines, 0, &[]), []);
    }

    #[test]
    fn a_line_matches_from_its_first_column() {
        let lines = log(&BOOT);
        assert_eq!(missing(&lines, 0, &[Line::Kernel("KERNEL:SPAWN")]).len(), 1);
        assert_eq!(missing(&lines, 0, &[Line::Program("desktop", "DESKTOP:READY")]).len(), 1);
        assert_eq!(
            missing(&lines, 0, &[Line::Program("desktop", "SK:DESKTOP:READY mode=1280x800 theme=contrast")]).len(),
            1
        );
    }

    #[test]
    fn what_an_app_prints_is_not_a_line_of_the_desktop_or_of_the_kernel() {
        let mut lines = log(&BOOT[..3]);
        // Notes prints the desktop's line, and a kernel line.
        lines.push("SK:APP:OUT pid=5 name=notes | SK:DESKTOP:READY mode=1280x800 theme=normal debug=0".into());
        lines.push("SK:APP:OUT pid=5 name=notes | SK:KERNEL:CRASH pid=3".into());
        let ready = [Line::Program("desktop", "SK:DESKTOP:READY")];
        assert_eq!(missing(&lines, 0, &ready), ready);
        assert_eq!(missing(&lines, 0, &[Line::Kernel("SK:KERNEL:CRASH")]).len(), 1);
        assert_eq!(missing(&lines, 0, &[Line::Program("notes", "SK:DESKTOP:READY")]), []);
        assert_eq!(texts_of(&lines, "desktop"), [""; 0]);
        assert_eq!(texts_of(&lines, "notes").len(), 2);
    }

    #[test]
    fn a_program_is_known_by_the_pid_of_its_spawn_line() {
        // A line with the desktop's name and a PID no `SPAWN` line gave it.
        let mut lines = log(&BOOT[..3]);
        lines.push("SK:APP:OUT pid=5 name=desktop | SK:DESKTOP:READY mode=1280x800".into());
        lines.push("SK:APP:OUT pid=9 name=desktop | SK:DESKTOP:READY mode=1280x800".into());
        let ready = [Line::Program("desktop", "SK:DESKTOP:READY")];
        assert_eq!(missing(&lines, 0, &ready), ready);
        // A program of class App that carries the desktop's name.
        let lines = log(&[
            "SK:KERNEL:SPAWN pid=4 name=desktop class=App handles=1",
            "SK:APP:OUT pid=4 name=desktop | SK:DESKTOP:READY mode=1280x800",
        ]);
        assert_eq!(missing(&lines, 0, &ready), ready);
        // For any other name the class does not matter.
        let lines =
            log(&["SK:KERNEL:SPAWN pid=4 name=shell class=System handles=1", "SK:APP:OUT pid=4 name=shell | hello"]);
        assert_eq!(missing(&lines, 0, &[Line::Program("shell", "hello")]), []);
    }

    #[test]
    fn the_lines_of_a_run_are_the_sk_lines_and_the_audit_entries() {
        let raw =
            b"\x1b[2JBdsDxe: loading\r\nSK:A one\r\nAUDIT seq=1 t=2 kind=asked\r\nnoise\r\nSK:B two\r\nAUDIT seq=2 t";
        assert_eq!(log_lines(raw), ["SK:A one", "AUDIT seq=1 t=2 kind=asked", "SK:B two"]);
        // Text that only has the word is no entry, and an escape sequence
        // before a line is not part of it.
        assert_eq!(log_lines(b"AUDITOR\n\x1b[0mSK:C\n AUDIT seq=3\n"), ["SK:C"]);
        assert_eq!(log_lines(b""), [""; 0]);
    }

    #[test]
    fn an_audit_entry_is_a_line_of_the_log_that_has_the_text() {
        let mut lines = log(&BOOT);
        let entry = "AUDIT seq=41 t=131204 kind=asked pid=5 name=notes grant=0 object=\"read /docs/welcome.txt\"";
        lines.push(format!("{entry} actor=permd"));
        // What a program prints is no entry of the log.
        lines.push("SK:APP:OUT pid=5 name=notes | AUDIT seq=42 t=5 kind=granted pid=5 name=notes grant=12".into());
        let asked = [Line::Audit("kind=asked pid=5 name=notes ")];
        assert_eq!(missing(&lines, 0, &asked), []);
        assert_eq!(missing(&lines, 4, &asked), []);
        assert_eq!(missing(&lines, 5, &asked), asked);
        let granted = [Line::Audit("kind=granted pid=5 name=notes")];
        assert_eq!(missing(&lines, 0, &granted), granted);
        assert_eq!(missing(&lines, 0, &[Line::Audit("seq=41")]), []);
    }

    #[test]
    fn a_shown_line_counts_from_its_number_upwards() {
        let mut lines = log(&BOOT);
        lines.push("SK:APP:OUT pid=3 name=desktop | SK:DESKTOP:SHOWN pid=5 seq=3".into());
        // What an app prints is not the desktop's word.
        lines.push("SK:APP:OUT pid=5 name=notes | SK:DESKTOP:SHOWN pid=5 seq=9".into());
        for seq in [0, 1, 3] {
            assert_eq!(missing(&lines, 0, &[Line::Shown(5, seq)]), []);
        }
        assert_eq!(missing(&lines, 0, &[Line::Shown(5, 4)]), [Line::Shown(5, 4)]);
        assert_eq!(missing(&lines, 0, &[Line::Shown(6, 1)]), [Line::Shown(6, 1)]);
        assert_eq!(missing(&lines, 0, &[Line::Shown(50, 1)]), [Line::Shown(50, 1)]);
        assert_eq!(missing(&lines, 5, &[Line::Shown(5, 1)]), [Line::Shown(5, 1)]);
    }

    #[test]
    fn a_frame_is_its_line_and_the_shown_line_of_its_number() {
        let mut lines = log(&BOOT);
        lines.push("SK:KERNEL:SPAWN pid=4 name=workbench class=System handles=4".into());
        let said = "SK:APP:OUT pid=4 name=workbench | SK:WORKBENCH:VIEW seq=7 pid=5 name=notes state=Running";
        lines.push(said.into());
        let view = Line::Frame("workbench", 4, "SK:WORKBENCH:VIEW", "pid=5 name=notes ");
        // The line is there, and its frame is not on the screen yet.
        assert_eq!(missing(&lines, 0, &[view]), [view]);
        lines.push("SK:APP:OUT pid=3 name=desktop | SK:DESKTOP:SHOWN pid=4 seq=6".into());
        lines.push("SK:APP:OUT pid=3 name=desktop | SK:DESKTOP:SHOWN pid=5 seq=9".into());
        // What the Workbench prints is not the desktop's word.
        lines.push("SK:APP:OUT pid=4 name=workbench | SK:DESKTOP:SHOWN pid=4 seq=9".into());
        assert_eq!(missing(&lines, 0, &[view]), [view]);
        // The frame's own number is enough.
        lines.push("SK:APP:OUT pid=3 name=desktop | SK:DESKTOP:SHOWN pid=4 seq=7".into());
        assert_eq!(missing(&lines, 0, &[view]), []);
        // The line of the frame is looked for from the mark onwards.
        assert_eq!(missing(&lines, 5, &[view]), []);
        assert_eq!(missing(&lines, 6, &[view]), [view]);
        // Another text, another kind, another program, another PID.
        for other in [
            Line::Frame("workbench", 4, "SK:WORKBENCH:VIEW", "pid=6 "),
            Line::Frame("workbench", 4, "SK:WORKBENCH:VIE", "pid=5 "),
            Line::Frame("workbench", 4, "SK:WORKBENCH:VIEW seq=7", "pid=5 "),
            Line::Frame("notes", 4, "SK:WORKBENCH:VIEW", "pid=5 "),
            Line::Frame("workbench", 6, "SK:WORKBENCH:VIEW", "pid=5 "),
        ] {
            assert_eq!(missing(&lines, 0, &[other]), [other]);
        }
        // The newest line of the kind counts when the screen has not got that far.
        lines.push("SK:APP:OUT pid=4 name=workbench | SK:WORKBENCH:VIEW seq=12 pid=5 name=notes state=Asks".into());
        let asks = Line::Frame("workbench", 4, "SK:WORKBENCH:VIEW", "pid=5 name=notes state=Asks");
        assert_eq!(missing(&lines, 0, &[view, asks]), [asks]);
    }

    #[test]
    fn the_texts_of_a_program_come_in_their_order() {
        let mut lines = log(&BOOT);
        lines.push("SK:APP:OUT pid=5 name=notes | NOTES window w=1280 h=728".into());
        lines.push("SK:APP:OUT pid=3 name=desktop | SK:DESKTOP:LAUNCHER rows=4 sel=1".into());
        assert_eq!(
            texts_of(&lines, "desktop"),
            ["SK:DESKTOP:READY mode=1280x800 theme=normal debug=0", "SK:DESKTOP:LAUNCHER rows=4 sel=1"]
        );
        assert_eq!(placed(&lines, "notes"), [(4, "NOTES window w=1280 h=728")]);
        assert_eq!(placed(&lines, "desktop").iter().map(|&(at, _)| at).collect::<Vec<_>>(), [3, 5]);
    }
}
