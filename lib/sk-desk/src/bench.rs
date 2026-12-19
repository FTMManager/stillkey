//! The Workbench's model (docs/12 section 9.5, docs/05 section 3.2): the
//! table of processes, what the selected one may reach, where the keys go,
//! and the text copies of what is on the screen. It is told what the kernel
//! and `permd` say, and says what to ask of `permd` and of `init`; it calls
//! nothing itself.
//!
//! One look is `begin`, a `process` for every record, `listed`, then every
//! `grant`, `held`, `waiting` and `crash`, `totals`, and `end`. What is known
//! of the selected process is known from the last look only: when the
//! selection moves it is forgotten, so no key acts on what belongs to
//! another process.

use core::cmp::Ordering;
use core::fmt::Write;
use core::ops::Range;

use sk_ui::buf::Buf;
use stillkey_abi::TICK_NS;
use stillkey_abi::diag::{
    AuditRecord, CLASS_APP, CLASS_SYSTEM, CRASH_HAS_REGISTERS, CrashRecord, GRANT_ACTIVE, GRANT_REVOKED, GrantRecord,
    NO_IMAGE_OFFSET, ProcessRecord, STATE_ALIVE, STATE_CRASHED, STATE_ENDED, Totals, name_of, text_of,
};
use stillkey_abi::keys::{
    ALT, BACKSPACE, CTRL, DOWN, END, ENTER, ESC, HOME, LEFT, PAGE_DOWN, PAGE_UP, RIGHT, SHIFT, SPACE, STATE_DOWN,
    STATE_UP, TAB, UP,
};
use stillkey_abi::launcher;

use crate::copies::Copies;
use crate::keys::KeyEvent;

/// The rows the table has: every process of one boot (D-K-17).
pub const ROWS: usize = 64;
/// The grants that are kept of the selected process: as many as `permd`
/// lets one process hold, so that every grant that can be taken back has
/// its place. Where the kernel has more records of the process, those of
/// the oldest grants that ended have none.
pub const GRANTS: usize = 64;
/// The most grants a frame shows, each with its line of the text copies.
pub const GRANT_LINES: usize = 8;
/// The waiting requests and the crashes that are kept of the selected
/// process: the newest of each.
pub const ASKS: usize = 4;
pub const CRASHES: usize = 4;
/// The events of the strip.
pub const EVENTS: usize = 6;
/// The longest text to find a name by.
pub const FIND_MAX: usize = 16;
/// The longest label and the longest path that are kept.
const TEXT_MAX: usize = 112;

/// The share of the processor is measured over spans of at least this.
const CPU_SPAN_MS: u64 = 500;
const TICK_MS: u64 = TICK_NS / 1_000_000;

/// Which line of the text copies has which slot of the queue.
const SLOT_HEADER: usize = 0;
const SLOT_VIEW: usize = 1;
const SLOT_CRASH: usize = 2;
const SLOT_GRANT: usize = 3;
const SLOT_ASK: usize = SLOT_GRANT + GRANT_LINES;
const SLOT_MORE: usize = SLOT_ASK + ASKS;
const _: () = assert!(SLOT_MORE < crate::copies::SLOTS);

/// Where the keys go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Table,
    /// The grants of the selected process.
    Grants,
    /// Its crashes.
    Crashes,
    /// The question whether to revoke a grant.
    Revoke,
    /// The question whether to end the process.
    End,
    /// The crash sheet.
    Crash,
    /// The field that finds a process by its name.
    Find,
}

impl Focus {
    pub const fn word(self) -> &'static str {
        match self {
            Focus::Table => "table",
            Focus::Grants => "grants",
            Focus::Crashes => "crashes",
            Focus::Revoke => "revoke",
            Focus::End => "end",
            Focus::Crash => "crash",
            Focus::Find => "find",
        }
    }
}

/// The button of an open question that has the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    None,
    /// The acting button, on the left.
    Confirm,
    /// The keeping button, on the right.
    Keep,
}

impl Button {
    pub const fn word(self) -> &'static str {
        match self {
            Button::None => "none",
            Button::Confirm => "confirm",
            Button::Keep => "keep",
        }
    }
}

/// Where a process is in its life (docs/05 section 2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    Running,
    /// Alive, with a request that waits for an answer.
    Asks,
    Crashed,
    Exited,
    Ended,
}

impl Life {
    pub const fn word(self) -> &'static str {
        match self {
            Life::Running => "Running",
            Life::Asks => "Asks",
            Life::Crashed => "Crashed",
            Life::Exited => "Exited",
            Life::Ended => "Ended",
        }
    }
}

/// The order of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// As the processes were started, so that rows keep their place.
    Launch,
    Name,
    /// The most memory first.
    Memory,
}

impl Sort {
    pub const fn word(self) -> &'static str {
        match self {
            Sort::Launch => "start",
            Sort::Name => "name",
            Sort::Memory => "memory",
        }
    }
}

/// What a key asks of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Nothing,
    /// What is shown changed: look again and draw.
    Changed,
    /// Give the screen back.
    Leave,
    /// Ask `permd` to take this grant back.
    Revoke(u64),
    /// Ask `init` to end this process.
    End(u64),
}

/// One row of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub pid: u64,
    pub name: [u8; 16],
    pub class: u32,
    /// The kernel's word for where it is in its life.
    pub state: u32,
    pub wait_reason: u32,
    pub threads: u32,
    pub start_ms: u64,
    /// Its image, heap, stack, page tables and shared memory, in pages.
    pub pages: [u32; 5],
    /// Its share of the processor over the last span, in percent.
    pub cpu: u32,
    /// The grants it holds that are active.
    pub grants: u32,
    /// Its requests that wait for an answer.
    pub asks: u32,
    /// Whether the kernel keeps a crash record of it.
    pub crashed: bool,
    /// The ticks it had run at `measured_ms`.
    ticks: u64,
    measured_ms: u64,
}

const NO_ROW: Row = Row {
    pid: 0,
    name: [0; 16],
    class: 0,
    state: 0,
    wait_reason: 0,
    threads: 0,
    start_ms: 0,
    pages: [0; 5],
    cpu: 0,
    grants: 0,
    asks: 0,
    crashed: false,
    ticks: 0,
    measured_ms: 0,
};

impl Row {
    pub fn name(&self) -> &str {
        name_of(&self.name)
    }

    pub const fn is_alive(&self) -> bool {
        self.state == STATE_ALIVE
    }

    /// Whether it is an app. Everything else is a trusted service, which is
    /// shown and is neither ended nor revoked from here.
    pub const fn is_app(&self) -> bool {
        self.class == CLASS_APP
    }

    pub const fn life(&self) -> Life {
        match self.state {
            STATE_ALIVE if self.asks > 0 => Life::Asks,
            STATE_ALIVE => Life::Running,
            STATE_CRASHED => Life::Crashed,
            STATE_ENDED => Life::Ended,
            _ => Life::Exited,
        }
    }

    /// Its memory: the five counts added up.
    pub fn kib(&self) -> u64 {
        self.pages.iter().map(|&pages| u64::from(pages)).sum::<u64>() * 4
    }

    /// Whether it is an app that the launcher's registry declares Outside:
    /// one that talks to a model outside the machine (docs/13 section 4).
    /// The class is the kernel's word, so a service with such a name is a
    /// service.
    pub fn outside(&self) -> bool {
        let row = launcher::row_of_process(self.name().as_bytes()).and_then(launcher::row);
        self.is_app() && row.is_some_and(|row| row.outside)
    }

    /// What it may reach, as the text copies say it: `system`, `files:<n>`
    /// or `none`, and `grants:<n>` for an Outside program, whose grants are
    /// not all over files.
    pub fn access(&self) -> Buf<16> {
        let mut text = Buf::new();
        let _ = match (self.class, self.grants) {
            (CLASS_SYSTEM, _) => write!(text, "system"),
            (_, 0) => write!(text, "none"),
            (_, grants) if self.outside() => write!(text, "grants:{grants}"),
            (_, files) => write!(text, "files:{files}"),
        };
        text
    }
}

/// The text of a field that is kept: what is valid of it.
fn kept(bytes: &[u8]) -> &str {
    match core::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => core::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or(""),
    }
}

/// One grant of the selected process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    pub id: u64,
    /// The kernel's word: active, revoked or released.
    pub state: u32,
    pub created_ms: u64,
    pub ended_ms: u64,
    /// When it was revoked; 0 if it never was.
    pub revoked_ms: u64,
    pub actor: u32,
    /// The messages its holder sent through it; 0 for a file's grant.
    pub uses: u64,
    /// Whether `permd` lists it, and so can take it back.
    pub held: bool,
    label: [u8; TEXT_MAX],
}

const NO_GRANT: Grant = Grant {
    id: 0,
    state: 0,
    created_ms: 0,
    ended_ms: 0,
    revoked_ms: 0,
    actor: 0,
    uses: 0,
    held: false,
    label: [0; TEXT_MAX],
};

impl Grant {
    /// The label's two parts: `read /docs/welcome.txt`.
    fn parts(&self) -> (&str, &str) {
        let text = kept(text_of(&self.label));
        text.split_once(' ').unwrap_or((text, ""))
    }

    pub fn action(&self) -> &str {
        self.parts().0
    }

    pub fn path(&self) -> &str {
        self.parts().1
    }

    /// The process name of the app a delegation is over (D-K-37); `None`
    /// for the grant of a file, whose path begins with a slash.
    pub fn app(&self) -> Option<&str> {
        self.path().strip_prefix("app:").filter(|name| !name.is_empty())
    }

    pub const fn word(&self) -> &'static str {
        match self.state {
            GRANT_ACTIVE => "Active",
            GRANT_REVOKED => "Revoked",
            _ => "Released",
        }
    }

    /// Whether the Revoke control is there for it.
    pub const fn can_revoke(&self) -> bool {
        self.state == GRANT_ACTIVE && self.held
    }
}

/// One request of the selected process that waits for an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: u64,
    path: [u8; TEXT_MAX],
    len: usize,
}

const NO_ASK: Ask = Ask { id: 0, path: [0; TEXT_MAX], len: 0 };

impl Ask {
    pub fn path(&self) -> &str {
        kept(&self.path[..self.len])
    }
}

/// The header's counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// The processes that are alive.
    pub processes: u32,
    /// The grants that are active, of every process.
    pub grants: u32,
    /// The crashes since boot.
    pub crashes: u32,
    /// The requests that wait for an answer, of every process.
    pub asking: u32,
}

/// A few things of one kind, in a place of a fixed size.
#[derive(Clone, Copy)]
struct List<T: Copy, const N: usize> {
    items: [T; N],
    len: usize,
}

impl<T: Copy, const N: usize> List<T, N> {
    const fn new(fill: T) -> Self {
        List { items: [fill; N], len: 0 }
    }

    fn as_slice(&self) -> &[T] {
        &self.items[..self.len]
    }

    fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.items[..self.len]
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    /// Puts `item` last. A full list lets its first go.
    fn push(&mut self, item: T) {
        if self.len == N {
            self.items.copy_within(1.., 0);
            self.len -= 1;
        }
        self.items[self.len] = item;
        self.len += 1;
    }

    /// Takes out what is at `place`; what follows it moves up.
    fn remove(&mut self, place: usize) {
        if place < self.len {
            self.items.copy_within(place + 1..self.len, place);
            self.len -= 1;
        }
    }

    /// Puts `item` first. A full list lets its last go.
    fn push_front(&mut self, item: T) {
        self.insert(0, item);
    }

    /// Puts `item` at `place`, before what is there. A full list lets its
    /// last go, and has no place after its last.
    fn insert(&mut self, place: usize, item: T) {
        if place >= N || place > self.len {
            return;
        }
        let stay = self.len.min(N - 1);
        self.items.copy_within(place..stay, place + 1);
        self.items[place] = item;
        self.len = stay + 1;
    }
}

const NO_CRASH: CrashRecord = CrashRecord {
    seq: 0,
    time_ms: 0,
    pid: 0,
    rip: 0,
    addr: 0,
    image_offset: 0,
    error: 0,
    vector: 0,
    flags: 0,
    digest: [0; 8],
    name: [0; 16],
};

const NO_EVENT: AuditRecord = AuditRecord {
    seq: 0,
    time_ms: 0,
    pid: 0,
    grant: 0,
    last_ms: 0,
    kind: 0,
    actor: 0,
    reason: 0,
    count: 0,
    name: [0; 16],
    label_len: 0,
    label: [0; 136],
};

const NO_TOTALS: Totals =
    Totals { change: 0, uptime_ms: 0, total_pages: 0, free_pages: 0, kernel_pages: 0, processes: 0, crashes: 0 };

/// The model.
pub struct Bench {
    /// Whether registers may be read (`debug=registers`).
    debug: bool,
    /// Whether the Workbench is in front.
    front: bool,
    /// The next report writes every line anew.
    anew: bool,
    /// The program that was in front when the Workbench came there, until
    /// the processes are listed.
    behind: Option<u64>,
    rows: [Row; ROWS],
    count: usize,
    /// The rows in the order of the table.
    order: [u8; ROWS],
    sort: Sort,
    /// The PID of the selected row; 0 for none.
    selected: u64,
    /// The first row on the screen, and how many it has.
    top: usize,
    page: usize,
    focus: Focus,
    button: Button,
    /// Where the focus returns when a question or the sheet closes.
    back: Focus,
    /// What an open question is about: the grant's id, the process's PID, or
    /// the sequence number of the crash on the sheet.
    asked: u64,
    grant_at: usize,
    crash_at: usize,
    grants: List<Grant, GRANTS>,
    asks: List<Ask, ASKS>,
    /// Newest first.
    crashes: List<CrashRecord, CRASHES>,
    /// Newest first.
    events: List<AuditRecord, EVENTS>,
    find: Buf<FIND_MAX>,
    now_ms: u64,
    totals: Totals,
    active: u32,
    asking: u32,
}

// The Workbench has one `Bench`, in a static of its own. Should one ever be
// built on a stack, it is well below the 64 KiB a program has there.
const _: () = assert!(core::mem::size_of::<Bench>() <= 24 << 10);

impl Bench {
    pub const fn new(debug: bool) -> Bench {
        Bench {
            debug,
            front: false,
            anew: false,
            behind: None,
            rows: [NO_ROW; ROWS],
            count: 0,
            order: [0; ROWS],
            sort: Sort::Launch,
            selected: 0,
            top: 0,
            page: ROWS,
            focus: Focus::Table,
            button: Button::None,
            back: Focus::Table,
            asked: 0,
            grant_at: 0,
            crash_at: 0,
            grants: List::new(NO_GRANT),
            asks: List::new(NO_ASK),
            crashes: List::new(NO_CRASH),
            events: List::new(NO_EVENT),
            find: Buf::new(),
            now_ms: 0,
            totals: NO_TOTALS,
            active: 0,
            asking: 0,
        }
    }

    /// Registers may be read (`debug=registers`): said once, before the
    /// first look.
    pub fn allow_registers(&mut self) {
        self.debug = true;
    }

    // ---- One look ---------------------------------------------------------

    /// A look begins at `now_ms`: what the last one counted is forgotten.
    pub fn begin(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        self.active = 0;
        self.asking = 0;
        self.grants.clear();
        self.asks.clear();
        self.crashes.clear();
        for row in &mut self.rows[..self.count] {
            (row.grants, row.asks, row.crashed) = (0, 0, false);
        }
    }

    fn place_of(&self, pid: u64) -> Option<usize> {
        self.rows[..self.count].iter().position(|row| row.pid == pid && pid != 0)
    }

    /// One process, as the kernel says it is. A PID is never used again, so
    /// a row is its process for good.
    pub fn process(&mut self, record: &ProcessRecord) {
        let place = match self.place_of(record.pid) {
            Some(place) => place,
            None if self.count < ROWS && record.pid != 0 => {
                let row = Row { pid: record.pid, ticks: record.cpu_ticks, measured_ms: self.now_ms, ..NO_ROW };
                self.rows[self.count] = row;
                self.count += 1;
                self.count - 1
            }
            None => return,
        };
        let row = &mut self.rows[place];
        row.name = record.name;
        row.class = record.class;
        row.state = record.state;
        row.wait_reason = record.wait_reason;
        row.threads = record.threads;
        row.start_ms = record.start_ms;
        row.pages =
            [record.image_pages, record.heap_pages, record.stack_pages, record.table_pages, record.shared_pages];
        let span = self.now_ms.saturating_sub(row.measured_ms);
        if span >= CPU_SPAN_MS {
            let ran = record.cpu_ticks.saturating_sub(row.ticks).saturating_mul(TICK_MS);
            row.cpu = (ran.saturating_mul(100) / span).min(100) as u32;
            (row.ticks, row.measured_ms) = (record.cpu_ticks, self.now_ms);
        }
        if !row.is_alive() {
            row.cpu = 0;
        }
    }

    /// Every process was named. The program that was in front is selected;
    /// without a selection it is the first row.
    pub fn listed(&mut self) {
        if let Some(pid) = self.behind.take()
            && self.place_of(pid).is_some()
        {
            self.select(pid);
        }
        if self.place_of(self.selected).is_none() {
            let first = self.rows[..self.count].first().map_or(0, |row| row.pid);
            self.select(first);
        }
        self.arrange();
    }

    /// One grant record of the kernel.
    pub fn grant(&mut self, record: &GrantRecord) {
        if record.state == GRANT_ACTIVE {
            self.active = self.active.saturating_add(1);
            if let Some(place) = self.place_of(record.grantee_pid) {
                self.rows[place].grants = self.rows[place].grants.saturating_add(1);
            }
        }
        if record.grantee_pid == self.selected && self.selected != 0 {
            let mut label = [0u8; TEXT_MAX];
            let text = text_of(&record.label);
            let len = text.len().min(TEXT_MAX);
            label[..len].copy_from_slice(&text[..len]);
            self.keep(Grant {
                id: record.id,
                state: record.state,
                created_ms: record.created_ms,
                ended_ms: record.ended_ms,
                revoked_ms: record.revoked_ms,
                actor: record.actor,
                uses: record.uses,
                held: false,
                label,
            });
        }
    }

    /// Keeps one more grant of the selected process. Without a place left,
    /// the record of the oldest grant that ended goes, which may be the
    /// new one: a grant that is active is never the one without a place
    /// while there are no more of them than places, and `permd` lets no
    /// process hold more.
    fn keep(&mut self, grant: Grant) {
        if self.grants.len < GRANTS {
            return self.grants.push(grant);
        }
        let kept = self.grants.as_slice().iter().enumerate();
        let oldest = kept.filter(|(_, kept)| kept.state != GRANT_ACTIVE).min_by_key(|(_, kept)| kept.id);
        if let Some((place, ended)) = oldest.map(|(place, kept)| (place, kept.id))
            && (grant.state == GRANT_ACTIVE || ended < grant.id)
        {
            self.grants.remove(place);
            self.grants.push(grant);
        }
    }

    /// A grant that `permd` lists: it can be taken back.
    pub fn held(&mut self, grant_id: u64) {
        if let Some(grant) = self.grants.as_mut_slice().iter_mut().find(|grant| grant.id == grant_id) {
            grant.held = true;
        }
    }

    /// A request in `permd`'s list of those that wait for an answer.
    pub fn waiting(&mut self, request_id: u64, pid: u64, path: &[u8]) {
        self.asking = self.asking.saturating_add(1);
        if let Some(place) = self.place_of(pid) {
            self.rows[place].asks = self.rows[place].asks.saturating_add(1);
        }
        if pid == self.selected && pid != 0 {
            let mut ask = Ask { id: request_id, ..NO_ASK };
            ask.len = path.len().min(TEXT_MAX);
            ask.path[..ask.len].copy_from_slice(&path[..ask.len]);
            self.asks.push(ask);
        }
    }

    /// One crash record of the kernel; they come oldest first.
    pub fn crash(&mut self, record: &CrashRecord) {
        if let Some(place) = self.place_of(record.pid) {
            self.rows[place].crashed = true;
        }
        if record.pid == self.selected && record.pid != 0 {
            self.crashes.push_front(*record);
        }
    }

    pub fn totals(&mut self, totals: &Totals) {
        self.totals = *totals;
    }

    /// The look is over. A question about something that is no longer there
    /// to act on closes, and so does the sheet of a crash that is gone.
    pub fn end(&mut self) {
        self.grant_at = self.grant_at.min(self.grants.len.saturating_sub(1));
        self.crash_at = self.crash_at.min(self.crashes.len.saturating_sub(1));
        // The mark is where the grant of an open question is now: the
        // records can have moved since it was asked.
        if self.focus == Focus::Revoke
            && let Some(place) = self.grants.as_slice().iter().position(|grant| grant.id == self.asked)
        {
            self.grant_at = place;
        }
        let stands = match self.focus {
            Focus::Revoke => self.revocable(self.asked),
            Focus::End => self.endable(self.asked),
            Focus::Crash => self.open_crash().is_some(),
            _ => true,
        };
        if !stands {
            self.close();
        }
    }

    /// One entry of the audit log. The two rings are read one after the
    /// other, so the entries do not come in the order of their numbers: those
    /// with the highest are kept. An entry that comes again takes the place
    /// of what was kept of it: a refusal can be counted in an entry that
    /// exists.
    pub fn event(&mut self, record: &AuditRecord) {
        let kept = self.events.as_mut_slice();
        if let Some(same) = kept.iter_mut().find(|event| event.seq == record.seq) {
            *same = *record;
            return;
        }
        let place = kept.iter().position(|event| event.seq < record.seq).unwrap_or(kept.len());
        self.events.insert(place, *record);
    }

    /// The number from which the rings are read: no entry below it can be
    /// among the last events, and every one from it on can have changed.
    pub fn events_from(&self) -> u64 {
        match self.events.as_slice().last() {
            Some(oldest) if self.events.len == EVENTS => oldest.seq,
            _ => 0,
        }
    }

    // ---- The screen -------------------------------------------------------

    /// The Workbench came to the front; `pid` is the program that was there,
    /// 0 for none. Every line is written anew.
    pub fn front(&mut self, pid: u64) {
        self.front = true;
        self.anew = true;
        self.behind = Some(pid);
        if self.place_of(pid).is_some() {
            self.select(pid);
        }
    }

    /// Something else is in front. What was open closes: a question is not
    /// answered by someone who comes back to it later.
    pub fn covered(&mut self) {
        self.front = false;
        self.focus = Focus::Table;
        self.back = Focus::Table;
        self.button = Button::None;
        self.find.clear();
    }

    pub const fn is_front(&self) -> bool {
        self.front
    }

    /// How many rows of the table the screen has.
    pub fn set_page(&mut self, rows: usize) {
        self.page = rows.max(1);
        self.scroll();
    }

    /// Selects the row of `pid`. What was known of the row before is
    /// forgotten. `false` when it is selected already.
    fn select(&mut self, pid: u64) -> bool {
        if pid == self.selected {
            return false;
        }
        self.selected = pid;
        self.grants.clear();
        self.asks.clear();
        self.crashes.clear();
        (self.grant_at, self.crash_at) = (0, 0);
        self.scroll();
        true
    }

    /// Puts the rows in the order of the table.
    fn arrange(&mut self) {
        let Bench { order, rows, sort, count, .. } = self;
        for (place, slot) in order[..*count].iter_mut().enumerate() {
            *slot = place as u8;
        }
        let by = |a: &u8, b: &u8| -> Ordering {
            let (left, right) = (&rows[usize::from(*a)], &rows[usize::from(*b)]);
            let first = match sort {
                Sort::Launch => Ordering::Equal,
                Sort::Name => left.name().cmp(right.name()),
                Sort::Memory => right.kib().cmp(&left.kib()),
            };
            first.then(a.cmp(b))
        };
        order[..*count].sort_unstable_by(by);
        self.scroll();
    }

    /// Keeps the selected row on the screen.
    fn scroll(&mut self) {
        let place = self.selected_place().unwrap_or(0);
        if place < self.top {
            self.top = place;
        } else if place >= self.top + self.page {
            self.top = place + 1 - self.page;
        }
    }

    fn revocable(&self, grant_id: u64) -> bool {
        let app = self.selected().is_some_and(Row::is_app);
        app && self.grants.as_slice().iter().any(|grant| grant.id == grant_id && grant.can_revoke())
    }

    fn endable(&self, pid: u64) -> bool {
        self.selected().is_some_and(|row| row.pid == pid && row.is_alive() && row.is_app())
    }

    /// Opens a question or the sheet; the focus returns to where it is now.
    fn open(&mut self, focus: Focus, button: Button, about: u64) -> Act {
        self.back = self.focus;
        self.focus = focus;
        self.button = button;
        self.asked = about;
        Act::Changed
    }

    fn close(&mut self) {
        self.focus = self.back;
        self.button = Button::None;
    }

    // ---- Keys -------------------------------------------------------------

    /// A key. Covered, the Workbench takes none.
    pub fn key(&mut self, event: KeyEvent) -> Act {
        if !self.front || event.state == STATE_UP || event.mods & (CTRL | ALT) != 0 {
            return Act::Nothing;
        }
        let down = event.state == STATE_DOWN;
        match self.focus {
            Focus::Find => self.find_key(event.key, down),
            // A key that is held answers no question.
            Focus::Revoke | Focus::End if down => self.question_key(event.key),
            Focus::Crash if down && event.key == ESC => {
                self.close();
                Act::Changed
            }
            Focus::Revoke | Focus::End | Focus::Crash => Act::Nothing,
            Focus::Table | Focus::Grants | Focus::Crashes => self.pane_key(event, down),
        }
    }

    /// Moves the selection to the place `to` gives for the place it has and
    /// the last place.
    fn step(&mut self, to: impl FnOnce(usize, usize) -> usize) -> Act {
        let Some(place) = self.selected_place() else {
            return Act::Nothing;
        };
        let last = self.count - 1;
        let pid = self.rows[usize::from(self.order[to(place, last).min(last)])].pid;
        if self.select(pid) { Act::Changed } else { Act::Nothing }
    }

    /// Moves the mark in a list of `len` things one up or one down.
    fn walk(at: &mut usize, len: usize, down: bool) -> Act {
        let to = if down { (*at + 1).min(len.saturating_sub(1)) } else { at.saturating_sub(1) };
        if core::mem::replace(at, to) == to { Act::Nothing } else { Act::Changed }
    }

    fn pane_key(&mut self, event: KeyEvent, down: bool) -> Act {
        let page = self.page;
        let letter = u8::try_from(event.key).map_or(0, |byte| byte.to_ascii_lowercase());
        let acts = matches!(self.focus, Focus::Table | Focus::Grants);
        match (self.focus, event.key) {
            (Focus::Table, UP) => self.step(|at, _| at.saturating_sub(1)),
            (Focus::Table, DOWN) => self.step(|at, _| at + 1),
            (Focus::Table, PAGE_UP) => self.step(|at, _| at.saturating_sub(page)),
            (Focus::Table, PAGE_DOWN) => self.step(|at, _| at + page),
            (Focus::Table, HOME) => self.step(|_, _| 0),
            (Focus::Table, END) => self.step(|_, last| last),
            (Focus::Grants, UP | DOWN) => Self::walk(&mut self.grant_at, self.grants.len, event.key == DOWN),
            (Focus::Crashes, UP | DOWN) => Self::walk(&mut self.crash_at, self.crashes.len, event.key == DOWN),
            // What follows is done once for a press.
            _ if !down => Act::Nothing,
            (focus, TAB) => {
                let back = event.mods & SHIFT != 0;
                self.focus = match (focus, back) {
                    (Focus::Table, false) | (Focus::Crashes, true) => Focus::Grants,
                    (Focus::Grants, false) | (Focus::Table, true) => Focus::Crashes,
                    _ => Focus::Table,
                };
                Act::Changed
            }
            (Focus::Table, ENTER) => {
                self.focus = Focus::Grants;
                Act::Changed
            }
            (Focus::Grants, ENTER) => self.revoke_key(),
            (Focus::Crashes, ENTER) => self.crash_key(),
            (Focus::Table, ESC) => Act::Leave,
            (_, ESC) => {
                self.focus = Focus::Table;
                Act::Changed
            }
            _ if acts && letter == b'r' => self.revoke_key(),
            _ if acts && letter == b'k' => match self.selected().map(|row| row.pid) {
                Some(pid) if self.endable(pid) => self.open(Focus::End, Button::Keep, pid),
                _ => Act::Nothing,
            },
            _ if letter == b'c' => self.crash_key(),
            _ if acts && letter == b's' => {
                self.sort = match self.sort {
                    Sort::Launch => Sort::Name,
                    Sort::Name => Sort::Memory,
                    Sort::Memory => Sort::Launch,
                };
                self.arrange();
                Act::Changed
            }
            _ if acts && letter == b'/' => {
                self.find.clear();
                self.focus = Focus::Find;
                Act::Changed
            }
            _ => Act::Nothing,
        }
    }

    /// `R`, and `Enter` on a grant. From the table it asks at once when one
    /// grant can be revoked, and goes to the first of them when there are
    /// more; on a grant it asks about that one.
    fn revoke_key(&mut self) -> Act {
        if !self.selected().is_some_and(Row::is_app) {
            return Act::Nothing;
        }
        let grants = self.grants.as_slice();
        let mut open = grants.iter().enumerate().filter(|(_, grant)| grant.can_revoke());
        let pick = match self.focus {
            Focus::Table => match (open.next(), open.next()) {
                (Some((at, grant)), None) => Some((at, grant.id, true)),
                (Some((at, grant)), Some(_)) => Some((at, grant.id, false)),
                _ => None,
            },
            _ => grants
                .get(self.grant_at)
                .filter(|grant| grant.can_revoke())
                .map(|grant| (self.grant_at, grant.id, true)),
        };
        match pick {
            Some((at, id, true)) => {
                self.grant_at = at;
                self.open(Focus::Revoke, Button::Confirm, id)
            }
            Some((at, _, false)) => {
                self.grant_at = at;
                self.focus = Focus::Grants;
                Act::Changed
            }
            None => Act::Nothing,
        }
    }

    /// `C`, and `Enter` on a crash: the sheet of the crash that has the
    /// focus, or of the newest.
    fn crash_key(&mut self) -> Act {
        let at = if self.focus == Focus::Crashes { self.crash_at } else { 0 };
        match self.crashes.as_slice().get(at).map(|record| record.seq) {
            Some(seq) => {
                self.crash_at = at;
                self.open(Focus::Crash, Button::None, seq)
            }
            None => Act::Nothing,
        }
    }

    /// A key on an open question.
    fn question_key(&mut self, key: u32) -> Act {
        let to = match key {
            LEFT => Button::Confirm,
            RIGHT => Button::Keep,
            TAB if self.button == Button::Confirm => Button::Keep,
            TAB => Button::Confirm,
            ESC => {
                self.close();
                return Act::Changed;
            }
            ENTER | SPACE => {
                let act = match (self.focus, self.button) {
                    (Focus::Revoke, Button::Confirm) if self.revocable(self.asked) => Act::Revoke(self.asked),
                    (Focus::End, Button::Confirm) if self.endable(self.asked) => Act::End(self.asked),
                    _ => Act::Changed,
                };
                self.close();
                return act;
            }
            _ => return Act::Nothing,
        };
        if core::mem::replace(&mut self.button, to) == to { Act::Nothing } else { Act::Changed }
    }

    /// A key while the field is open: every printable key is text.
    fn find_key(&mut self, key: u32, down: bool) -> Act {
        match key {
            ESC | ENTER if down => self.focus = Focus::Table,
            BACKSPACE => {
                if self.find.pop().is_none() {
                    return Act::Nothing;
                }
            }
            0x20..=0x7E if self.find.len() < FIND_MAX => _ = self.find.push(key as u8 as char),
            _ => return Act::Nothing,
        }
        let has = |row: &Row| {
            let (name, text) = (row.name().as_bytes(), self.find.as_str().as_bytes());
            !text.is_empty() && name.windows(text.len()).any(|part| part.eq_ignore_ascii_case(text))
        };
        let found = self.order[..self.count].iter().map(|&at| &self.rows[usize::from(at)]).find(|row| has(row));
        if let Some(pid) = found.map(|row| row.pid) {
            self.select(pid);
        }
        Act::Changed
    }

    // ---- The text copies --------------------------------------------------

    /// Queues the lines of the frame that the `Present` with the number
    /// `seq` shows (docs/12 section 8.7). Covered, the Workbench writes none.
    /// `given` says whether the kernel gave the registers of the crash on
    /// the sheet, for a sheet that shows them. `shown` are the grants the
    /// frame shows, as the view gave them: each has its line, and one more
    /// line counts the grants of the process that the frame does not show.
    pub fn report(&mut self, seq: u32, copies: &mut Copies, given: bool, shown: Range<usize>) {
        if !self.front {
            return;
        }
        if core::mem::take(&mut self.anew) {
            copies.forget();
        }
        let counts = self.counts();
        let debug = u32::from(self.debug);
        copies.framed(
            SLOT_HEADER,
            "HEADER",
            seq,
            format_args!(
                "processes={} grants={} crashes={} asking={} debug={debug}",
                counts.processes, counts.grants, counts.crashes, counts.asking
            ),
        );
        let Some(row) = self.selected().copied() else {
            return;
        };
        let pid = row.pid;
        // The mark of an Outside program is in the line of its row (D-UI-14).
        let outside = if row.outside() { " outside=1" } else { "" };
        copies.framed(
            SLOT_VIEW,
            "VIEW",
            seq,
            format_args!(
                "pid={pid} name={} state={} access={} focus={} button={}{outside}",
                row.name(),
                row.life().word(),
                row.access().as_str(),
                self.focus.word(),
                self.button.word()
            ),
        );
        let grants = self.grants.as_slice();
        let end = shown.end.min(grants.len());
        let start = shown.start.min(end);
        let end = end.min(start + GRANT_LINES);
        for (place, at) in (start..end).enumerate() {
            let grant = &grants[at];
            let focused = u32::from(self.focus == Focus::Grants && at == self.grant_at);
            copies.framed(
                SLOT_GRANT + place,
                "GRANT",
                seq,
                format_args!(
                    "pid={pid} grant={} state={} revoked={} focused={focused} action={} path={}",
                    grant.id,
                    grant.word(),
                    u32::from(grant.revoked_ms != 0),
                    grant.action(),
                    grant.path()
                ),
            );
        }
        // The crash sheet covers the pane: it shows no grant, and none is counted.
        match grants.len() - (end - start) {
            _ if self.focus == Focus::Crash => {}
            0 => copies.forget_slot(SLOT_MORE),
            rest => copies.framed(SLOT_MORE, "MORE", seq, format_args!("pid={pid} grants={rest}")),
        }
        for (at, ask) in self.asks.as_slice().iter().enumerate() {
            let rest = format_args!("pid={pid} request={} action=read path={}", ask.id, ask.path());
            copies.framed(SLOT_ASK + at, "WAITING", seq, rest);
        }
        let Some(record) = self.open_crash() else {
            return copies.forget_slot(SLOT_CRASH);
        };
        let mut offset = Buf::<20>::new();
        let _ = match record.image_offset {
            NO_IMAGE_OFFSET => write!(offset, "-"),
            at => write!(offset, "{at:#x}"),
        };
        copies.framed(
            SLOT_CRASH,
            "CRASH",
            seq,
            format_args!(
                "pid={} name={} vector={} addr={:#x} rip={:#x} offset={} registers={}",
                record.pid,
                name_of(&record.name),
                record.vector,
                record.addr,
                record.rip,
                offset.as_str(),
                if self.registers_shown() && given { "shown" } else { "hidden" }
            ),
        );
    }

    // ---- What is drawn ----------------------------------------------------

    pub const fn debug(&self) -> bool {
        self.debug
    }

    pub const fn focus(&self) -> Focus {
        self.focus
    }

    pub const fn button(&self) -> Button {
        self.button
    }

    pub const fn sort(&self) -> Sort {
        self.sort
    }

    /// The text of the field that finds a process.
    pub fn find(&self) -> &str {
        self.find.as_str()
    }

    pub const fn row_count(&self) -> usize {
        self.count
    }

    /// The row at `place` of the table, in its order.
    pub fn row(&self, place: usize) -> Option<&Row> {
        self.order[..self.count].get(place).map(|&at| &self.rows[usize::from(at)])
    }

    /// The place of the first row that is on the screen.
    pub const fn top(&self) -> usize {
        self.top
    }

    pub fn selected(&self) -> Option<&Row> {
        self.place_of(self.selected).map(|at| &self.rows[at])
    }

    /// The place of the selected row in the table.
    pub fn selected_place(&self) -> Option<usize> {
        let at = self.place_of(self.selected)?;
        self.order[..self.count].iter().position(|&place| usize::from(place) == at)
    }

    /// The grants of the selected process, in the order of the kernel's
    /// records.
    pub fn grants(&self) -> &[Grant] {
        self.grants.as_slice()
    }

    /// Which of them has the focus, or had it last.
    pub const fn grant_at(&self) -> usize {
        self.grant_at
    }

    /// The requests of the selected process that wait for an answer.
    pub fn asks(&self) -> &[Ask] {
        self.asks.as_slice()
    }

    /// The crashes of the selected process, newest first.
    pub fn crashes(&self) -> &[CrashRecord] {
        self.crashes.as_slice()
    }

    pub const fn crash_at(&self) -> usize {
        self.crash_at
    }

    /// The grant an open question is about.
    pub fn confirming(&self) -> Option<&Grant> {
        let asked = self.focus == Focus::Revoke;
        self.grants.as_slice().iter().find(|grant| asked && grant.id == self.asked)
    }

    /// The crash on the open sheet.
    pub fn open_crash(&self) -> Option<&CrashRecord> {
        let open = self.focus == Focus::Crash;
        self.crashes.as_slice().iter().find(|record| open && record.seq == self.asked)
    }

    /// Whether the open sheet has the Registers section: only in debug
    /// mode, only of an app, and only when the kernel kept them.
    pub fn registers_shown(&self) -> bool {
        let kept = self.open_crash().is_some_and(|record| record.flags & CRASH_HAS_REGISTERS != 0);
        self.debug && kept && self.selected().is_some_and(Row::is_app)
    }

    /// The last events of the audit log, newest first.
    pub fn events(&self) -> &[AuditRecord] {
        self.events.as_slice()
    }

    pub const fn counts(&self) -> Counts {
        Counts {
            processes: self.totals.processes,
            grants: self.active,
            crashes: self.totals.crashes,
            asking: self.asking,
        }
    }

    /// The memory that is in use and all of it, in KiB.
    pub const fn memory_kib(&self) -> (u64, u64) {
        let used = self.totals.total_pages.saturating_sub(self.totals.free_pages);
        (used.saturating_mul(4), self.totals.total_pages.saturating_mul(4))
    }

    /// When the last look was, in milliseconds since boot.
    pub const fn now_ms(&self) -> u64 {
        self.now_ms
    }
}
