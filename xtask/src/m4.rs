//! The tests of the desktop (docs/12 section 10): `m4`, the walkthrough, as
//! far as it is built, and `m4-desktopkill`.

use std::fs;
use std::path::Path;

use sk_desk::layout::Layout;
use sk_ui::Rect;
use sk_ui::tokens::{BASE, CYAN, VOID};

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
const READY: &str = "SK:DESKTOP:READY ";
const ROW: &str = "SK:DESKTOP:ROW ";
const LAUNCHER: &str = "SK:DESKTOP:LAUNCHER ";
const FRONT_LAUNCHER: Line = Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=launcher pid=0 name=-");
const FRONT_WORKBENCH: Line = Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=workbench pid=4 name=workbench");
const FRONT_NOTES: Line = Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=app pid=5 name=notes");

/// The walkthrough so far. The first step is step 1 of `m4` (docs/12 section
/// 10); the others are the keys of the launcher, the Workbench's place, and
/// two apps with their windows. Where a step sends two keys they are in one
/// write, and their lines can only come in this order (assumption A-29).
const WALK: &[Step] = &[
    Step {
        keys: &[],
        lines: &[
            Line::Kernel("SK:KERNEL:FB owner=user pid="),
            Line::Program(DESKTOP, "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0"),
            Line::Program(DESKTOP, "SK:DESKTOP:ROW i=3 "),
            Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=4 sel=0 focus=list details=0 filter=0"),
            FRONT_LAUNCHER,
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=0 asking=0 debug=0 app=-"),
        ],
        shot: Some("launcher"),
    },
    Step {
        keys: &["down"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=4 sel=1 focus=list details=0 filter=0")],
        shot: None,
    },
    // `F12` puts the Workbench in front, and its `Esc` brings back what was
    // there.
    Step { keys: &["f12"], lines: &[FRONT_WORKBENCH], shot: None },
    Step { keys: &["esc"], lines: &[FRONT_LAUNCHER], shot: None },
    Step {
        keys: &["up"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=4 sel=0 focus=list details=0 filter=0")],
        shot: None,
    },
    // Notes is started, asks for its file, gets its window and comes to the
    // front. Nobody answers the request yet.
    Step {
        keys: &["ret"],
        lines: &[
            Line::Kernel("SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1"),
            Line::Audit("kind=asked pid=5 name=notes "),
            Line::Program("notes", "NOTES window w=1280 h=728"),
            Line::Program("notes", "NOTES shown seq=1"),
            FRONT_NOTES,
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=2 "),
            Line::Shown(5, 1),
        ],
        shot: Some("notes"),
    },
    Step { keys: &["f11"], lines: &[FRONT_LAUNCHER], shot: None },
    // Ticker presents once when it has its window and once a tick.
    Step {
        keys: &["down", "ret"],
        lines: &[
            Line::Kernel("SK:KERNEL:SPAWN pid=6 name=ticker class=App handles=1"),
            Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=app pid=6 name=ticker"),
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=3 "),
            Line::Program("ticker", "tick 1"),
            Line::Shown(6, 2),
        ],
        shot: Some("ticker"),
    },
    // `F9` is the next app, and after the last the first.
    Step { keys: &["f9"], lines: &[FRONT_NOTES], shot: None },
    Step { keys: &["f12"], lines: &[FRONT_WORKBENCH], shot: None },
    Step { keys: &["esc"], lines: &[FRONT_NOTES], shot: None },
];

/// The rows of the first frame: the name, the access and the state of each.
const ROWS: [[&str; 3]; 4] = [
    ["name=notes", "access=none", "state=stopped"],
    ["name=ticker", "access=none", "state=stopped"],
    ["name=faulter", "access=none", "state=stopped"],
    ["name=workbench", "access=system", "state=running"],
];

/// What the walkthrough asks of the desktop's lines besides the waits of its
/// steps: `READY` is its first line and comes once, and the `ROW` lines
/// before the first `LAUNCHER` line are those of [`ROWS`], each with a
/// registry id of its own.
fn check_walk(lines: &[String]) -> Result<(), String> {
    let texts = texts_of(lines, DESKTOP);
    if !texts.first().is_some_and(|text| text.starts_with(READY)) {
        return Err("the desktop's first line is not its `READY` line".to_string());
    }
    if texts.iter().filter(|text| text.starts_with(READY)).count() != 1 {
        return Err("the desktop printed `READY` more than once".to_string());
    }
    let first = texts.iter().position(|text| text.starts_with(LAUNCHER)).ok_or("no `LAUNCHER` line")?;
    let rows: Vec<Vec<&str>> =
        texts[..first].iter().filter_map(|text| Some(text.strip_prefix(ROW)?.split(' ').collect())).collect();
    let mut ids = Vec::new();
    for (index, want) in ROWS.iter().enumerate() {
        let place = format!("i={index}");
        let fits = |row: &&Vec<&str>| row.len() == 5 && row[0] == place && row[2..] == want[..];
        let row = rows.get(index).filter(fits).ok_or_else(|| format!("row {index} is not `{}`", want.join(" ")))?;
        let id = row[1].strip_prefix("id=").and_then(|id| id.parse::<u32>().ok());
        ids.push(id.ok_or_else(|| format!("row {index} has no registry id"))?);
    }
    ids.sort_unstable();
    ids.dedup();
    if rows.len() != ROWS.len() || ids.len() != ROWS.len() {
        return Err(format!("the rows before the first `LAUNCHER` line are {rows:?}"));
    }
    Ok(())
}

/// What a screenshot must show. In each, row 2 of the screen is `base` from
/// edge to edge, as every row of the top bar is that has no text.
fn check_shot(name: &str, picture: &screen::Picture<'_>) -> Result<(), String> {
    let size = |n: usize| u32::try_from(n).map_err(|_| "the picture is too large".to_string());
    let layout = Layout::of(size(picture.width)?, size(picture.height)?).ok_or("the picture is too small")?;
    let (bar, app) = (layout.top_bar, layout.app);
    screen::check_rect(picture, Rect::new(bar.x, bar.y, bar.w, 8), BASE)?;
    screen::check_rect(picture, Rect::new(bar.x, bar.bottom() - 8, bar.w, 8), BASE)?;
    match name {
        // The launcher's panel on the ground, and the mark of its selected
        // row, the first.
        "launcher" => {
            let launcher = layout.launcher();
            let (panel, row) = (launcher.panel, launcher.row(0).ok_or("the launcher has no row")?);
            screen::check_rect(picture, Rect::new(app.x, app.y, panel.x - app.x, app.h), VOID)?;
            screen::check_rect(picture, Rect::new(panel.right(), app.y, app.right() - panel.right(), app.h), VOID)?;
            screen::check_rect(picture, Rect::new(row.x, row.y, 4, row.h), CYAN)
        }
        // The window of an app fills the app area: its ground, `base`,
        // reaches the left edge, where the ground of the desktop is `void`.
        _ => screen::check_rect(picture, Rect::new(app.x, app.y, 8, app.h), BASE),
    }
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
    let run = monitor::run(&monitored(o, &dir), WALK, &dir)?;
    let raw = fs::read(dir.join("serial.log")).unwrap_or_default();
    let (lines, firmware_lines) = sk_lines(whole(&raw));
    let kept = keep_evidence(&dir, name, art, &lines)?;
    let outcome = Outcome { status: run.status, lines, firmware_lines };
    let lines = &outcome.lines;
    let verdict = (|| {
        for (index, (shot_name, ppm)) in run.shots.iter().enumerate() {
            shot(&kept, index + 1, shot_name, ppm, &|picture| check_shot(shot_name, picture))?;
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

    const READY_LINE: &str = "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0";
    const LAUNCHER_LINE: &str = "SK:DESKTOP:LAUNCHER rows=4 sel=0 focus=list details=0 filter=0";

    fn log(desktop: &[&str]) -> Vec<String> {
        let mut lines = vec!["SK:KERNEL:SPAWN pid=3 name=desktop class=System handles=1".to_string()];
        lines.extend(desktop.iter().map(|text| format!("SK:APP:OUT pid=3 name=desktop | {text}")));
        lines
    }

    /// The four rows of the first frame, each with the registry id given.
    fn rows(ids: [u32; 4]) -> Vec<String> {
        let row = |(index, id): (usize, u32)| format!("SK:DESKTOP:ROW i={index} id={id} {}", ROWS[index].join(" "));
        ids.into_iter().enumerate().map(row).collect()
    }

    fn walk(before: &[String], after: &[&str]) -> Vec<String> {
        let mut texts = vec![READY_LINE];
        texts.extend(before.iter().map(String::as_str));
        texts.push(LAUNCHER_LINE);
        texts.extend(after);
        log(&texts)
    }

    #[test]
    fn the_walk_is_the_ready_line_first_and_the_four_rows_before_the_launcher() {
        let good = rows([4, 6, 7, 36]);
        assert_eq!(check_walk(&walk(&good, &[])), Ok(()));
        // What comes after the first `LAUNCHER` line is not looked at.
        assert_eq!(check_walk(&walk(&good, &["SK:DESKTOP:ROW i=0 id=4 name=notes access=none state=running"])), Ok(()));

        // A row too few, a row too many, two rows in the other order.
        assert!(check_walk(&walk(&good[..3], &[])).is_err());
        let mut more = good.clone();
        more.push("SK:DESKTOP:ROW i=4 id=9 name=imposter access=none state=stopped".to_string());
        assert!(check_walk(&walk(&more, &[])).is_err());
        let mut swapped = good.clone();
        swapped.swap(0, 1);
        assert!(check_walk(&walk(&swapped, &[])).is_err());
        // A row that says something else: its state, its access, a word more.
        for (index, from, to) in [
            (0, "state=stopped", "state=running"),
            (3, "state=running", "state=stopped"),
            (3, "access=system", "access=none"),
            (1, "access=none", "access=files:1"),
            (2, "state=stopped", "state=stopped more"),
            (2, "id=7", "id=x"),
        ] {
            let mut odd = good.clone();
            odd[index] = odd[index].replace(from, to);
            assert!(check_walk(&walk(&odd, &[])).is_err(), "row {index} with {to}");
        }
        // Two rows with one registry id.
        assert!(check_walk(&walk(&rows([4, 4, 7, 36]), &[])).is_err());

        // A line before `READY`, a second `READY`, no `LAUNCHER` line, nothing.
        let mut early: Vec<&str> = vec![LAUNCHER_LINE, READY_LINE];
        early.extend(good.iter().map(String::as_str));
        early.push(LAUNCHER_LINE);
        assert!(check_walk(&log(&early)).is_err());
        assert!(check_walk(&walk(&good, &[READY_LINE])).is_err());
        let mut open: Vec<&str> = vec![READY_LINE];
        open.extend(good.iter().map(String::as_str));
        assert!(check_walk(&log(&open)).is_err());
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

    /// A picture of 1280 by 800 with `fill` in each of `rects`, the later
    /// over the earlier, and one white pixel at `odd`.
    fn picture(rects: &[(Rect, u32)], odd: Option<(u32, u32)>) -> Vec<u8> {
        let mut rgb = vec![0u8; 1280 * 800 * 3];
        let mut put = |x: u32, y: u32, colour: u32| {
            let at = (y as usize * 1280 + x as usize) * 3;
            rgb[at..at + 3].copy_from_slice(&colour.to_be_bytes()[1..]);
        };
        for &(rect, colour) in rects {
            for y in rect.y..rect.bottom() {
                for x in rect.x..rect.right() {
                    put(x, y, colour);
                }
            }
        }
        if let Some((x, y)) = odd {
            put(x, y, 0x00FF_FFFF);
        }
        rgb
    }

    #[test]
    fn the_first_frame_has_its_bar_its_ground_and_the_mark_of_the_first_row() {
        let layout = Layout::of(1280, 800).unwrap();
        let launcher = layout.launcher();
        let (panel, row) = (launcher.panel, launcher.row(0).unwrap());
        let frame = |odd| {
            picture(
                &[
                    (layout.top_bar, BASE),
                    (layout.app, VOID),
                    (panel, 0x0010_1010),
                    (Rect::new(row.x, row.y, 4, row.h), CYAN),
                    (layout.shelf, BASE),
                ],
                odd,
            )
        };
        let check = |rgb: &[u8]| check_shot("launcher", &screen::Picture { width: 1280, height: 800, rgb });
        assert_eq!(check(&frame(None)), Ok(()));
        // What the panel, the text rows of the bar and the shelf show is not
        // looked at.
        for free in [(panel.x + 9, panel.y + 9), (600, 8), (600, 23), (0, 799)] {
            assert_eq!(check(&frame(Some(free))), Ok(()), "a white pixel at {free:?}");
        }
        let odd = [
            (0, 0),
            (1279, 2),
            (1279, 7),
            (0, 24),
            (1279, 31),
            (0, 32),
            (panel.x - 1, 400),
            (panel.right(), 400),
            (1279, 759),
            (row.x, row.y),
            (row.x + 3, row.bottom() - 1),
        ];
        for at in odd {
            assert!(check(&frame(Some(at))).is_err(), "a white pixel at {at:?}");
        }
        // A picture of another size is measured by its own layout.
        let small = picture(&[], None);
        assert!(
            check_shot("launcher", &screen::Picture { width: 64, height: 100, rgb: &small[..64 * 100 * 3] }).is_err()
        );
    }

    #[test]
    fn the_window_of_an_app_reaches_the_left_edge_of_the_app_area() {
        let layout = Layout::of(1280, 800).unwrap();
        let frame = |ground, odd| picture(&[(layout.screen, BASE), (layout.app, ground)], odd);
        let check = |rgb: &[u8]| check_shot("notes", &screen::Picture { width: 1280, height: 800, rgb });
        assert_eq!(check(&frame(BASE, None)), Ok(()));
        assert_eq!(check(&frame(BASE, Some((8, 32)))), Ok(()));
        // The ground of the desktop, where the window should be.
        assert!(check(&frame(VOID, None)).is_err());
        for at in [(0, 32), (7, 759), (0, 0), (640, 31)] {
            assert!(check(&frame(BASE, Some(at))).is_err(), "a white pixel at {at:?}");
        }
    }
}
