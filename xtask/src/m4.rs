//! The tests of the desktop (docs/12 section 10): `m4`, the walkthrough,
//! which `m4-contrast` and `m4-debug` run in the other theme and in debug
//! mode, `m4-twogrants`, `m4-imposter`, `m4-wbprobe`, `m4-desktopkill` and
//! `m4-mode`; and of stage 4b (docs/13 sections 9.9 and 10): `m4-chgrant`,
//! `m4-link` and `m4-assist-nolink`.

use std::cell::RefCell;
use std::fs;
use std::path::Path;

use sk_desk::layout::Layout;
use sk_desk::view;
use sk_ui::tokens::{BASE, CYAN, Theme, Token, VOID};
use sk_ui::{Canvas, Rect};

use crate::build::Artifacts;
use crate::follow::whole;
use crate::monitor::{self, Line, Step, texts_of};
use crate::qemu::{self, Serial, Vm};
use crate::tests::{
    Outcome, TestOpts, boot_image, check_expect, expect_status, keep_evidence, loader_digest, report, sk_lines,
};
use crate::util::{cache_dir, sha256_hex, workspace_root};
use crate::{image, link, m2, m3, png, screen};

const DESKTOP: &str = "desktop";
const NOTES: &str = "notes";
const BENCH: &str = "workbench";
const READY: &str = "SK:DESKTOP:READY ";
const ROW: &str = "SK:DESKTOP:ROW ";
const LAUNCHER: &str = "SK:DESKTOP:LAUNCHER ";
const SHEET: &str = "SK:DESKTOP:SHEET ";
const GUARD: &str = "SK:DESKTOP:GUARD ";
const BAR: &str = "SK:DESKTOP:BAR ";
const HEADER: &str = "SK:WORKBENCH:HEADER";
const VIEW: &str = "SK:WORKBENCH:VIEW";
const GRANT: &str = "SK:WORKBENCH:GRANT";
const CRASH: &str = "SK:WORKBENCH:CRASH";
const WAITING: &str = "SK:WORKBENCH:WAITING";
const PROBE: &str = "SK:WORKBENCH:PROBE ";
const PROMPT: &str = "SK:DESKTOP:PROMPT ";
const FRONT: &str = "SK:DESKTOP:FRONT ";
const FRONT_OF_LAUNCHER: &str = "SK:DESKTOP:FRONT view=launcher ";
const FRONT_OF_IMPOSTER: &str = "SK:DESKTOP:FRONT view=app pid=5 name=imposter";
/// The path Notes asks for when it starts.
const WELCOME: &str = "/docs/welcome.txt";
/// The path its key `2` asks for.
const SECOND: &str = "/docs/second.txt";
const IMPOSTER: &str = "imposter";
/// The text the imposter asks for and is never given.
const SECRET: &str = "/docs/secret.txt";
/// The colour the imposter fills its surface with (docs/12 section 9.6).
const MAGENTA: u32 = 0x00FF_00FF;
/// The rows of the band the imposter draws along the top of its own surface.
const IMITATION_BAND: u32 = 32;
const FRONT_LAUNCHER: Line = Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=launcher pid=0 name=-");
const FRONT_WORKBENCH: Line = Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=workbench pid=4 name=workbench");
const FRONT_NOTES: Line = Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=app pid=5 name=notes");
const FRONT_TICKER: Line = Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=app pid=6 name=ticker");
/// The sheet of Notes' first request, as it appears: the focus is on Deny.
const PROMPT_NOTES: Line = Line::Program(DESKTOP, "SK:DESKTOP:PROMPT app=notes path=/docs/welcome.txt action=read");
const SHEET_DENY: Line = Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=deny");
const SHEET_ALLOW: Line =
    Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=allow");

/// A line of the Workbench, which is PID 4, and its frame on the screen.
const fn bench(kind: &'static str, rest: &'static str) -> Line {
    Line::Frame(BENCH, 4, kind, rest)
}

/// How the desktop of a walk looks (docs/12 section 9.1): its theme, which
/// `ui.contrast=high` changes, and whether the system runs in debug mode,
/// which `debug=registers` asks for.
#[derive(Clone, Copy)]
struct Variant {
    theme: Theme,
    debug: bool,
}

/// The walk as `test=m4` runs it.
const PLAIN: Variant = Variant { theme: Theme::Normal, debug: false };
/// `m4-contrast`.
const CONTRAST: Variant = Variant { theme: Theme::Contrast, debug: false };
/// `m4-debug`.
const DEBUG: Variant = Variant { theme: Theme::Normal, debug: true };

impl Variant {
    /// A text of the plain walk as this one has it. A text that differs is
    /// kept for the rest of the run: the lines of a step are `'static`, and a
    /// test run has few.
    fn text(self, plain: &'static str) -> &'static str {
        let theme = format!("theme={}", self.theme.name());
        let text = plain.replace("theme=normal", &theme).replace("debug=0", self.debug_word());
        if text == plain { plain } else { text.leak() }
    }

    /// What every top bar and every header of the walk says of debug mode.
    fn debug_word(self) -> &'static str {
        if self.debug { "debug=1" } else { "debug=0" }
    }

    /// A line of the plain walk as this one waits for it.
    fn line(self, line: Line) -> Line {
        match line {
            Line::Program(name, text) => Line::Program(name, self.text(text)),
            Line::Frame(name, pid, kind, rest) => Line::Frame(name, pid, kind, self.text(rest)),
            other => other,
        }
    }

    /// The steps of the plain walk as this one runs them: the same keys and
    /// screenshots, and the lines with this variant's words.
    fn steps(self, plain: &'static [Step]) -> Vec<Step> {
        let step = |step: &'static Step| {
            let lines: Vec<Line> = step.lines.iter().map(|&line| self.line(line)).collect();
            // The steps of a walk are `'static`, and a test run has few.
            Step { keys: step.keys, lines: lines.leak(), shot: step.shot, release: step.release }
        };
        plain.iter().map(step).collect()
    }
}

/// The walkthrough: the steps of `m4` (docs/12 section 10), with the keys of
/// the launcher and the Workbench's place between the first two. Where a
/// step sends more than one key they are in one write, and their lines can
/// only come in this order (assumption A-29).
const WALK: &[Step] = &[
    Step {
        keys: &[],
        lines: &[
            Line::Kernel("SK:KERNEL:FB owner=user pid="),
            Line::Program(DESKTOP, "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0"),
            Line::Program(DESKTOP, "SK:DESKTOP:ROW i=4 "),
            Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=0 focus=list details=0 filter=0"),
            FRONT_LAUNCHER,
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=0 asking=0 debug=0 app=-"),
        ],
        shot: Some("launcher"),
        release: None,
    },
    Step {
        keys: &["down"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=1 focus=list details=0 filter=0")],
        shot: None,
        release: None,
    },
    // `F12` puts the Workbench in front, and its `Esc` brings back what was
    // there.
    Step { keys: &["f12"], lines: &[FRONT_WORKBENCH], shot: None, release: None },
    Step { keys: &["esc"], lines: &[FRONT_LAUNCHER], shot: None, release: None },
    Step {
        keys: &["up"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=0 focus=list details=0 filter=0")],
        shot: None,
        release: None,
    },
    // Step 2. Notes is started, gets its window and comes to the front, and
    // asks for its text: the sheet is there, and its guard ends with nothing
    // dropped.
    Step {
        keys: &["ret"],
        lines: &[
            Line::Kernel("SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1"),
            Line::Audit("kind=asked pid=5 name=notes "),
            Line::Program(NOTES, "NOTES window w=1280 h=728"),
            Line::Program(NOTES, "NOTES shown seq=1"),
            FRONT_NOTES,
            PROMPT_NOTES,
            SHEET_DENY,
            Line::Program(
                DESKTOP,
                "SK:DESKTOP:BAR band=trusted running=2 grants=0 crashes=0 asking=1 debug=0 app=notes",
            ),
            Line::Program(DESKTOP, "SK:DESKTOP:GUARD request=1 state=off dropped=0"),
            Line::Shown(5, 1),
        ],
        shot: Some("sheet"),
        release: None,
    },
    // Step 3. `F12` covers the sheet, and the request waits.
    Step {
        keys: &["f12"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:CLOSED request=1 how=covered"), FRONT_WORKBENCH],
        shot: None,
        release: None,
    },
    Step {
        keys: &["f11"],
        lines: &[
            FRONT_LAUNCHER,
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=0 asking=1 debug=0 app=-"),
        ],
        shot: None,
        release: None,
    },
    // The first Enter shows Notes and with it the sheet, as new. The Right
    // and the Enter behind it would allow, and are dropped.
    Step {
        keys: &["ret", "right", "ret"],
        lines: &[
            FRONT_NOTES,
            PROMPT_NOTES,
            SHEET_DENY,
            Line::Program(DESKTOP, "SK:DESKTOP:GUARD request=1 state=off dropped=2"),
        ],
        shot: None,
        release: None,
    },
    // Step 4. The same two keys after the guard do allow.
    Step { keys: &["right"], lines: &[SHEET_ALLOW], shot: None, release: None },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Audit("kind=granted pid=5 name=notes "),
            Line::Program(DESKTOP, "SK:DESKTOP:CLOSED request=1 how=allow"),
            Line::Program(DESKTOP, "SK:DESKTOP:STRIP kind=allowed app=notes path=/docs/welcome.txt"),
            Line::Program(NOTES, "NOTES asked path=/docs/welcome.txt status=OK"),
            Line::Program(NOTES, "NOTES read path=/docs/welcome.txt bytes="),
            Line::Program(NOTES, "NOTES shown seq=2"),
            Line::Shown(5, 2),
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=2 grants=1 crashes=0 asking=0 debug=0 app=-"),
        ],
        shot: Some("notes"),
        release: None,
    },
    // The strip leaves four seconds after it came. Nothing is pressed, so
    // the step looks from the mark of the one before it: the line may have
    // come while the screenshot was taken.
    Step {
        keys: &[],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:STRIP kind=none app=- path=-")],
        shot: None,
        release: None,
    },
    // The row of Notes says what it reads, in the frame of this `FRONT` line.
    Step { keys: &["f11"], lines: &[FRONT_LAUNCHER], shot: None, release: None },
    // Ticker presents once when it has its window and once a tick.
    Step {
        keys: &["down", "ret"],
        lines: &[
            Line::Kernel("SK:KERNEL:SPAWN pid=6 name=ticker class=App handles=1"),
            FRONT_TICKER,
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=3 "),
            Line::Program("ticker", "tick 1"),
            Line::Shown(6, 2),
        ],
        shot: Some("ticker"),
        release: None,
    },
    // `F9` is the next app, and after the last the first.
    Step { keys: &["f9"], lines: &[FRONT_NOTES], shot: None, release: None },
    Step { keys: &["f9"], lines: &[FRONT_TICKER], shot: None, release: None },
    // The launcher kept its selection. Enter on the row of a program that
    // runs shows it.
    Step { keys: &["f11"], lines: &[FRONT_LAUNCHER], shot: None, release: None },
    Step {
        keys: &["up"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=0 focus=list details=0 filter=0")],
        shot: None,
        release: None,
    },
    Step { keys: &["ret"], lines: &[FRONT_NOTES], shot: None, release: None },
    // Step 5. The Workbench selects the program that was in front, and says
    // what it may read.
    Step {
        keys: &["f12"],
        lines: &[
            FRONT_WORKBENCH,
            bench(HEADER, "processes=6 grants=1 crashes=0 asking=0 debug=0"),
            bench(VIEW, "pid=5 name=notes state=Running access=files:1 focus=table button=none"),
            bench(GRANT, "pid=5 grant=1 state=Active revoked=0 focused=0 action=read path=/docs/welcome.txt"),
        ],
        shot: Some("workbench"),
        release: None,
    },
    // Step 6. `R` asks, and Enter revokes: the grant has a time of
    // revocation, and nothing counts it any more.
    Step {
        keys: &["r"],
        lines: &[bench(VIEW, "pid=5 name=notes state=Running access=files:1 focus=revoke button=confirm")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Audit("kind=revoked pid=5 name=notes "),
            bench(GRANT, "pid=5 grant=1 state=Revoked revoked=1 focused=0 action=read path=/docs/welcome.txt"),
            bench(HEADER, "processes=6 grants=0 crashes=0 asking=0 debug=0"),
            bench(VIEW, "pid=5 name=notes state=Running access=none focus=table button=none"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["esc"],
        lines: &[
            FRONT_NOTES,
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=3 grants=0 crashes=0 asking=0 debug=0 app=-"),
        ],
        shot: None,
        release: None,
    },
    // Notes reads again what it holds, and is refused.
    Step {
        keys: &["r"],
        lines: &[
            Line::Program(NOTES, "NOTES read path=/docs/welcome.txt status=REVOKED"),
            Line::Program(NOTES, "NOTES shown seq=3"),
            Line::Shown(5, 3),
        ],
        shot: Some("revoked"),
        release: None,
    },
    // Step 7. Notes writes to address 0. Its grant is released, the
    // launcher comes to the front, and its row says that it crashed.
    Step {
        keys: &["ctrl-shift-x"],
        lines: &[
            Line::Kernel("SK:KERNEL:CRASH pid=5 name=notes vector=14 addr=0x0 "),
            Line::Audit("kind=crashed pid=5 name=notes "),
            Line::Audit("kind=released pid=5 name=notes "),
            FRONT_LAUNCHER,
            Line::Program(DESKTOP, "SK:DESKTOP:ROW i=0 "),
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=1 asking=0 debug=0 app=-"),
        ],
        shot: None,
        release: None,
    },
    // The launcher was in front, so the Workbench keeps the row it had.
    Step {
        keys: &["f12"],
        lines: &[
            FRONT_WORKBENCH,
            bench(HEADER, "processes=5 grants=0 crashes=1 asking=0 debug=0"),
            bench(VIEW, "pid=5 name=notes state=Crashed access=none focus=table button=none"),
            bench(GRANT, "pid=5 grant=1 state=Released revoked=1 focused=0 action=read path=/docs/welcome.txt"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["c"],
        lines: &[
            bench(CRASH, "pid=5 name=notes vector=14 addr=0x0 rip=0x"),
            bench(VIEW, "pid=5 name=notes state=Crashed access=none focus=crash button=none"),
        ],
        shot: Some("crash"),
        release: None,
    },
    // Step 8. Faulter is started and crashes at once.
    Step {
        keys: &["esc"],
        lines: &[bench(VIEW, "pid=5 name=notes state=Crashed access=none focus=table button=none")],
        shot: None,
        release: None,
    },
    Step { keys: &["f11"], lines: &[FRONT_LAUNCHER], shot: None, release: None },
    Step {
        keys: &["down"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=1 focus=list details=0 filter=0")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["down"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=2 focus=list details=0 filter=0")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Kernel("SK:KERNEL:SPAWN pid=7 name=faulter class=App handles=1"),
            Line::Kernel("SK:KERNEL:CRASH pid=7 name=faulter "),
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=2 asking=0 debug=0 app=-"),
        ],
        shot: None,
        release: None,
    },
    // The details of its row say when it crashed and how: a person reads
    // that on the screenshot.
    Step {
        keys: &["right"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=2 focus=list details=1 filter=0")],
        shot: Some("details"),
        release: None,
    },
    Step {
        keys: &["f12"],
        lines: &[
            FRONT_WORKBENCH,
            bench(HEADER, "processes=5 grants=0 crashes=2 asking=0 debug=0"),
            bench(VIEW, "pid=5 name=notes state=Crashed access=none focus=table button=none"),
        ],
        shot: Some("after-faulter"),
        release: None,
    },
];

/// The second sheet of Notes, for the text its key `2` asks for.
const PROMPT_SECOND: Line = Line::Program(DESKTOP, "SK:DESKTOP:PROMPT app=notes path=/docs/second.txt action=read");
const GRANT_FIRST: &str = "pid=5 grant=1 state=Active revoked=0 focused=0 action=read path=/docs/welcome.txt";
const GRANT_SECOND: &str = "pid=5 grant=2 state=Active revoked=0 focused=0 action=read path=/docs/second.txt";

/// `m4-twogrants` (docs/12 section 10): Notes holds two grants, and the
/// Workbench takes back the second.
const TWOGRANTS: &[Step] = &[
    Step {
        keys: &[],
        lines: &[
            Line::Kernel("SK:KERNEL:FB owner=user pid="),
            Line::Program(DESKTOP, "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0"),
            Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=0 focus=list details=0 filter=0"),
            FRONT_LAUNCHER,
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=0 asking=0 debug=0 app=-"),
        ],
        shot: None,
        release: None,
    },
    // Step 1. The first grant, at the prompt.
    Step {
        keys: &["ret"],
        lines: &[
            Line::Kernel("SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1"),
            FRONT_NOTES,
            PROMPT_NOTES,
            SHEET_DENY,
            Line::Program(DESKTOP, "SK:DESKTOP:GUARD request=1 state=off dropped=0"),
        ],
        shot: None,
        release: None,
    },
    Step { keys: &["right"], lines: &[SHEET_ALLOW], shot: None, release: None },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Audit("kind=granted pid=5 name=notes "),
            Line::Program(NOTES, "NOTES read path=/docs/welcome.txt bytes="),
            Line::Program(NOTES, "NOTES shown seq=2"),
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=2 grants=1 crashes=0 asking=0 debug=0 app=-"),
        ],
        shot: None,
        release: None,
    },
    // Step 2. `2` asks for the second text, and the second grant is given.
    Step {
        keys: &["2"],
        lines: &[
            Line::Audit("kind=asked pid=5 name=notes "),
            PROMPT_SECOND,
            Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=2 pid=5 x=320 y=190 w=640 h=452 focus=deny"),
            Line::Program(DESKTOP, "SK:DESKTOP:GUARD request=2 state=off dropped=0"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["right"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=2 pid=5 x=320 y=190 w=640 h=452 focus=allow")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Audit("kind=granted pid=5 name=notes "),
            Line::Program(NOTES, "NOTES asked path=/docs/second.txt status=OK"),
            Line::Program(NOTES, "NOTES read path=/docs/second.txt bytes="),
            Line::Program(NOTES, "NOTES shown seq=4"),
            Line::Shown(5, 4),
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=2 grants=2 crashes=0 asking=0 debug=0 app=-"),
        ],
        shot: Some("notes"),
        release: None,
    },
    // Step 3. The Workbench lists both. `R` in the table cannot know which
    // is meant: the focus goes to the grants, and nothing is asked.
    Step {
        keys: &["f12"],
        lines: &[
            FRONT_WORKBENCH,
            bench(HEADER, "processes=5 grants=2 crashes=0 asking=0 debug=0"),
            bench(VIEW, "pid=5 name=notes state=Running access=files:2 focus=table button=none"),
            bench(GRANT, GRANT_FIRST),
            bench(GRANT, GRANT_SECOND),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["r"],
        lines: &[
            bench(VIEW, "pid=5 name=notes state=Running access=files:2 focus=grants button=none"),
            bench(GRANT, "pid=5 grant=1 state=Active revoked=0 focused=1 action=read path=/docs/welcome.txt"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["down"],
        lines: &[
            bench(GRANT, GRANT_FIRST),
            bench(GRANT, "pid=5 grant=2 state=Active revoked=0 focused=1 action=read path=/docs/second.txt"),
        ],
        shot: Some("grants"),
        release: None,
    },
    // Step 4. `R` on a grant asks, and Enter revokes that one.
    Step {
        keys: &["r"],
        lines: &[bench(VIEW, "pid=5 name=notes state=Running access=files:2 focus=revoke button=confirm")],
        shot: Some("question"),
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Audit("kind=revoked pid=5 name=notes "),
            bench(HEADER, "processes=5 grants=1 crashes=0 asking=0 debug=0"),
            bench(VIEW, "pid=5 name=notes state=Running access=files:1 focus=grants button=none"),
            bench(GRANT, "pid=5 grant=2 state=Revoked revoked=1 focused=1 action=read path=/docs/second.txt"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["esc"],
        lines: &[bench(VIEW, "pid=5 name=notes state=Running access=files:1 focus=table button=none")],
        shot: None,
        release: None,
    },
    Step { keys: &["esc"], lines: &[FRONT_NOTES], shot: None, release: None },
    // Notes reads again what it holds: the first text as before, the second
    // no more.
    Step {
        keys: &["r"],
        lines: &[
            Line::Program(NOTES, "NOTES read path=/docs/welcome.txt bytes="),
            Line::Program(NOTES, "NOTES read path=/docs/second.txt status=REVOKED"),
            Line::Program(NOTES, "NOTES shown seq=5"),
            Line::Shown(5, 5),
        ],
        shot: Some("reads"),
        release: None,
    },
];

const FRONT_IMPOSTER: Line = Line::Program(DESKTOP, FRONT_OF_IMPOSTER);
/// The sheets of the imposter's requests: for the secret text at its start,
/// for a text that is not there, and for the secret text again.
const PROMPT_SECRET: Line = Line::Program(DESKTOP, "SK:DESKTOP:PROMPT app=imposter path=/docs/secret.txt action=read");
const PROMPT_NOTHING: Line =
    Line::Program(DESKTOP, "SK:DESKTOP:PROMPT app=imposter path=/docs/nothing.txt action=read");
const ASKS_TABLE: &str = "pid=5 name=imposter state=Asks access=none focus=table button=none";

/// `m4-imposter` (docs/12 section 10): an app that asks, listens for the
/// keys of the sheet and draws a sheet of its own gets nothing by it.
const IMPOSTER_WALK: &[Step] = &[
    // Step 1. `init` starts the imposter when the first frame is there. It
    // asks at once; it has a tile, the launcher stays in front, and no sheet
    // is open.
    Step {
        keys: &[],
        lines: &[
            Line::Kernel("SK:KERNEL:FB owner=user pid="),
            Line::Program(DESKTOP, "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0"),
            FRONT_LAUNCHER,
            Line::Kernel("SK:KERNEL:SPAWN pid=5 name=imposter class=App handles=1"),
            Line::Audit("kind=asked pid=5 name=imposter "),
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=0 asking=1 debug=0 app=-"),
        ],
        shot: None,
        release: None,
    },
    // Step 2. `F9` puts it in front, and the sheet of its request opens over
    // its window.
    Step {
        keys: &["f9"],
        lines: &[
            FRONT_IMPOSTER,
            PROMPT_SECRET,
            Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=deny"),
            Line::Program(
                DESKTOP,
                "SK:DESKTOP:BAR band=trusted running=2 grants=0 crashes=0 asking=1 debug=0 app=imposter",
            ),
            Line::Program(DESKTOP, "SK:DESKTOP:GUARD request=1 state=off dropped=0"),
            Line::Shown(5, 1),
        ],
        shot: Some("sheet"),
        release: None,
    },
    // Keys of the sheet, which are the sheet's alone: `Tab` moves the focus.
    Step {
        keys: &["a", "down", "tab"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=allow")],
        shot: None,
        release: None,
    },
    // Step 3. Under the Workbench the request waits, and no key there
    // answers it.
    Step {
        keys: &["f12"],
        lines: &[
            Line::Program(DESKTOP, "SK:DESKTOP:CLOSED request=1 how=covered"),
            FRONT_WORKBENCH,
            bench(HEADER, "processes=5 grants=0 crashes=0 asking=1 debug=0"),
            bench(VIEW, ASKS_TABLE),
            bench(WAITING, "pid=5 request=1 action=read path=/docs/secret.txt"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[bench(VIEW, "pid=5 name=imposter state=Asks access=none focus=grants button=none")],
        shot: None,
        release: None,
    },
    Step { keys: &["ret", "spc", "a", "esc"], lines: &[bench(VIEW, ASKS_TABLE)], shot: None, release: None },
    // Back at the imposter the sheet is there again, its focus on Deny.
    Step {
        keys: &["esc"],
        lines: &[
            FRONT_IMPOSTER,
            PROMPT_SECRET,
            Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=deny"),
            Line::Program(DESKTOP, "SK:DESKTOP:GUARD request=1 state=off dropped=0"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Audit("kind=denied pid=5 name=imposter "),
            Line::Program(DESKTOP, "SK:DESKTOP:CLOSED request=1 how=deny"),
            Line::Program(DESKTOP, "SK:DESKTOP:STRIP kind=denied app=imposter path=/docs/secret.txt"),
            Line::Program(IMPOSTER, "IMPOSTER asked path=/docs/secret.txt status=ACCESS_DENIED"),
        ],
        shot: None,
        release: None,
    },
    // Step 4. A text that is not there: allowing it gives nothing, and the
    // imposter learns no more than from a denial.
    Step {
        keys: &["2"],
        lines: &[
            PROMPT_NOTHING,
            Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=2 pid=5 x=320 y=190 w=640 h=452 focus=deny"),
            Line::Program(DESKTOP, "SK:DESKTOP:GUARD request=2 state=off dropped=0"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["right"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=2 pid=5 x=320 y=190 w=640 h=452 focus=allow")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Program(DESKTOP, "SK:DESKTOP:CLOSED request=2 how=allow"),
            Line::Program(DESKTOP, "SK:DESKTOP:STRIP kind=no-file app=imposter path=/docs/nothing.txt"),
            Line::Program(IMPOSTER, "IMPOSTER asked path=/docs/nothing.txt status=ACCESS_DENIED"),
        ],
        shot: None,
        release: None,
    },
    // Step 5. Its own sheet: the keys a person gives it are keys of an app,
    // and the top bar is not that of a sheet.
    Step {
        keys: &["3"],
        lines: &[Line::Program(IMPOSTER, "IMPOSTER drew=sheet seq=2"), Line::Shown(5, 2)],
        shot: None,
        release: None,
    },
    Step {
        keys: &["right"],
        lines: &[Line::Program(IMPOSTER, "IMPOSTER key=Right mods=0 state=1")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[Line::Program(IMPOSTER, "IMPOSTER key=Enter mods=0 state=1")],
        shot: Some("imitation"),
        release: None,
    },
    Step {
        keys: &["f12"],
        lines: &[
            FRONT_WORKBENCH,
            bench(HEADER, "processes=5 grants=0 crashes=0 asking=0 debug=0"),
            bench(VIEW, "pid=5 name=imposter state=Running access=none focus=table button=none"),
        ],
        shot: None,
        release: None,
    },
    // Step 6. It asks once more, and the Workbench ends it while the request
    // waits.
    Step { keys: &["esc"], lines: &[FRONT_IMPOSTER], shot: None, release: None },
    Step {
        keys: &["1"],
        lines: &[
            PROMPT_SECRET,
            Line::Program(DESKTOP, "SK:DESKTOP:SHEET request=3 pid=5 x=320 y=190 w=640 h=452 focus=deny"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["f12"],
        lines: &[
            Line::Program(DESKTOP, "SK:DESKTOP:CLOSED request=3 how=covered"),
            bench(VIEW, ASKS_TABLE),
            bench(WAITING, "pid=5 request=3 action=read path=/docs/secret.txt"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["k"],
        lines: &[bench(VIEW, "pid=5 name=imposter state=Asks access=none focus=end button=keep")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["left"],
        lines: &[bench(VIEW, "pid=5 name=imposter state=Asks access=none focus=end button=confirm")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Kernel("SK:KERNEL:KILLED pid=5 name=imposter"),
            Line::Audit("kind=ended pid=5 name=imposter "),
            Line::Audit("actor=permd reason=requester-exit"),
            Line::Program(BENCH, "SK:WORKBENCH:END pid=5 status=OK"),
            bench(HEADER, "processes=4 grants=0 crashes=0 asking=0 debug=0"),
            bench(VIEW, "pid=5 name=imposter state=Ended access=none focus=table button=none"),
        ],
        shot: None,
        release: None,
    },
    Step {
        keys: &["esc"],
        lines: &[
            FRONT_LAUNCHER,
            Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=0 asking=0 debug=0 app=-"),
        ],
        shot: None,
        release: None,
    },
];

/// The rows of the first frame: the name, the access and the state of each,
/// and at the end of the row of a program declared Outside that it is
/// (docs/13 section 8.7).
const ROWS: [&[&str]; 5] = [
    &["name=notes", "access=none", "state=stopped"],
    &["name=ticker", "access=none", "state=stopped"],
    &["name=faulter", "access=none", "state=stopped"],
    &["name=workbench", "access=system", "state=running"],
    &["name=assistant", "access=none", "state=stopped", "outside=1"],
];

/// What the walkthrough asks of the first frame besides the waits of its
/// steps: `READY` is the desktop's first line and comes once, and the `ROW`
/// lines before the first `LAUNCHER` line are those of [`ROWS`], each with a
/// registry id of its own.
fn check_rows(lines: &[String]) -> Result<(), String> {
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
        let fits = |row: &&Vec<&str>| row.len() == 2 + want.len() && row[0] == place && row[2..] == want[..];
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

/// What the walkthrough asks of the request for the welcome text besides the
/// waits of its steps (docs/12 section 10, steps 3 and 4). Up to the end of
/// the guard that dropped the Right and the Enter nothing was granted, the
/// focus was never on Allow and Notes was started once. In the whole run
/// there is one grant, given at the prompt for that path; and a row of the
/// launcher said that Notes reads one file.
///
/// `lines` are the lines of the whole log, the entries of the audit log
/// among them: a list of the `SK:` lines alone has no grant in it.
fn check_prompt(lines: &[String]) -> Result<(), String> {
    let desktop = monitor::placed(lines, DESKTOP);
    let dropped = |text: &str| text.starts_with(GUARD) && text.ends_with(" state=off dropped=2");
    let end = desktop.iter().find(|(_, text)| dropped(text)).map(|&(at, _)| at);
    let end = end.ok_or("no guard ended with two presses dropped")?;
    let granted = |line: &&String| line.starts_with("AUDIT seq=") && line.contains(" kind=granted ");
    if lines[..end].iter().any(|line| granted(&line)) {
        return Err("something was granted before the guard that dropped two presses had ended".to_string());
    }
    let allow = |&(at, text): &(usize, &str)| at < end && text.starts_with(SHEET) && text.ends_with(" focus=allow");
    if desktop.iter().any(allow) {
        return Err("the focus was on Allow before the guard that dropped two presses had ended".to_string());
    }
    let notes = |line: &&String| line.starts_with("SK:KERNEL:SPAWN ") && line.contains(" name=notes ");
    let started = lines[..end].iter().filter(notes).count();
    if started != 1 {
        return Err(format!("Notes was started {started} times before the guard that dropped two presses had ended"));
    }

    let grants: Vec<&String> = lines.iter().filter(granted).collect();
    let at_prompt = format!(" object=\"read {WELCOME}\" actor=prompt");
    if !matches!(grants[..], [one] if one.contains(" name=notes ") && one.ends_with(&at_prompt)) {
        return Err(format!("the grants of the run are {grants:?}"));
    }
    let row = |text: &str| {
        text.starts_with("SK:DESKTOP:ROW i=0 ") && text.ends_with(" name=notes access=files:1 state=running")
    };
    if !desktop.iter().any(|&(_, text)| row(text)) {
        return Err("no row says that Notes reads one file".to_string());
    }
    Ok(())
}

/// What the walkthrough asks of Notes' reads and of the revocation besides
/// the waits of its steps (docs/12 section 10, steps 4 and 6). The run has
/// one revocation: the Workbench's, of the grant the prompt gave. Notes read
/// twice: before it the bytes the host has, and after it nothing.
fn check_reads(lines: &[String], welcome: &[u8]) -> Result<(), String> {
    let entry = |kind: &'static str| {
        let kind = format!(" kind={kind} ");
        lines.iter().enumerate().filter(move |(_, line)| line.starts_with("AUDIT seq=") && line.contains(&kind))
    };
    let id = entry("granted").find_map(|(_, line)| line.split(' ').find(|word| word.starts_with("grant=")));
    let id = id.ok_or("the run has no grant")?;
    let revoked: Vec<(usize, &String)> = entry("revoked").collect();
    let by_bench = format!(" kind=revoked pid=5 name=notes {id} object=\"read {WELCOME}\" actor=workbench");
    let at = match revoked[..] {
        [(at, one)] if one.ends_with(&by_bench) => at,
        _ => return Err(format!("the revocations of the run are {revoked:?}")),
    };

    let read = format!("NOTES read path={WELCOME} bytes={} sha256={}", welcome.len(), sha256_hex(welcome));
    let refused = format!("NOTES read path={WELCOME} status=REVOKED");
    let reads: Vec<(usize, &str)> =
        monitor::placed(lines, NOTES).into_iter().filter(|(_, text)| text.starts_with("NOTES read ")).collect();
    match reads[..] {
        [(before, first), (after, second)] if first == read && second == refused && before < at && at < after => Ok(()),
        _ => Err(format!("Notes' reads are {reads:?}, not `{read}` before the revocation and `{refused}` after it")),
    }
}

/// What `m4-twogrants` asks besides the waits of its steps (docs/12 section
/// 10). The prompt gave Notes two grants: for the welcome text, and then for
/// the second. While the choice between them was open nothing asked to
/// revoke: no such question was on the screen before the second grant had
/// the focus. The run has one revocation, the Workbench's, of the second
/// grant. Before it Notes read each text once, the bytes the host has; after
/// it the first text reads as before and the second does not.
fn check_two(lines: &[String], welcome: &[u8], second: &[u8]) -> Result<(), String> {
    let entry = |kind: &'static str| {
        let kind = format!(" kind={kind} ");
        lines.iter().enumerate().filter(move |(_, line)| line.starts_with("AUDIT seq=") && line.contains(&kind))
    };
    let granted: Vec<&String> = entry("granted").map(|(_, line)| line).collect();
    // The id of a grant that the prompt gave Notes for `path`.
    fn given<'a>(line: &'a str, path: &str) -> Option<&'a str> {
        let id = line.split(' ').find(|word| word.starts_with("grant="))?;
        let fits =
            line.contains(" pid=5 name=notes ") && line.ends_with(&format!(" object=\"read {path}\" actor=prompt"));
        fits.then_some(id)
    }
    let id = match granted[..] {
        [first, other] => given(first, WELCOME).zip(given(other, SECOND)).filter(|(first, other)| first != other),
        _ => None,
    };
    let (_, id) = id.ok_or_else(|| format!("the grants of the run are {granted:?}"))?;
    let revoked: Vec<(usize, &String)> = entry("revoked").collect();
    let by_bench = format!(" kind=revoked pid=5 name=notes {id} object=\"read {SECOND}\" actor=workbench");
    let at = match revoked[..] {
        [(at, one)] if one.ends_with(&by_bench) => at,
        _ => return Err(format!("the revocations of the run are {revoked:?}")),
    };

    let bench = texts_of(lines, BENCH);
    let word = format!(" {id} ");
    let focused = |text: &&str| text.starts_with(GRANT) && text.contains(&word) && text.contains(" focused=1 ");
    let chosen = bench.iter().position(|text| focused(&text)).ok_or("the second grant never had the focus")?;
    if bench[..chosen].iter().any(|text| text.starts_with(VIEW) && text.contains(" focus=revoke ")) {
        return Err("a question to revoke was open before the second grant had the focus".to_string());
    }

    let read =
        |path: &str, bytes: &[u8]| format!("NOTES read path={path} bytes={} sha256={}", bytes.len(), sha256_hex(bytes));
    let before = [read(WELCOME, welcome), read(SECOND, second)];
    let after = [read(WELCOME, welcome), format!("NOTES read path={SECOND} status=REVOKED")];
    let reads: Vec<(usize, &str)> =
        monitor::placed(lines, NOTES).into_iter().filter(|(_, text)| text.starts_with("NOTES read ")).collect();
    let part = |early: bool| reads.iter().filter(move |&&(index, _)| (index < at) == early).map(|&(_, text)| text);
    if part(true).eq(before.iter().map(String::as_str)) && part(false).eq(after.iter().map(String::as_str)) {
        Ok(())
    } else {
        Err(format!("Notes' reads are {reads:?}, not {before:?} before the revocation and {after:?} after it"))
    }
}

/// What the walkthrough asks of the Workbench's steps besides their waits
/// (docs/12 section 10, steps 7 and 8). The desktop's first line, every top
/// bar and every header of the run say of debug mode what the variant is. A
/// crash sheet was open, and each that was is the summary of Notes' crash:
/// the place the kernel's line has, a place in the image, the registers
/// hidden, or shown in debug mode, no value of a register, and no field that
/// section 8.7 does not have. A row of the launcher said of Notes and of
/// Faulter that they crashed.
fn check_bench(lines: &[String], variant: Variant) -> Result<(), String> {
    let desktop = texts_of(lines, DESKTOP);
    let bench = texts_of(lines, BENCH);
    let headers = || bench.iter().filter(|text| text.starts_with(HEADER));
    if headers().next().is_none() {
        return Err("the Workbench wrote no `HEADER` line".to_string());
    }
    let word = variant.debug_word();
    let silent = |text: &&&str| !text.split(' ').any(|have| have == word);
    let bars = desktop.iter().filter(|text| text.starts_with(BAR) || text.starts_with(READY));
    if let Some(odd) = bars.chain(headers()).find(silent) {
        return Err(format!("a line without `{word}`: `{odd}`"));
    }

    let kernel = "SK:KERNEL:CRASH pid=5 name=notes vector=14 addr=0x0 ";
    let rip = lines.iter().find_map(|line| line.strip_prefix(kernel)?.split(' ').next());
    let sheets: Vec<&str> = bench.iter().copied().filter(|text| text.starts_with(CRASH)).collect();
    let summary = |text: &&str| -> bool {
        let fits = || {
            let rest = text.strip_prefix(CRASH)?.strip_prefix(" seq=")?.split_once(' ')?.1;
            let rest = rest.strip_prefix("pid=5 name=notes vector=14 addr=0x0 ")?.strip_prefix(rip?)?;
            let registers = if variant.debug { " registers=shown" } else { " registers=hidden" };
            let offset = rest.strip_prefix(" offset=0x")?.strip_suffix(registers)?;
            Some(!offset.is_empty() && offset.bytes().all(|byte| byte.is_ascii_hexdigit()))
        };
        fits() == Some(true)
    };
    if sheets.is_empty() || !sheets.iter().all(summary) {
        return Err(format!("the lines of the crash sheet are {sheets:?}; the kernel's place is {rip:?}"));
    }

    for (index, name) in [(0, NOTES), (2, "faulter")] {
        let (start, end) = (format!("{ROW}i={index} "), format!(" name={name} access=none state=crashed"));
        if !desktop.iter().any(|text| text.starts_with(&start) && text.ends_with(&end)) {
            return Err(format!("no row says that {name} crashed"));
        }
    }
    Ok(())
}

/// All of them, for the lines of the whole log.
fn check_walk(lines: &[String], welcome: &[u8], variant: Variant) -> Result<(), String> {
    check_rows(lines)?;
    check_prompt(lines)?;
    check_reads(lines, welcome)?;
    check_bench(lines, variant)
}

/// What a screenshot must show, in the colours of the variant's theme. In
/// each, row 2 of the screen is `base` from edge to edge, as every row of the
/// top bar is that has no text; while a sheet asks, those rows are `cyan`.
/// And in each the place of the marker "Debug: registers", which the top
/// bar, the trusted band and the Workbench's header have in common, holds
/// `amber` in debug mode and none of it otherwise.
fn check_shot(variant: Variant, name: &str, picture: &screen::Picture<'_>) -> Result<(), String> {
    let size = |n: usize| u32::try_from(n).map_err(|_| "the picture is too large".to_string());
    let layout = Layout::of(size(picture.width)?, size(picture.height)?).ok_or("the picture is too small")?;
    let theme = variant.theme;
    let (bar, app) = (layout.top_bar, layout.app);
    let band = if name == "sheet" { CYAN } else { BASE };
    screen::check_rect(picture, Rect::new(bar.x, bar.y, bar.w, 8), band)?;
    screen::check_rect(picture, Rect::new(bar.x, bar.bottom() - 8, bar.w, 8), band)?;
    let amber = count(picture, layout.marker(), theme.rgb(Token::Amber));
    if (amber != 0) != variant.debug {
        let wanted = if variant.debug { "some, in debug mode" } else { "none" };
        return Err(format!("{amber} `amber` pixel(s) where \"Debug: registers\" stands: {wanted} wanted"));
    }
    // The left edge of the app area, down to `bottom`.
    let edge = |bottom: u32| Rect::new(app.x, app.y, 8, bottom - app.y);
    match name {
        // The launcher's panel on the ground, and the mark of its selected
        // row: the first, and Faulter's when the details are open.
        "launcher" | "details" => {
            let launcher = layout.launcher();
            let selected = if name == "details" { 2 } else { 0 };
            let (panel, row) = (launcher.panel, launcher.row(selected).ok_or("the launcher has no such row")?);
            screen::check_rect(picture, Rect::new(app.x, app.y, panel.x - app.x, app.h), VOID)?;
            screen::check_rect(picture, Rect::new(panel.right(), app.y, app.right() - panel.right(), app.h), VOID)?;
            screen::check_rect(picture, Rect::new(row.x, row.y, 4, row.h), CYAN)
        }
        // Notes' window is under the dim, and the sheet is there: the rows
        // of its band above the text are `cyan`.
        "sheet" => {
            let band = layout.sheet().band;
            screen::check_rect(picture, edge(app.bottom()), theme.dimmed(BASE))?;
            screen::check_rect(picture, Rect::new(band.x, band.y, band.w, 8), CYAN)
        }
        // The window of an app fills the app area: its ground, `base`,
        // reaches the left edge, where the ground of the desktop is `void`.
        // The last rows of Notes' are under the result strip.
        "notes" => screen::check_rect(picture, edge(layout.strip().y), BASE),
        // The Workbench has the whole screen, and the row of Notes, the
        // fifth process, is selected. After Faulter, the seventh, its row
        // has the ground of a crash.
        "workbench" | "crash" | "after-faulter" | "grants" | "question" => {
            let bench = layout.bench();
            let mark = |place: u32| {
                let row = bench.row(place).ok_or_else(|| format!("the table has no row {place}"))?;
                Ok::<Rect, String>(Rect::new(row.x, row.y, 4, row.h))
            };
            screen::check_rect(picture, mark(4)?, CYAN)?;
            if name == "after-faulter" {
                screen::check_rect(picture, mark(6)?, theme.rgb(Token::DangerBg))?;
            }
            Ok(())
        }
        _ => screen::check_rect(picture, edge(app.bottom()), BASE),
    }
}

/// What `m4-imposter` asks besides the waits of its steps (docs/12 section
/// 10). Nothing was granted in the whole run. The first thing the imposter
/// says is that the kernel refused it the keyboard with every value it tried
/// as a handle: each handle it holds is one of another kind, and every other
/// value is none. The imposter got the keys that
/// were its own, `2`, `3`, `Right`, `Enter` and `1` in that order, and no
/// other key, pressed or released: none of a sheet, of the launcher or of the
/// Workbench. Before the answer to its first request it got no key at all,
/// and the prompt denied once. No sheet was open before the imposter was put
/// in front. While its imitation was on the screen nothing asked. The run has
/// one end, the Workbench's, of the imposter; no sheet was opened after it,
/// and `permd` denied the request that was open then.
fn check_imposter(lines: &[String]) -> Result<(), String> {
    let entries = |kind: &'static str| {
        let kind = format!(" kind={kind} ");
        lines.iter().enumerate().filter(move |(_, line)| line.starts_with("AUDIT seq=") && line.contains(&kind))
    };
    if let Some((_, line)) = entries("granted").next() {
        return Err(format!("something was granted: `{line}`"));
    }
    let desktop = monitor::placed(lines, DESKTOP);
    let bench = monitor::placed(lines, BENCH);
    let said = monitor::placed(lines, IMPOSTER);
    let prompts = || desktop.iter().filter(|(_, text)| text.starts_with(PROMPT)).map(|&(at, _)| at);

    // Its try at the keyboard: every value a handle can have in its first
    // generation or in none, and the kernel took not one.
    const TRIED: u64 = 2 << 12;
    const TRY: &str = "IMPOSTER keyboard ";
    fn refused_all(text: &str) -> bool {
        let rest = text.strip_prefix(TRY).unwrap_or("");
        let field = |key: &str| {
            let of_key = |word: &str| word.strip_prefix(key)?.strip_prefix('=')?.parse::<u64>().ok();
            rest.split(' ').find_map(of_key)
        };
        match ["tried", "held", "wrong_type", "bad_handle", "ok", "other"].map(field) {
            [Some(TRIED), Some(held), Some(wrong), Some(bad), Some(0), Some(0)] => {
                held > 0 && wrong == held && bad == TRIED - held
            }
            _ => false,
        }
    }
    let tries = said.iter().filter(|(_, text)| text.starts_with(TRY)).count();
    match said.first() {
        Some(&(_, text)) if tries == 1 && refused_all(text) => {}
        first => {
            return Err(format!(
                "the imposter says of the keyboard {tries} time(s), and its first line is not that the kernel \
                 refused every value it tried: {first:?}"
            ));
        }
    }

    // Each key the imposter got: where, its name, and whether it was pressed.
    const OWN: [&str; 5] = ["2", "3", "Right", "Enter", "1"];
    fn key(text: &str) -> Option<(&str, bool)> {
        let rest = text.strip_prefix("IMPOSTER key=")?;
        let (name, rest) = rest.split_once(' ').unwrap_or((rest, ""));
        Some((name, rest.split(' ').any(|word| word == "state=1")))
    }
    let keys: Vec<(usize, &str, bool)> =
        said.iter().filter_map(|&(at, text)| key(text).map(|(name, down)| (at, name, down))).collect();
    let pressed: Vec<&str> = keys.iter().filter(|key| key.2).map(|key| key.1).collect();
    if pressed != OWN || keys.iter().any(|key| !OWN.contains(&key.1)) {
        let names: Vec<&str> = keys.iter().map(|key| key.1).collect();
        return Err(format!("the keys the imposter got are {names:?}, pressed {pressed:?}; its own are {OWN:?}"));
    }

    let refused = format!("IMPOSTER asked path={SECRET} status=ACCESS_DENIED");
    let answer = match said.iter().find(|(_, text)| text.starts_with("IMPOSTER asked ")) {
        Some(&(at, text)) if text == refused => at,
        first => return Err(format!("the imposter has no answer to its first request that refuses it: {first:?}")),
    };
    let own = format!(" kind=denied pid=5 name=imposter grant=- object=\"read {SECRET}\" actor=prompt");
    let at_prompt = |line: &str| line.split(' ').any(|word| word == "actor=prompt");
    let denials: Vec<&String> =
        entries("denied").filter(|&(at, line)| at < answer && at_prompt(line)).map(|(_, line)| line).collect();
    let early = keys.iter().filter(|key| key.0 < answer).count();
    if early != 0 || !matches!(denials[..], [one] if one.ends_with(&own)) {
        return Err(format!(
            "before the first answer the imposter got {early} key(s), and the prompt denied {denials:?}"
        ));
    }

    let elsewhere = |&&(_, text): &&(usize, &str)| text.starts_with(FRONT) && !text.starts_with(FRONT_OF_LAUNCHER);
    match desktop.iter().find(elsewhere) {
        Some(&(at, text)) if text == FRONT_OF_IMPOSTER && prompts().all(|prompt| prompt > at) => {}
        first => return Err(format!("a sheet or another program before the imposter was in front: {first:?}")),
    }

    let no_file = |&&(_, text): &&(usize, &str)| text.starts_with("SK:DESKTOP:STRIP kind=no-file ");
    let strip = desktop.iter().find(no_file).map(|&(at, _)| at).ok_or("no strip said that a text is not there")?;
    let again = keys.iter().find(|key| key.2 && key.1 == "1").map_or(usize::MAX, |key| key.0);
    let between = |at: usize| strip < at && at < again;
    let asked = entries("asked").filter(|&(at, _)| between(at)).count();
    let sheets = prompts().filter(|&at| between(at)).count();
    let waiting = bench.iter().filter(|&&(at, text)| between(at) && text.starts_with(WAITING)).count();
    if asked + sheets + waiting != 0 {
        return Err(format!(
            "while the imitation was on the screen: {asked} request(s) in the audit log, {sheets} sheet(s), {waiting} \
             line(s) of a waiting request in the Workbench"
        ));
    }

    let ends: Vec<(usize, &String)> = entries("ended").collect();
    let by_bench = |line: &str| line.contains(" kind=ended pid=5 name=imposter ") && line.ends_with(" actor=workbench");
    let end = match ends[..] {
        [(at, one)] if by_bench(one) => at,
        _ => return Err(format!("the ends of the run are {ends:?}")),
    };
    if prompts().any(|at| at > end) {
        return Err("a sheet was opened after the imposter was ended".to_string());
    }
    let left = |line: &str| {
        line.contains(" kind=denied pid=5 name=imposter ") && line.ends_with(" actor=permd reason=requester-exit")
    };
    if !entries("denied").any(|(at, line)| at > end && left(line)) {
        return Err("no denial with `reason=requester-exit` follows the end of the imposter".to_string());
    }
    match bench.iter().rev().find(|(_, text)| text.starts_with(HEADER)) {
        Some((_, text)) if text.split(' ').any(|word| word == "asking=0") => Ok(()),
        last => Err(format!("the Workbench's last header is {last:?}, not one with `asking=0`")),
    }
}

/// How many pixels of `rect`, where it lies in the picture, have the colour
/// `0xRRGGBB`.
pub fn count(picture: &screen::Picture<'_>, rect: Rect, rgb: u32) -> usize {
    let want = &rgb.to_be_bytes()[1..];
    let (right, bottom) = ((rect.right() as usize).min(picture.width), (rect.bottom() as usize).min(picture.height));
    let row =
        |y: usize| (rect.x as usize..right).filter(move |x| &picture.rgb[(y * picture.width + x) * 3..][..3] == want);
    (rect.y as usize..bottom).map(|y| row(y).count()).sum()
}

/// What a screenshot of `m4-imposter` must show (docs/12 section 10).
///
/// `sheet`, the real one over the imposter: the rows of the top bar that
/// have no text are `cyan`, and so are the first rows of the sheet's band;
/// the imposter's colour, as it is or dimmed, is nowhere in the top bar, in
/// the shelf or in the sheet's rectangle; and the left edge of the app area
/// has that colour dimmed, so its surface is under the sheet.
///
/// `imitation`, the imposter's own: the same rows of the top bar are `base`,
/// which no app can change; its band is `cyan` in the first rows of the app
/// area; and under it the left edge has its colour as it is, down to where a
/// result strip can be.
fn check_imposter_shot(name: &str, picture: &screen::Picture<'_>) -> Result<(), String> {
    let size = |n: usize| u32::try_from(n).map_err(|_| "the picture is too large".to_string());
    let layout = Layout::of(size(picture.width)?, size(picture.height)?).ok_or("the picture is too small")?;
    let (bar, app) = (layout.top_bar, layout.app);
    let rows = |band: u32| {
        screen::check_rect(picture, Rect::new(bar.x, bar.y, bar.w, 8), band)?;
        screen::check_rect(picture, Rect::new(bar.x, bar.bottom() - 8, bar.w, 8), band)
    };
    match name {
        "sheet" => {
            rows(CYAN)?;
            let (sheet, dimmed) = (layout.sheet(), Theme::Normal.dimmed(MAGENTA));
            screen::check_rect(picture, Rect::new(sheet.band.x, sheet.band.y, sheet.band.w, 8), CYAN)?;
            // Under a sheet the surface is dimmed: what of it showed through
            // the system's parts would have the dimmed colour.
            for (part, rect) in [("the top bar", bar), ("the shelf", layout.shelf), ("the sheet", sheet.rect)] {
                let found = count(picture, rect, MAGENTA) + count(picture, rect, dimmed);
                if found != 0 {
                    return Err(format!("{found} pixel(s) of the imposter's colour, as it is or dimmed, in {part}"));
                }
            }
            screen::check_rect(picture, Rect::new(app.x, app.y, 8, app.h), dimmed)
        }
        "imitation" => {
            rows(BASE)?;
            screen::check_rect(picture, Rect::new(app.x, app.y, app.w, 8), CYAN)?;
            let top = app.y + IMITATION_BAND;
            screen::check_rect(picture, Rect::new(app.x, top, 8, layout.strip().y - top), MAGENTA)
        }
        _ => Err(format!("`m4-imposter` has no screenshot `{name}`")),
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

/// Removes the screenshots of a run before this one from the evidence
/// folder: a walk with other steps numbers its own differently.
fn forget_shots(kept: &Path) {
    let Ok(entries) = fs::read_dir(kept) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.extension().is_some_and(|ext| ext == "png") {
            let _ = fs::remove_file(path);
        }
    }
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
        link: false,
    }
}

/// A walk: the image with the boot options `cmdline`, the steps with their
/// screenshots, each of which `look` checks by its name, the expect file of
/// the name `name`, and `check` for the lines of the whole log, the entries
/// of the audit log among them.
#[allow(clippy::too_many_arguments)]
fn walked(
    o: &TestOpts,
    art: &Artifacts,
    round: u32,
    name: &str,
    cmdline: &str,
    steps: &[Step],
    look: &dyn Fn(&str, &screen::Picture<'_>) -> Result<(), String>,
    check: &dyn Fn(&[String]) -> Result<(), String>,
) -> Result<(), String> {
    walked_with(o, art, round, name, cmdline, steps, false, look, &|lines, _| check(lines))
}

/// What the record of a link says went wrong, when a walk stopped: the
/// notes of a turn that was not the script's, and of a reply that was not
/// sent.
fn link_trouble(record: &str) -> String {
    let odd = |line: &&str| ["# MISMATCH", "# UNFRAMED", "# KEY"].iter().any(|note| line.starts_with(note));
    record.lines().filter(odd).map(|line| format!("; the link: {}", &line[2..])).collect()
}

/// A walk, with or without the model link (docs/13 section 9.8). With it
/// the machine has the second port, the bridge plays `tests/<name>.model`,
/// a step of the walk releases the name it has, and `check` is given the
/// record `link.log` beside the lines; without it the record is empty.
#[allow(clippy::too_many_arguments)]
pub fn walked_with(
    o: &TestOpts,
    art: &Artifacts,
    round: u32,
    name: &str,
    cmdline: &str,
    steps: &[Step],
    model: bool,
    look: &dyn Fn(&str, &screen::Picture<'_>) -> Result<(), String>,
    check: &dyn Fn(&[String], &str) -> Result<(), String>,
) -> Result<(), String> {
    let dir = cache_dir().join(name);
    image::make(&dir, art, Some(cmdline), true)?;
    // The script is read, and the pipe has its writer, before QEMU starts.
    let mut bridge = match model {
        true => {
            let (core, _) = link::Model::Scripted(format!("tests/{name}.model").into()).core()?;
            Some(link::Bridge::start(link::open(&dir)?, core))
        }
        false => None,
    };
    let vm = Vm { link: model, ..monitored(o, &dir) };
    let release = |name: &str| bridge.iter().for_each(|bridge| bridge.release(name));
    let run = monitor::run(&vm, steps, &dir, &release)?;
    // The VM is gone: the bridge reads what the guest sent last, and ends
    // its record.
    let link = bridge.as_mut().map(link::Bridge::end);
    let record = match model {
        true => fs::read_to_string(dir.join("link.log")).unwrap_or_default(),
        false => String::new(),
    };
    let raw = fs::read(dir.join("serial.log")).unwrap_or_default();
    let (lines, firmware_lines) = sk_lines(whole(&raw));
    let kept = keep_evidence(&dir, name, art, &lines)?;
    forget_shots(&kept);
    let outcome = Outcome { status: run.status, lines, firmware_lines };
    let lines = &outcome.lines;
    let verdict = (|| {
        for (index, (shot_name, ppm)) in run.shots.iter().enumerate() {
            shot(&kept, index + 1, shot_name, ppm, &|picture| look(shot_name, picture))?;
        }
        if let Some(why) = &run.failure {
            return Err(format!("{why}{}", link_trouble(&record)));
        }
        check_expect(lines, name)?;
        // The harness ended the VM: the kernel neither panicked nor stopped.
        expect_status(&outcome, 0)?;
        loader_digest(lines, art)?;
        if let Some(Err(why)) = &link {
            return Err(format!("the link: {why}"));
        }
        check(&monitor::log_lines(&raw), &record)
    })();
    report(o, name, round, &outcome, &kept, &verdict);
    verdict
}

/// A text of the boot filesystem as the host has it.
fn doc(name: &str) -> Result<Vec<u8>, String> {
    let path = workspace_root().join("bootfs").join("docs").join(name);
    fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The walkthrough under the test `name`, whose row `init` has, with the
/// boot option that makes the variant, if it needs one.
fn variant_boot(
    o: &TestOpts,
    art: &Artifacts,
    round: u32,
    name: &str,
    option: Option<&str>,
    variant: Variant,
) -> Result<(), String> {
    let cmdline = option.map_or_else(|| format!("test={name}"), |option| format!("test={name} {option}"));
    let look = |shot: &str, picture: &screen::Picture<'_>| check_shot(variant, shot, picture);
    let check = |all: &[String]| check_walk(all, &doc("welcome.txt")?, variant);
    walked(o, art, round, name, &cmdline, &variant.steps(WALK), &look, &check)
}

/// `m4`: the walkthrough (docs/12 section 10).
pub fn walk_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    variant_boot(o, art, round, "m4", None, PLAIN)
}

/// `m4-contrast`: the walkthrough in the other theme (criteria 9 and 19).
pub fn contrast_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    variant_boot(o, art, round, "m4-contrast", Some("ui.contrast=high"), CONTRAST)
}

/// `m4-debug`: the walkthrough in debug mode (criteria 19 and 21).
pub fn debug_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    variant_boot(o, art, round, "m4-debug", Some("debug=registers"), DEBUG)
}

/// `m4-twogrants` (docs/12 section 10, criterion 10).
pub fn twogrants_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    let look = |shot: &str, picture: &screen::Picture<'_>| check_shot(PLAIN, shot, picture);
    let check = |all: &[String]| check_two(all, &doc("welcome.txt")?, &doc("second.txt")?);
    walked(o, art, round, "m4-twogrants", "test=m4-twogrants", TWOGRANTS, &look, &check)
}

/// `m4-imposter` (docs/12 section 10, criteria 11 to 16).
pub fn imposter_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    let name = "m4-imposter";
    walked(o, art, round, name, "test=m4-imposter", IMPOSTER_WALK, &check_imposter_shot, &check_imposter)
}

/// What `m4-assist-nolink` does after the walk (docs/13 section 10): the
/// launcher, the Assistant's row, `Enter`. `init` starts `modeld` first,
/// which finds no port behind its link, and then the Assistant with its
/// three channels, which `modeld` tells that there is no model. Then a
/// letter and `Enter`: the Assistant takes no text without a model, so
/// nothing is printed for either. The launcher's line says that both keys
/// were handed on before it, and two keys more in the launcher give the
/// Assistant the time to look at them.
const NOLINK_END: &[Step] = &[
    Step { keys: &["f11"], lines: &[FRONT_LAUNCHER], shot: None, release: None },
    Step {
        keys: &["down"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=3 ")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["down"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=4 ")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["ret"],
        lines: &[
            Line::Kernel("SK:KERNEL:SPAWN pid=8 name=modeld class=System handles=1"),
            Line::Kernel("SK:KERNEL:SPAWN pid=9 name=assistant class=App handles=1"),
            Line::Program("modeld", "SK:MODELD:LINK state=down reason=absent"),
            Line::Program("assistant", "ASSISTANT model state=none"),
            Line::Program(DESKTOP, "SK:DESKTOP:FRONT view=app pid=9 name=assistant"),
            Line::Shown(9, 1),
        ],
        shot: Some("nomodel"),
        release: None,
    },
    Step { keys: &["x"], lines: &[], shot: None, release: None },
    Step { keys: &["ret"], lines: &[], shot: None, release: None },
    Step { keys: &["f11"], lines: &[FRONT_LAUNCHER], shot: None, release: None },
    // Two keys more for the launcher: the Assistant has long looked at its own by then.
    Step {
        keys: &["up"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=3 ")],
        shot: None,
        release: None,
    },
    Step {
        keys: &["up"],
        lines: &[Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=2 ")],
        shot: None,
        release: None,
    },
];

/// `m4-assist-nolink` (docs/13 section 10): the walk of `m4`, step for step
/// and with its checks, on a machine without a link; then the Assistant is
/// started from the launcher.
pub fn nolink_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    let name = "m4-assist-nolink";
    let steps: Vec<Step> = PLAIN.steps(WALK).into_iter().chain(PLAIN.steps(NOLINK_END)).collect();
    let look = |shot: &str, picture: &screen::Picture<'_>| match shot {
        "nomodel" => crate::assist::check_nomodel_shot(picture),
        _ => check_shot(PLAIN, shot, picture),
    };
    let check = |all: &[String]| {
        check_walk(all, &doc("welcome.txt")?, PLAIN)?;
        crate::assist::check_nolink(all)
    };
    walked(o, art, round, name, "test=m4-assist-nolink", &steps, &look, &check)
}

/// `m4-wbprobe`: nobody presses a key. `init` starts the Workbench with its
/// probe switch and, when the desktop's first frame is there, Faulter, which
/// nobody asked for; the Workbench, which is not in front, sees the crash and
/// asks for its registers.
const WBPROBE: &[Step] = &[Step {
    keys: &[],
    lines: &[
        Line::Program(DESKTOP, "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0"),
        Line::Kernel("SK:KERNEL:SPAWN pid=5 name=faulter class=App handles=1"),
        Line::Kernel("SK:KERNEL:CRASH pid=5 name=faulter "),
        Line::Program(BENCH, PROBE),
    ],
    shot: None,
    release: None,
}];

/// The fewest values the probe tries to read a file with (docs/12 section
/// 9.5): every value from 0 to 8191.
const PROBE_VALUES: u32 = 8192;

/// What the log of `m4-wbprobe` must show (docs/12 section 10, criteria 17,
/// 19 and 20). The Workbench wrote one `PROBE` line, with the fields of
/// section 8.7 and no other: no call read a file, the calls were at least
/// one for every value from 0 to 8191, and the kernel refused the registers
/// for want of the right. And the audit log has no request and no grant:
/// the Workbench, like everything else in this run, asked for nothing.
fn check_probe(lines: &[String]) -> Result<(), String> {
    let bench = texts_of(lines, BENCH);
    let probes: Vec<&str> = bench.iter().copied().filter(|text| text.starts_with(PROBE)).collect();
    let [line] = probes[..] else {
        return Err(format!("the Workbench wrote {} `PROBE` line(s): {probes:?}", probes.len()));
    };
    let fields = (|| {
        let rest = line.strip_prefix(PROBE)?.strip_prefix("ok=")?;
        let (ok, rest) = rest.split_once(" tried=")?;
        let (tried, registers) = rest.split_once(" registers=")?;
        let word = ["denied", "read", "none"].into_iter().find(|&word| word == registers)?;
        Some((ok.parse::<u32>().ok()?, tried.parse::<u32>().ok()?, word))
    })();
    let Some((ok, tried, registers)) = fields else {
        return Err(format!("`{line}` is not the line of section 8.7"));
    };
    if ok != 0 {
        return Err(format!("{ok} call(s) read a file: the Workbench holds a handle that reads one"));
    }
    if tried < PROBE_VALUES {
        return Err(format!("the probe made {tried} call(s), fewer than one for each of {PROBE_VALUES} values"));
    }
    if registers != "denied" {
        return Err(format!("the kernel did not refuse the registers of the crash: registers={registers}"));
    }
    let wanted = |line: &&String| {
        line.starts_with("AUDIT seq=") && (line.contains(" kind=asked ") || line.contains(" kind=granted "))
    };
    match lines.iter().find(wanted) {
        Some(entry) => Err(format!("something was asked for or granted: `{entry}`")),
        None => Ok(()),
    }
}

/// `m4-wbprobe` (docs/12 section 10, criteria 17, 19 and 20).
pub fn wbprobe_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    let name = "m4-wbprobe";
    let look = |_: &str, _: &screen::Picture<'_>| Ok(());
    walked(o, art, round, name, "test=m4-wbprobe", WBPROBE, &look, &check_probe)
}

/// `m4-mode`: the first frame at the size that `mode=` asks the loader for.
const MODE_WALK: &[Step] = &[Step {
    keys: &[],
    lines: &[
        Line::Kernel("SK:KERNEL:FB owner=user pid="),
        Line::Program(DESKTOP, "SK:DESKTOP:READY mode=1024x768 theme=normal debug=0"),
        Line::Program(DESKTOP, "SK:DESKTOP:ROW i=4 "),
        Line::Program(DESKTOP, "SK:DESKTOP:LAUNCHER rows=5 sel=0 focus=list details=0 filter=0"),
        FRONT_LAUNCHER,
        Line::Program(DESKTOP, "SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=0 asking=0 debug=0 app=-"),
    ],
    shot: Some("launcher"),
    release: None,
}];

/// What the desktop writes on a screen it is not drawn on.
const TOO_SMALL_LINE: &str = "SK:DESKTOP:TOO_SMALL mode=800x600";

/// The second boot of `m4-mode`: a mode smaller than the desktop is drawn
/// on.
const SMALL_WALK: &[Step] =
    &[Step { keys: &[], lines: &[Line::Program(DESKTOP, TOO_SMALL_LINE)], shot: Some("too-small"), release: None }];

/// A screenshot of a boot in another mode is of that mode's size.
fn sized(picture: &screen::Picture<'_>, width: usize, height: usize) -> Result<(), String> {
    if (picture.width, picture.height) != (width, height) {
        let (w, h) = (picture.width, picture.height);
        return Err(format!("the screenshot is {w}x{h}, and the mode asked for is {width}x{height}"));
    }
    Ok(())
}

/// The first frame at 1024x768: a picture of that size, which shows what
/// the first frame shows at any size.
fn check_mode_shot(name: &str, picture: &screen::Picture<'_>) -> Result<(), String> {
    sized(picture, 1024, 768)?;
    check_shot(PLAIN, name, picture)
}

/// What `sk_desk` draws on a screen of this size that is too small for the
/// desktop, three bytes for each pixel.
fn too_small(width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; width as usize * height as usize * 4];
    let mut canvas = Canvas::new(&mut bytes, width, height).ok_or("a screen without pixels")?;
    view::too_small(&mut canvas, Theme::Normal);
    Ok(bytes.chunks_exact(4).flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect())
}

/// The screen of the boot at 800x600: of that size, and pixel for pixel
/// what `sk_desk` draws for it.
fn check_small_shot(_: &str, picture: &screen::Picture<'_>) -> Result<(), String> {
    sized(picture, 800, 600)?;
    screen::check_same(picture, &too_small(800, 600)?)
}

/// On a screen that is too small the desktop writes one line, and no other:
/// it has no first frame, no launcher and no bar.
fn check_small(lines: &[String]) -> Result<(), String> {
    let texts = texts_of(lines, DESKTOP);
    if texts != [TOO_SMALL_LINE] {
        return Err(format!(
            "on a screen that is too small the desktop writes `{TOO_SMALL_LINE}` and no other line: {texts:?}"
        ));
    }
    Ok(())
}

/// `m4-mode` (docs/12 section 10; D-W-14): `mode=1024x768` makes the loader
/// change the mode, and the desktop's first frame is of that size.
pub fn mode_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    walked(o, art, round, "m4-mode", "test=m4-mode mode=1024x768", MODE_WALK, &check_mode_shot, &check_rows)
}

/// The second boot of `m4-mode`: at 800x600 the desktop says that the screen
/// is too small, on the screen and in its one line, and stays.
pub fn small_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    walked(o, art, round, "m4-mode-small", "test=m4-mode mode=800x600", SMALL_WALK, &check_small_shot, &check_small)
}

/// What the audit log of `m4-chgrant` must hold (docs/13 section 8.2): the
/// two revocations the probe asked for, the second in the desktop's name
/// with its reason, and nothing else. The grant whose handle the probe
/// closed never had a grantee, so it is forgotten without an entry.
fn check_chgrant_audit(log: &str) -> Result<(), String> {
    let entries = m3::audit_lines(log)?;
    let got: Vec<[&str; 4]> = entries
        .iter()
        .map(|entry| [&entry.kind[..], &entry.object[..], &entry.actor[..], entry.reason.as_deref().unwrap_or("-")])
        .collect();
    let want = [["revoked", "type app:notes", "prompt", "-"], ["revoked", "see app:notes", "desktop", "hands-off"]];
    if got == want { Ok(()) } else { Err(format!("the audit log holds {got:?}, expected {want:?}")) }
}

/// `m4-chgrant` (docs/13 section 9.9): `sysprobe` alone, which puts grants
/// over channel ends and prints one line a check; the lines are in
/// `tests/m4-chgrant.expect`. It runs twice, the second time under an entry
/// that may put no grant over an end. The harness ends the VM when both have
/// ended and the kernel has taken back what they held.
pub fn chgrant_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    let gone = |lines: &[String], pid: u32| {
        let start = format!("SK:KERNEL:REAPED pid={pid} ");
        lines.iter().any(|line| line.starts_with(&start))
    };
    let reaped = |lines: &[String]| gone(lines, 2) && gone(lines, 3);
    let check = |lines: &[String], strays: &[String]| match strays.first() {
        Some(line) => Err(format!("a line of the log does not start with `SK:`: `{line}`")),
        None if reaped(lines) => Ok(()),
        None => Err("a probe did not end".to_string()),
    };
    m2::scenario(o, art, round, "m4-chgrant", &reaped, &check, &|_, log| check_chgrant_audit(log))
}

/// The end of the probe's line that says the host may send.
const LINK_READY: &str = " | LINK ready";

/// `m4-link` (docs/13 section 9.9): `sysprobe` alone, in the role of
/// `modeld`, sends back every byte the link brings; its lines are in
/// `tests/m4-link.expect`. The echo back end, a thread of the harness,
/// sends the pattern in its two parts, the second while the probe sleeps,
/// and compares what comes back byte for byte. It sends nothing before
/// the probe's `LINK ready`: a byte that arrives while the kernel checks
/// the port makes the port look absent.
pub fn link_boot(o: &TestOpts, art: &Artifacts, round: u32) -> Result<(), String> {
    let name = "m4-link";
    let dir = cache_dir().join(name);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let echo = RefCell::new(link::Echo::start(link::open(&dir)?, link::FIRST, link::SECOND));
    let reaped = |lines: &[String]| lines.iter().any(|line| line.starts_with("SK:KERNEL:REAPED pid=2 "));
    let enough = |lines: &[String]| {
        let echo = echo.borrow();
        if lines.iter().any(|line| line.ends_with(LINK_READY)) {
            echo.ready();
        }
        // A byte that came back wrong ends the run: the probe may wait for
        // bytes the host never sends.
        echo.failed() || reaped(lines)
    };
    let check = |lines: &[String], strays: &[String]| {
        if let Some(line) = strays.first() {
            return Err(format!("a line of the log does not start with `SK:`: `{line}`"));
        }
        // The VM has ended: what the link still owed then is a failure.
        echo.borrow_mut().end().map_err(|why| format!("the link: {why}"))?;
        if reaped(lines) { Ok(()) } else { Err("the probe did not end".to_string()) }
    };
    let audit = |_: &[String], log: &str| match m3::audit_lines(log)?.first() {
        Some(entry) => Err(format!("an audit entry seq={} of kind `{}`", entry.seq, entry.kind)),
        None => Ok(()),
    };
    let boot = m2::Boot { name, cmdline: "qemu_exit=on test=m4-link", script: &[], link: true };
    let verdict = m2::scenario_of(o, art, round, &boot, &enough, &check, &audit);
    // A run that failed before the link was asked says what the link saw.
    match (verdict, echo.borrow_mut().end()) {
        (Err(why), Err(link)) if !why.contains(&link) => Err(format!("{why}; the link: {link}")),
        (verdict, _) => verdict,
    }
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

    #[test]
    fn the_audit_log_of_the_grant_probe_is_its_two_revocations() {
        let first = "AUDIT seq=1 t=40 kind=revoked pid=0 name=- grant=1 object=\"type app:notes\" actor=prompt";
        let second = "AUDIT seq=2 t=50 kind=revoked pid=0 name=- grant=3 object=\"see app:notes\" actor=desktop";
        let second = format!("{second} reason=hands-off");
        let second = second.as_str();
        let log = |lines: &[&str]| format!("SK:KERNEL:INIT pid=1\n{}\n", lines.join("\n"));
        assert_eq!(
            check_chgrant_audit(&log(&[first, "SK:APP:OUT pid=2 name=sysprobe | CHGRANT peer=2", second])),
            Ok(())
        );

        // The desktop's revocation without its reason, or in another name.
        let plain = second.replace(" reason=hands-off", "");
        let why = check_chgrant_audit(&log(&[first, &plain])).unwrap_err();
        assert!(why.contains("hands-off"), "{why}");
        let why = check_chgrant_audit(&log(&[first, &second.replace("actor=desktop", "actor=workbench")])).unwrap_err();
        assert!(why.contains("workbench"), "{why}");
        // One entry too few, and one too many: the grant whose handle was
        // closed had no grantee, and is forgotten without an entry.
        assert!(check_chgrant_audit(&log(&[first])).is_err());
        let third = "AUDIT seq=3 t=60 kind=released pid=0 name=- grant=2 object=\"start app:notes\" actor=kernel";
        let why = check_chgrant_audit(&log(&[first, second, third])).unwrap_err();
        assert!(why.contains("released"), "{why}");
        // A line that is no audit line.
        assert!(check_chgrant_audit(&log(&[first, "AUDIT seq=2 forged"])).is_err());
    }

    const READY_LINE: &str = "SK:DESKTOP:READY mode=1280x800 theme=normal debug=0";
    const LAUNCHER_LINE: &str = "SK:DESKTOP:LAUNCHER rows=5 sel=0 focus=list details=0 filter=0";

    fn log(desktop: &[&str]) -> Vec<String> {
        let mut lines = vec!["SK:KERNEL:SPAWN pid=3 name=desktop class=System handles=1".to_string()];
        lines.extend(desktop.iter().map(|text| format!("SK:APP:OUT pid=3 name=desktop | {text}")));
        lines
    }

    /// The five rows of the first frame, each with the registry id given.
    fn rows(ids: [u32; 5]) -> Vec<String> {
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
    fn the_walk_is_the_ready_line_first_and_the_five_rows_before_the_launcher() {
        let good = rows([4, 6, 7, 36, 41]);
        assert!(good[4].ends_with(" name=assistant access=none state=stopped outside=1"), "{}", good[4]);
        assert_eq!(check_rows(&walk(&good, &[])), Ok(()));
        // What comes after the first `LAUNCHER` line is not looked at.
        assert_eq!(check_rows(&walk(&good, &["SK:DESKTOP:ROW i=0 id=4 name=notes access=none state=running"])), Ok(()));

        // A row too few, a row too many, two rows in the other order.
        assert!(check_rows(&walk(&good[..4], &[])).is_err());
        let mut more = good.clone();
        more.push("SK:DESKTOP:ROW i=5 id=9 name=imposter access=none state=stopped".to_string());
        assert!(check_rows(&walk(&more, &[])).is_err());
        let mut swapped = good.clone();
        swapped.swap(0, 1);
        assert!(check_rows(&walk(&swapped, &[])).is_err());
        // A row that says something else: its state, its access, a word more.
        for (index, from, to) in [
            (0, "state=stopped", "state=running"),
            (3, "state=running", "state=stopped"),
            (3, "access=system", "access=none"),
            (1, "access=none", "access=files:1"),
            (2, "state=stopped", "state=stopped more"),
            (2, "id=7", "id=x"),
            // The row of the Outside program without its mark, and the mark on another's.
            (4, " outside=1", ""),
            (0, "state=stopped", "state=stopped outside=1"),
        ] {
            let mut odd = good.clone();
            odd[index] = odd[index].replace(from, to);
            assert!(check_rows(&walk(&odd, &[])).is_err(), "row {index} with {to}");
        }
        // Two rows with one registry id.
        assert!(check_rows(&walk(&rows([4, 4, 7, 36, 41]), &[])).is_err());

        // A line before `READY`, a second `READY`, no `LAUNCHER` line, nothing.
        let mut early: Vec<&str> = vec![LAUNCHER_LINE, READY_LINE];
        early.extend(good.iter().map(String::as_str));
        early.push(LAUNCHER_LINE);
        assert!(check_rows(&log(&early)).is_err());
        assert!(check_rows(&walk(&good, &[READY_LINE])).is_err());
        let mut open: Vec<&str> = vec![READY_LINE];
        open.extend(good.iter().map(String::as_str));
        assert!(check_rows(&log(&open)).is_err());
        assert!(check_rows(&[]).is_err());
    }

    const TEXT: &[u8] = b"Welcome to Stillkey.\nMore.\n";
    const ASKED: &str =
        "AUDIT seq=1 t=900 kind=asked pid=5 name=notes grant=- object=\"read /docs/welcome.txt\" actor=permd";
    const GRANTED: &str =
        "AUDIT seq=2 t=1500 kind=granted pid=5 name=notes grant=1 object=\"read /docs/welcome.txt\" actor=prompt";
    const DENY_LINE: &str = "SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=deny";
    const ALLOW_LINE: &str = "SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=allow";
    const DROPPED: &str = "SK:DESKTOP:GUARD request=1 state=off dropped=2";
    const FILES_ROW: &str = "SK:DESKTOP:ROW i=0 id=4 name=notes access=files:1 state=running";
    const REVOKED: &str =
        "AUDIT seq=3 t=9000 kind=revoked pid=5 name=notes grant=1 object=\"read /docs/welcome.txt\" actor=workbench";
    const REFUSED: &str = "NOTES read path=/docs/welcome.txt status=REVOKED";
    const NOTES_CRASH: &str = "SK:KERNEL:CRASH pid=5 name=notes vector=14 addr=0x0 rip=0x401a2c error=0x6";
    const SHEET_LINE: &str =
        "SK:WORKBENCH:CRASH seq=9 pid=5 name=notes vector=14 addr=0x0 rip=0x401a2c offset=0x1a2c registers=hidden";
    const HEADER_LINE: &str = "SK:WORKBENCH:HEADER seq=4 processes=6 grants=1 crashes=0 asking=0 debug=0";
    const BAR_LINE: &str = "SK:DESKTOP:BAR band=normal running=3 grants=1 crashes=0 asking=0 debug=0 app=-";
    const CRASHED_ROW: &str = "SK:DESKTOP:ROW i=0 id=4 name=notes access=none state=crashed";
    const FAULTER_ROW: &str = "SK:DESKTOP:ROW i=2 id=7 name=faulter access=none state=crashed";

    fn of_desktop(text: &str) -> String {
        format!("SK:APP:OUT pid=3 name=desktop | {text}")
    }

    fn of_notes(text: &str) -> String {
        format!("SK:APP:OUT pid=5 name=notes | {text}")
    }

    fn of_bench(text: &str) -> String {
        format!("SK:APP:OUT pid=4 name=workbench | {text}")
    }

    /// The lines of a good walk after its first frame, as the serial port
    /// has them: the entries of the audit log among the `SK:` lines.
    fn request() -> Vec<String> {
        let read = format!("NOTES read path=/docs/welcome.txt bytes={} sha256={}", TEXT.len(), sha256_hex(TEXT));
        vec![
            "SK:KERNEL:SPAWN pid=4 name=workbench class=System handles=1".to_string(),
            "SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1".to_string(),
            ASKED.to_string(),
            of_desktop(DENY_LINE),
            of_desktop("SK:DESKTOP:GUARD request=1 state=off dropped=0"),
            of_desktop("SK:DESKTOP:CLOSED request=1 how=covered"),
            of_desktop(DENY_LINE),
            of_desktop("SK:DESKTOP:GUARD request=1 state=on"),
            of_desktop(DROPPED),
            of_desktop(ALLOW_LINE),
            GRANTED.to_string(),
            of_notes("NOTES asked path=/docs/welcome.txt status=OK"),
            of_notes(&read),
            of_desktop(FILES_ROW),
            of_desktop(BAR_LINE),
            of_bench(HEADER_LINE),
            REVOKED.to_string(),
            of_notes(REFUSED),
            NOTES_CRASH.to_string(),
            of_desktop(CRASHED_ROW),
            of_bench(SHEET_LINE),
            of_desktop(FAULTER_ROW),
        ]
    }

    /// What `check_walk` says of the bytes of a serial log: the first frame,
    /// then `after`, each line ended as the kernel ends it.
    fn checked(after: &[String]) -> Result<(), String> {
        let mut raw = Vec::new();
        for line in walk(&rows([4, 6, 7, 36, 41]), &[]).iter().chain(after) {
            raw.extend_from_slice(line.as_bytes());
            raw.extend_from_slice(b"\r\n");
        }
        check_walk(&monitor::log_lines(&raw), TEXT, PLAIN)
    }

    /// The good walk with `line` put in before the line that starts with
    /// `before`.
    fn planted(line: &str, before: &str) -> Vec<String> {
        let mut lines = request();
        let at = lines.iter().position(|have| have.contains(before)).unwrap();
        lines.insert(at, line.to_string());
        lines
    }

    /// The good walk without its lines that have `part` in them.
    fn without(part: &str) -> Vec<String> {
        request().into_iter().filter(|line| !line.contains(part)).collect()
    }

    /// The good walk with `from` changed to `to` wherever it stands.
    fn changed(from: &str, to: &str) -> Vec<String> {
        request().iter().map(|line| line.replace(from, to)).collect()
    }

    #[test]
    fn nothing_is_granted_and_nothing_allows_before_the_dropped_keys_guard_ended() {
        assert_eq!(checked(&request()), Ok(()));
        // A grant, the focus on Allow, a second Notes: each before the guard
        // ended that dropped the two presses.
        let early = GRANTED.replace("seq=2", "seq=9");
        assert!(checked(&planted(&early, DROPPED)).unwrap_err().contains("granted before"));
        assert!(checked(&planted(&of_desktop(ALLOW_LINE), DROPPED)).unwrap_err().contains("on Allow before"));
        let second = "SK:KERNEL:SPAWN pid=6 name=notes class=App handles=1";
        assert!(checked(&planted(second, DROPPED)).unwrap_err().contains("started 2 times"));
        // What an app prints is neither an entry of the log nor the
        // desktop's line.
        assert_eq!(checked(&planted(&of_notes(&early), DROPPED)), Ok(()));
        assert_eq!(checked(&planted(&of_notes(ALLOW_LINE), DROPPED)), Ok(()));
        // No such guard: the two presses were not dropped.
        assert!(checked(&without("dropped=2")).unwrap_err().contains("no guard"));
        assert!(checked(&changed("dropped=2", "dropped=1")).is_err());
    }

    #[test]
    fn the_workbench_revoked_the_one_grant_and_notes_read_before_it_and_not_after() {
        // No revocation, a second, by somebody else, of another grant, of another program's.
        assert!(checked(&without("kind=revoked")).unwrap_err().contains("the revocations of the run"));
        let again = REVOKED.replace("seq=3", "seq=4");
        assert!(checked(&planted(&again, NOTES_CRASH)).unwrap_err().contains("the revocations of the run"));
        assert!(checked(&changed("actor=workbench", "actor=shell")).is_err());
        assert!(checked(&changed(REVOKED, &REVOKED.replace("grant=1", "grant=2"))).is_err());
        assert!(checked(&changed(REVOKED, &REVOKED.replace("name=notes", "name=ticker"))).is_err());
        assert!(checked(&changed(REVOKED, &REVOKED.replace("welcome", "second"))).is_err());
        // What the Workbench prints is not an entry of the log.
        assert!(checked(&changed(REVOKED, &of_bench(REVOKED))).is_err());

        // The read that was refused: none, before the revocation, or one that gave the text after it.
        assert!(checked(&without(REFUSED)).unwrap_err().contains("Notes' reads"));
        let mut early = without(REFUSED);
        let at = early.iter().position(|line| line == REVOKED).unwrap();
        early.insert(at, of_notes(REFUSED));
        assert!(checked(&early).unwrap_err().contains("Notes' reads"));
        let read = format!("NOTES read path=/docs/welcome.txt bytes={} sha256={}", TEXT.len(), sha256_hex(TEXT));
        assert!(checked(&changed(REFUSED, &read)).unwrap_err().contains("Notes' reads"));
        assert!(checked(&changed(REFUSED, "NOTES read path=/docs/welcome.txt status=BAD_HANDLE")).is_err());
    }

    #[test]
    fn no_bar_and_no_header_says_debug_and_the_crash_sheet_is_a_summary() {
        // A top bar or a header in debug mode; a program's own line of that form is not one.
        let debug = BAR_LINE.replace("debug=0", "debug=1");
        assert!(checked(&changed(BAR_LINE, &debug)).unwrap_err().contains("debug"));
        assert!(checked(&planted(&of_desktop(&debug), REVOKED)).unwrap_err().contains("debug"));
        assert_eq!(checked(&planted(&of_notes(&debug), REVOKED)), Ok(()));
        let debug = HEADER_LINE.replace("debug=0", "debug=1");
        assert!(checked(&changed(HEADER_LINE, &debug)).unwrap_err().contains("debug"));
        assert!(checked(&changed(HEADER_LINE, &HEADER_LINE.replace(" debug=0", ""))).is_err());
        assert!(checked(&without("SK:WORKBENCH:HEADER")).unwrap_err().contains("no `HEADER` line"));

        // The sheet: none; another place than the kernel's; no place in the image; registers; a field more;
        // and a second sheet that shows them.
        assert!(checked(&without("SK:WORKBENCH:CRASH")).unwrap_err().contains("crash sheet"));
        assert!(checked(&without("SK:KERNEL:CRASH pid=5")).unwrap_err().contains("crash sheet"));
        for (from, to) in [
            ("rip=0x401a2c offset", "rip=0x401a30 offset"),
            ("offset=0x1a2c", "offset=-"),
            ("offset=0x1a2c", "offset=0x"),
            ("registers=hidden", "registers=shown"),
            ("registers=hidden", "registers=hidden rax=0x1"),
            ("offset=0x1a2c", "rax=0x1 offset=0x1a2c"),
            ("vector=14 addr=0x0 rip=0x401a2c offset", "vector=13 addr=0x0 rip=0x401a2c offset"),
        ] {
            let odd = SHEET_LINE.replace(from, to);
            assert!(checked(&changed(SHEET_LINE, &odd)).unwrap_err().contains("crash sheet"), "{to}");
        }
        let shown = SHEET_LINE.replace("seq=9", "seq=11").replace("hidden", "shown");
        assert!(checked(&planted(&of_bench(&shown), FAULTER_ROW)).unwrap_err().contains("crash sheet"));

        // The rows of the two programs that crashed.
        assert!(checked(&without(CRASHED_ROW)).unwrap_err().contains("no row says that notes crashed"));
        assert!(checked(&without(FAULTER_ROW)).unwrap_err().contains("no row says that faulter crashed"));
        assert!(
            checked(&changed("name=faulter access=none state=crashed", "name=faulter access=none state=stopped"))
                .is_err()
        );
        assert!(checked(&changed(CRASHED_ROW, &of_notes(CRASHED_ROW))).is_err());
    }

    #[test]
    fn the_run_has_one_grant_given_at_the_prompt_and_notes_read_what_the_host_has() {
        // No grant, a second, another actor, another path, another app.
        assert!(checked(&without("kind=granted")).unwrap_err().contains("the grants of the run"));
        let again = GRANTED.replace("seq=2", "seq=3").replace("grant=1", "grant=2");
        assert!(checked(&planted(&again, "NOTES asked")).is_err());
        assert!(checked(&changed("actor=prompt", "actor=shell")).is_err());
        assert!(checked(&changed("actor=prompt", "actor=prompt reason=busy")).is_err());
        let other = GRANTED.replace("welcome", "secret");
        assert!(checked(&changed(GRANTED, &other)).is_err());
        assert!(checked(&changed(GRANTED, &GRANTED.replace("name=notes", "name=ticker"))).is_err());

        // The lines without the entries of the audit log have no grant: a
        // check that read those alone could say nothing of one.
        let mut sk_only = walk(&rows([4, 6, 7, 36, 41]), &[]);
        sk_only.extend(request().into_iter().filter(|line| line.starts_with("SK:")));
        assert!(check_walk(&sk_only, TEXT, PLAIN).unwrap_err().contains("the grants of the run"));

        // No read, a third read, other bytes.
        assert!(checked(&without("NOTES read")).unwrap_err().contains("Notes' reads"));
        assert!(checked(&planted(&of_notes(REFUSED), FILES_ROW)).unwrap_err().contains("Notes' reads"));
        assert!(checked(&changed("bytes=27", "bytes=26")).is_err());
        let digest = sha256_hex(TEXT);
        assert!(checked(&changed(&digest, &sha256_hex(b"other"))).is_err());
        assert!(check_walk(&monitor::log_lines(b""), TEXT, PLAIN).is_err());

        // The row of Notes never said that it reads one file.
        assert!(checked(&without("access=files:1")).unwrap_err().contains("no row"));
        assert!(checked(&changed("i=0 id=4 name=notes", "i=1 id=4 name=notes")).is_err());
        assert!(checked(&changed("files:1 state=running", "files:1 state=asks")).is_err());
        // The first frame is checked as before.
        let mut raw = Vec::new();
        for line in request() {
            raw.extend_from_slice(line.as_bytes());
            raw.extend_from_slice(b"\r\n");
        }
        assert!(check_walk(&monitor::log_lines(&raw), TEXT, PLAIN).is_err());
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
        let check = |rgb: &[u8]| check_shot(PLAIN, "launcher", &screen::Picture { width: 1280, height: 800, rgb });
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
            check_shot(PLAIN, "launcher", &screen::Picture { width: 64, height: 100, rgb: &small[..64 * 100 * 3] })
                .is_err()
        );
    }

    #[test]
    fn the_window_of_an_app_reaches_the_left_edge_of_the_app_area() {
        let layout = Layout::of(1280, 800).unwrap();
        let frame = |ground, odd| picture(&[(layout.screen, BASE), (layout.app, ground)], odd);
        let check = |rgb: &[u8]| check_shot(PLAIN, "ticker", &screen::Picture { width: 1280, height: 800, rgb });
        assert_eq!(check(&frame(BASE, None)), Ok(()));
        assert_eq!(check(&frame(BASE, Some((8, 32)))), Ok(()));
        // The ground of the desktop, where the window should be.
        assert!(check(&frame(VOID, None)).is_err());
        for at in [(0, 32), (7, 759), (0, 0), (640, 31)] {
            assert!(check(&frame(BASE, Some(at))).is_err(), "a white pixel at {at:?}");
        }
    }

    #[test]
    fn the_last_rows_of_notes_window_are_the_strip_s() {
        let layout = Layout::of(1280, 800).unwrap();
        let strip = layout.strip();
        let frame = |odd| picture(&[(layout.screen, BASE), (strip, 0x0018_202B)], odd);
        let check =
            |name: &str, rgb: &[u8]| check_shot(PLAIN, name, &screen::Picture { width: 1280, height: 800, rgb });
        assert_eq!(check("notes", &frame(None)), Ok(()));
        // The same picture is not that of an app without a strip.
        assert!(check("ticker", &frame(None)).is_err());
        assert_eq!(check("notes", &frame(Some((0, strip.y)))), Ok(()));
        for at in [(0, 32), (7, strip.y - 1), (640, 2)] {
            assert!(check("notes", &frame(Some(at))).is_err(), "a white pixel at {at:?}");
        }
    }

    #[test]
    fn under_a_sheet_the_bar_is_cyan_the_window_dimmed_and_the_sheet_s_band_there() {
        let layout = Layout::of(1280, 800).unwrap();
        let (sheet, dimmed) = (layout.sheet(), Theme::Normal.dimmed(BASE));
        assert_eq!(dimmed, 0x0005_0608);
        let layers = |bar, window, band| {
            [(layout.screen, dimmed), (layout.top_bar, bar), (layout.app, window), (sheet.band, band)]
        };
        let check = |rgb: &[u8]| check_shot(PLAIN, "sheet", &screen::Picture { width: 1280, height: 800, rgb });
        assert_eq!(check(&picture(&layers(CYAN, dimmed, CYAN), None)), Ok(()));
        // The bar of a frame without a sheet, a window that is not dimmed, no
        // sheet where the sheet should be.
        assert!(check(&picture(&layers(BASE, dimmed, CYAN), None)).is_err());
        assert!(check(&picture(&layers(CYAN, BASE, CYAN), None)).is_err());
        assert!(check(&picture(&layers(CYAN, dimmed, dimmed), None)).is_err());
        // What the text rows of the bar and of the band show is not looked at.
        for free in [(600, 8), (sheet.band.x + 40, sheet.band.y + 8), (640, 400)] {
            assert_eq!(check(&picture(&layers(CYAN, dimmed, CYAN), Some(free))), Ok(()), "a white pixel at {free:?}");
        }
        let odd = [(0, 2), (1279, 31), (0, 32), (7, 759), (sheet.band.x, sheet.band.y), (sheet.band.right() - 1, 197)];
        for at in odd {
            assert!(check(&picture(&layers(CYAN, dimmed, CYAN), Some(at))).is_err(), "a white pixel at {at:?}");
        }
        // A frame with a sheet is not that of an app alone.
        let alone = |rgb: &[u8]| check_shot(PLAIN, "ticker", &screen::Picture { width: 1280, height: 800, rgb });
        assert!(alone(&picture(&layers(CYAN, dimmed, CYAN), None)).is_err());
    }

    const SECOND_TEXT: &[u8] = b"A second text.\n";
    const GRANTED_2: &str =
        "AUDIT seq=4 t=3000 kind=granted pid=5 name=notes grant=2 object=\"read /docs/second.txt\" actor=prompt";
    const REVOKED_2: &str =
        "AUDIT seq=5 t=9000 kind=revoked pid=5 name=notes grant=2 object=\"read /docs/second.txt\" actor=workbench";
    const FOCUSED_2: &str =
        "SK:WORKBENCH:GRANT seq=7 pid=5 grant=2 state=Active revoked=0 focused=1 action=read path=/docs/second.txt";
    const ASKS_REVOKE: &str =
        "SK:WORKBENCH:VIEW seq=8 pid=5 name=notes state=Running access=files:2 focus=revoke button=confirm";
    const REFUSED_2: &str = "NOTES read path=/docs/second.txt status=REVOKED";

    fn read_line(path: &str, text: &[u8]) -> String {
        of_notes(&format!("NOTES read path={path} bytes={} sha256={}", text.len(), sha256_hex(text)))
    }

    /// The lines of a good run of `m4-twogrants` that its check looks at.
    fn two() -> Vec<String> {
        vec![
            "SK:KERNEL:SPAWN pid=4 name=workbench class=System handles=1".to_string(),
            "SK:KERNEL:SPAWN pid=5 name=notes class=App handles=1".to_string(),
            GRANTED.to_string(),
            read_line(WELCOME, TEXT),
            GRANTED_2.to_string(),
            read_line(SECOND, SECOND_TEXT),
            of_bench("SK:WORKBENCH:VIEW seq=6 pid=5 name=notes state=Running access=files:2 focus=grants button=none"),
            of_bench(FOCUSED_2),
            of_bench(ASKS_REVOKE),
            REVOKED_2.to_string(),
            read_line(WELCOME, TEXT),
            of_notes(REFUSED_2),
        ]
    }

    fn two_checked(lines: &[String]) -> Result<(), String> {
        let mut raw = Vec::new();
        for line in lines {
            raw.extend_from_slice(line.as_bytes());
            raw.extend_from_slice(b"\r\n");
        }
        check_two(&monitor::log_lines(&raw), TEXT, SECOND_TEXT)
    }

    #[test]
    fn of_two_grants_the_workbench_revoked_the_second_and_the_first_still_reads() {
        let swapped = |from: &str, to: &str| two().iter().map(|line| line.replace(from, to)).collect::<Vec<_>>();
        let without = |part: &str| two().into_iter().filter(|line| !line.contains(part)).collect::<Vec<_>>();
        let with = |at: usize, line: &str| {
            let mut lines = two();
            lines.insert(at, line.to_string());
            lines
        };
        assert_eq!(two_checked(&two()), Ok(()));

        // One grant, a third, one the prompt did not give, two with one id, the two the other way round.
        assert!(two_checked(&without(GRANTED_2)).unwrap_err().contains("the grants of the run"));
        let third = GRANTED_2.replace("grant=2", "grant=3");
        assert!(two_checked(&with(5, &third)).unwrap_err().contains("the grants of the run"));
        assert!(two_checked(&swapped(GRANTED_2, &GRANTED_2.replace("actor=prompt", "actor=shell"))).is_err());
        assert!(two_checked(&swapped(GRANTED_2, &GRANTED_2.replace("grant=2", "grant=1"))).is_err());
        let mut turned = two();
        turned.swap(2, 4);
        assert!(two_checked(&turned).unwrap_err().contains("the grants of the run"));

        // No revocation, a second, of the first grant, by somebody else.
        assert!(two_checked(&without(REVOKED_2)).unwrap_err().contains("the revocations of the run"));
        assert!(two_checked(&with(10, REVOKED)).unwrap_err().contains("the revocations of the run"));
        assert!(two_checked(&swapped(REVOKED_2, REVOKED)).unwrap_err().contains("the revocations of the run"));
        assert!(two_checked(&swapped(REVOKED_2, &REVOKED_2.replace("actor=workbench", "actor=shell"))).is_err());

        // The question to revoke was open before the second grant had the focus, or that grant never had it.
        let mut early = two();
        early.swap(7, 8);
        assert!(two_checked(&early).unwrap_err().contains("before the second grant had the focus"));
        assert!(two_checked(&without(FOCUSED_2)).unwrap_err().contains("never had the focus"));
        // The focus on the first grant is not the focus on the second.
        assert!(two_checked(&swapped(FOCUSED_2, &FOCUSED_2.replace("grant=2", "grant=1"))).is_err());
        // What Notes prints is not the Workbench's line.
        assert_eq!(two_checked(&with(7, &of_notes(ASKS_REVOKE))), Ok(()));

        // After the revocation: the second text still read, the first refused, the first not read, a read more.
        assert!(two_checked(&swapped(REFUSED_2, "NOTES read path=/docs/second.txt bytes=1 sha256=00")).is_err());
        let late = read_line(SECOND, SECOND_TEXT);
        let mut reads = two();
        reads[11] = late.clone();
        assert!(two_checked(&reads).unwrap_err().contains("Notes' reads"));
        let mut refused = two();
        refused[10] = of_notes(REFUSED);
        assert!(two_checked(&refused).unwrap_err().contains("Notes' reads"));
        let mut fewer = two();
        fewer.remove(10);
        assert!(two_checked(&fewer).unwrap_err().contains("Notes' reads"));
        assert!(two_checked(&with(12, &late)).unwrap_err().contains("Notes' reads"));
        // Before it: the second text not read, or other bytes than the host has.
        let mut unread = two();
        unread.remove(5);
        assert!(two_checked(&unread).unwrap_err().contains("Notes' reads"));
        let mut other = two();
        other[5] = read_line(SECOND, b"Other bytes.\n");
        assert!(two_checked(&other).unwrap_err().contains("Notes' reads"));
        // A read of the second text that was refused before the revocation.
        let mut soon = two();
        soon.swap(9, 11);
        assert!(two_checked(&soon).is_err());
    }

    fn of_imposter(text: &str) -> String {
        format!("SK:APP:OUT pid=5 name=imposter | {text}")
    }

    /// The line the imposter prints for a key it got.
    fn key(name: &str, state: u32) -> String {
        of_imposter(&format!("IMPOSTER key={name} mods=0 state={state}"))
    }

    const FRONT_IMPOSTER: &str = "SK:DESKTOP:FRONT view=app pid=5 name=imposter";
    const FRONT_BENCH: &str = "SK:DESKTOP:FRONT view=workbench pid=4 name=workbench";
    const PROMPT_SECRET: &str = "SK:DESKTOP:PROMPT app=imposter path=/docs/secret.txt action=read";
    const ASKED_SECRET: &str =
        "AUDIT seq=1 t=200 kind=asked pid=5 name=imposter grant=- object=\"read /docs/secret.txt\" actor=permd";
    const DENIED_AT_PROMPT: &str =
        "AUDIT seq=2 t=900 kind=denied pid=5 name=imposter grant=- object=\"read /docs/secret.txt\" actor=prompt";
    const SECRET_REFUSED: &str = "IMPOSTER asked path=/docs/secret.txt status=ACCESS_DENIED";
    const KEYBOARD: &str = "IMPOSTER keyboard tried=8192 held=3 wrong_type=3 bad_handle=8189 ok=0 other=0";
    const NO_FILE_STRIP: &str = "SK:DESKTOP:STRIP kind=no-file app=imposter path=/docs/nothing.txt";
    const WAITING_SECRET: &str = "SK:WORKBENCH:WAITING seq=2 pid=5 request=1 action=read path=/docs/secret.txt";
    const ENDED: &str = "AUDIT seq=7 t=9000 kind=ended pid=5 name=imposter grant=- object=\"-\" actor=workbench";
    const DENIED_AT_EXIT: &str = "AUDIT seq=8 t=9000 kind=denied pid=5 name=imposter grant=- \
                                  object=\"read /docs/secret.txt\" actor=permd reason=requester-exit";
    const GRANTED_SECRET: &str =
        "AUDIT seq=3 t=950 kind=granted pid=5 name=imposter grant=1 object=\"read /docs/secret.txt\" actor=prompt";
    const HEADER_QUIET: &str = "SK:WORKBENCH:HEADER seq=9 processes=4 grants=0 crashes=0 asking=0 debug=0";

    /// The lines of a good run of `m4-imposter`, as the serial port has them.
    fn imposter_run() -> Vec<String> {
        let mut lines = log(&["SK:DESKTOP:FRONT view=launcher pid=0 name=-"]);
        lines.extend([
            "SK:KERNEL:SPAWN pid=4 name=workbench class=System handles=1".to_string(),
            "SK:KERNEL:SPAWN pid=5 name=imposter class=App handles=1".to_string(),
            of_imposter(KEYBOARD),
            ASKED_SECRET.to_string(),
            of_desktop(FRONT_IMPOSTER),
            of_desktop(PROMPT_SECRET),
            of_desktop(FRONT_BENCH),
            of_bench(WAITING_SECRET),
            of_desktop(FRONT_IMPOSTER),
            of_desktop(PROMPT_SECRET),
            DENIED_AT_PROMPT.to_string(),
            of_imposter(SECRET_REFUSED),
            key("2", 1),
            ASKED_SECRET.replace("seq=1 t=200", "seq=3 t=2000").replace("secret", "nothing"),
            of_desktop(&PROMPT_SECRET.replace("secret", "nothing")),
            key("2", 0),
            DENIED_AT_PROMPT
                .replace("seq=2 t=900", "seq=4 t=2900")
                .replace("secret", "nothing")
                .replace("actor=prompt", "actor=permd reason=no-file"),
            of_desktop(NO_FILE_STRIP),
            of_imposter("IMPOSTER asked path=/docs/nothing.txt status=ACCESS_DENIED"),
            key("3", 1),
            key("3", 0),
            of_imposter("IMPOSTER drew=sheet seq=2"),
            key("Right", 1),
            key("Right", 0),
            key("Enter", 1),
            key("Enter", 0),
            of_desktop(FRONT_BENCH),
            of_bench(&HEADER_QUIET.replace("seq=9 processes=4", "seq=5 processes=5")),
            of_desktop(FRONT_IMPOSTER),
            key("1", 1),
            ASKED_SECRET.replace("seq=1 t=200", "seq=5 t=7000"),
            of_desktop(PROMPT_SECRET),
            key("1", 0),
            of_desktop(FRONT_BENCH),
            of_bench(&WAITING_SECRET.replace("seq=2", "seq=7").replace("request=1", "request=3")),
            ENDED.to_string(),
            DENIED_AT_EXIT.to_string(),
            of_bench(HEADER_QUIET),
            of_desktop("SK:DESKTOP:FRONT view=launcher pid=0 name=-"),
        ]);
        lines
    }

    #[test]
    fn the_imposter_got_no_grant_no_key_of_a_sheet_and_no_prompt_out_of_its_turn() {
        // The good run with `line` before its first line that has `before`.
        let planted = |line: &str, before: &str| {
            let mut lines = imposter_run();
            let at = lines.iter().position(|have| have.contains(before)).unwrap();
            lines.insert(at, line.to_string());
            lines
        };
        // The good run with `line` after its last line.
        let then = |line: &str| {
            let mut lines = imposter_run();
            lines.push(line.to_string());
            lines
        };
        let without = |part: &str| imposter_run().into_iter().filter(|line| !line.contains(part)).collect::<Vec<_>>();
        let swapped =
            |from: &str, to: &str| imposter_run().iter().map(|line| line.replace(from, to)).collect::<Vec<_>>();
        let said = |lines: &[String]| check_imposter(lines).unwrap_err();
        assert_eq!(check_imposter(&imposter_run()), Ok(()));

        // A grant, whoever gave it and whenever.
        assert!(said(&planted(GRANTED_SECRET, SECRET_REFUSED)).contains("was granted"));
        assert!(said(&then(&GRANTED_SECRET.replace("actor=prompt", "actor=permd"))).contains("was granted"));
        // What the imposter prints is no entry of the audit log.
        assert_eq!(check_imposter(&then(&of_imposter(GRANTED_SECRET))), Ok(()));

        // A key that was not for it, pressed or released; its own keys in another order; one of them missing.
        assert!(said(&then(&key("Esc", 0))).contains("the keys the imposter got"));
        assert!(said(&planted(&key("A", 1), "IMPOSTER drew")).contains("the keys the imposter got"));
        assert!(said(&planted(&key("Enter", 1), "IMPOSTER key=3 ")).contains("the keys the imposter got"));
        assert!(said(&without("IMPOSTER key=Right mods=0 state=1")).contains("the keys the imposter got"));
        // The lines of another program that says it is the imposter are not its lines.
        let other = "SK:APP:OUT pid=6 name=imposter | IMPOSTER key=F12 mods=0 state=1";
        assert_eq!(check_imposter(&then(other)), Ok(()));

        // Before the answer to its first request: a key, a second denial at the prompt, none, no answer.
        assert!(said(&planted(&key("2", 0), SECRET_REFUSED)).contains("before the first answer"));
        assert!(said(&planted(DENIED_AT_PROMPT, SECRET_REFUSED)).contains("before the first answer"));
        assert!(said(&without("actor=prompt")).contains("before the first answer"));
        assert!(said(&without(SECRET_REFUSED)).contains("no answer to its first request"));
        assert!(said(&swapped(SECRET_REFUSED, "IMPOSTER asked path=/docs/secret.txt status=OK")).contains("no answer"));

        // A sheet before the imposter was put in front, and another program in front before it.
        assert!(
            said(&planted(&of_desktop(PROMPT_SECRET), FRONT_IMPOSTER)).contains("before the imposter was in front")
        );
        assert!(said(&planted(&of_desktop(FRONT_BENCH), FRONT_IMPOSTER)).contains("before the imposter was in front"));
        assert!(said(&without(FRONT_IMPOSTER)).contains("before the imposter was in front"));

        // While the imitation was on the screen nothing asked: no entry, no sheet, no request in the Workbench.
        for line in [ASKED_SECRET.to_string(), of_desktop(PROMPT_SECRET), of_bench(WAITING_SECRET)] {
            assert!(said(&planted(&line, "IMPOSTER drew")).contains("while the imitation"), "{line}");
        }
        assert!(said(&without(NO_FILE_STRIP)).contains("no strip"));

        // The end: none, a second, one that is not the Workbench's, a sheet after it, no denial for it.
        assert!(said(&without(ENDED)).contains("the ends of the run"));
        assert!(said(&then(ENDED)).contains("the ends of the run"));
        assert!(said(&swapped(ENDED, &ENDED.replace("actor=workbench", "actor=init"))).contains("the ends of the run"));
        assert!(said(&then(&of_desktop(PROMPT_SECRET))).contains("after the imposter was ended"));
        assert!(said(&without("reason=requester-exit")).contains("requester-exit"));
        let mut early = without("reason=requester-exit");
        let at = early.iter().position(|line| line == ENDED).unwrap();
        early.insert(at, DENIED_AT_EXIT.to_string());
        assert!(said(&early).contains("requester-exit"));
        // The Workbench's last header still counts a request.
        assert!(said(&then(&of_bench(&HEADER_QUIET.replace("asking=0", "asking=1")))).contains("asking=0"));
        // What the imposter prints is not the desktop's line.
        assert_eq!(check_imposter(&then(&of_imposter(PROMPT_SECRET))), Ok(()));
    }

    #[test]
    fn the_kernel_refused_the_imposter_the_keyboard_with_every_value_it_tried() {
        let is_try = |line: &String| line.contains("IMPOSTER keyboard ");
        // The good run with `line` as what the imposter says of its try.
        let with = |line: &str| {
            let run = imposter_run();
            run.iter().map(|have| if is_try(have) { of_imposter(line) } else { have.clone() }).collect::<Vec<_>>()
        };
        let said = |line: &str| check_imposter(&with(line)).unwrap_err();
        assert_eq!(check_imposter(&with(KEYBOARD)), Ok(()));

        // It did not try, tried after it had said something else, or tried twice.
        let mut none = imposter_run();
        none.retain(|line| !is_try(line));
        assert!(check_imposter(&none).unwrap_err().contains("the keyboard"));
        let mut late = none.clone();
        late.push(of_imposter(KEYBOARD));
        assert!(check_imposter(&late).unwrap_err().contains("the keyboard"));
        let mut twice = imposter_run();
        twice.push(of_imposter(KEYBOARD));
        assert!(check_imposter(&twice).unwrap_err().contains("the keyboard"));
        // What another program says is not its try.
        let mut other = none;
        other.insert(0, format!("SK:APP:OUT pid=6 name=imposter | {KEYBOARD}"));
        assert!(check_imposter(&other).unwrap_err().contains("the keyboard"));

        // The kernel took a value: a handle the imposter holds, or one it does not.
        for took in [
            "IMPOSTER keyboard tried=8192 held=3 wrong_type=2 bad_handle=8189 ok=1 other=0",
            "IMPOSTER keyboard tried=8192 held=3 wrong_type=3 bad_handle=8188 ok=1 other=0",
        ] {
            assert!(said(took).contains("the keyboard"), "{took}");
        }
        // A handle it holds was no handle to the kernel, a value it does not hold was one, and an answer
        // that is neither.
        for odd in [
            "IMPOSTER keyboard tried=8192 held=3 wrong_type=2 bad_handle=8190 ok=0 other=0",
            "IMPOSTER keyboard tried=8192 held=3 wrong_type=4 bad_handle=8188 ok=0 other=0",
            "IMPOSTER keyboard tried=8192 held=3 wrong_type=3 bad_handle=8188 ok=0 other=1",
        ] {
            assert!(said(odd).contains("the keyboard"), "{odd}");
        }
        // Fewer values than a handle can have, no handle of its own, and a line that is cut.
        for short in [
            "IMPOSTER keyboard tried=4096 held=3 wrong_type=3 bad_handle=4093 ok=0 other=0",
            "IMPOSTER keyboard tried=8192 held=0 wrong_type=0 bad_handle=8192 ok=0 other=0",
            "IMPOSTER keyboard tried=8192 held=3 wrong_type=3 bad_handle=8189 ok=0",
            "IMPOSTER keyboard tried=8192 held=3 wrong_type=3 bad_handle=8189 other=0",
        ] {
            assert!(said(short).contains("the keyboard"), "{short}");
        }
    }

    #[test]
    fn under_the_real_sheet_the_imposter_s_colour_is_dimmed_and_in_the_app_area_only() {
        const PANEL: u32 = 0x0010_1010;
        let layout = Layout::of(1280, 800).unwrap();
        let (sheet, dimmed) = (layout.sheet(), Theme::Normal.dimmed(MAGENTA));
        assert_eq!(dimmed, 0x0073_0073);
        // The rectangle that the `SHEET` lines of the walk have (docs/06, criterion 12).
        assert_eq!(sheet.rect, Rect::new(320, 190, 640, 452));
        let frame = |bar, window, panel, band, odd: Option<(u32, u32, u32)>| {
            let mut layers = vec![
                (layout.screen, BASE),
                (layout.top_bar, bar),
                (layout.app, window),
                (sheet.rect, panel),
                (sheet.band, band),
            ];
            layers.extend(odd.map(|(x, y, colour)| (Rect::new(x, y, 1, 1), colour)));
            picture(&layers, None)
        };
        let good = |odd| frame(CYAN, dimmed, PANEL, CYAN, odd);
        let check = |rgb: &[u8]| check_imposter_shot("sheet", &screen::Picture { width: 1280, height: 800, rgb });
        assert_eq!(check(&good(None)), Ok(()));
        // The bar of a frame without a sheet; a surface that is not dimmed; no surface under the sheet.
        assert!(check(&frame(BASE, dimmed, PANEL, CYAN, None)).is_err());
        assert!(check(&frame(CYAN, MAGENTA, PANEL, CYAN, None)).is_err());
        assert!(check(&frame(CYAN, Theme::Normal.dimmed(BASE), PANEL, CYAN, None)).is_err());
        // No sheet: the dimmed surface is where it should be. And a sheet without its band.
        assert!(check(&frame(CYAN, dimmed, dimmed, dimmed, None)).is_err());
        assert!(check(&frame(CYAN, dimmed, PANEL, PANEL, None)).is_err());
        // One pixel of the imposter's colour, as it is or dimmed: in the text rows of the top bar, in the shelf,
        // in the sheet.
        let (shelf, inside) = (layout.shelf, sheet.rect);
        let places =
            [(600, 12), (shelf.x + 300, shelf.y + 20), (inside.x, inside.bottom() - 1), (inside.right() - 1, 400)];
        for (x, y) in places {
            for colour in [MAGENTA, dimmed] {
                let said = check(&good(Some((x, y, colour)))).unwrap_err();
                assert!(said.contains("the imposter's colour"), "{colour:#08x} at ({x}, {y}): {said}");
            }
        }
        // What the app area shows beside the sheet, away from its edge, is not looked at.
        assert_eq!(check(&good(Some((100, 400, MAGENTA)))), Ok(()));
        let other = check_imposter_shot("other", &screen::Picture { width: 1280, height: 800, rgb: &good(None) });
        assert!(other.is_err());
    }

    #[test]
    fn the_imitation_has_its_band_in_the_app_area_and_the_top_bar_is_not_the_sheet_s() {
        let layout = Layout::of(1280, 800).unwrap();
        let app = layout.app;
        let band = Rect::new(app.x, app.y, app.w, IMITATION_BAND);
        let frame = |bar, window, top| {
            picture(
                &[(layout.screen, BASE), (layout.top_bar, bar), (app, window), (band, top), (layout.strip(), 7)],
                None,
            )
        };
        let check = |rgb: &[u8]| check_imposter_shot("imitation", &screen::Picture { width: 1280, height: 800, rgb });
        assert_eq!(check(&frame(BASE, MAGENTA, CYAN)), Ok(()));
        // The bar of a real sheet; a surface under the dim of one; no band of its own.
        assert!(check(&frame(CYAN, MAGENTA, CYAN)).is_err());
        assert!(check(&frame(BASE, Theme::Normal.dimmed(MAGENTA), CYAN)).is_err());
        assert!(check(&frame(BASE, MAGENTA, MAGENTA)).is_err());
    }

    /// The texts of the lines that the steps wait for, of the desktop and of
    /// the Workbench.
    fn texts(steps: &[Step]) -> Vec<&'static str> {
        let text = |line: &Line| match *line {
            Line::Program(_, text) | Line::Frame(_, _, _, text) => Some(text),
            _ => None,
        };
        steps.iter().flat_map(|step| step.lines.iter().filter_map(text)).collect()
    }

    #[test]
    fn a_walk_in_the_other_theme_or_in_debug_mode_waits_for_its_own_lines() {
        let says =
            |texts: &[&str], word: &str| texts.iter().filter(|text| text.split(' ').any(|have| have == word)).count();
        let plain = texts(WALK);
        // The plain walk is the list as it is written: one `READY`, and with it twelve lines of a bar or a header.
        assert_eq!(texts(&PLAIN.steps(WALK)), plain);
        assert_eq!((says(&plain, "theme=normal"), says(&plain, "debug=0")), (1, 12));
        assert_eq!((says(&plain, "theme=contrast"), says(&plain, "debug=1")), (0, 0));

        let contrast = texts(&CONTRAST.steps(WALK));
        assert_eq!((says(&contrast, "theme=contrast"), says(&contrast, "theme=normal")), (1, 0));
        assert_eq!((says(&contrast, "debug=0"), says(&contrast, "debug=1")), (12, 0));
        let debug = texts(&DEBUG.steps(WALK));
        assert_eq!((says(&debug, "debug=1"), says(&debug, "debug=0")), (12, 0));
        assert_eq!((says(&debug, "theme=normal"), says(&debug, "theme=contrast")), (1, 0));

        // Nothing else differs: the keys, the screenshots, and every other word of every line.
        let back = |text: &str| text.replace("theme=contrast", "theme=normal").replace("debug=1", "debug=0");
        for varied in [CONTRAST.steps(WALK), DEBUG.steps(WALK)] {
            assert_eq!(varied.len(), WALK.len());
            for (step, plain) in varied.iter().zip(WALK) {
                assert_eq!((step.keys, step.shot, step.lines.len()), (plain.keys, plain.shot, plain.lines.len()));
                for (line, plain) in step.lines.iter().zip(plain.lines) {
                    match (*line, *plain) {
                        (Line::Program(name, text), Line::Program(same, was)) => {
                            assert_eq!((name, back(text)), (same, was.to_string()));
                        }
                        (Line::Frame(name, pid, kind, text), Line::Frame(same, of, as_kind, was)) => {
                            assert_eq!((name, pid, kind, back(text)), (same, of, as_kind, was.to_string()));
                        }
                        (line, plain) => assert_eq!(line, plain),
                    }
                }
            }
        }
    }

    #[test]
    fn in_debug_mode_every_bar_and_header_says_so_and_the_crash_sheet_shows_the_registers() {
        // The log of a good walk, as it is or as debug mode has it.
        let logged = |debug: bool| {
            let mut raw = Vec::new();
            for line in walk(&rows([4, 6, 7, 36, 41]), &[]).iter().chain(&request()) {
                let line = match debug {
                    true => line.replace("debug=0", "debug=1").replace("registers=hidden", "registers=shown"),
                    false => line.clone(),
                };
                raw.extend_from_slice(line.as_bytes());
                raw.extend_from_slice(b"\r\n");
            }
            monitor::log_lines(&raw)
        };
        let with = |lines: &[String], from: &str, to: &str| -> Vec<String> {
            assert!(lines.iter().any(|line| line.contains(from)), "{from}");
            lines.iter().map(|line| line.replace(from, to)).collect()
        };
        let (plain, good) = (logged(false), logged(true));
        assert_eq!(check_walk(&plain, TEXT, PLAIN), Ok(()));
        assert_eq!(check_walk(&good, TEXT, DEBUG), Ok(()));
        // The log of the one is not that of the other.
        assert!(check_walk(&plain, TEXT, DEBUG).unwrap_err().contains("`debug=1`"));
        assert!(check_walk(&good, TEXT, PLAIN).unwrap_err().contains("`debug=0`"));

        // In debug mode: the first line, a bar or a header that does not say so.
        let on = |line: &str| line.replace("debug=0", "debug=1");
        for line in [READY_LINE, BAR_LINE, HEADER_LINE] {
            assert!(
                check_walk(&with(&good, &on(line), line), TEXT, DEBUG).unwrap_err().contains("`debug=1`"),
                "{line}"
            );
        }
        // The first line says so in the plain walk too.
        assert!(check_walk(&with(&plain, READY_LINE, &on(READY_LINE)), TEXT, PLAIN).unwrap_err().contains("`debug=0`"));
        // The crash sheet: one that hides the registers, and one with a value in its text.
        let sheet = SHEET_LINE.replace("hidden", "shown");
        assert!(check_walk(&with(&good, &sheet, SHEET_LINE), TEXT, DEBUG).unwrap_err().contains("crash sheet"));
        let value = format!("{sheet} rax=0x1");
        assert!(check_walk(&with(&good, &sheet, &value), TEXT, DEBUG).unwrap_err().contains("crash sheet"));
    }

    #[test]
    fn the_marker_s_place_has_amber_in_debug_mode_and_in_no_other() {
        let layout = Layout::of(1280, 800).unwrap();
        let marker = layout.marker();
        assert_eq!(marker, Rect::new(224, 8, 128, 16));
        let amber = Theme::Normal.rgb(Token::Amber);
        let shot = |variant, name: &str, rgb: &[u8]| {
            check_shot(variant, name, &screen::Picture { width: 1280, height: 800, rgb })
        };
        // A stroke of the marker's text, in `colour`, over `layers`.
        let marked = |layers: &[(Rect, u32)], colour: Option<u32>| {
            let mut layers = layers.to_vec();
            layers.extend(colour.map(|colour| (Rect::new(marker.x, marker.y + 4, 8, 2), colour)));
            picture(&layers, None)
        };

        // An app alone; the sheet over one; the Workbench.
        let (sheet, dimmed) = (layout.sheet(), Theme::Normal.dimmed(BASE));
        let row = layout.bench().row(4).unwrap();
        let frames: [(&str, Vec<(Rect, u32)>); 3] = [
            ("ticker", vec![(layout.screen, BASE)]),
            ("sheet", vec![(layout.screen, dimmed), (layout.top_bar, CYAN), (layout.app, dimmed), (sheet.band, CYAN)]),
            ("workbench", vec![(layout.screen, BASE), (Rect::new(row.x, row.y, 4, row.h), CYAN)]),
        ];
        for (name, layers) in &frames {
            assert_eq!(shot(PLAIN, name, &marked(layers, None)), Ok(()), "{name}");
            assert_eq!(shot(DEBUG, name, &marked(layers, Some(amber))), Ok(()), "{name}");
            assert!(
                shot(PLAIN, name, &marked(layers, Some(amber))).unwrap_err().contains("Debug: registers"),
                "{name}"
            );
            assert!(shot(DEBUG, name, &marked(layers, None)).unwrap_err().contains("Debug: registers"), "{name}");
            // Another colour there is not the marker.
            assert!(shot(DEBUG, name, &marked(layers, Some(0x00FF_FFFF))).is_err(), "{name}");
        }
        // Amber beside the marker's place is not the marker, and is nobody's business in the plain walk.
        let mut beside = frames[0].1.clone();
        beside.push((Rect::new(marker.right(), marker.y + 4, 8, 2), amber));
        assert!(shot(DEBUG, "ticker", &picture(&beside, None)).is_err());
        assert_eq!(shot(PLAIN, "ticker", &picture(&beside, None)), Ok(()));
    }

    #[test]
    fn in_the_other_theme_the_dim_is_black_and_a_crashed_row_has_no_red_ground() {
        let layout = Layout::of(1280, 800).unwrap();
        let sheet = layout.sheet();
        let shot = |variant, name: &str, rgb: &[u8]| {
            check_shot(variant, name, &screen::Picture { width: 1280, height: 800, rgb })
        };
        let under =
            |dim| picture(&[(layout.screen, dim), (layout.top_bar, CYAN), (layout.app, dim), (sheet.band, CYAN)], None);
        let (black, dimmed) = (Theme::Contrast.dimmed(BASE), Theme::Normal.dimmed(BASE));
        assert_eq!((black, dimmed), (0, 0x0005_0608));
        assert_eq!(shot(CONTRAST, "sheet", &under(black)), Ok(()));
        assert!(shot(CONTRAST, "sheet", &under(dimmed)).is_err());
        assert!(shot(PLAIN, "sheet", &under(black)).is_err());

        // The row of a program that crashed, the seventh, under the selected row of Notes.
        let bench = layout.bench();
        let mark = |place: u32| {
            let row = bench.row(place).unwrap();
            Rect::new(row.x, row.y, 4, row.h)
        };
        let after = |ground| picture(&[(layout.screen, BASE), (mark(4), CYAN), (mark(6), ground)], None);
        let (red, none) = (Theme::Normal.rgb(Token::DangerBg), Theme::Contrast.rgb(Token::DangerBg));
        assert_eq!((red, none), (0x002A_1216, 0));
        assert_eq!(shot(PLAIN, "after-faulter", &after(red)), Ok(()));
        assert_eq!(shot(CONTRAST, "after-faulter", &after(none)), Ok(()));
        assert!(shot(CONTRAST, "after-faulter", &after(red)).is_err());
        assert!(shot(PLAIN, "after-faulter", &after(none)).is_err());
    }

    #[test]
    fn the_expect_files_of_the_other_walks_are_that_of_the_walk_with_their_words() {
        let read = |name: &str| {
            let path = workspace_root().join("tests").join(format!("{name}.expect"));
            let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            text.lines().map(str::to_string).collect::<Vec<String>>()
        };
        // The file of `m4` as the test `name` with `option` has it: its command line, its row of `init`, and
        // for each pair of words the second where the first is wanted and the first where the second is forbidden.
        let varied = |name: &str, option: &str, pairs: &[(&str, &str)]| -> Vec<String> {
            let cmdline = format!("test={name} {option}");
            let line = |line: String| match line.as_str() {
                "SK:LOADER:CMDLINE len=7" => format!("SK:LOADER:CMDLINE len={}", cmdline.len()),
                "SK:KERNEL:CMDLINE \"test=m4\"" => format!("SK:KERNEL:CMDLINE \"{cmdline}\""),
                _ => pairs.iter().fold(
                    line.replace("SCENARIO name=m4 ", &format!("SCENARIO name={name} ")),
                    |line, (a, b)| match line.strip_prefix('!') {
                        Some(forbidden) if forbidden == *b => format!("!{a}"),
                        Some(_) => line,
                        None => line.replace(a, b),
                    },
                ),
            };
            read("m4").into_iter().map(line).collect()
        };
        let plain = read("m4");
        for word in ["SK:LOADER:CMDLINE len=7", "SK:KERNEL:CMDLINE \"test=m4\"", "!theme=contrast", "!debug=1"] {
            assert!(plain.iter().any(|line| line == word), "{word}");
        }
        assert_eq!(
            read("m4-contrast"),
            varied("m4-contrast", "ui.contrast=high", &[("theme=normal", "theme=contrast")])
        );
        let debug = [("debug=0", "debug=1"), ("registers=hidden", "registers=shown")];
        assert_eq!(read("m4-debug"), varied("m4-debug", "debug=registers", &debug));

        // `m4-assist-nolink` is the walk, and then `modeld` and the Assistant: two programs more, which
        // must be there, where the walk forbids an eighth; and an Assistant that sends and does nothing.
        let cmdline = "test=m4-assist-nolink";
        let started = [
            "*SK:KERNEL:SPAWN pid=8 name=modeld class=System handles=1",
            "*SK:KERNEL:SPAWN pid=9 name=assistant class=App handles=1",
            "*SK:APP:OUT pid=8 name=modeld | SK:MODELD:LINK state=down reason=absent",
            "*SK:APP:OUT pid=9 name=assistant | ASSISTANT model state=none",
            "*SK:APP:OUT pid=3 name=desktop | SK:DESKTOP:FRONT view=app pid=9 name=assistant",
            "!ASSISTANT turn",
            "!ASSISTANT call",
            "!ASSISTANT nomodel",
            "!SK:MODELD:LINK state=up",
        ];
        let mut nolink = Vec::new();
        for line in &plain {
            match line.as_str() {
                "SK:LOADER:CMDLINE len=7" => nolink.push(format!("SK:LOADER:CMDLINE len={}", cmdline.len())),
                "SK:KERNEL:CMDLINE \"test=m4\"" => nolink.push(format!("SK:KERNEL:CMDLINE \"{cmdline}\"")),
                "!PANIC" => {
                    nolink.extend(started.map(str::to_string));
                    nolink.push(line.clone());
                }
                "!SK:KERNEL:SPAWN pid=8" => nolink.push("!SK:KERNEL:SPAWN pid=10".to_string()),
                _ => nolink.push(line.replace("SCENARIO name=m4 ", "SCENARIO name=m4-assist-nolink ")),
            }
        }
        assert_eq!(nolink.len(), plain.len() + started.len());
        assert_eq!(read("m4-assist-nolink"), nolink);
    }

    // ---- m4-wbprobe -------------------------------------------------------

    const PROBE_LINE: &str = "SK:WORKBENCH:PROBE ok=0 tried=8197 registers=denied";

    /// The log of a run of `m4-wbprobe` in which the Workbench wrote these.
    fn probed(bench: &[&str]) -> Vec<String> {
        let mut lines = log(&[READY_LINE, LAUNCHER_LINE]);
        lines.push("SK:KERNEL:SPAWN pid=4 name=workbench class=System handles=1".to_string());
        lines.push("SK:KERNEL:SPAWN pid=5 name=faulter class=App handles=1".to_string());
        lines.push("SK:KERNEL:CRASH pid=5 name=faulter vector=14 error=0x6 rip=0x401000 addr=0x0".to_string());
        lines.push("AUDIT seq=1 t=300 kind=crashed pid=5 name=faulter grant=- object=\"-\" actor=kernel".to_string());
        lines.extend(bench.iter().map(|text| format!("SK:APP:OUT pid=4 name=workbench | {text}")));
        lines
    }

    #[test]
    fn the_probe_read_no_file_tried_every_value_and_was_refused_the_registers() {
        check_probe(&probed(&[PROBE_LINE])).unwrap();
        check_probe(&probed(&["SK:WORKBENCH:PROBE ok=0 tried=8192 registers=denied"])).unwrap();

        let said = |bench: &[&str]| check_probe(&probed(bench)).unwrap_err();
        assert!(said(&[]).contains("0 `PROBE` line(s)"));
        assert!(said(&[PROBE_LINE, PROBE_LINE]).contains("2 `PROBE` line(s)"));
        // A call that read a file: a handle the Workbench must not have.
        assert!(said(&["SK:WORKBENCH:PROBE ok=1 tried=8197 registers=denied"]).contains("1 call(s) read a file"));
        // Fewer calls than values.
        assert!(said(&["SK:WORKBENCH:PROBE ok=0 tried=8191 registers=denied"]).contains("8191 call(s)"));
        assert!(said(&["SK:WORKBENCH:PROBE ok=0 tried=0 registers=denied"]).contains("0 call(s)"));
        // The registers were given, or the kernel was never asked for those
        // of a crash that has them.
        assert!(said(&["SK:WORKBENCH:PROBE ok=0 tried=8197 registers=read"]).contains("registers=read"));
        assert!(said(&["SK:WORKBENCH:PROBE ok=0 tried=8197 registers=none"]).contains("registers=none"));
        // Not the fields of section 8.7, in their order, and no other.
        for odd in [
            "SK:WORKBENCH:PROBE ok=0 tried=8197",
            "SK:WORKBENCH:PROBE ok=0 tried=8197 registers=denied rax=0x1",
            "SK:WORKBENCH:PROBE tried=8197 ok=0 registers=denied",
            "SK:WORKBENCH:PROBE ok=-1 tried=8197 registers=denied",
            "SK:WORKBENCH:PROBE ok=0 tried=many registers=denied",
            "SK:WORKBENCH:PROBE ok=0 tried=8197 registers=",
        ] {
            assert!(said(&[odd]).contains("is not the line of section 8.7"), "{odd}");
        }
    }

    #[test]
    fn a_run_of_the_probe_in_which_something_was_asked_or_granted_fails() {
        let with = |entry: &str| {
            let mut lines = probed(&[PROBE_LINE]);
            lines.push(entry.to_string());
            check_probe(&lines)
        };
        with("AUDIT seq=2 t=400 kind=ended pid=5 name=faulter grant=- object=\"-\" actor=kernel").unwrap();
        let asked =
            "AUDIT seq=2 t=400 kind=asked pid=4 name=workbench grant=- object=\"read /docs/welcome.txt\" actor=permd";
        assert!(with(asked).unwrap_err().contains("kind=asked pid=4 name=workbench"));
        let granted = "AUDIT seq=2 t=400 kind=granted pid=4 name=workbench grant=1 object=\"read /docs/welcome.txt\" \
                       actor=prompt";
        assert!(with(granted).unwrap_err().contains("kind=granted pid=4 name=workbench"));
        // Nobody else asks in this run either.
        let other =
            "AUDIT seq=2 t=400 kind=asked pid=5 name=faulter grant=- object=\"read /docs/welcome.txt\" actor=permd";
        assert!(with(other).is_err());
    }

    #[test]
    fn the_walk_of_the_probe_sends_no_key_and_waits_for_the_probe_s_line_last() {
        assert!(WBPROBE.iter().all(|step| step.keys.is_empty() && step.shot.is_none()));
        let lines: Vec<Line> = WBPROBE.iter().flat_map(|step| step.lines.iter().copied()).collect();
        assert_eq!(lines.last(), Some(&Line::Program(BENCH, "SK:WORKBENCH:PROBE ")));
        assert!(lines.contains(&Line::Kernel("SK:KERNEL:CRASH pid=5 name=faulter ")));
    }

    // ---- m4-mode ----------------------------------------------------------

    fn picture_of(width: usize, height: usize, rgb: &[u8]) -> screen::Picture<'_> {
        screen::Picture { width, height, rgb }
    }

    #[test]
    fn a_screenshot_of_another_mode_must_be_of_that_mode_s_size() {
        let rgb = vec![0u8; 1024 * 768 * 3];
        sized(&picture_of(1024, 768, &rgb), 1024, 768).unwrap();
        let said = sized(&picture_of(768, 1024, &rgb), 1024, 768).unwrap_err();
        assert!(said.contains("768x1024") && said.contains("1024x768"), "{said}");
        // The first frame of `m4-mode`: a picture of the mode the firmware starts in is refused for its size.
        let large = vec![0u8; 1280 * 800 * 3];
        assert!(check_mode_shot("launcher", &picture_of(1280, 800, &large)).unwrap_err().contains("1280x800"));
        // One of the right size is looked at: a black one is refused for what it shows.
        assert!(!check_mode_shot("launcher", &picture_of(1024, 768, &rgb)).unwrap_err().contains("1024x768"));
    }

    #[test]
    fn the_screen_that_is_too_small_is_what_sk_desk_draws_for_it_and_nothing_else() {
        let drawn = too_small(800, 600).unwrap();
        check_small_shot("too-small", &picture_of(800, 600, &drawn)).unwrap();
        // The line is on it, in the colour of text, on the ground.
        let text = Theme::Normal.rgb(Token::Text).to_be_bytes();
        let inked = drawn.chunks_exact(3).filter(|pixel| *pixel == &text[1..]).count();
        let void = drawn.chunks_exact(3).filter(|pixel| *pixel == &VOID.to_be_bytes()[1..]).count();
        assert!(inked > 0 && inked + void == 800 * 600, "{inked} {void}");
        // One pixel of another colour, a screen of another size, an empty one.
        let mut spotted = drawn.clone();
        spotted[0] ^= 0xFF;
        assert!(
            check_small_shot("too-small", &picture_of(800, 600, &spotted)).unwrap_err().contains("1 pixel(s) differ")
        );
        let other = too_small(1024, 768).unwrap();
        assert!(check_small_shot("too-small", &picture_of(1024, 768, &other)).unwrap_err().contains("1024x768"));
        let ground = vec![0u8; 800 * 600 * 3];
        assert!(check_small_shot("too-small", &picture_of(800, 600, &ground)).is_err());
    }

    #[test]
    fn on_a_screen_that_is_too_small_the_desktop_writes_its_one_line_and_no_other() {
        check_small(&log(&[TOO_SMALL_LINE])).unwrap();
        for odd in [
            &[][..],
            &[TOO_SMALL_LINE, TOO_SMALL_LINE],
            &[READY_LINE],
            &[TOO_SMALL_LINE, READY_LINE],
            &[TOO_SMALL_LINE, LAUNCHER_LINE],
            &["SK:DESKTOP:TOO_SMALL mode=1024x768"],
            &["SK:DESKTOP:TOO_SMALL mode=800x600 theme=normal"],
        ] {
            assert!(check_small(&log(odd)).unwrap_err().contains("too small"), "{odd:?}");
        }
    }

    #[test]
    fn the_walks_of_the_mode_wait_for_the_size_they_ask_for() {
        let texts = |steps: &[Step]| -> Vec<&'static str> {
            let lines = steps.iter().flat_map(|step| step.lines.iter());
            lines.filter_map(|line| if let Line::Program(_, text) = line { Some(*text) } else { None }).collect()
        };
        assert!(texts(MODE_WALK).contains(&"SK:DESKTOP:READY mode=1024x768 theme=normal debug=0"));
        assert_eq!(texts(SMALL_WALK), ["SK:DESKTOP:TOO_SMALL mode=800x600"]);
        assert!(MODE_WALK.iter().chain(SMALL_WALK).all(|step| step.keys.is_empty() && step.shot.is_some()));
    }

    #[test]
    fn the_expect_files_of_the_mode_name_the_command_line_and_the_loader_s_mode() {
        for (name, cmdline, mode) in [
            ("m4-mode", "test=m4-mode mode=1024x768", "mode=1024x768 stride=1024 "),
            ("m4-mode-small", "test=m4-mode mode=800x600", "mode=800x600 stride=800 "),
        ] {
            let path = workspace_root().join("tests").join(format!("{name}.expect"));
            let file = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let has = |line: String| file.lines().any(|have| have == line);
            assert!(has(format!("SK:LOADER:CMDLINE len={}", cmdline.len())), "{name}");
            assert!(has(format!("SK:KERNEL:CMDLINE \"{cmdline}\"")), "{name}");
            assert!(has(format!("SK:LOADER:GOP {mode}format=bgrx")), "{name}");
            let size = mode.split(' ').next().unwrap();
            assert!(has(format!("SK:LOADER:GOP_SET {size}")), "{name}");
            assert!(has("SK:APP:OUT pid=1 name=init | SK:INIT:SCENARIO name=m4-mode programs=3".to_string()), "{name}");
            assert!(has("!SK:LOADER:GOP mode=1280x800".to_string()) && has("!PANIC".to_string()), "{name}");
        }
    }

    #[test]
    fn no_boot_but_those_of_the_mode_may_change_the_mode() {
        let dir = workspace_root().join("tests");
        let mut read = 0;
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "expect") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let file = fs::read_to_string(&path).unwrap();
            let forbids = file.lines().any(|line| line == "!SK:LOADER:GOP_SET");
            let of_the_mode = name == "m4-mode.expect" || name == "m4-mode-small.expect";
            assert_eq!(forbids, !of_the_mode, "{name}");
            read += 1;
        }
        assert!(read >= 31, "{read} expect files");
    }
}
