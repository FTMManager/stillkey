//! A program's side of its window channel (docs/12 section 8.5): the
//! surface that `desktop` makes for it, what `desktop` sends it, and what it
//! tells `desktop`.

use core::slice;

use stillkey_abi::assist::Assist;
use stillkey_abi::keys::FLAG_INJECTED;
use stillkey_abi::msg::{MAX_MESSAGE, Msg, SURFACE_RGBX};
use stillkey_abi::signals::{PEER_CLOSED, READABLE};
use stillkey_abi::{DEADLINE_NOW, Status};

use crate::{Mapping, Memory, handle_close, recv, send, send_assist, wait};

/// The bytes of a pixel.
const PIXEL: u64 = 4;

/// The picture a program draws: `desktop` made the object, and copies from
/// it what the program says is ready.
#[derive(Debug)]
pub struct Surface {
    mapping: Mapping,
    width: u32,
    height: u32,
    contrast: bool,
}

impl Surface {
    /// The surface that a `Surface` message describes. The handle is closed
    /// here either way: a mapping keeps its object.
    fn of(handle: u32, width: u32, height: u32, stride: u32, format: u32, contrast: bool) -> Result<Surface, Status> {
        let memory = Memory::of(handle, u64::from(stride) * u64::from(height));
        if format != SURFACE_RGBX || width == 0 || height == 0 || u64::from(stride) != u64::from(width) * PIXEL {
            return Err(Status::InvalidArgs);
        }
        let mapping = memory.map(true)?;
        Ok(Surface { mapping, width, height, contrast })
    }

    /// The width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// The height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Whether Contrast+ was on when the surface was made.
    pub const fn contrast(&self) -> bool {
        self.contrast
    }

    /// The pixels: four bytes each, red first, the fourth zero, row after
    /// row from the top with no bytes between the rows.
    pub fn pixels(&mut self) -> &mut [u8] {
        let len = self.width as usize * self.height as usize * PIXEL as usize;
        // SAFETY: the kernel mapped the whole object at this address,
        // readable and writable, and the mapping lasts as long as `self`.
        // `desktop`, which made the object for this program, named its
        // size, and `of` took only a stride of `width` pixels, so the object
        // holds `len` bytes. The borrow of `self` is the only way to the
        // bytes in this program; `desktop` only reads them.
        unsafe { slice::from_raw_parts_mut(self.mapping.addr(), len) }
    }
}

/// What came on a window channel.
#[derive(Debug)]
pub enum Event {
    /// The answer to [`Window::ask`]: the surface, or why there is none.
    Surface(Result<Surface, Status>),
    /// A key event, in the words of `abi::keys`. `injected`: a program that
    /// was allowed to type here sent it, and no key was pressed (docs/13
    /// section 8.5).
    Key { key: u32, mods: u32, state: u32, injected: bool },
    /// Contrast+ was switched on or off.
    Theme { contrast: bool },
    /// For the Workbench: it is in front now, where the program of this PID
    /// was, or the launcher when the PID is 0.
    Front { pid: u64 },
    /// For the Workbench: it is no longer in front.
    Covered,
    /// `desktop` closed the channel, or sent what cannot be taken. Nothing
    /// more comes: the program stops asking.
    Closed,
    /// A message this program has no use for.
    Unknown,
}

/// A program's end of its window channel.
#[derive(Debug)]
pub struct Window {
    channel: u32,
    /// The number of the last `Present`.
    seq: u32,
}

impl Window {
    pub const fn of(channel: u32) -> Window {
        Window { channel, seq: 0 }
    }

    /// The handle, to wait on.
    pub const fn channel(&self) -> u32 {
        self.channel
    }

    /// Asks `desktop` for the surface. The answer is an [`Event::Surface`].
    pub fn ask(&self) -> Status {
        send(self.channel, &Msg::CreateSurface, &[])
    }

    /// Says that the pixels of this part of the surface are ready to be
    /// shown. Returns the number of the message, counted from 1.
    pub fn present(&mut self, x: u32, y: u32, width: u32, height: u32) -> Result<u32, Status> {
        let seq = self.seq.wrapping_add(1);
        match send(self.channel, &Msg::Present { x, y, width, height, seq }, &[]) {
            Status::Ok => {
                self.seq = seq;
                Ok(seq)
            }
            failure => Err(failure),
        }
    }

    /// Publishes the outline of what the surface shows (docs/13 section
    /// 8.8), built with `sk_ui::outline`.
    pub fn outline(&self, text: &[u8]) -> Status {
        send_assist(self.channel, &Assist::Outline { text }, &[])
    }

    /// For the Workbench: asks `desktop` to show what was in front before.
    pub fn leave(&self) -> Status {
        send(self.channel, &Msg::Leave, &[])
    }

    /// The next message that waits; `None` when none does. This never
    /// waits.
    pub fn poll(&self) -> Option<Event> {
        let set = wait(self.channel, READABLE | PEER_CLOSED, DEADLINE_NOW).ok()?;
        if set & READABLE == 0 {
            return (set & PEER_CLOSED != 0).then_some(Event::Closed);
        }
        let mut bytes = [0u8; MAX_MESSAGE];
        let mut handles = [0u32; 1];
        let Ok((msg, count)) = recv(self.channel, &mut bytes, &mut handles) else {
            // A message with more than one handle stays in the queue.
            return Some(Event::Closed);
        };
        let event = match msg {
            Some(Msg::Surface { width, height, stride, format, contrast }) if count == 1 => {
                return Some(Event::Surface(Surface::of(handles[0], width, height, stride, format, contrast != 0)));
            }
            // No handle: `desktop` could not make the surface.
            Some(Msg::Surface { .. }) => Event::Surface(Err(Status::NoMemory)),
            Some(Msg::Key { key, mods, state, flags }) => {
                Event::Key { key, mods, state, injected: flags & FLAG_INJECTED != 0 }
            }
            Some(Msg::Theme { contrast }) => Event::Theme { contrast: contrast != 0 },
            Some(Msg::Front { pid }) => Event::Front { pid },
            Some(Msg::Covered) => Event::Covered,
            _ => Event::Unknown,
        };
        // None of these brings a handle.
        handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
        Some(event)
    }
}
