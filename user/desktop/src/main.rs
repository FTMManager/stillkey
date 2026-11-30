//! `desktop` (docs/12 section 9.3): the program that has the screen and the
//! keyboard. This is its first part: it maps the framebuffer, draws the
//! ground, the top bar and the shelf into a buffer of its own, copies the
//! frame out, says so, and moves the launcher's selection with the arrow
//! keys. The launcher's rows, the windows and the prompt come with the
//! steps after this one.

#![no_std]
#![no_main]

use core::slice;

use libstill::abi::diag::{KIND_SCREEN, SCREEN_BGRX, SCREEN_RGBX, ScreenRecord};
use libstill::abi::msg::{MAX_MESSAGE, Msg};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{DEADLINE_NEVER, FIRST_HANDLE, Status, WaitItem};
use libstill::{Memory, diag_read, handle_close, input_read, out, recv, send, wait_many};
use sk_desk::layout::Layout;
use sk_ui::tokens::{BASE, VOID};
use sk_ui::{Canvas, Order, PIXEL, Target};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The launcher's rows. Until they are drawn, the selection moves among
/// this many.
const ROWS: u32 = 4;
/// The bytes of the keyboard read with one call.
const KEYS: usize = 64;

/// Where a start went wrong, and how.
type Failed = (&'static str, Status);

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

/// The arrow keys as the keyboard sends them: `E0`, then the key's code,
/// with bit 7 set when the key goes up (docs/12 section 8.2).
#[derive(Default)]
struct Arrows {
    extended: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arrow {
    Up,
    Down,
}

impl Arrows {
    fn take(&mut self, byte: u8) -> Option<Arrow> {
        let extended = core::mem::replace(&mut self.extended, byte == 0xE0);
        match (extended, byte) {
            (true, 0x48) => Some(Arrow::Up),
            (true, 0x50) => Some(Arrow::Down),
            _ => None,
        }
    }
}

fn launcher_line(selected: u32) {
    out!("SK:DESKTOP:LAUNCHER rows={} sel={} focus=list details=0 filter=0", ROWS, selected);
}

fn run() -> Result<core::convert::Infallible, Failed> {
    let gifts = launch()?;
    let record = mode(gifts.diag)?;
    let order = match record.format {
        SCREEN_RGBX => Order::Rgbx,
        SCREEN_BGRX => Order::Bgrx,
        _ => return Err(("format", Status::InvalidArgs)),
    };
    let layout = Layout::of(record.width, record.height).ok_or(("layout", Status::InvalidArgs))?;
    let target = Target { width: record.width, height: record.height, stride: record.stride, order };

    // The frame is drawn into a buffer of this program's own and copied to
    // the framebuffer, so the screen never shows a frame half drawn.
    let back_len = u64::from(record.width) * u64::from(record.height) * PIXEL as u64;
    let back = Memory::create(back_len).map_err(|status| ("back", status))?;
    let back_map = back.map(true).map_err(|status| ("back-map", status))?;
    let front = Memory::of(gifts.screen, record.size);
    let front_map = front.map(true).map_err(|status| ("screen-map", status))?;
    // SAFETY: the kernel mapped the whole object at this address, readable
    // and writable; the object is new, this program holds its only handle,
    // and the mapping lives as long as this function, which never returns.
    let back_bytes = unsafe { slice::from_raw_parts_mut(back_map.addr(), back_len as usize) };
    // SAFETY: the kernel mapped the `size` bytes of the framebuffer at this
    // address, readable and writable, for as long as this function runs.
    // The kernel's console stopped drawing when the mapping was made
    // (docs/12 section 8.3), and no other program has a handle to it.
    let front_bytes = unsafe { slice::from_raw_parts_mut(front_map.addr(), record.size as usize) };

    let mut canvas = Canvas::new(back_bytes, record.width, record.height).ok_or(("canvas", Status::InvalidArgs))?;
    canvas.fill(layout.screen, VOID);
    canvas.fill(layout.top_bar, BASE);
    canvas.fill(layout.shelf, BASE);
    if !canvas.copy_out(layout.screen, &target, front_bytes) {
        return Err(("copy", Status::InvalidArgs));
    }
    // The text copies follow the frame they describe (docs/12 section 8.7).
    out!("SK:DESKTOP:READY mode={}x{} theme=normal debug=0", record.width, record.height);
    let mut selected = 0;
    launcher_line(selected);
    let _ = send(BOOTSTRAP, &Msg::Ready, &[]);

    let mut arrows = Arrows::default();
    let mut listening = true;
    loop {
        let mut items = [
            WaitItem { handle: gifts.input, signals: READABLE, observed: 0 },
            WaitItem { handle: BOOTSTRAP, signals: READABLE | PEER_CLOSED, observed: 0 },
        ];
        let count = if listening { 2 } else { 1 };
        wait_many(&mut items[..count], DEADLINE_NEVER).map_err(|status| ("wait", status))?;
        if items[0].observed & READABLE != 0 {
            let mut keys = [0u8; KEYS];
            let len = input_read(gifts.input, &mut keys).map_err(|status| ("input", status))?;
            for &byte in &keys[..len] {
                let before = selected;
                match arrows.take(byte) {
                    Some(Arrow::Up) => selected = selected.saturating_sub(1),
                    Some(Arrow::Down) => selected = (selected + 1).min(ROWS - 1),
                    None => {}
                }
                if selected != before {
                    launcher_line(selected);
                }
            }
        }
        if count == 2 && items[1].observed != 0 {
            // Nothing `init` sends is used yet. The handles of a message
            // are closed, and a channel that fails is no longer heard.
            let mut bytes = [0u8; MAX_MESSAGE];
            let mut handles = [0u32; 4];
            match recv(BOOTSTRAP, &mut bytes, &mut handles) {
                Ok((_, came)) => handles[..came].iter().for_each(|&handle| _ = handle_close(handle)),
                Err(_) => listening = false,
            }
        }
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
