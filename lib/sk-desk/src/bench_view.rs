//! What the Workbench draws (docs/05 section 3.2): the header with its
//! counts, the table of processes, what the selected one is doing, what it
//! can reach and its crashes, the strip of the last events, and the line of
//! keys. A question and the crash sheet are drawn in the detail pane. Each
//! part fills its rectangle of the layout and draws nowhere else, and never
//! where the clip does not let it.

use core::fmt::Write;
use core::ops::Range;

use sk_ui::buf::Buf;
use sk_ui::font::Size;
use sk_ui::tokens::{Theme, Token};
use sk_ui::widgets::{self, PADDING, SELECTION_BAR};
use sk_ui::{Canvas, Rect, icons};
use stillkey_abi::diag::{
    AUDIT_ASKED, AUDIT_CRASHED, AUDIT_DENIED, AUDIT_ENDED, AUDIT_GRANTED, AUDIT_RELEASED, AUDIT_REVOKED, AuditRecord,
    CrashRecord, Escaped, GRANT_ACTIVE, GRANT_REVOKED, NO_IMAGE_OFFSET, REGISTERS_SIZE, WAIT_CHANNEL, WAIT_CONSOLE,
    WAIT_INPUT, WAIT_PROCESS, WAIT_SLEEP, name_of,
};
use stillkey_abi::{actor, launcher};

use crate::bench::{Bench, Button, Focus, GRANT_LINES, Grant, Life, Row, Sort};
use crate::layout::{BUTTON_ROWS, BUTTON_WIDTH, Bench as Panes, LINE, Layout, ROW};
use crate::view::{CELL, CRASHED, GAP, RUNS, counted, from_right, within, wrapped};

/// The cells of a row of the table at which its state's glyph, its state's
/// word, its name and what it reaches begin, and at which its PID, its
/// memory and its share of the processor end.
const GLYPH_CELL: u32 = 2;
const STATE_CELL: u32 = 4;
const NAME_CELL: u32 = 13;
const PID_END: u32 = 36;
const MEMORY_END: u32 = 47;
const CPU_END: u32 = 53;
const ACCESS_CELL: u32 = 56;
/// The cells of a line of the detail pane at which a word and a value begin.
const WORD_CELL: u32 = 2;
const VALUE_CELL: u32 = 10;
/// The control that revokes one grant, at the right of the grant's lines.
const CONTROL_WIDTH: u32 = 10 * CELL;
const CONTROL_ROWS: u32 = 24;
/// The cells between a register's name and its value, and between two
/// columns of registers; the cells both columns need.
const REGISTER_VALUE: u32 = 8;
const REGISTER_COLUMN: u32 = 28;
const REGISTER_PAIR: u32 = REGISTER_COLUMN + REGISTER_VALUE + 18;
/// The registers in the order the kernel hands them over.
const REGISTERS: [&str; REGISTERS_SIZE / 8] = [
    "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "rip",
    "rsp", "rflags",
];
/// The glyph of a process that exited, and of a value that is not there.
const DASH: &str = "\u{2013}";
/// The most cells the strip has for what an event is about. The longest
/// label `permd` makes of a path it accepts, `read /` and 64 characters, is
/// whole.
const LABEL_CELLS: usize = 72;

/// A size in the largest unit that leaves a whole number: KiB as it is, MiB
/// and GiB with one digit after the point below 100.
pub fn size(kib: u64) -> Buf<16> {
    let mut text = Buf::new();
    let (unit, word) = match kib {
        0..1024 => (1, "KiB"),
        1024..1_048_576 => (1024, "MiB"),
        _ => (1_048_576, "GiB"),
    };
    let (whole, tenths) = (kib / unit, kib % unit * 10 / unit);
    let _ = match unit == 1 || whole >= 100 {
        true => write!(text, "{whole} {word}"),
        false => write!(text, "{whole}.{tenths} {word}"),
    };
    text
}

/// A time since boot: `+MM:SS`, and `+H:MM:SS` from an hour on.
pub fn since(ms: u64) -> Buf<16> {
    let mut text = Buf::new();
    let secs = ms / 1000;
    let (hours, minutes, seconds) = (secs / 3600, secs / 60 % 60, secs % 60);
    let _ = match hours {
        0 => write!(text, "+{minutes:02}:{seconds:02}"),
        _ => write!(text, "+{hours}:{minutes:02}:{seconds:02}"),
    };
    text
}

/// How long something lasted: `14 s`, `2 min 14 s`, and `1 h 2 min` from an
/// hour on.
pub fn lasted(ms: u64) -> Buf<24> {
    let mut text = Buf::new();
    let secs = ms / 1000;
    let (hours, minutes, seconds) = (secs / 3600, secs / 60 % 60, secs % 60);
    let _ = match (hours, minutes) {
        (0, 0) => write!(text, "{seconds} s"),
        (0, _) => write!(text, "{minutes} min {seconds} s"),
        _ => write!(text, "{hours} h {minutes} min"),
    };
    text
}

/// How many cells a line of the detail pane has between its paddings.
fn line_cells(panes: &Panes) -> u32 {
    panes.detail.w.saturating_sub(2 * PADDING) / CELL
}

/// How many characters of a path are on one line of the detail pane. A path
/// that is longer goes on in the next line and is never cut.
pub fn path_cells(panes: &Panes) -> usize {
    line_cells(panes).saturating_sub(VALUE_CELL + CONTROL_WIDTH / CELL + 2).max(1) as usize
}

/// The name of a CPU exception.
fn fault(vector: u32) -> &'static str {
    match vector {
        0 => "division by zero",
        6 => "invalid instruction",
        13 => "general protection fault",
        14 => "page fault",
        _ => "CPU exception",
    }
}

/// What the process did, in a sentence. The error code of a page fault says
/// whether it wrote and whether it ran what it reached.
fn reason(crash: &CrashRecord) -> &'static str {
    match (crash.vector, crash.error) {
        (0, _) => "It divided by zero.",
        (6, _) => "It ran what is not an instruction.",
        (13, _) => "It did what an app is not allowed.",
        (14, error) if error & 0x10 != 0 => "It ran memory it may not run.",
        (14, error) if error & 0x02 != 0 => "It wrote to memory it may not use.",
        (14, _) => "It read memory it may not use.",
        _ => "The processor stopped it.",
    }
}

/// Where a crash was: the address a page fault reached, and for every other
/// exception the instruction.
fn place(crash: &CrashRecord) -> u64 {
    if crash.vector == 14 { crash.addr } else { crash.rip }
}

/// The word of an action as a label has it.
fn titled(action: &str) -> &str {
    match action {
        "read" => "Read",
        "start" => "Start",
        "see" => "See",
        "type" => "Type",
        "end" => "End",
        other => other,
    }
}

/// The name a person reads for the app whose process is `process`. An app
/// the launcher does not know keeps its process name.
fn app_name(process: &str) -> &str {
    launcher::row_of_process(process.as_bytes()).and_then(launcher::row).map_or(process, |row| row.name)
}

/// A grant in its two columns: the word of what it lets its holder do, and
/// what stands beside it, the path of a file or the app of a delegation.
pub fn grant_words(grant: &Grant) -> (&str, Buf<128>) {
    let mut beside = Buf::new();
    match grant.app() {
        Some(app) if grant.action() == "type" => _ = write!(beside, "in {}", app_name(app)),
        Some(app) => _ = beside.push_str(app_name(app)),
        None => _ = beside.push_str(grant.path()),
    }
    (titled(grant.action()), beside)
}

/// How often a delegation was used, in words.
pub fn uses(count: u64) -> Buf<32> {
    let mut text = Buf::new();
    let _ = write!(text, "{count} {}", if count == 1 { "use" } else { "uses" });
    text
}

/// What a question about `grant` asks.
pub fn asking(row: &Row, grant: &Grant) -> Buf<192> {
    let mut asks = Buf::new();
    let doing = match (grant.action(), grant.app().is_some()) {
        ("read", _) => "reading",
        ("start", true) => "starting",
        ("see", true) => "seeing",
        ("type", true) => "typing",
        ("end", true) => "ending",
        _ => "using",
    };
    let _ = write!(asks, "Stop {} {doing} {}?", row.name(), grant_words(grant).1.as_str());
    asks
}

/// What a question about `grant` says of what its holder keeps.
pub fn keeping(row: &Row, grant: &Grant) -> Buf<96> {
    let (name, mut keeps) = (row.name(), Buf::new());
    let _ = match (grant.app().is_some(), grant.action() == "read") {
        (true, _) => write!(keeps, "What {name} has already done stays done."),
        (false, true) => write!(keeps, "{name} keeps what it has already read."),
        (false, false) => write!(keeps, "{name} keeps what it already has."),
    };
    keeps
}

/// What an entry of the audit log is about. An app may have chosen every
/// byte of it, so it stands in quotes, and a byte that is no plain
/// character, a quote or a backslash is written as its number, as the
/// kernel's `AUDIT` line has it: a label cannot end its own quotes, and
/// nothing in them is an event. What is longer than [`LABEL_CELLS`] is cut
/// after a whole byte, and says so before the closing quote.
fn quoted(out: &mut impl Write, label: &[u8]) {
    let _ = out.write_char('"');
    let mut cells = 0;
    for byte in label {
        let mut one = Buf::<4>::new();
        let _ = write!(one, "{}", Escaped(core::slice::from_ref(byte)));
        if cells + one.len() > LABEL_CELLS {
            let _ = out.write_str("...");
            break;
        }
        cells += one.len();
        let _ = out.write_str(one.as_str());
    }
    let _ = out.write_char('"');
}

/// The word of an event of the audit log.
fn happened(kind: u32) -> &'static str {
    match kind {
        AUDIT_ASKED => "Asked",
        AUDIT_DENIED => "Denied",
        AUDIT_GRANTED => "Granted",
        AUDIT_REVOKED => "Revoked",
        AUDIT_RELEASED => "Released",
        AUDIT_CRASHED => "Crashed",
        AUDIT_ENDED => "Ended",
        _ => "Event",
    }
}

/// The header: the Workbench's name, the debug marker where `desktop` has
/// it, and from the right the key that leaves, the requests that wait, the
/// crashes, the grants that are active, the memory in use and the processes
/// that are alive. Its text is in the rows 8 to 23.
fn header(canvas: &mut Canvas, theme: Theme, layout: &Layout, rect: Rect, bench: &Bench) {
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Base));
        let y = rect.y.saturating_add(CELL);
        canvas.text(rect.x.saturating_add(PADDING), y, Size::Body, theme.rgb(Token::Text), "Workbench");
        let marker = layout.marker();
        if bench.debug() {
            within(canvas, marker, |canvas| {
                canvas.text(marker.x, marker.y, Size::Body, theme.rgb(Token::Amber), "Debug: registers");
            });
        }

        let counts = bench.counts();
        let (used, total) = bench.memory_kib();
        let (mut hint, mut memory) = (Buf::<24>::new(), Buf::<24>::new());
        hint.push_str("Esc Desktop");
        let _ = write!(memory, "{} of {}", size(used).as_str(), size(total).as_str());
        let crashes = if counts.crashes > 0 { Token::Red } else { Token::Text2 };
        let items = [
            (hint, Token::Muted, true),
            (counted(counts.asking, "asking", "asking"), Token::Amber, counts.asking > 0),
            (counted(counts.crashes, "crash", "crashes"), crashes, true),
            (counted(counts.grants, "grant active", "grants active"), Token::Text, true),
            (memory, Token::Text2, true),
            (counted(counts.processes, "process", "processes"), Token::Text, true),
        ];
        let end = rect.right().saturating_sub(PADDING);
        from_right(canvas, theme, &items, marker.right().saturating_add(GAP), end, y);
    });
}

/// The heads of the table's columns. The head of the column the table is
/// in the order of is brighter; the PID stands for the order of starting.
fn heads(canvas: &mut Canvas, theme: Theme, rect: Rect, sort: Sort) {
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Panel));
        widgets::rule(canvas, theme, rect.x, rect.bottom().saturating_sub(1), rect.w);
        let y = widgets::middle(rect, Size::Body);
        let cell = |cells: u32| rect.x.saturating_add(cells * CELL);
        let ink = |ordered: bool| theme.rgb(if ordered { Token::Text } else { Token::Text2 });
        canvas.text(cell(GLYPH_CELL), y, Size::Body, ink(false), "State");
        canvas.text(cell(NAME_CELL), y, Size::Body, ink(sort == Sort::Name), "Name");
        canvas.text_end(cell(PID_END), y, Size::Body, ink(sort == Sort::Launch), "PID");
        canvas.text_end(cell(MEMORY_END), y, Size::Body, ink(sort == Sort::Memory), "Memory");
        canvas.text_end(cell(CPU_END), y, Size::Body, ink(false), "CPU");
        canvas.text(cell(ACCESS_CELL), y, Size::Body, ink(false), "Access");
    });
}

/// One row of the table. A state is never said by a colour alone: it has a
/// glyph and a word. A process that is gone has no live values.
fn row(canvas: &mut Canvas, theme: Theme, at: Rect, row: &Row, selected: bool) {
    let life = row.life();
    match life {
        _ if selected => widgets::selection(canvas, theme, at),
        Life::Crashed => canvas.fill(at, theme.rgb(Token::DangerBg)),
        Life::Asks => canvas.fill(at, theme.rgb(Token::WarnBg)),
        _ => {}
    }
    within(canvas, at, |canvas| {
        let y = widgets::middle(at, Size::Body);
        let cell = |cells: u32| at.x.saturating_add(cells * CELL);
        let rgb = |token: Token| theme.rgb(token);
        let glyph = cell(GLYPH_CELL);
        let ink = match life {
            Life::Running => {
                canvas.text(glyph, y, Size::Body, rgb(Token::Text), RUNS);
                Token::Text
            }
            Life::Asks => {
                canvas.bits(glyph, y, &icons::WARNING, icons::WIDTH, rgb(Token::Amber));
                Token::Amber
            }
            Life::Crashed => {
                canvas.text(glyph, y, Size::Body, rgb(Token::Red), CRASHED);
                Token::Red
            }
            Life::Exited => {
                canvas.text(glyph, y, Size::Body, rgb(Token::Muted), DASH);
                Token::Text2
            }
            Life::Ended => {
                canvas.bits(glyph, y, &icons::SQUARE, icons::WIDTH, rgb(Token::Text2));
                Token::Text2
            }
        };
        canvas.text(cell(STATE_CELL), y, Size::Body, rgb(ink), life.word());
        canvas.text(cell(NAME_CELL), y, Size::Body, rgb(Token::Text), row.name());

        let mut pid = Buf::<24>::new();
        let _ = write!(pid, "{}", row.pid);
        canvas.text_end(cell(PID_END), y, Size::Body, rgb(Token::Text2), pid.as_str());
        if row.is_alive() {
            let mut cpu = Buf::<8>::new();
            let _ = write!(cpu, "{}%", row.cpu);
            canvas.text_end(cell(MEMORY_END), y, Size::Body, rgb(Token::Text), size(row.kib()).as_str());
            canvas.text_end(cell(CPU_END), y, Size::Body, rgb(Token::Text2), cpu.as_str());
        } else {
            canvas.text_end(cell(MEMORY_END), y, Size::Body, rgb(Token::Muted), DASH);
            canvas.text_end(cell(CPU_END), y, Size::Body, rgb(Token::Muted), DASH);
        }

        if row.outside() {
            // The mark stands first, where the table's edge never cuts it.
            let after = canvas.text(cell(ACCESS_CELL), y, Size::Body, rgb(Token::Amber), "Outside");
            if row.grants > 0 {
                let mut reach = Buf::<24>::new();
                let _ = write!(reach, " \u{b7} {}", counted(row.grants, "grant", "grants").as_str());
                canvas.text(after, y, Size::Body, rgb(Token::Text), reach.as_str());
            }
            return;
        }
        let mut access = Buf::<24>::new();
        let ink = match (row.is_app(), row.grants) {
            (false, _) => {
                access.push_str("System");
                Token::Text2
            }
            (true, 0) => {
                access.push_str("No access");
                Token::Text2
            }
            (true, files) => {
                access = counted(files, "file", "files");
                Token::Text
            }
        };
        canvas.text(cell(ACCESS_CELL), y, Size::Body, rgb(ink), access.as_str());
    });
}

/// The table: the rows that are on the screen, from the model's first.
fn table(canvas: &mut Canvas, theme: Theme, panes: &Panes, bench: &Bench) {
    let rect = panes.table;
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Void));
        if bench.row_count() == 0
            && let Some(at) = panes.row(0)
        {
            let (x, y) = (at.x.saturating_add(STATE_CELL * CELL), widgets::middle(at, Size::Body));
            canvas.text(x, y, Size::Body, theme.rgb(Token::Text2), "Nothing to show yet");
        }
        let selected = bench.selected_place();
        for index in 0..panes.rows() {
            let place = bench.top().saturating_add(index as usize);
            let (Some(at), Some(one)) = (panes.row(index), bench.row(place)) else {
                break;
            };
            row(canvas, theme, at, one, selected == Some(place));
        }
    });
}

/// The line above the detail pane: who the pane is about.
fn title(canvas: &mut Canvas, theme: Theme, rect: Rect, bench: &Bench) {
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Panel));
        widgets::rule(canvas, theme, rect.x, rect.bottom().saturating_sub(1), rect.w);
        let Some(row) = bench.selected() else {
            return;
        };
        let (y, text2) = (widgets::middle(rect, Size::Body), theme.rgb(Token::Text2));
        let mut pid = Buf::<32>::new();
        let _ = write!(pid, "PID {}", row.pid);
        let x = canvas.text(rect.x.saturating_add(PADDING), y, Size::Body, theme.rgb(Token::Text), row.name());
        let x = canvas.text(x.saturating_add(GAP), y, Size::Body, text2, pid.as_str());
        canvas.text(x.saturating_add(GAP), y, Size::Body, text2, if row.is_app() { "App" } else { "System" });
    });
}

/// The detail pane while it is drawn: its lines are taken from the top, and
/// what has no line left is not drawn.
struct Pane<'c, 'p> {
    canvas: &'c mut Canvas<'p>,
    theme: Theme,
    panes: &'c Panes,
    line: u32,
}

impl Pane<'_, '_> {
    fn rgb(&self, token: Token) -> u32 {
        self.theme.rgb(token)
    }

    /// The column of cell `cells` of a line.
    fn cell(&self, cells: u32) -> u32 {
        self.panes.detail.x.saturating_add(PADDING).saturating_add(cells.saturating_mul(CELL))
    }

    fn next(&mut self) -> Option<Rect> {
        let at = self.panes.line(self.line)?;
        self.line += 1;
        Some(at)
    }

    /// Body text in the line `at` from the column `x`; gives the column
    /// after it.
    fn put(&mut self, at: Rect, x: u32, token: Token, text: &str) -> u32 {
        let rgb = self.rgb(token);
        self.canvas.text(x, widgets::middle(at, Size::Body), Size::Body, rgb, text)
    }

    /// A line of text from cell `cells`.
    fn say(&mut self, cells: u32, token: Token, text: &str) {
        if let Some(at) = self.next() {
            self.put(at, self.cell(cells), token, text);
        }
    }

    /// A line with what a value is, and the value.
    fn fact(&mut self, label: &str, value: &str, ink: Token) {
        if let Some(at) = self.next() {
            self.put(at, self.cell(0), Token::Text2, label);
            self.put(at, self.cell(VALUE_CELL), ink, value);
        }
    }

    /// The bar that marks where the keys go, beside `lines` lines from
    /// `first`.
    fn bar(&mut self, first: Rect, lines: u32) {
        let rgb = self.rgb(Token::Cyan);
        self.canvas.fill(Rect::new(first.x, first.y, SELECTION_BAR, lines.saturating_mul(ROW)), rgb);
    }

    /// The head of a part of the pane, with a hairline above every one but
    /// the first. `marked` when the keys go to this part and it has nothing
    /// that could be marked.
    fn heading(&mut self, text: &str, marked: bool) {
        let first = self.line == 0;
        let Some(at) = self.next() else {
            return;
        };
        if !first {
            let width = line_cells(self.panes) * CELL;
            widgets::rule(self.canvas, self.theme, self.cell(0), at.y, width);
        }
        self.put(at, self.cell(0), Token::Muted, text);
        if marked {
            self.bar(at, 1);
        }
    }

    /// The two buttons of a question, the acting one on the left, with the
    /// focus mark on the one that has the focus.
    fn buttons(&mut self, acting: &str, keeping: &str, focus: Button) {
        let (Some(first), Some(_)) = (self.next(), self.next()) else {
            return;
        };
        let y = first.y.saturating_add((2 * ROW).saturating_sub(BUTTON_ROWS) / 2);
        let act = Rect::new(self.cell(0), y, BUTTON_WIDTH, BUTTON_ROWS);
        let keep = Rect::new(act.right().saturating_add(GAP), y, BUTTON_WIDTH, BUTTON_ROWS);
        widgets::button(self.canvas, self.theme, act, acting, focus == Button::Confirm);
        widgets::button(self.canvas, self.theme, keep, keeping, focus == Button::Keep);
    }

    /// `path` from the value's cell of `first` on, and in as many more
    /// lines as it takes.
    fn path(&mut self, first: Rect, ink: Token, path: &str) {
        let cells = path_cells(self.panes);
        let (mut at, mut rest) = (Some(first), path);
        while let Some(line) = at {
            let cut = rest.char_indices().nth(cells).map_or(rest.len(), |(end, _)| end);
            self.put(line, self.cell(VALUE_CELL), ink, &rest[..cut]);
            rest = &rest[cut..];
            at = if rest.is_empty() { None } else { self.next() };
        }
    }

    /// What the process is doing, and the question whether to end it.
    fn doing(&mut self, bench: &Bench, row: &Row) {
        self.heading("WHAT IT IS DOING", false);
        let state = match (row.life(), row.wait_reason) {
            (Life::Asks, _) => "Waiting for your decision",
            (Life::Running, WAIT_SLEEP) => "Sleeping",
            (Life::Running, WAIT_CHANNEL) => "Waiting for a message",
            (Life::Running, WAIT_PROCESS) => "Waiting for a process",
            (Life::Running, WAIT_CONSOLE) => "Waiting for the console",
            (Life::Running, WAIT_INPUT) => "Waiting for a key",
            (life, _) => life.word(),
        };
        self.fact("State", state, Token::Text);
        if !row.is_alive() {
            self.fact("Started", since(row.start_ms).as_str(), Token::Text);
        } else {
            let mut running = Buf::<48>::new();
            let time = lasted(bench.now_ms().saturating_sub(row.start_ms));
            let threads = counted(row.threads, "thread", "threads");
            let _ = write!(running, "{} \u{b7} {}", time.as_str(), threads.as_str());
            self.fact("Running", running.as_str(), Token::Text);
            let mut cpu = Buf::<8>::new();
            let _ = write!(cpu, "{}%", row.cpu);
            self.fact("CPU", cpu.as_str(), Token::Text);
            self.fact("Memory", size(row.kib()).as_str(), Token::Text);
            let [image, heap, stack, tables, shared] = row.pages.map(|pages| size(u64::from(pages) * 4));
            let (mut first, mut second) = (Buf::<64>::new(), Buf::<64>::new());
            let (image, heap, stack) = (image.as_str(), heap.as_str(), stack.as_str());
            let _ = write!(first, "image {image} \u{b7} heap {heap} \u{b7} stack {stack}");
            let _ = write!(second, "page tables {} \u{b7} shared {}", tables.as_str(), shared.as_str());
            self.say(WORD_CELL, Token::Text2, first.as_str());
            self.say(WORD_CELL, Token::Text2, second.as_str());
        }
        if bench.focus() == Focus::End {
            let mut question = Buf::<32>::new();
            let _ = write!(question, "End {}?", row.name());
            self.say(0, Token::Text, question.as_str());
            self.say(0, Token::Text2, "It stops at once and its grants end with it.");
            self.buttons("End", "Keep running", bench.button());
        }
    }

    /// A request that waits: it is answered on the prompt, not here.
    fn request(&mut self, path: &str) {
        let Some(first) = self.next() else {
            return;
        };
        let (y, amber) = (widgets::middle(first, Size::Body), self.rgb(Token::Amber));
        self.canvas.bits(self.cell(0), y, &icons::WARNING, icons::WIDTH, amber);
        self.put(first, self.cell(WORD_CELL), Token::Amber, "Asks");
        self.path(first, Token::Text, path);
        self.say(VALUE_CELL, Token::Muted, "to read \u{b7} answer on the prompt (Esc)");
    }

    /// One grant: its key, what it lets the process do with which path or
    /// app, how often a delegation was used, when it was given and by whom
    /// or when it ended, and the control that revokes it when it can be
    /// revoked.
    fn grant(&mut self, grant: &Grant, app: bool, focused: bool) {
        let top = self.line;
        let Some(first) = self.next() else {
            return;
        };
        let active = grant.state == GRANT_ACTIVE;
        let (icon, tint) = match grant.state {
            GRANT_ACTIVE => (&icons::KEY, Token::Text),
            GRANT_REVOKED => (&icons::KEY_SLASH, Token::Red),
            _ => (&icons::KEY_OUTLINE, Token::Muted),
        };
        let (y, tint) = (widgets::middle(first, Size::Body), self.rgb(tint));
        self.canvas.bits(self.cell(0), y, icon, icons::WIDTH, tint);
        let (word, beside) = grant_words(grant);
        self.put(first, self.cell(WORD_CELL), Token::Text, word);
        self.path(first, if active { Token::Text } else { Token::Text2 }, beside.as_str());

        if let Some(at) = self.next() {
            let mut when = Buf::<96>::new();
            let mut x = self.cell(VALUE_CELL);
            let used = grant.app().map(|_| uses(grant.uses));
            if active {
                let who = match grant.actor {
                    actor::PROMPT => "by you",
                    actor::SHELL => "in the shell",
                    _ => "by the system",
                };
                if let Some(used) = used {
                    let _ = write!(when, "{} \u{b7} ", used.as_str());
                }
                let _ = write!(when, "granted at {} {who}", since(grant.created_ms).as_str());
                self.put(at, x, Token::Text2, when.as_str());
            } else {
                let revoked = grant.revoked_ms != 0 || grant.state == GRANT_REVOKED;
                // A delegation that ended keeps its uses before the word that says how.
                if let Some(used) = used {
                    x = self.put(at, x, Token::Text2, used.as_str()).saturating_add(2 * CELL);
                }
                if revoked {
                    let at_ms = if grant.revoked_ms != 0 { grant.revoked_ms } else { grant.ended_ms };
                    let _ = write!(when, "Revoked {}", since(at_ms).as_str());
                    x = self.put(at, x, Token::Red, when.as_str()).saturating_add(2 * CELL);
                }
                if grant.state != GRANT_REVOKED {
                    when.clear();
                    let _ = write!(when, "Released {}", since(grant.ended_ms).as_str());
                    self.put(at, x, Token::Muted, when.as_str());
                }
            }
        }
        if app && grant.can_revoke() {
            let x = self.panes.detail.right().saturating_sub(PADDING + CONTROL_WIDTH);
            let y = first.y.saturating_add((2 * ROW).saturating_sub(CONTROL_ROWS) / 2);
            let control = Rect::new(x, y, CONTROL_WIDTH, CONTROL_ROWS);
            widgets::button(self.canvas, self.theme, control, "Revoke", focused);
        }
        if focused {
            self.bar(first, self.line.saturating_sub(top));
        }
    }

    /// The question whether to revoke `grant`, in the grant's place.
    fn question(&mut self, row: &Row, grant: &Grant, focus: Button) {
        let (asks, keeps) = (asking(row, grant), keeping(row, grant));
        wrapped(asks.as_str(), line_cells(self.panes) as usize, 4, |_, line| self.say(0, Token::Text, line));
        self.say(0, Token::Text2, keeps.as_str());
        self.buttons("Revoke", "Keep", focus);
    }

    /// How many lines a grant takes: its path and when it was given, or
    /// the question about it.
    fn grant_lines(&self, row: &Row, grant: &Grant, asked: bool) -> u32 {
        if asked {
            let mut lines = 0;
            wrapped(asking(row, grant).as_str(), line_cells(self.panes) as usize, 4, |_, _| lines += 1);
            // What the process keeps, and the two buttons.
            return lines + 3;
        }
        let beside = grant_words(grant).1;
        let path = beside.as_str().chars().count().div_ceil(path_cells(self.panes)).max(1);
        path as u32 + 1
    }

    /// Which grants are drawn. All of them, when they fit between what is
    /// above them in the pane and what is below. Else as many as fit, from
    /// the first on or, when the grant the keys are on is not among those,
    /// ending with that one, and a line counts the rest. What is below the
    /// grants keeps its lines, and no frame has more than [`GRANT_LINES`]
    /// grants. The grant the keys are on is drawn whatever else is.
    fn window(&self, bench: &Bench, row: &Row, asked: Option<u64>) -> Range<usize> {
        let grants = bench.grants();
        // Below them: what the process has without a grant, and its
        // crashes under their heading.
        let own = match (row.is_app(), row.is_alive()) {
            (false, _) => 1,
            (true, true) => 2,
            (true, false) => 0,
        };
        let below = own + 1 + bench.crashes().len().max(1) as u32;
        let room = self.panes.lines().saturating_sub(self.line).saturating_sub(below);
        let lines = |index: usize| self.grant_lines(row, &grants[index], asked == Some(grants[index].id));
        let fits =
            |range: Range<usize>, room: u32| range.len() <= GRANT_LINES && range.map(&lines).sum::<u32>() <= room;
        if fits(0..grants.len(), room) {
            return 0..grants.len();
        }
        // One line counts the grants that are not drawn.
        let room = room.saturating_sub(1);
        let at = bench.grant_at().min(grants.len() - 1);
        let mut start = 0;
        while start < at && !fits(start..at + 1, room) {
            start += 1;
        }
        let mut end = at + 1;
        while end < grants.len() && fits(start..end + 1, room) {
            end += 1;
        }
        start..end
    }

    /// What the process can reach: the requests that wait, its grants, and
    /// what every app has without a grant. Gives the grants it drew.
    fn access(&mut self, bench: &Bench, row: &Row) -> Range<usize> {
        let on_grants = bench.focus() == Focus::Grants;
        self.heading("WHAT IT CAN ACCESS", on_grants && bench.grants().is_empty());
        for ask in bench.asks() {
            self.request(ask.path());
        }
        let asked = bench.confirming().map(|grant| grant.id);
        let shown = self.window(bench, row, asked);
        for (index, grant) in bench.grants().iter().enumerate().take(shown.end).skip(shown.start) {
            if asked == Some(grant.id) {
                self.question(row, grant, bench.button());
            } else {
                self.grant(grant, row.is_app(), on_grants && index == bench.grant_at());
            }
        }
        let rest = bench.grants().len() - shown.len();
        if rest > 0 {
            let mut more = Buf::<16>::new();
            let _ = write!(more, "{rest} more");
            self.say(WORD_CELL, Token::Muted, more.as_str());
        }
        if !row.is_app() {
            self.say(0, Token::Text2, "A trusted service: part of the system.");
            return shown;
        }
        if bench.asks().is_empty() && bench.grants().is_empty() {
            self.say(0, Token::Text2, "No files");
        }
        if row.is_alive() {
            for (what, how) in [("Window", "its own window only"), ("Keys", "only while focused")] {
                if let Some(at) = self.next() {
                    self.put(at, self.cell(WORD_CELL), Token::Text, what);
                    self.put(at, self.cell(VALUE_CELL), Token::Text2, how);
                }
            }
        }
        shown
    }

    /// The crashes the kernel keeps of the process, newest first.
    fn crashes(&mut self, bench: &Bench) {
        let on_crashes = bench.focus() == Focus::Crashes;
        self.heading("RECENT CRASHES", on_crashes && bench.crashes().is_empty());
        if bench.crashes().is_empty() {
            self.say(0, Token::Text2, "None");
        }
        for (index, crash) in bench.crashes().iter().enumerate() {
            let Some(at) = self.next() else {
                return;
            };
            let mut what = Buf::<64>::new();
            let _ = write!(what, "{} at {:#x}", fault(crash.vector), place(crash));
            self.put(at, self.cell(0), Token::Text2, since(crash.time_ms).as_str());
            self.put(at, self.cell(VALUE_CELL), Token::Text, what.as_str());
            if on_crashes && index == bench.crash_at() {
                self.bar(at, 1);
            }
        }
    }

    /// The crash sheet: a summary in words. The registers can hold the
    /// app's data, so they are drawn only when the model shows them.
    fn sheet(&mut self, bench: &Bench, crash: &CrashRecord, registers: Option<&[u8; REGISTERS_SIZE]>) {
        let (mut title, mut what, mut code) = (Buf::<64>::new(), Buf::<64>::new(), Buf::<32>::new());
        let _ = write!(title, "{} crashed at {}", name_of(&crash.name), since(crash.time_ms).as_str());
        self.say(0, Token::Text, title.as_str());
        self.fact("What", reason(crash), Token::Text);
        let _ = write!(what, "{} (vector {})", fault(crash.vector), crash.vector);
        self.fact("Fault", what.as_str(), Token::Text);
        if crash.vector == 14 {
            what.clear();
            let _ = write!(what, "{:#x}", crash.addr);
            self.fact("Address", what.as_str(), Token::Text);
        }
        let _ = match crash.image_offset {
            NO_IMAGE_OFFSET => write!(code, "{:#x}", crash.rip),
            offset => write!(code, "image + {offset:#x}"),
        };
        self.fact("Code at", code.as_str(), Token::Text);

        if !bench.registers_shown() {
            let hidden = match bench.debug() {
                true => "No registers are shown of this process.",
                false => "Registers are shown only in debug mode.",
            };
            self.say(0, Token::Muted, hidden);
            return;
        }
        self.heading("REGISTERS", false);
        let (Some(registers), Some(first)) = (registers, self.panes.line(self.line)) else {
            self.say(0, Token::Text2, "The kernel kept none.");
            return;
        };
        // Two columns where both fit, and one where they do not.
        let per =
            if line_cells(self.panes) >= REGISTER_PAIR { REGISTERS.len() as u32 / 2 } else { REGISTERS.len() as u32 };
        for (index, (name, bytes)) in REGISTERS.iter().zip(registers.chunks_exact(8)).enumerate() {
            let index = index as u32;
            let x = self.cell(index / per * REGISTER_COLUMN);
            let y = first.y.saturating_add(index % per * LINE).saturating_add((LINE - Size::Body.height()) / 2);
            let mut value = Buf::<24>::new();
            let _ = write!(value, "{:#018x}", u64::from_le_bytes(bytes.try_into().unwrap_or([0; 8])));
            let (text, text2) = (self.rgb(Token::Text), self.rgb(Token::Text2));
            self.canvas.text(x, y, Size::Body, text2, name);
            self.canvas.text(x.saturating_add(REGISTER_VALUE * CELL), y, Size::Body, text, value.as_str());
        }
    }
}

/// The detail pane: the crash sheet when one is open, and else the three
/// parts about the selected process. Gives the grants it drew.
fn detail(
    canvas: &mut Canvas,
    theme: Theme,
    panes: &Panes,
    bench: &Bench,
    registers: Option<&[u8; REGISTERS_SIZE]>,
) -> Range<usize> {
    let rect = panes.detail;
    let mut shown = 0..0;
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Void));
        let mut pane = Pane { canvas, theme, panes, line: 0 };
        let Some(row) = bench.selected() else {
            pane.say(0, Token::Text2, "No process is selected");
            return;
        };
        if let Some(crash) = bench.open_crash() {
            pane.sheet(bench, crash, registers);
        } else {
            pane.doing(bench, row);
            shown = pane.access(bench, row);
            pane.crashes(bench);
        }
    });
    shown
}

/// One event of the strip: when, what, and of whom with what. Gives how
/// many cells it takes.
fn event(record: &AuditRecord) -> (Buf<16>, &'static str, Buf<176>) {
    let mut about = Buf::new();
    let _ = write!(about, "{}", name_of(&record.name));
    // An entry of a crash or of an end is about nothing.
    if !record.label().is_empty() {
        let _ = about.write_char(' ');
        quoted(&mut about, record.label());
    }
    if record.count > 1 {
        let _ = write!(about, " {CRASHED}{}", record.count);
    }
    (since(record.time_ms), happened(record.kind), about)
}

/// The strip of the last events, the newest on the left. An event that has
/// no room is left out, but for the newest, which ends where the strip does.
fn events(canvas: &mut Canvas, theme: Theme, rect: Rect, bench: &Bench) {
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Panel));
        widgets::rule(canvas, theme, rect.x, rect.y, rect.w);
        let (y, end) = (widgets::middle(rect, Size::Body), rect.right().saturating_sub(PADDING));
        let mut x = rect.x.saturating_add(PADDING);
        if bench.events().is_empty() {
            canvas.text(x, y, Size::Body, theme.rgb(Token::Muted), "No events yet");
        }
        for (index, record) in bench.events().iter().enumerate() {
            let (when, kind, about) = event(record);
            let cells = when.len() + kind.len() + about.as_str().chars().count() + 2;
            if index > 0 && x.saturating_add(cells as u32 * CELL) > end {
                break;
            }
            x = canvas.text(x, y, Size::Body, theme.rgb(Token::Muted), when.as_str()).saturating_add(CELL);
            x = canvas.text(x, y, Size::Body, theme.rgb(Token::Text), kind).saturating_add(CELL);
            x = canvas.text(x, y, Size::Body, theme.rgb(Token::Text2), about.as_str()).saturating_add(GAP);
        }
    });
}

/// The line of keys: only what can be done now. While a question or the
/// sheet is open it says how to answer or to close it, and while a process
/// is looked for it has what is typed, with the caret.
fn keys(canvas: &mut Canvas, theme: Theme, rect: Rect, bench: &Bench) {
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Base));
        let (x, y) = (rect.x.saturating_add(PADDING), widgets::middle(rect, Size::Body));
        let muted = theme.rgb(Token::Muted);
        let mut line = Buf::<160>::new();
        match bench.focus() {
            Focus::Find => {
                let x = canvas.text(x, y, Size::Body, muted, "Find a process:");
                let x = canvas.text(x.saturating_add(CELL), y, Size::Body, theme.rgb(Token::Text), bench.find());
                canvas.fill(Rect::new(x, y, 2, Size::Body.height()), theme.rgb(Token::Cyan));
                let end = rect.right().saturating_sub(PADDING);
                canvas.text_end(end, y, Size::Body, muted, "Enter or Esc done");
                return;
            }
            Focus::Revoke | Focus::End => line.push_str("Left/Right move   Enter choose   Esc keep"),
            Focus::Crash => line.push_str("Esc close"),
            Focus::Table | Focus::Grants | Focus::Crashes => {
                let row = bench.selected();
                let app = row.is_some_and(Row::is_app);
                line.push_str("Up/Down process   Tab pane   Enter open");
                if app && bench.grants().iter().any(Grant::can_revoke) {
                    line.push_str("   R revoke");
                }
                if app && row.is_some_and(Row::is_alive) {
                    line.push_str("   K end");
                }
                if !bench.crashes().is_empty() {
                    line.push_str("   C crash");
                }
                let _ = write!(line, "   S sort by {}   / find   Esc desktop", bench.sort().word());
                true
            }
        };
        canvas.text(x, y, Size::Body, muted, line.as_str());
    });
}

/// The Workbench on the whole screen. `registers` are those of the crash on
/// the open sheet, when the program has them; they are drawn only when the
/// model shows them. Gives the grants of the selected process that the
/// frame shows, for the text copies.
pub fn draw(
    canvas: &mut Canvas,
    theme: Theme,
    layout: &Layout,
    bench: &Bench,
    registers: Option<&[u8; REGISTERS_SIZE]>,
) -> Range<usize> {
    let panes = layout.bench();
    header(canvas, theme, layout, panes.header, bench);
    heads(canvas, theme, panes.heads, bench.sort());
    table(canvas, theme, &panes, bench);
    // The column between the table and the pane.
    let (left, top) = (panes.table.right(), panes.heads.y);
    let between = Rect::new(left, top, panes.detail.x.saturating_sub(left), panes.table.bottom().saturating_sub(top));
    canvas.fill(between, theme.rgb(Token::Border));
    title(canvas, theme, panes.title, bench);
    let shown = detail(canvas, theme, &panes, bench, registers);
    events(canvas, theme, panes.events, bench);
    keys(canvas, theme, panes.keys, bench);
    shown
}
