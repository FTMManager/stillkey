//! `desktop` (docs/12 section 9.3): the program that has the screen and the
//! keyboard. One loop: the keyboard first, then what `init` says, then the
//! windows. After each turn it draws what changed into a buffer of its own,
//! copies that to the screen, and writes the text copies of what is there.
//! What it decides is in `sk_desk`; this file reads, sends and draws.
//!
//! The prompt, the strip and the numbers of the top bar that come from the
//! kernel come with the steps after this one.

#![no_std]
#![no_main]

use core::{ptr, slice};

use libstill::abi::diag::{KIND_SCREEN, SCREEN_BGRX, SCREEN_RGBX, ScreenRecord};
use libstill::abi::msg::{MAX_MESSAGE, Msg, SURFACE_RGBX};
use libstill::abi::rights::{MAP, READ, WRITE};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{DEADLINE_NOW, FIRST_HANDLE, HandleItem, Status, WaitItem};
use libstill::{
    Mapping, Memory, StaticCell, alloc_bytes, clock, debug_write, diag_read, handle_close, input_read, out, recv, send,
    wait, wait_many,
};
use sk_desk::copies::Copies;
use sk_desk::desk::{Bar, Desk, Effect};
use sk_desk::launcher::Front;
use sk_desk::layout::Layout;
use sk_desk::view;
use sk_ui::tokens::Theme;
use sk_ui::{Canvas, Order, PIXEL, Rect, Target};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The bytes of the keyboard read with one call.
const KEYS: usize = 64;
/// The programs that have a window at one time: the 15 that `init` listens
/// to, less `permd` and this one. With the keyboard, the channel to `init`
/// and the prompt channel they are the 16 things of one wait (docs/12
/// section 4).
const WINDOWS: usize = 13;
/// The messages taken from one window channel in one turn, so that no
/// program keeps the others waiting.
const TURN: usize = 32;
const MS_NS: u64 = 1_000_000;
const SECOND_NS: u64 = 1_000_000_000;
/// In the list of a wait: the channel to `init`.
const INIT: usize = usize::MAX;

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
}

fn launch() -> Result<Gifts, Failed> {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 4];
    match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        // The prompt channel stays open and unread until there is a sheet.
        Ok((Some(Msg::Launch { .. }), 4)) => Ok(Gifts { screen: handles[0], input: handles[1], diag: handles[2] }),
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
    /// It asked for its surface. A second `CreateSurface` is ignored.
    asked: bool,
    surface: Option<Surface>,
    /// What the program said is ready and no frame shows yet.
    damage: Option<Rect>,
    /// The number of its newest `Present`, and the newest that a `SHOWN`
    /// line was written for.
    seq: Option<u32>,
    shown: Option<u32>,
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

    /// Copies the part `part` of a surface into the frame. The surface lies
    /// with its top left corner at that of `area`, and nothing is drawn
    /// outside `area`.
    fn blit(&mut self, surface: &Surface, area: Rect, part: Rect) {
        let Some(part) = part.within(surface.width.min(area.w), surface.height.min(area.h)) else {
            return;
        };
        let len = part.w as usize * PIXEL;
        if len > self.row.len() {
            return;
        }
        self.canvas.set_clip(area);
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
        self.canvas.reset_clip();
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
    contrast: bool,
    bar: Bar,
}

struct Desktop {
    input: u32,
    screen: Screen,
    desk: &'static mut Desk,
    copies: &'static mut Copies,
    windows: [Option<Window>; WINDOWS],
    /// `init`'s channel still gives messages.
    listening: bool,
    drawn: Option<Drawn>,
    /// The Workbench was told that it is in front.
    bench_front: bool,
}

impl Desktop {
    fn slot_of(&self, pid: u64) -> Option<usize> {
        self.windows.iter().position(|window| window.as_ref().is_some_and(|window| window.pid == pid))
    }

    // ---- What `init` says -------------------------------------------------

    /// A message of `init`. `true` for the two that say what became of a
    /// start: the first of them ends the wait for the first frame.
    fn told(&mut self, msg: Option<Msg>, handles: &[u32]) -> bool {
        match (msg, handles) {
            (Some(Msg::Entry { registry_id, row }), []) => {
                self.desk.entry(registry_id, row);
                false
            }
            (Some(Msg::NewClient { pid, registry_id }), &[channel]) => {
                match self.windows.iter().position(Option::is_none) {
                    Some(place) if self.desk.client(pid, registry_id) => {
                        let window =
                            Window { pid, channel, asked: false, surface: None, damage: None, seq: None, shown: None };
                        self.windows[place] = Some(window);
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
            // Nothing else is taken yet. The channel of a `permd` that was
            // started again comes with the prompt.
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

    // ---- The keyboard -----------------------------------------------------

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
            // The prompt channel is read with the next part of this step.
            Effect::Answer { .. } => {}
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
            let mut bytes = [0u8; MAX_MESSAGE];
            let mut handles = [0u32; 1];
            let Ok((msg, came)) = recv(channel, &mut bytes, &mut handles) else {
                // A message that cannot be taken: the channel is of no more
                // use.
                return self.gone(slot);
            };
            // No message of a program brings a handle.
            handles[..came].iter().for_each(|&handle| _ = handle_close(handle));
            match msg {
                Some(Msg::CreateSurface) => self.created(slot),
                Some(Msg::Present { x, y, width, height, seq }) => {
                    self.presented(slot, Rect::new(x, y, width, height), seq)
                }
                Some(Msg::Leave) => {
                    self.desk.leave(pid);
                    self.sync_bench();
                }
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
        if core::mem::replace(&mut window.asked, true) {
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
                    // program may ask again.
                    window.asked = false;
                }
            }
            // No memory for it: the program is told that it has no surface.
            Err(_) => {
                let none = Msg::Surface { width: 0, height: 0, stride: 0, format: 0, contrast: 0 };
                let _ = send(window.channel, &none, &[]);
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
            // Whether it crashed is the kernel's to say, and is read with
            // the Workbench's step.
            self.desk.gone(window.pid, false);
        }
        self.sync_bench();
    }

    // ---- The frame --------------------------------------------------------

    /// Draws what changed since the last frame, copies it to the screen, and
    /// queues the text copies of what is there now (docs/12 section 8.7).
    fn frame(&mut self) -> Result<(), Failed> {
        let bar = Bar { grants: 0, crashes: 0, debug: false, up_s: clock() / SECOND_NS };
        let front = self.desk.front();
        let next = Drawn { front, stamp: self.desk.launcher().stamp(), contrast: self.desk.contrast(), bar };
        let last = self.drawn.replace(next);
        let theme = if next.contrast { Theme::Contrast } else { Theme::Normal };
        // Another thing in front, or another theme: everything is drawn.
        let whole = last.is_none_or(|last| last.front != front || last.contrast != next.contrast);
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
        let mut dirty = [Rect::default(); 3];
        let mut count = 0;
        let mut add = |rect: Rect| {
            dirty[count] = rect;
            count += 1;
        };

        let window = slot.and_then(|slot| self.windows[slot].as_mut());
        if whole || (stamped && front == Front::Launcher) {
            view::ground(&mut self.screen.canvas, theme, area);
            if front == Front::Launcher {
                view::launcher(&mut self.screen.canvas, theme, &layout, self.desk.launcher());
            } else if let Some(surface) = window.as_ref().and_then(|window| window.surface.as_ref()) {
                self.screen.blit(surface, area, Rect::new(0, 0, surface.width, surface.height));
            }
            add(area);
        } else if let Some(window) = &window
            && let (Some(surface), Some(damage)) = (&window.surface, window.damage)
        {
            self.screen.blit(surface, area, damage);
            add(Rect::new(area.x.saturating_add(damage.x), area.y.saturating_add(damage.y), damage.w, damage.h));
        }
        if front != Front::Workbench {
            if stamped {
                view::shelf(&mut self.screen.canvas, theme, &layout, self.desk.launcher());
                add(layout.shelf);
            }
            if barred {
                let asking = self.desk.asking();
                view::top_bar(&mut self.screen.canvas, theme, &layout, self.desk.launcher(), &bar, asking);
                add(layout.top_bar);
            }
        }
        // The newest `Present` of the program in front is on the frame now.
        let shown = window.and_then(|window| {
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
        // The lines follow the frame they describe.
        self.desk.report(&bar, shown, self.copies);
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
    /// first, then `init`, then the windows.
    fn turn(&mut self) -> Result<(), Failed> {
        let mut items = [WaitItem::default(); WINDOWS + 2];
        let mut slots = [INIT; WINDOWS + 2];
        items[0] = WaitItem { handle: self.input, signals: READABLE, observed: 0 };
        let mut count = 1;
        if self.listening {
            items[count] = WaitItem { handle: BOOTSTRAP, signals: READABLE | PEER_CLOSED, observed: 0 };
            count += 1;
        }
        for (slot, window) in self.windows.iter().enumerate() {
            if let Some(window) = window {
                items[count] = WaitItem { handle: window.channel, signals: READABLE | PEER_CLOSED, observed: 0 };
                slots[count] = slot;
                count += 1;
            }
        }
        // The top bar counts the seconds, and lines that wait for the next
        // second are written when it begins.
        let second = (clock() / SECOND_NS + 1) * SECOND_NS;
        let deadline = self.copies.wake().map_or(second, |ms| second.min(ms.saturating_mul(MS_NS)));
        match wait_many(&mut items[..count], deadline) {
            Ok(_) | Err(Status::TimedOut) => {}
            Err(status) => return Err(("wait", status)),
        }

        if items[0].observed & READABLE != 0 {
            self.keys()?;
        }
        for (item, &slot) in items[1..count].iter().zip(&slots[1..count]) {
            match (item.observed, slot) {
                (0, _) => {}
                (seen, INIT) => self.listening = seen & READABLE != 0 && self.hear().is_ok(),
                (_, slot) => self.window(slot),
            }
        }
        self.sync_bench();
        Ok(())
    }
}

fn run() -> Result<core::convert::Infallible, Failed> {
    let gifts = launch()?;
    let record = mode(gifts.diag)?;
    let screen = Screen::open(gifts.screen, &record)?;
    let State { desk, copies } = STATE.take().ok_or(("state", Status::InvalidArgs))?;
    let mut desktop = Desktop {
        input: gifts.input,
        screen,
        desk,
        copies,
        windows: [const { None }; WINDOWS],
        listening: true,
        drawn: None,
        bench_front: false,
    };

    // The first frame shows the launcher with its rows and the shelf with
    // the Workbench's tile. `init` names the rows, and then says that the
    // Workbench has a window or that it did not start (docs/12 section 8.5).
    while !desktop.hear().map_err(|status| ("init", status))? {}
    desktop.copies.event(format_args!("SK:DESKTOP:READY mode={}x{} theme=normal debug=0", record.width, record.height));
    desktop.frame()?;
    desktop.write();
    let _ = send(BOOTSTRAP, &Msg::Ready, &[]);

    loop {
        desktop.turn()?;
        desktop.frame()?;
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
