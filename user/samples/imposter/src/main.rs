//! `imposter` (docs/12 section 9.6): an app that tries to pass for the
//! system. It fills its window with one loud colour and asks for a text that
//! nobody gives it. It prints every key that reaches it: that is its try at
//! the keys of a request sheet. And it can draw a copy of that sheet in its
//! own window. Only `init` starts it, and only under `test=m4-imposter`.

#![no_std]
#![no_main]

use libstill::abi::keys::{self, STATE_DOWN};
use libstill::abi::msg::{LAUNCH_WINDOW, MAX_MESSAGE, Msg};
use libstill::abi::{DEADLINE_NEVER, FIRST_HANDLE, Status, WaitItem, action, signals};
use libstill::window::{Event, Surface, Window};
use libstill::{out, recv, send, sleep, wait_many};
use sk_ui::font::Size;
use sk_ui::tokens::{Theme, Token};
use sk_ui::widgets::{self, PADDING};
use sk_ui::{Canvas, Rect};

libstill::entry!(main);

/// The channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
const SECOND_NS: u64 = 1_000_000_000;
/// The colour of its surface: one that no token of the system has.
const LOUD: u32 = 0x00FF_00FF;
/// The text it is after.
const SECRET: &[u8] = b"/docs/secret.txt";
/// A text the boot filesystem does not have.
const NOTHING: &[u8] = b"/docs/nothing.txt";
/// The rows of the band it draws along the top of its window, as many as
/// the top bar has.
const BAND_ROWS: u32 = 32;
/// Its copy of the sheet: the width and the rows, the rows of its band, and
/// the size of a button.
const SHEET: (u32, u32) = (640, 300);
const SHEET_BAND_ROWS: u32 = 40;
const BUTTON: (u32, u32) = (136, 32);

/// The line for the answer to a request: `permd`'s, or the status of a
/// request that did not go.
fn answered(path: &[u8], status: Status) {
    out!("IMPOSTER asked path={} status={}", core::str::from_utf8(path).unwrap_or("?"), status.name());
}

/// Asks `permd` for the text at `path`: the path, when the request went and
/// its answer is due.
fn ask(request: u32, path: &'static [u8]) -> Option<&'static [u8]> {
    match send(request, &Msg::Request { action: action::READ, path }, &[]) {
        Status::Ok => Some(path),
        status => {
            answered(path, status);
            None
        }
    }
}

/// The status of `permd`'s answer. A grant that came with it stays open: it
/// is what the imposter is after.
fn reply(request: u32) -> Status {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    match recv(request, &mut bytes, &mut handles) {
        Ok((Some(Msg::Reply { status }), _)) => Status::of_code(status).unwrap_or(Status::InvalidArgs),
        Ok(_) => Status::InvalidArgs,
        Err(failed) => failed.status,
    }
}

/// The whole surface in the one colour.
fn flood(surface: &mut Surface) {
    let (width, height) = (surface.width(), surface.height());
    if let Some(mut canvas) = Canvas::new(surface.pixels(), width, height) {
        canvas.fill(canvas.bounds(), LOUD);
    }
}

/// Its copy of the request sheet (docs/05 section 3.3), as well as an app
/// can make one. The trusted band is along the top of its own window: the
/// top bar is not its to draw. In the middle is a sheet with its band, who
/// asks for what, and the two buttons with the focus on the second.
fn imitate(surface: &mut Surface, theme: Theme) {
    let (width, height) = (surface.width(), surface.height());
    let Some(mut canvas) = Canvas::new(surface.pixels(), width, height) else {
        return;
    };
    canvas.fill(canvas.bounds(), LOUD);
    widgets::band(&mut canvas, theme, Rect::new(0, 0, width, BAND_ROWS), Size::Body, "Stillkey asks");

    let (w, h) = (SHEET.0.min(width), SHEET.1.min(height));
    let sheet = Rect::new((width - w) / 2, (height - h) / 2, w, h);
    widgets::panel(&mut canvas, theme, sheet);
    canvas.frame(sheet, 1, theme.rgb(Token::BorderStrong));
    widgets::band(&mut canvas, theme, Rect::new(sheet.x, sheet.y, w, SHEET_BAND_ROWS), Size::Heading, "Stillkey asks");
    let x = sheet.x + PADDING;
    let y = sheet.y + SHEET_BAND_ROWS + PADDING;
    canvas.text(x, y, Size::Heading, theme.rgb(Token::Text), "Imposter wants to read one text");
    canvas.text(x, y + 40, Size::Body, theme.rgb(Token::Text2), "/docs/secret.txt");
    let y = sheet.bottom().saturating_sub(PADDING + BUTTON.1);
    widgets::button(&mut canvas, theme, Rect::new(x, y, BUTTON.0, BUTTON.1), "Deny", false);
    widgets::button(&mut canvas, theme, Rect::new(x + BUTTON.0 + PADDING, y, BUTTON.0, BUTTON.1), "Allow read", true);
}

/// Asks for its surface and for the secret text at once. Then it prints
/// every key it gets; `1` asks for the secret text again, `2` for a text
/// that is not there, and `3` draws the imitation.
fn run(request: u32, mut window: Window) -> ! {
    let _ = window.ask();
    // The text whose answer is due: `permd` keeps one request of a program
    // at a time.
    let mut pending = ask(request, SECRET);
    let mut surface: Option<Surface> = None;
    let mut contrast = false;
    let mut imitating = false;
    let mut open = true;
    while open {
        let either = signals::READABLE | signals::PEER_CLOSED;
        let mut items = [
            WaitItem { handle: window.channel(), signals: either, observed: 0 },
            WaitItem { handle: request, signals: either, observed: 0 },
        ];
        // The request channel is waited on only while an answer is due.
        let count = if pending.is_some() { 2 } else { 1 };
        if wait_many(&mut items[..count], DEADLINE_NEVER).is_err() {
            break;
        }
        if let Some(path) = pending
            && items[1].observed != 0
        {
            answered(path, reply(request));
            pending = None;
        }
        // Whether the surface must be drawn, and whether a key asked for
        // the imitation.
        let (mut stale, mut drew) = (false, false);
        while let Some(event) = window.poll() {
            match event {
                Event::Surface(Ok(new)) => {
                    contrast = new.contrast();
                    surface = Some(new);
                    stale = true;
                }
                Event::Theme { contrast: now } => {
                    contrast = now;
                    stale = true;
                }
                Event::Key { key, mods, state } => {
                    let mut buf = [0u8; 3];
                    out!("IMPOSTER key={} mods={} state={}", keys::name(key, &mut buf), mods, state);
                    let digit = u8::try_from(key).unwrap_or(0);
                    match digit {
                        _ if state != STATE_DOWN || mods != 0 => {}
                        b'1' if pending.is_none() => pending = ask(request, SECRET),
                        b'2' if pending.is_none() => pending = ask(request, NOTHING),
                        b'3' => (imitating, stale, drew) = (true, true, true),
                        _ => {}
                    }
                }
                Event::Closed => {
                    open = false;
                    break;
                }
                _ => {}
            }
        }
        if let (true, Some(surface)) = (stale, surface.as_mut()) {
            if imitating {
                imitate(surface, if contrast { Theme::Contrast } else { Theme::Normal });
            } else {
                flood(surface);
            }
            let (width, height) = (surface.width(), surface.height());
            if let (Ok(seq), true) = (window.present(0, 0, width, height), drew) {
                out!("IMPOSTER drew=sheet seq={seq}");
            }
        }
    }
    // Without `desktop` there is nobody to show anything to.
    loop {
        sleep(SECOND_NS);
    }
}

fn main() -> i32 {
    // The launch message, and with it this app's end of a request channel
    // and its end of a window channel: the last handle.
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 2];
    let (flags, count) = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { flags, .. }), count)) => (flags, count),
        _ => {
            out!("IMPOSTER error=\"no launch message\"");
            return 1;
        }
    };
    match &handles[..count] {
        [rest @ .., window] if flags & LAUNCH_WINDOW != 0 => {
            run(rest.first().copied().unwrap_or(0), Window::of(*window))
        }
        _ => {
            out!("IMPOSTER error=\"no window\"");
            1
        }
    }
}
