//! `desktop` (docs/12 section 9.3): the program that has the screen and the
//! keyboard. One loop: the keyboard first, then what `init` and `permd` say,
//! then the windows, then the control channels of the delegations (docs/13
//! section 8.5). After each turn it draws what changed into a buffer of its
//! own, copies that to the screen, and writes the text copies of what is
//! there. What it decides is in `sk_desk`; this file reads, sends and draws.

#![no_std]
#![no_main]

use core::{ptr, slice};

use libstill::abi::assist::{
    Assist, CONTROL_DONE, CONTROL_DROPPED, CONTROL_NOT_RUNNING, LARGE_MESSAGE, LINES_MAX, LinesBuf, TAKE_MAX, TEXT_MAX,
};
use libstill::abi::diag::{
    CrashRecord, GRANT_ACTIVE, GrantRecord, KIND_CRASHES, KIND_GRANTS, KIND_PROCESSES, KIND_SCREEN, KIND_TOTALS,
    ProcessRecord, SCREEN_BGRX, SCREEN_RGBX, STATE_CRASHED, ScreenRecord, Totals, text_of,
};
use libstill::abi::keys::FLAG_INJECTED;
use libstill::abi::launcher::{row as registry_row, row_of_process};
use libstill::abi::msg::{LAUNCH_CONTRAST, LAUNCH_DEBUG, MAX_MESSAGE, Msg, SURFACE_RGBX};
use libstill::abi::rights::{GRANT, MAP, READ, WRITE};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NOW, FIRST_HANDLE, GRANT_RECORDS, HandleItem, MESSAGE_MAX_BYTES, Status, WAIT_MANY_MAX, WaitItem, action,
};
use libstill::{
    Mapping, Memory, Message, StaticCell, alloc_bytes, channel_create, channel_read, clock, debug_write, diag_read,
    handle_close, input_read, out, recv, recv_large, send, send_assist, wait, wait_many,
};
use sk_desk::control::{CONTROLS_MAX, Control, Controls, Counts, Do};
use sk_desk::copies::Copies;
use sk_desk::desk::{Bar, Desk, Effect};
use sk_desk::launcher::{Crash, Front};
use sk_desk::layout::{self, Layout};
use sk_desk::prompt::{ACCESS_MAX, Held, Row, Sheet, Target as Over};
use sk_desk::view::{self, Asked, Listed};
use sk_ui::outline::{OUTLINE_MAX, valid};
use sk_ui::tokens::Theme;
use sk_ui::{Canvas, Order, PIXEL, Rect, Target};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The bytes of the keyboard read with one call.
const KEYS: usize = 64;
/// The programs that have a window at one time: the 15 that `init` listens
/// to, less `permd` and this one (docs/12 section 4).
const WINDOWS: usize = 13;
/// The things of one wait: the keyboard, the channel to `init`, the prompt
/// channel, the windows, and the control channels (docs/13 section 8.5).
const WAITED: usize = 3 + WINDOWS + CONTROLS_MAX;
const _: () = assert!(WAITED as u64 <= WAIT_MANY_MAX);
// An outline that is kept is one that a control channel can carry.
const _: () = assert!(OUTLINE_MAX == TEXT_MAX);
/// The bytes of the label in the record of a grant.
const LABEL: usize = 112;
/// The messages taken from one channel in one turn, so that no program
/// keeps the others waiting.
const TURN: usize = 32;
/// The records of grants read with one call, and those of crashes.
const GRANTS: usize = 8;
const CRASHES: usize = 8;
const MS_NS: u64 = 1_000_000;
const SECOND_NS: u64 = 1_000_000_000;
/// In the list of a wait: the channel to `init`, and the prompt channel.
/// A window has the number of its slot, and a control channel that of its
/// place after the last slot.
const INIT: usize = usize::MAX;
const PROMPT: usize = usize::MAX - 1;
/// The rights the far end of a control channel goes to `permd` with: those
/// of the grant that will hold it, and `GRANT`, without which the kernel
/// wraps no end (docs/13 section 8.2).
const FAR_END: u32 = READ | WRITE | GRANT;

/// Where a start went wrong, and how.
type Failed = (&'static str, Status);

/// The desk and the queue of the text copies, which are too large for the
/// stack.
struct State {
    desk: Desk,
    copies: Copies,
}

static STATE: StaticCell<State> = StaticCell::new(State { desk: Desk::new(false), copies: Copies::new("SK:DESKTOP") });

/// What `init`'s launch message brought, in the order of docs/12 section
/// 8.5: the framebuffer, the keyboard, the diagnostics and the deciding end
/// of the prompt channel.
struct Gifts {
    screen: u32,
    input: u32,
    diag: u32,
    prompt: u32,
    /// What the message says of the boot: `LAUNCH_CONTRAST`, `LAUNCH_DEBUG`.
    flags: u32,
}

fn launch() -> Result<Gifts, Failed> {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 4];
    match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { flags, .. }), 4)) => {
            Ok(Gifts { screen: handles[0], input: handles[1], diag: handles[2], prompt: handles[3], flags })
        }
        Ok(_) => Err(("launch", Status::InvalidArgs)),
        Err(failed) => Err(("launch", failed.status)),
    }
}

/// The mode of the framebuffer, from the diagnostics (docs/12 section 8.9).
fn mode(diag: u32) -> Result<ScreenRecord, Failed> {
    let mut buf = [0u8; ScreenRecord::SIZE];
    let (ret, _) = diag_read(diag, KIND_SCREEN, 0, buf.as_mut_ptr(), buf.len());
    if ret != ScreenRecord::SIZE as u64 {
        return Err(("screen", Status::of_return(ret).unwrap_or(Status::NotFound)));
    }
    ScreenRecord::decode(&buf).ok_or(("screen", Status::InvalidArgs))
}

/// The surface of a program: an object of this program's, which it maps to
/// read.
struct Surface {
    mapping: Mapping,
    width: u32,
    height: u32,
}

impl Surface {
    /// A new surface, and the object to send the program a handle of.
    fn make(width: u32, height: u32) -> Result<(Surface, Memory), Status> {
        let memory = Memory::create(u64::from(width) * u64::from(height) * PIXEL as u64)?;
        let mapping = memory.map(false)?;
        Ok((Surface { mapping, width, height }, memory))
    }
}

/// A program with a window.
struct Window {
    pid: u64,
    /// This end of its window channel.
    channel: u32,
    surface: Option<Surface>,
    /// What the program said is ready and no frame shows yet.
    damage: Option<Rect>,
    /// The number of its newest `Present`, and the newest that a `SHOWN`
    /// line was written for.
    seq: Option<u32>,
    shown: Option<u32>,
}

/// The newest outline that the program of each window sent (docs/13
/// section 8.8), in memory of this program's own.
struct Outlines {
    text: &'static mut [u8],
    len: [usize; WINDOWS],
}

impl Outlines {
    fn new() -> Option<Outlines> {
        Some(Outlines { text: alloc_bytes(WINDOWS * OUTLINE_MAX)?, len: [0; WINDOWS] })
    }

    /// Keeps `text` for the window in `slot`. One that is too long or is no
    /// text of an outline's form is dropped, and the one before stays.
    fn keep(&mut self, slot: usize, text: &[u8]) {
        if text.len() <= OUTLINE_MAX && valid(text) {
            self.text[slot * OUTLINE_MAX..][..text.len()].copy_from_slice(text);
            self.len[slot] = text.len();
        }
    }

    /// The outline of the window in `slot`: empty when its program sent
    /// none.
    fn of(&self, slot: usize) -> &[u8] {
        &self.text[slot * OUTLINE_MAX..][..self.len[slot]]
    }

    fn forget(&mut self, slot: usize) {
        self.len[slot] = 0;
    }
}

/// The frame, in a buffer of this program's own, and the framebuffer it is
/// copied to, so that the screen never shows a frame half drawn.
struct Screen {
    layout: Layout,
    target: Target,
    canvas: Canvas<'static>,
    front: &'static mut [u8],
    /// One row of pixels: what a program draws is copied through it.
    row: &'static mut [u8],
}

impl Screen {
    fn open(framebuffer: u32, record: &ScreenRecord) -> Result<Screen, Failed> {
        let order = match record.format {
            SCREEN_RGBX => Order::Rgbx,
            SCREEN_BGRX => Order::Bgrx,
            _ => return Err(("format", Status::InvalidArgs)),
        };
        let layout = Layout::of(record.width, record.height).ok_or(("layout", Status::InvalidArgs))?;
        let target = Target { width: record.width, height: record.height, stride: record.stride, order };

        let back_len = u64::from(record.width) * u64::from(record.height) * PIXEL as u64;
        let back = Memory::create(back_len).map_err(|status| ("back", status))?;
        let back_map = back.map(true).map_err(|status| ("back-map", status))?;
        let front = Memory::of(framebuffer, record.size);
        let front_map = front.map(true).map_err(|status| ("screen-map", status))?;
        // SAFETY: the kernel mapped the whole object at this address,
        // readable and writable. The object is new and this program holds
        // its only handle. The mapping is never taken away (see below), so
        // the bytes are there for as long as the program runs.
        let back_bytes = unsafe { slice::from_raw_parts_mut(back_map.addr(), back_len as usize) };
        // SAFETY: the kernel mapped the `size` bytes of the framebuffer at
        // this address, readable and writable, and the mapping is never
        // taken away. The kernel's console stopped drawing when the mapping
        // was made (docs/12 section 8.3), and no other program has a handle
        // to the framebuffer.
        let front_bytes = unsafe { slice::from_raw_parts_mut(front_map.addr(), record.size as usize) };
        // The two mappings and the handles of their objects stay for as long
        // as the program runs.
        core::mem::forget((back_map, front_map));
        let _ = (back.release(), front.release());

        let canvas = Canvas::new(back_bytes, record.width, record.height).ok_or(("canvas", Status::InvalidArgs))?;
        let row = alloc_bytes(record.width as usize * PIXEL).ok_or(("row", Status::NoMemory))?;
        Ok(Screen { layout, target, canvas, front: front_bytes, row })
    }

    /// Copies a surface into the frame where the clip lets it. The surface
    /// lies with its top left corner at that of `area`, and nothing is
    /// drawn outside `area`.
    fn blit(&mut self, surface: &Surface, area: Rect) {
        let outer = self.canvas.clip();
        let Some(clip) = area.intersect(outer) else {
            return;
        };
        // The part of the surface that the clip shows.
        let part = Rect::new(clip.x - area.x, clip.y - area.y, clip.w, clip.h);
        let Some(part) = part.within(surface.width, surface.height) else {
            return;
        };
        let len = part.w as usize * PIXEL;
        if len > self.row.len() {
            return;
        }
        self.canvas.set_clip(clip);
        for y in part.y..part.bottom() {
            let from = (y as usize * surface.width as usize + part.x as usize) * PIXEL;
            // SAFETY: the mapping holds `width * height` pixels, `part` lies
            // within them, and the row buffer holds `len` bytes of this
            // program's own. The program whose surface this is may write to
            // it at any time, so no reference is made to its bytes: they
            // are copied out once, and what was copied is drawn.
            unsafe { ptr::copy_nonoverlapping(surface.mapping.addr().add(from), self.row.as_mut_ptr(), len) };
            let dest = Rect::new(area.x.saturating_add(part.x), area.y.saturating_add(y), part.w, 1);
            self.canvas.blit(dest, &self.row[..len], part.w, 1, None);
        }
        self.canvas.set_clip(outer);
    }

    /// Copies a part of the frame to the screen.
    fn out(&mut self, rect: Rect) -> bool {
        self.canvas.copy_out(rect, &self.target, self.front)
    }
}

/// What the last frame showed of the things that are drawn anew only when
/// they change.
#[derive(Clone, Copy)]
struct Drawn {
    front: Front,
    /// The launcher's stamp: its rows and the tiles of the shelf.
    stamp: u32,
    /// The desk's stamp: the sheet, its focus, the strip and what waits.
    asked: u32,
    contrast: bool,
    bar: Bar,
}

/// What the kernel counted when it was asked last.
#[derive(Clone, Copy, Default)]
struct Counted {
    grants: u32,
    crashes: u32,
    /// The second it was asked in.
    second: u64,
}

struct Desktop {
    input: u32,
    diag: u32,
    /// The deciding end of the prompt channel, while `permd` has the other.
    prompt: Option<u32>,
    screen: Screen,
    desk: &'static mut Desk,
    copies: &'static mut Copies,
    windows: [Option<Window>; WINDOWS],
    /// `init`'s channel still gives messages.
    listening: bool,
    drawn: Option<Drawn>,
    /// The Workbench was told that it is in front.
    bench_front: bool,
    counted: Counted,
    /// Something happened since that can have changed what the kernel
    /// counts.
    stale: bool,
    /// The boot is in debug mode (`LAUNCH_DEBUG`).
    debug: bool,
    /// The control channels that are served.
    controls: Controls,
    outlines: Outlines,
    /// Room for what the grants of one program are over, when the access
    /// sheet is made.
    held: &'static mut [u8],
    /// Room for the longest message a channel carries: whatever comes
    /// through a control channel is taken, and answered.
    scratch: &'static mut [u8],
}

impl Desktop {
    fn slot_of(&self, pid: u64) -> Option<usize> {
        self.windows.iter().position(|window| window.as_ref().is_some_and(|window| window.pid == pid))
    }

    /// The registry's row of the program with this registry id.
    fn row_of(&self, registry_id: u32) -> u32 {
        let row = self.desk.launcher().registry(registry_id);
        row.and_then(|row| row_of_process(row.process.as_bytes())).unwrap_or(u32::MAX)
    }

    // ---- What `init` says -------------------------------------------------

    /// A message of `init`. `true` for the two that say what became of a
    /// start: the first of them ends the wait for the first frame.
    fn told(&mut self, msg: Option<Msg>, handles: &[u32]) -> bool {
        self.stale = true;
        match (msg, handles) {
            (Some(Msg::Entry { registry_id, row }), []) => {
                self.desk.entry(registry_id, row);
                false
            }
            (Some(Msg::NewClient { pid, registry_id }), &[channel]) => {
                match self.windows.iter().position(Option::is_none) {
                    Some(place) if self.desk.client(pid, registry_id) => {
                        let window = Window { pid, channel, surface: None, damage: None, seq: None, shown: None };
                        self.windows[place] = Some(window);
                        self.outlines.forget(place);
                    }
                    // No place or no tile for it: the program finds its
                    // window channel closed.
                    _ => _ = handle_close(channel),
                }
                true
            }
            (Some(Msg::StartFailed { registry_id, .. }), []) => {
                self.desk.start_failed(registry_id);
                true
            }
            // A new `permd` runs. What the one before it asked is forgotten
            // before its channel is used (docs/12 section 9.3).
            (Some(Msg::NewChannels), &[decide]) => {
                self.lose_prompt();
                self.prompt = Some(decide);
                false
            }
            // Nothing else is taken.
            _ => {
                handles.iter().for_each(|&handle| _ = handle_close(handle));
                false
            }
        }
    }

    /// The next message of `init`, which is there or will come.
    fn hear(&mut self) -> Result<bool, Status> {
        let mut bytes = [0u8; MAX_MESSAGE];
        let mut handles = [0u32; 4];
        let (msg, came) = recv(BOOTSTRAP, &mut bytes, &mut handles).map_err(|failed| failed.status)?;
        Ok(self.told(msg, &handles[..came]))
    }

    // ---- What `permd` says ------------------------------------------------

    /// The prompt channel is of no more use: an open sheet closes, and no
    /// request that came on it is answered.
    fn lose_prompt(&mut self) {
        if let Some(prompt) = self.prompt.take() {
            handle_close(prompt);
        }
        self.desk.reset();
        self.stale = true;
    }

    /// Takes what waits on the prompt channel: the requests of `permd`, and
    /// what became of those that were allowed.
    fn asked(&mut self) {
        for _ in 0..TURN {
            let Some(prompt) = self.prompt else {
                return;
            };
            match wait(prompt, READABLE | PEER_CLOSED, DEADLINE_NOW) {
                Ok(set) if set & READABLE != 0 => {}
                // `permd` is gone. `init` sends the channel of the next.
                Ok(_) => return self.lose_prompt(),
                // Nothing waits.
                Err(_) => return,
            }
            let mut bytes = [0u8; LARGE_MESSAGE];
            let mut handles = [0u32; 1];
            let Ok((msg, came)) = recv_large(prompt, &mut bytes, &mut handles) else {
                return self.lose_prompt();
            };
            // No message of `permd` brings a handle.
            handles[..came].iter().for_each(|&handle| _ = handle_close(handle));
            self.stale = true;
            match msg {
                Some(Message::Msg(Msg::Ask { request_id, pid, registry_id, action, path })) => {
                    if let Some(effect) = self.desk.ask(request_id, pid, registry_id, action, path) {
                        self.apply(effect);
                    }
                }
                Some(Message::Msg(Msg::Cancel { request_id })) => self.desk.cancel(request_id),
                Some(Message::Msg(Msg::Outcome { request_id, outcome })) => self.desk.outcome(request_id, outcome),
                Some(Message::Assist(Assist::AskList { request_id, pid, registry_id, outside, lines })) => {
                    let effect = self.desk.ask_list(request_id, pid, registry_id, outside != 0, lines);
                    if let Some(effect) = effect {
                        self.apply(effect);
                    }
                }
                Some(Message::Assist(Assist::HandsOffDone { revoked })) => self.desk.hands_off_done(revoked),
                _ => {}
            }
        }
    }

    // ---- The keyboard -----------------------------------------------------

    /// Takes the bytes the keyboard has: each key event to its end before
    /// the next.
    fn keys(&mut self) -> Result<(), Failed> {
        let mut keys = [0u8; KEYS];
        let len = input_read(self.input, &mut keys).map_err(|status| ("input", status))?;
        for &byte in &keys[..len] {
            if let Some(effect) = self.desk.byte(byte) {
                self.apply(effect);
            }
            // The Workbench hears that it is in front, or no longer, before
            // any key that comes after.
            self.sync_bench();
        }
        Ok(())
    }

    /// Takes every byte the keyboard has waiting. A read with nothing there
    /// would wait, so each is asked for first.
    fn drain(&mut self) -> Result<(), Failed> {
        while wait(self.input, READABLE, DEADLINE_NOW).is_ok_and(|set| set & READABLE != 0) {
            self.keys()?;
        }
        Ok(())
    }

    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::Start(id) => {
                if send(BOOTSTRAP, &Msg::Start { registry_id: id }, &[]) != Status::Ok {
                    self.desk.start_failed(id);
                }
            }
            Effect::Key(pid, event) => {
                // A key for a program whose queue is full is dropped.
                if let Some(window) = self.slot_of(pid).and_then(|slot| self.windows[slot].as_ref()) {
                    let key = Msg::Key { key: event.key, mods: event.mods, state: event.state, flags: 0 };
                    let _ = send(window.channel, &key, &[]);
                }
            }
            Effect::Theme => {
                let theme = Msg::Theme { contrast: u32::from(self.desk.contrast()) };
                for window in self.windows.iter().flatten().filter(|window| window.surface.is_some()) {
                    let _ = send(window.channel, &theme, &[]);
                }
            }
            Effect::Answer { request_id, allow } => {
                let answer = Msg::Answer { request_id, allow: u32::from(allow) };
                // An answer that does not go ends the channel: `permd`
                // refuses what waits when it finds this end closed.
                if !self.prompt.is_some_and(|prompt| send(prompt, &answer, &[]) == Status::Ok) {
                    self.lose_prompt();
                }
                self.stale = true;
            }
            Effect::AnswerList { request_id, allow } => self.answer_list(request_id, allow),
            Effect::Access(pid) => self.open_access(pid),
            Effect::Given(pid) => {
                let all = self.give(pid);
                self.desk.given_read();
                if !all {
                    self.desk.unserved(pid);
                }
                self.marked();
                self.stale = true;
            }
            Effect::HandsOff => self.hands_off(),
        }
    }

    // ---- The delegations (docs/13 sections 8.5 and 8.6) -------------------

    /// The top bar names the apps that a control channel is served for.
    fn marked(&mut self) {
        self.desk.set_mark(self.controls.mark());
    }

    /// A new control channel for one action of the program `holder` over
    /// the app at `target` of the registry. This end is served from now;
    /// the far end is for `permd`, which wraps it in a grant. Gives the
    /// place of this end and the far end; `None` when the places are taken
    /// or there is no memory for a channel.
    fn control_for(&mut self, holder: u64, holder_row: u32, action: u32, target: u32) -> Option<(usize, u32)> {
        if self.controls.len() == CONTROLS_MAX {
            return None;
        }
        let (near, far) = channel_create().ok()?;
        let place = self.controls.add(Control { channel: near, holder, holder_row, action, target });
        if place.is_none() {
            handle_close(near);
            handle_close(far);
        }
        place.map(|place| (place, far))
    }

    /// Gives up the channels of a message that did not go: both ends.
    fn unmake(&mut self, made: &[(usize, u32)]) {
        for &(place, far) in made {
            if let Some((control, _)) = self.controls.remove(place) {
                handle_close(control.channel);
            }
            handle_close(far);
        }
    }

    /// The person answered a list. For each row that is allowed and over
    /// an app a control channel is made, and `permd` gets its far end with
    /// the answer, in the order of the rows. A row there is no channel for
    /// is marked as not served.
    fn answer_list(&mut self, request_id: u64, allow: u8) {
        let mut made = [(0usize, 0u32); LINES_MAX];
        let mut items = [HandleItem::default(); LINES_MAX];
        let (mut count, mut unserved) = (0, 0u32);
        if let Some((holder, registry_id)) = self.desk.asker_of(request_id).filter(|_| allow != 0) {
            let holder_row = self.row_of(registry_id);
            // The rows are copied: a channel that is made changes the desk.
            let mut rows = [None; LINES_MAX];
            for (place, row) in rows.iter_mut().zip(self.desk.rows_of(request_id)) {
                *place = Some(*row);
            }
            for (at, row) in rows.iter().enumerate().filter(|(at, _)| allow & 1 << at != 0) {
                let Some(Row { action, target: Over::App(app), .. }) = *row else {
                    continue;
                };
                match self.control_for(holder, holder_row, action, app) {
                    Some((place, far)) => {
                        (made[count], items[count]) = ((place, far), HandleItem { handle: far, rights: FAR_END });
                        count += 1;
                    }
                    None => unserved |= 1 << at,
                }
            }
        }
        let answer = Assist::AnswerList { request_id, allow: u32::from(allow), unserved };
        // An answer that does not go ends the channel: `permd` refuses what
        // waits when it finds this end closed.
        if !self.prompt.is_some_and(|prompt| send_assist(prompt, &answer, &items[..count]) == Status::Ok) {
            self.unmake(&made[..count]);
            self.lose_prompt();
        }
        self.marked();
        self.stale = true;
    }

    /// `F8` before an Outside program: what the kernel's records say the
    /// program holds and held is read, and the access sheet opens with it.
    fn open_access(&mut self, pid: u64) {
        let mut held = [Held { id: 0, action: 0, target: &[], active: false }; GRANT_RECORDS];
        let mut count = 0;
        let mut rest = &mut self.held[..];
        let mut raw = [0u8; GRANTS * GrantRecord::SIZE];
        let mut cursor = 0;
        loop {
            let (ret, next) = diag_read(self.diag, KIND_GRANTS, cursor, raw.as_mut_ptr(), raw.len());
            if ret > raw.len() as u64 {
                return;
            }
            let records = raw[..ret as usize].chunks_exact(GrantRecord::SIZE).filter_map(GrantRecord::decode);
            for record in records.filter(|record| record.grantee_pid == pid) {
                // The label is the word of the action, a space, and what
                // the grant is over.
                let label = text_of(&record.label);
                let over = label.iter().position(|&byte| byte == b' ').map_or(&[][..], |space| &label[space + 1..]);
                if count == held.len() || rest.len() < over.len() {
                    break;
                }
                let (place, tail) = core::mem::take(&mut rest).split_at_mut(over.len());
                rest = tail;
                place.copy_from_slice(over);
                let active = record.state == GRANT_ACTIVE;
                held[count] = Held { id: record.id, action: record.action, target: place, active };
                count += 1;
            }
            if next == 0 {
                break;
            }
            cursor = next;
        }
        self.desk.access(pid, &held[..count]);
    }

    /// Sends one `Give` with the far ends of the channels in `made`.
    /// `false` when it did not go: the channels are given up, and the
    /// prompt channel with them.
    fn send_give(&mut self, pid: u64, lines: &LinesBuf, made: &[(usize, u32)]) -> bool {
        let mut items = [HandleItem::default(); LINES_MAX];
        for (item, &(_, far)) in items.iter_mut().zip(made) {
            *item = HandleItem { handle: far, rights: FAR_END };
        }
        let give = Assist::Give { pid, lines: lines.lines() };
        let sent = self.prompt.is_some_and(|prompt| send_assist(prompt, &give, &items[..made.len()]) == Status::Ok);
        if !sent {
            self.unmake(made);
            self.lose_prompt();
        }
        sent
    }

    /// Allow on the access sheet of the program `pid`. The rows that were
    /// ticked go to `permd` as `Give`, eight lines a message at most, each
    /// row over an app with the far end of a new control channel; the
    /// grants of the rows whose tick was removed go as `Take`. `false`
    /// when not every row could be given: one with no channel is left out.
    fn give(&mut self, pid: u64) -> bool {
        let holder_row = self.desk.launcher().tile_of(pid).map_or(u32::MAX, |tile| self.row_of(tile.id));
        // What the sheet says is copied: the desk changes while it is sent.
        let mut rows = [None; ACCESS_MAX];
        for (place, row) in rows.iter_mut().zip(self.desk.given()) {
            *place = Some(row);
        }
        let mut ids = [0u64; GRANT_RECORDS];
        let mut taken = 0;
        for (place, id) in ids.iter_mut().zip(self.desk.taken()) {
            *place = id;
            taken += 1;
        }

        let mut lines = LinesBuf::new(LINES_MAX);
        let mut made = [(0usize, 0u32); LINES_MAX];
        let (mut count, mut all) = (0, true);
        for row in rows.iter().flatten() {
            let end = match row.target {
                Over::App(app) => match self.control_for(pid, holder_row, row.action, app) {
                    Some(end) => Some(end),
                    None => {
                        all = false;
                        continue;
                    }
                },
                _ => None,
            };
            let target = row.text().as_bytes();
            // A message that is full goes, and this line begins the next.
            if !lines.push(row.action, target) {
                if !self.send_give(pid, &lines, &made[..count]) {
                    end.iter().for_each(|&end| self.unmake(&[end]));
                    return false;
                }
                lines.clear();
                count = 0;
                lines.push(row.action, target);
            }
            if let Some(end) = end {
                made[count] = end;
                count += 1;
            }
        }
        if !lines.lines().is_empty() && !self.send_give(pid, &lines, &made[..count]) {
            return false;
        }
        for chunk in ids[..taken].chunks(TAKE_MAX) {
            let mut some = [0u64; TAKE_MAX];
            some[..chunk.len()].copy_from_slice(chunk);
            let take = Assist::Take { count: chunk.len() as u32, ids: some };
            if !self.prompt.is_some_and(|prompt| send_assist(prompt, &take, &[]) == Status::Ok) {
                self.lose_prompt();
                return false;
            }
        }
        all
    }

    /// `F10`: every control channel is closed, each with its last line,
    /// and `permd` is told to end what the Outside programs hold.
    fn hands_off(&mut self) {
        for place in 0..CONTROLS_MAX {
            self.control_ended(place);
        }
        if let Some(prompt) = self.prompt
            && send_assist(prompt, &Assist::HandsOff, &[]) != Status::Ok
        {
            self.lose_prompt();
        }
        self.stale = true;
    }

    /// The answers that were given on one control channel since it was
    /// made, as a line.
    fn control_line(&mut self, control: &Control, counts: Counts) {
        self.copies.event(format_args!(
            concat!(
                "SK:DESKTOP:CONTROL holder={} action={} target={}",
                " done={} dropped={} not_allowed={} not_running={}"
            ),
            control.holder,
            action::name(control.action).unwrap_or("-"),
            registry_row(control.target).map_or("-", |row| row.process),
            counts.done,
            counts.dropped,
            counts.not_allowed,
            counts.not_running
        ));
    }

    /// The control channel at `place` is over: it is closed with what its
    /// queue holds, and its answers are written once more.
    fn control_ended(&mut self, place: usize) {
        if let Some((control, counts)) = self.controls.remove(place) {
            handle_close(control.channel);
            self.control_line(&control, counts);
            self.marked();
            self.stale = true;
        }
    }

    /// Does what was decided about one message of a control channel, and
    /// answers it: with the outline that was asked for, else with the
    /// result. An answer that cannot be sent is dropped. Gives the result,
    /// which is counted.
    fn carry_out(&mut self, control: &Control, what: Do) -> u32 {
        let app = control.target;
        let result = match what {
            Do::Answer(result) => result,
            // The start is the launcher's own, and the window stays behind.
            Do::Start => match self.desk.control_start(app) {
                Some(Effect::Start(id)) if send(BOOTSTRAP, &Msg::Start { registry_id: id }, &[]) != Status::Ok => {
                    self.desk.start_failed(id);
                    CONTROL_NOT_RUNNING
                }
                _ => CONTROL_DONE,
            },
            Do::Outline => {
                let slot = self.desk.pid_of(app).and_then(|pid| self.slot_of(pid));
                let text = slot.map_or(&[][..], |slot| self.outlines.of(slot));
                let _ = send_assist(control.channel, &Assist::Outline { text }, &[]);
                return CONTROL_DONE;
            }
            // The key does not pass the routing of the keys of the keyboard.
            Do::Key(event) => {
                let slot = self.desk.pid_of(app).and_then(|pid| self.slot_of(pid));
                let key = Msg::Key { key: event.key, mods: event.mods, state: event.state, flags: FLAG_INJECTED };
                match slot.and_then(|slot| self.windows[slot].as_ref()) {
                    Some(window) if send(window.channel, &key, &[]) == Status::Ok => CONTROL_DONE,
                    // The app's queue is full: the key is dropped, as one
                    // of the keyboard is.
                    Some(_) => CONTROL_DROPPED,
                    None => CONTROL_NOT_RUNNING,
                }
            }
            Do::End => match self.desk.pid_of(app) {
                Some(pid) if send(BOOTSTRAP, &Msg::EndProcess { pid }, &[]) == Status::Ok => CONTROL_DONE,
                _ => CONTROL_NOT_RUNNING,
            },
        };
        let _ = send_assist(control.channel, &Assist::ControlReply { result }, &[]);
        result
    }

    /// Takes what waits on the control channel at `place`: each message
    /// gets one answer, in the order they came.
    fn control(&mut self, place: usize) {
        for _ in 0..TURN {
            let Some(control) = self.controls.get(place).copied() else {
                return;
            };
            match wait(control.channel, READABLE | PEER_CLOSED, DEADLINE_NOW) {
                // The grant is over: what the queue still holds is not
                // read.
                Ok(set) if set & PEER_CLOSED != 0 => return self.control_ended(place),
                Ok(set) if set & READABLE != 0 => {}
                // Nothing waits.
                _ => return,
            }
            let mut handles = [0u32; 1];
            let Ok((len, came)) = channel_read(control.channel, self.scratch, &mut handles) else {
                // A message that cannot be taken: the channel is of no
                // more use.
                return self.control_ended(place);
            };
            handles[..came].iter().for_each(|&handle| _ = handle_close(handle));
            // A message that brought something is none of the service's.
            let msg = Assist::decode(&self.scratch[..len]).filter(|_| came == 0);
            // The key of the message, kept past the buffer it was read from.
            let keyed = match msg {
                Some(Assist::ControlKey { key, state, .. }) => Some((key, state)),
                _ => None,
            };
            let what = self.controls.decide(place, msg, self.desk.seen(control.target));
            let result = self.carry_out(&control, what);
            if let Some((key, state)) = keyed {
                self.controls.keyed(place, key, state, result);
            }
            self.stale = true;
            if let Some(counts) = self.controls.counted(place, result, clock() / MS_NS) {
                self.control_line(&control, counts);
            }
        }
    }

    /// Tells the Workbench when it has come to the front, and where what
    /// program was, and when it is there no longer (docs/12 section 8.5).
    fn sync_bench(&mut self) {
        let front = self.desk.front() == Front::Workbench;
        if front == self.bench_front {
            return;
        }
        self.bench_front = front;
        let bench = self.desk.launcher().workbench().and_then(|pid| self.slot_of(pid));
        let Some(window) = bench.and_then(|slot| self.windows[slot].as_ref()) else {
            return;
        };
        let msg = match (front, self.desk.launcher().behind()) {
            (true, Front::App(pid)) => Msg::Front { pid },
            (true, _) => Msg::Front { pid: 0 },
            (false, _) => Msg::Covered,
        };
        let _ = send(window.channel, &msg, &[]);
    }

    // ---- The windows ------------------------------------------------------

    /// Takes what waits on the window channel in `slot`.
    fn window(&mut self, slot: usize) {
        for _ in 0..TURN {
            let Some((channel, pid)) = self.windows[slot].as_ref().map(|window| (window.channel, window.pid)) else {
                return;
            };
            match wait(channel, READABLE | PEER_CLOSED, DEADLINE_NOW) {
                Ok(set) if set & READABLE != 0 => {}
                // The far end is closed and nothing waits: the program is
                // gone.
                Ok(_) => return self.gone(slot),
                // Nothing waits.
                Err(_) => return,
            }
            // With the room for an outline, the one message of a program
            // that can be longer than the others (docs/13 section 8.8).
            let mut bytes = [0u8; LARGE_MESSAGE];
            let mut handles = [0u32; 1];
            let Ok((msg, came)) = recv_large(channel, &mut bytes, &mut handles) else {
                // A message that cannot be taken: the channel is of no more
                // use.
                return self.gone(slot);
            };
            // No message of a program brings a handle.
            handles[..came].iter().for_each(|&handle| _ = handle_close(handle));
            match msg {
                Some(Message::Msg(Msg::CreateSurface)) => self.created(slot),
                Some(Message::Msg(Msg::Present { x, y, width, height, seq })) => {
                    self.presented(slot, Rect::new(x, y, width, height), seq)
                }
                Some(Message::Msg(Msg::Leave)) => {
                    self.desk.leave(pid);
                    self.sync_bench();
                    // What the Workbench did may have changed the counts.
                    self.stale = true;
                }
                // The newest outline is kept for who may see the app.
                Some(Message::Assist(Assist::Outline { text })) => self.outlines.keep(slot, text),
                _ => {}
            }
        }
    }

    /// `CreateSurface`: the program gets a surface as large as the place of
    /// its window, which is the whole screen for the Workbench and the app
    /// area for an app. The object is this program's; the program is sent a
    /// handle to map it.
    fn created(&mut self, slot: usize) {
        let Some(window) = self.windows[slot].as_mut() else {
            return;
        };
        // A second `CreateSurface` is ignored.
        if !self.desk.surface_asked(window.pid) {
            return;
        }
        let whole = self.desk.launcher().workbench() == Some(window.pid);
        let area = if whole { self.screen.layout.screen } else { self.screen.layout.app };
        match Surface::make(area.w, area.h) {
            Ok((surface, memory)) => {
                let contrast = u32::from(self.desk.contrast());
                let stride = area.w.saturating_mul(PIXEL as u32);
                let msg = Msg::Surface { width: area.w, height: area.h, stride, format: SURFACE_RGBX, contrast };
                let handle = HandleItem { handle: memory.value(), rights: MAP | READ | WRITE };
                if send(window.channel, &msg, &[handle]) == Status::Ok {
                    // The handle went with the message.
                    memory.release();
                    window.surface = Some(surface);
                } else {
                    // Nothing was sent, and the object ends here. The
                    // program is made no other.
                    self.desk.surface_unsent(window.pid);
                }
            }
            // No memory for it: the program is told that it has no surface,
            // and the strip says so.
            Err(_) => {
                let none = Msg::Surface { width: 0, height: 0, stride: 0, format: 0, contrast: 0 };
                let _ = send(window.channel, &none, &[]);
                self.desk.surface_failed(window.pid);
            }
        }
    }

    /// `Present`: the part of the rectangle that lies in the surface is
    /// ready to be shown.
    fn presented(&mut self, slot: usize, rect: Rect, seq: u32) {
        let Some(window) = self.windows[slot].as_mut() else {
            return;
        };
        let part = window.surface.as_ref().and_then(|surface| rect.within(surface.width, surface.height));
        if let Some(part) = part {
            window.damage = Some(window.damage.map_or(part, |damage| damage.union(part)));
            window.seq = Some(seq);
        }
    }

    /// The program of the window in `slot` is gone, or its channel is of no
    /// more use. Its surface is unmapped and its object ends with the last
    /// mapping of it.
    fn gone(&mut self, slot: usize) {
        if let Some(window) = self.windows[slot].take() {
            handle_close(window.channel);
            self.outlines.forget(slot);
            let crashed = self.crashed(window.pid);
            self.desk.gone(window.pid, crashed);
            // The kernel keeps so many crash records and no more: their
            // count stops changing, and the record of this crash is there.
            if crashed {
                self.crashes();
            }
        }
        self.sync_bench();
        self.stale = true;
    }

    /// Whether the kernel says that the process crashed. The kernel puts a
    /// process in its last state before it closes the process's handles, so
    /// the answer is there when the window channel has ended.
    fn crashed(&self, pid: u64) -> bool {
        let mut raw = [0u8; ProcessRecord::SIZE];
        let (ret, _) = diag_read(self.diag, KIND_PROCESSES, pid, raw.as_mut_ptr(), raw.len());
        let record = if ret == raw.len() as u64 { ProcessRecord::decode(&raw) } else { None };
        record.is_some_and(|record| record.pid == pid && record.state == STATE_CRASHED)
    }

    /// Asks the kernel for its crash records, oldest first, and tells the
    /// launcher the last crash of each program for the details of its row.
    fn crashes(&mut self) {
        let mut raw = [0u8; CRASHES * CrashRecord::SIZE];
        let mut cursor = 0;
        loop {
            let (ret, next) = diag_read(self.diag, KIND_CRASHES, cursor, raw.as_mut_ptr(), raw.len());
            if ret > raw.len() as u64 {
                return;
            }
            for record in raw[..ret as usize].chunks_exact(CrashRecord::SIZE).filter_map(CrashRecord::decode) {
                let crash = Crash { time_ms: record.time_ms, vector: record.vector, addr: record.addr };
                self.desk.set_crash(text_of(&record.name), crash);
            }
            if next <= cursor {
                return;
            }
            cursor = next;
        }
    }

    // ---- The frame --------------------------------------------------------

    /// Asks the kernel what the top bar and the rows count: the crashes, the
    /// grants that are active, and how many of those each program with a
    /// window has. A count the kernel does not give stays what it was.
    fn count(&mut self, second: u64) {
        self.stale = false;
        self.counted.second = second;
        let mut raw = [0u8; Totals::SIZE];
        let (ret, _) = diag_read(self.diag, KIND_TOTALS, 0, raw.as_mut_ptr(), raw.len());
        if ret == Totals::SIZE as u64
            && let Some(totals) = Totals::decode(&raw)
        {
            if totals.crashes != self.counted.crashes {
                self.crashes();
            }
            self.counted.crashes = totals.crashes;
        }

        let mut held = [(0u64, 0u32); WINDOWS];
        for (place, window) in held.iter_mut().zip(&self.windows) {
            place.0 = window.as_ref().map_or(0, |window| window.pid);
        }
        let mut active = 0u32;
        let mut raw = [0u8; GRANTS * GrantRecord::SIZE];
        let mut cursor = 0;
        loop {
            let (ret, next) = diag_read(self.diag, KIND_GRANTS, cursor, raw.as_mut_ptr(), raw.len());
            if ret > raw.len() as u64 {
                return;
            }
            let records = raw[..ret as usize].chunks_exact(GrantRecord::SIZE).filter_map(GrantRecord::decode);
            for record in records.filter(|record| record.state == GRANT_ACTIVE) {
                active = active.saturating_add(1);
                let of = |place: &&mut (u64, u32)| place.0 != 0 && place.0 == record.grantee_pid;
                if let Some(place) = held.iter_mut().find(of) {
                    place.1 = place.1.saturating_add(1);
                }
            }
            if next == 0 {
                break;
            }
            cursor = next;
        }
        self.counted.grants = active;
        for (pid, count) in held {
            if pid != 0 {
                self.desk.set_files(pid, count);
            }
        }
    }

    /// Draws the layers of the frame where `clip` lets them, from the bottom
    /// (docs/12 section 9.3): the ground, the surface of the program in
    /// front or the launcher, the strip, the shelf and the top bar; and for
    /// an open sheet the dim over all but the top bar, the trusted band, and
    /// the sheet. The Workbench in front has the whole screen. `slot` is
    /// the window of the program in front.
    fn compose(&mut self, clip: Rect, theme: Theme, bar: &Bar, slot: Option<usize>) {
        let layout = self.screen.layout;
        let desk = &*self.desk;
        let front = desk.front();
        let surface = slot.and_then(|slot| self.windows[slot].as_ref()).and_then(|window| window.surface.as_ref());
        let screen = &mut self.screen;
        screen.canvas.set_clip(clip);

        let area = if front == Front::Workbench { layout.screen } else { layout.app };
        if !surface.is_some_and(|surface| surface.width >= area.w && surface.height >= area.h) {
            view::ground(&mut screen.canvas, theme, area);
        }
        if front == Front::Launcher {
            view::launcher(&mut screen.canvas, theme, &layout, desk.launcher());
        } else if let Some(surface) = surface {
            screen.blit(surface, area);
        }
        if front != Front::Workbench {
            if let Some(strip) = desk.strip() {
                let name = desk.display_of(strip.registry);
                view::strip(&mut screen.canvas, theme, &layout, strip.kind, name, strip.path.as_str());
            }
            view::shelf(&mut screen.canvas, theme, &layout, desk.launcher());
            // The note of the top bar: what hands off ended, while that is
            // said, else the apps that can be acted on.
            let (notice, mark) = (desk.notice().map(view::notice_text), view::mark_text(&desk.mark()));
            let note = notice.as_ref().map_or(mark.as_str(), |notice| notice.as_str());
            let asking = desk.asking();
            match desk.sheet() {
                None => view::top_bar_with(&mut screen.canvas, theme, &layout, desk.launcher(), bar, asking, note),
                Some(open) => {
                    let (request, top) = (open.request, layout.top_bar);
                    let name = desk.display_of(request.registry);
                    let below = Rect::new(top.x, top.bottom(), top.w, layout.screen.h.saturating_sub(top.bottom()));
                    screen.canvas.dim(below, theme);
                    view::trusted_bar_with(&mut screen.canvas, theme, &layout, name, asking, bar.debug, note);
                    if matches!(open.sheet, Sheet::List | Sheet::Access) {
                        let (rows, first, access) = (desk.rows(), desk.first(), open.sheet == Sheet::Access);
                        let (pid, outside, focus) = (request.pid, open.outside, open.focus);
                        let listed = Listed { name, pid, outside, access, rows, first, focus };
                        view::list_sheet(&mut screen.canvas, theme, &layout, &listed);
                    } else {
                        let path = request.path.as_str();
                        let asked = Asked { name, pid: request.pid, path, action: request.action, focus: open.focus };
                        view::sheet(&mut screen.canvas, theme, &layout, &asked);
                    }
                }
            }
        }
        screen.canvas.reset_clip();
    }

    /// Draws what changed since the last frame, copies it to the screen, and
    /// queues the text copies of what is there now (docs/12 section 8.7).
    fn frame(&mut self) -> Result<(), Failed> {
        let up_s = clock() / SECOND_NS;
        if self.stale || up_s != self.counted.second {
            self.count(up_s);
        }
        let bar = Bar { grants: self.counted.grants, crashes: self.counted.crashes, debug: self.debug, up_s };
        let front = self.desk.front();
        let (stamp, asked) = (self.desk.launcher().stamp(), self.desk.stamp());
        let next = Drawn { front, stamp, asked, contrast: self.desk.contrast(), bar };
        let last = self.drawn.replace(next);
        let theme = if next.contrast { Theme::Contrast } else { Theme::Normal };
        // Another thing in front, another theme, or another sheet, focus or
        // strip: everything is drawn.
        let same = |last: Drawn| last.front == front && last.contrast == next.contrast && last.asked == asked;
        let whole = !last.is_some_and(same);
        let stamped = whole || last.is_none_or(|last| last.stamp != next.stamp);
        let barred = stamped || last.is_none_or(|last| last.bar != bar);

        let layout = self.screen.layout;
        // The Workbench has the whole screen, and anything else the app
        // area between the top bar and the shelf.
        let (area, slot) = match front {
            Front::Launcher => (layout.app, None),
            Front::App(pid) => (layout.app, self.slot_of(pid)),
            Front::Workbench => (layout.screen, self.desk.launcher().workbench().and_then(|pid| self.slot_of(pid))),
        };
        let window = slot.and_then(|slot| self.windows[slot].as_ref());
        let damage = window.and_then(|window| window.surface.as_ref().and(window.damage));
        let mut dirty = [Rect::default(); 3];
        let mut count = 0;
        let mut add = |rect: Rect| {
            dirty[count] = rect;
            count += 1;
        };
        if whole {
            add(layout.screen);
        } else {
            if stamped && front == Front::Launcher {
                add(area);
            } else if let Some(damage) = damage {
                add(Rect::new(area.x.saturating_add(damage.x), area.y.saturating_add(damage.y), damage.w, damage.h));
            }
            if stamped && front != Front::Workbench {
                add(layout.shelf);
            }
            if barred && front != Front::Workbench {
                add(layout.top_bar);
            }
        }
        for &rect in &dirty[..count] {
            self.compose(rect, theme, &bar, slot);
        }

        // The newest `Present` of the program in front is on the frame now.
        let shown = slot.and_then(|slot| self.windows[slot].as_mut()).and_then(|window| {
            let seq = window.seq.filter(|&seq| window.surface.is_some() && window.shown != Some(seq))?;
            window.shown = Some(seq);
            Some((window.pid, seq))
        });
        for window in self.windows.iter_mut().flatten() {
            window.damage = None;
        }

        for &rect in &dirty[..count] {
            if !self.screen.out(rect) {
                return Err(("copy", Status::InvalidArgs));
            }
        }
        // The lines follow the frame they describe. The sheet of a list is
        // as tall as its rows.
        let sheet = match self.desk.sheet() {
            Some(open) if matches!(open.sheet, Sheet::List | Sheet::Access) => {
                layout.list_sheet(self.desk.rows().len() as u32).rect
            }
            _ => layout.sheet().rect,
        };
        self.desk.set_sheet(sheet);
        self.desk.report(&bar, shown, self.copies);
        Ok(())
    }

    /// Draws the frame. When it shows a sheet for the first time, every
    /// byte the keyboard has waiting is taken and dropped, and the sheet's
    /// guard runs from then (docs/12 section 9.3). A reserved key among
    /// those bytes does what it always does, so the frame is drawn again.
    fn show(&mut self) -> Result<(), Failed> {
        self.frame()?;
        while self.desk.guard_pending() {
            self.drain()?;
            self.desk.guard_from(clock() / MS_NS, self.copies);
            self.frame()?;
        }
        Ok(())
    }

    /// Writes the text copies that the budget of this second allows.
    fn write(&mut self) {
        while let Some(line) = self.copies.next(clock() / MS_NS) {
            let _ = debug_write(line.as_str().as_bytes());
        }
    }

    // ---- The loop ---------------------------------------------------------

    /// Waits until there is something to do, and does it: the keyboard
    /// first, then `init` and `permd`, then the windows, then the control
    /// channels.
    fn turn(&mut self) -> Result<(), Failed> {
        let mut items = [WaitItem::default(); WAITED];
        let mut slots = [INIT; WAITED];
        items[0] = WaitItem { handle: self.input, signals: READABLE, observed: 0 };
        let mut count = 1;
        if self.listening {
            items[count] = WaitItem { handle: BOOTSTRAP, signals: READABLE | PEER_CLOSED, observed: 0 };
            count += 1;
        }
        if let Some(prompt) = self.prompt {
            items[count] = WaitItem { handle: prompt, signals: READABLE | PEER_CLOSED, observed: 0 };
            slots[count] = PROMPT;
            count += 1;
        }
        for (slot, window) in self.windows.iter().enumerate() {
            if let Some(window) = window {
                items[count] = WaitItem { handle: window.channel, signals: READABLE | PEER_CLOSED, observed: 0 };
                slots[count] = slot;
                count += 1;
            }
        }
        for place in 0..CONTROLS_MAX {
            if let Some(control) = self.controls.get(place) {
                items[count] = WaitItem { handle: control.channel, signals: READABLE | PEER_CLOSED, observed: 0 };
                slots[count] = WINDOWS + place;
                count += 1;
            }
        }
        // The top bar counts the seconds. Lines that wait for the next
        // second are written when it begins, a guard ends at its time, and
        // so do a strip and the note of hands off; the answers of a control
        // channel that were counted and not written wait half a second.
        let second = (clock() / SECOND_NS + 1) * SECOND_NS;
        let wakes = [self.copies.wake(), self.desk.wake(), self.controls.next_line_ms()];
        let deadline = wakes.into_iter().flatten().fold(second, |soonest, ms| soonest.min(ms.saturating_mul(MS_NS)));
        match wait_many(&mut items[..count], deadline) {
            Ok(_) | Err(Status::TimedOut) => {}
            Err(status) => return Err(("wait", status)),
        }

        let now = clock() / MS_NS;
        self.desk.at(now);
        if items[0].observed & READABLE != 0 {
            self.keys()?;
        }
        for (item, &slot) in items[1..count].iter().zip(&slots[1..count]) {
            match (item.observed, slot) {
                (0, _) => {}
                (seen, INIT) => self.listening = seen & READABLE != 0 && self.hear().is_ok(),
                (_, PROMPT) => self.asked(),
                (_, slot) if slot >= WINDOWS => self.control(slot - WINDOWS),
                (_, slot) => self.window(slot),
            }
        }
        while let Some((place, counts)) = self.controls.overdue(now) {
            if let Some(control) = self.controls.get(place).copied() {
                self.control_line(&control, counts);
            }
        }
        self.sync_bench();
        // A key of the turn a guard ends in is dropped with the others.
        self.desk.tick(now, self.copies);
        Ok(())
    }
}

/// A screen the desktop is not drawn on (docs/12 section 4): it says so on
/// the screen and in one line, and does nothing more. It is not ready, reads
/// no key and answers nobody. What `init` sends is taken and kept, so that
/// neither `init` nor a program that waits for this one meets a closed end.
fn too_small(mut screen: Screen, record: &ScreenRecord, theme: Theme) -> Failed {
    view::too_small(&mut screen.canvas, theme);
    let all = screen.canvas.bounds();
    if !screen.out(all) {
        return ("screen", Status::InvalidArgs);
    }
    out!("SK:DESKTOP:TOO_SMALL mode={}x{}", record.width, record.height);
    loop {
        let mut bytes = [0u8; MAX_MESSAGE];
        let mut handles = [0u32; 4];
        if let Err(failed) = recv(BOOTSTRAP, &mut bytes, &mut handles) {
            return ("init", failed.status);
        }
    }
}

/// Makes the desk that of a start with Contrast+. A desk is a third of
/// the stack, so the new one is made in a frame that ends here.
#[inline(never)]
fn with_contrast(desk: &mut Desk) {
    *desk = Desk::new(true);
}

fn run() -> Result<core::convert::Infallible, Failed> {
    let gifts = launch()?;
    let record = mode(gifts.diag)?;
    let screen = Screen::open(gifts.screen, &record)?;
    if !layout::fits(record.width, record.height) {
        let theme = if gifts.flags & LAUNCH_CONTRAST != 0 { Theme::Contrast } else { Theme::Normal };
        return Err(too_small(screen, &record, theme));
    }
    let State { desk, copies } = STATE.take().ok_or(("state", Status::InvalidArgs))?;
    let (contrast, debug) = (gifts.flags & LAUNCH_CONTRAST != 0, gifts.flags & LAUNCH_DEBUG != 0);
    if contrast {
        with_contrast(desk);
    }
    let outlines = Outlines::new().ok_or(("outlines", Status::NoMemory))?;
    let held = alloc_bytes(GRANT_RECORDS * LABEL).ok_or(("held", Status::NoMemory))?;
    let scratch = alloc_bytes(MESSAGE_MAX_BYTES as usize).ok_or(("scratch", Status::NoMemory))?;
    let mut desktop = Desktop {
        input: gifts.input,
        diag: gifts.diag,
        prompt: Some(gifts.prompt),
        screen,
        desk,
        copies,
        windows: [const { None }; WINDOWS],
        listening: true,
        drawn: None,
        bench_front: false,
        counted: Counted::default(),
        stale: true,
        debug,
        controls: Controls::new(),
        outlines,
        held,
        scratch,
    };

    // The first frame shows the launcher with its rows and the shelf with
    // the Workbench's tile. `init` names the rows, and then says that the
    // Workbench has a window or that it did not start (docs/12 section 8.5).
    while !desktop.hear().map_err(|status| ("init", status))? {}
    desktop.copies.event(format_args!(
        "SK:DESKTOP:READY mode={}x{} theme={} debug={}",
        record.width,
        record.height,
        if contrast { Theme::Contrast } else { Theme::Normal }.name(),
        u32::from(debug)
    ));
    desktop.show()?;
    desktop.write();
    let _ = send(BOOTSTRAP, &Msg::Ready, &[]);

    loop {
        desktop.turn()?;
        desktop.show()?;
        desktop.write();
    }
}

fn main() -> i32 {
    match run() {
        Ok(never) => match never {},
        Err((step, status)) => {
            out!("SK:DESKTOP:FAILED step={} status={}", step, status.name());
            1
        }
    }
}
