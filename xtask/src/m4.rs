//! The tests of the desktop (docs/12 section 10): `m4`, the walkthrough, as
//! far as it is built, and `m4-desktopkill`.

use std::fs;
use std::path::Path;

use sk_desk::layout::Layout;
use sk_ui::tokens::{BASE, VOID};

use crate::build::Artifacts;
use crate::follow::whole;
use crate::monitor::{self, Line, Step, texts_of};
use crate::qemu::{self, Serial, Vm};
use crate::tests::{
    Outcome, TestOpts, boot_image, check_expect, expect_status, keep_evidence, loader_digest, report, sk_lines,
};
use crate::util::cache_dir;
use crate::{image, png, screen};

const DESKTOP: &str = "desktop";
const LAUNCHER: &str = "SK:DESKTOP:LAUNCHER ";

/// The walkthrough so far: the first frame, and the keyboard as far as the
/// launcher's selection. The second step sends one key, the third three in
/// one write, whose lines can only come in this order (assumption A-29).
const WALK: [Step; 3] = [
    Step {
        keys: &[],
        lines: &[
            Line::Kernel("SK:KERNEL:FB owner=user pid="),
            Line::Program(DESKTOP, "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0"),
            Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=4 sel=0 focus=list details=0 filter=0"),
        ],
        shot: Some("launcher"),
    },
    Step {
        keys: &["down"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=4 sel=1 focus=list details=0 filter=0")],
        shot: None,
    },
    Step {
        keys: &["up", "down", "down"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=4 sel=2 focus=list details=0 filter=0")],
        shot: None,
    },
];
/// The selection in every `LAUNCHER` line of that script, in order.
const SELECTIONS: [&str; 5] = ["sel=0", "sel=1", "sel=0", "sel=1", "sel=2"];

/// What the walkthrough asks of its lines besides the waits of its steps.
fn check_walk(lines: &[String]) -> Result<(), String> {
    let texts = texts_of(lines, DESKTOP);
    if !texts.first().is_some_and(|text| text.starts_with("SK:DESKTOP:READY ")) {
        return Err("the desktop's first line is not its `READY` line".to_string());
    }
    let selections: Vec<&str> =
        texts.iter().filter_map(|text| text.strip_prefix(LAUNCHER)?.split(' ').nth(1)).collect();
    if selections != SELECTIONS {
        return Err(format!("the launcher's selections were {selections:?}, expected {SELECTIONS:?}"));
    }
    Ok(())
}

/// The first frame: the top bar and the shelf in `base`, the ground between
/// them in `void`, and no other pixel.
fn check_first_frame(picture: &screen::Picture<'_>) -> Result<(), String> {
    let size = |n: usize| u32::try_from(n).map_err(|_| "the picture is too large".to_string());
    let layout = Layout::of(size(picture.width)?, size(picture.height)?).ok_or("the picture is too small")?;
    screen::check_rect(picture, layout.top_bar, BASE)?;
    screen::check_rect(picture, layout.app, VOID)?;
    screen::check_rect(picture, layout.shelf, BASE)
}

/// Saves a screenshot in the evidence folder as `<nn>-<name>.png` and
/// gives the picture to `check`.
fn shot(
    kept: &Path,
    number: usize,
    name: &str,
    ppm: &Path,
    check: &dyn Fn(&screen::Picture<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let file = fs::read(ppm).map_err(|e| format!("{}: {e}", ppm.display()))?;
    let picture = screen::parse_ppm(&file)?;
    let size = |n: usize| u32::try_from(n).map_err(|_| "the picture is too large".to_string());
    let encoded = png::encode(size(picture.width)?, size(picture.height)?, picture.rgb)?;
    let path = kept.join(format!("{number:02}-{name}.png"));
    fs::write(&path, encoded).map_err(|e| format!("{}: {e}", path.display()))?;
    check(&picture).map_err(|why| format!("screenshot `{name}`: {why}"))
}

fn monitored<'a>(o: &TestOpts, dir: &'a Path) -> Vm<'a> {
    Vm {
        dir,
        accel: o.accel,
        timeout: Some(o.timeout),
        serial: Serial::File,
        gui: false,
        monitor: true,
        trace: false,
        gdb: false,
        keyboard: true,
    }
}

/// `m4`: the walkthrough (docs/12 section 10), as far as it is built.
pub fn walk_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    let name = "m4";
    let dir = cache_dir().join(name);
    image::make(&dir, art, Some("test=m4"), true)?;
    let run = monitor::run(&monitored(o, &dir), &WALK, &dir)?;
    let raw = fs::read(dir.join("serial.log")).unwrap_or_default();
    let (lines, firmware_lines) = sk_lines(whole(&raw));
    let kept = keep_evidence(&dir, name, art, &lines)?;
    let outcome = Outcome { status: run.status, lines, firmware_lines };
    let lines = &outcome.lines;
    let verdict = (|| {
        for (index, (shot_name, ppm)) in run.shots.iter().enumerate() {
            shot(&kept, index + 1, shot_name, ppm, &check_first_frame)?;
        }
        if let Some(why) = &run.failure {
            return Err(why.clone());
        }
        check_expect(lines, name)?;
        // The harness ended the VM: the kernel neither panicked nor stopped.
        expect_status(&outcome, 0)?;
        loader_digest(lines, art)?;
        check_walk(lines)
    })();
    report(o, name, round, &outcome, &kept, &verdict);
    verdict
}

/// The lines of the kernel's banner: from `PANIC_BEGIN` to `PANIC_END`.
fn banner(lines: &[String]) -> Result<&[String], String> {
    let begin = lines.iter().position(|line| line.starts_with("SK:KERNEL:PANIC_BEGIN"));
    let end = lines.iter().position(|line| line.starts_with("SK:KERNEL:PANIC_END"));
    match (begin, end) {
        (Some(begin), Some(end)) if begin < end => Ok(&lines[begin..=end]),
        _ => Err("the kernel did not print its banner".to_string()),
    }
}

/// `m4-desktopkill` (docs/12 section 10, criterion 18): `init` ends
/// `desktop` once its first frame is on the screen. The kernel must stop
/// and say which service it lost, and it must take the screen back: with
/// the VM left running, every pixel is the one the console code draws, on
/// the host, from the lines of the banner alone.
pub fn desktopkill_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    let name = "m4-desktopkill";
    let (outcome, kept) = boot_image(o, art, "m4-desktopkill/exit", "qemu_exit=on test=m4-desktopkill", true)?;
    let verdict = (|| {
        check_expect(&outcome.lines, name)?;
        expect_status(&outcome, 37)?;
        loader_digest(&outcome.lines, art)?;
        let lost = banner(&outcome.lines)?.iter().any(|line| line.contains("system service lost: desktop"));
        if lost { Ok(()) } else { Err("the banner does not say `system service lost: desktop`".to_string()) }
    })();
    report(o, "m4-desktopkill image=exit", round, &outcome, &kept, &verdict);
    verdict?;

    let run_name = "m4-desktopkill/screen";
    let dir = cache_dir().join(run_name);
    image::make(&dir, art, Some("test=m4-desktopkill"), true)?;
    let ppm = dir.join("screen.ppm");
    // The kernel ends a line on the serial port after it drew the line.
    let status = qemu::capture_screen(&monitored(o, &dir), "SK:KERNEL:PANIC_END\r\n", &ppm)?;
    let raw = fs::read(dir.join("serial.log")).unwrap_or_default();
    let (lines, firmware_lines) = sk_lines(&raw);
    let kept = keep_evidence(&dir, run_name, art, &lines)?;
    let outcome = Outcome { status, lines, firmware_lines };
    let verdict = (|| {
        check_expect(&outcome.lines, name)?;
        expect_status(&outcome, 0)?;
        let drawn = banner(&outcome.lines)?;
        shot(&kept, 1, "banner", &ppm, &|picture| {
            screen::check_same(picture, &screen::render_console(picture.width, picture.height, drawn)?)
        })
    })();
    report(o, "m4-desktopkill image=screen", round, &outcome, &kept, &verdict);
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(desktop: &[&str]) -> Vec<String> {
        let mut lines = vec!["SK:KERNEL:SPAWN pid=3 name=desktop class=System handles=1".to_string()];
        lines.extend(desktop.iter().map(|text| format!("SK:APP:OUT pid=3 name=desktop | {text}")));
        lines
    }

    fn launcher(sel: u32) -> String {
        format!("SK:DESKTOP:LAUNCHER rows=4 sel={sel} focus=list details=0 filter=0")
    }

    fn walk(selections: &[u32]) -> Vec<String> {
        let mut texts = vec!["SK:DESKTOP:READY mode=1280x800 theme=normal debug=0".to_string()];
        texts.extend(selections.iter().map(|&sel| launcher(sel)));
        log(&texts.iter().map(String::as_str).collect::<Vec<_>>())
    }

    #[test]
    fn the_walk_is_the_ready_line_first_and_the_selections_in_order() {
        assert_eq!(check_walk(&walk(&[0, 1, 0, 1, 2])), Ok(()));
        // The three keys of the last step in another order.
        assert!(check_walk(&walk(&[0, 1, 2, 1, 2])).is_err());
        assert!(check_walk(&walk(&[0, 1, 2, 3, 2])).is_err());
        // A key that never arrived, and one that arrived twice.
        assert!(check_walk(&walk(&[0, 1, 0, 1])).is_err());
        assert!(check_walk(&walk(&[0, 1, 0, 1, 2, 3])).is_err());
        // A line before `READY`.
        let early = log(&[&launcher(0), "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0"]);
        assert!(check_walk(&early).is_err());
        assert!(check_walk(&[]).is_err());
    }

    #[test]
    fn the_banner_is_the_lines_from_its_begin_to_its_end() {
        let lines: Vec<String> =
            ["SK:KERNEL:FB owner=user pid=3", "SK:KERNEL:PANIC_BEGIN", "SK:KERNEL:PANIC at x", "SK:KERNEL:PANIC_END"]
                .map(String::from)
                .to_vec();
        assert_eq!(banner(&lines), Ok(&lines[1..]));
        assert!(banner(&lines[..3]).is_err());
        assert!(banner(&lines[2..]).is_err());
    }

    #[test]
    fn the_first_frame_is_three_bands_and_nothing_else() {
        let (width, height) = (64usize, 100usize);
        let frame = |odd: Option<(usize, usize)>| -> Vec<u8> {
            let mut rgb = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let token = if !(32..60).contains(&y) { BASE } else { VOID };
                    let pixel = if odd == Some((x, y)) { 0x00FF_FFFF } else { token };
                    rgb.extend_from_slice(&pixel.to_be_bytes()[1..]);
                }
            }
            rgb
        };
        let check = |rgb: &[u8]| check_first_frame(&screen::Picture { width, height, rgb });
        assert_eq!(check(&frame(None)), Ok(()));
        for odd in [(0, 0), (63, 31), (0, 32), (63, 59), (0, 60), (63, 99)] {
            assert!(check(&frame(Some(odd))).is_err(), "a white pixel at {odd:?}");
        }
    }
}
