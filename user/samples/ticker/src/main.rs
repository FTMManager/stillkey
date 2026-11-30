//! Prints a line every second, for ever (docs/10 section 9). The other
//! programs of a scenario must not stop it. Beside the desktop it has a
//! window, and shows its count there (docs/12 section 9.4).

#![no_std]
#![no_main]

use core::fmt::Write as _;

use libstill::abi::FIRST_HANDLE;
use libstill::abi::msg::{LAUNCH_WINDOW, MAX_MESSAGE, Msg};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::window::{Event, Surface, Window};
use libstill::{clock, out, recv, sleep, wait};
use sk_ui::buf::Buf;
use sk_ui::font::Size;
use sk_ui::tokens::{Theme, Token};
use sk_ui::widgets::PADDING;
use sk_ui::{Canvas, Rect};

libstill::entry!(main);

/// The channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
const SECOND_NS: u64 = 1_000_000_000;
/// Where the window shows the count: room for the 20 digits of a `u64` in
/// the largest size.
const COUNT: Rect = Rect::new(PADDING, 72, 20 * 16, 32);

/// The window channel, when the launch message brings one: it is the last
/// handle (docs/12 section 9.1). `init` sends the message at once; without
/// one after a second, there is no window.
fn window() -> Option<Window> {
    wait(BOOTSTRAP, READABLE, clock() + SECOND_NS).ok()?;
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 2];
    match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { flags, .. }), count)) if flags & LAUNCH_WINDOW != 0 => {
            handles[..count].last().map(|&channel| Window::of(channel))
        }
        _ => None,
    }
}

fn theme(contrast: bool) -> Theme {
    if contrast { Theme::Contrast } else { Theme::Normal }
}

/// Draws the count, and with `whole` everything around it. Returns the part
/// that was drawn.
fn draw(surface: &mut Surface, theme: Theme, n: u64, whole: bool) -> Rect {
    let (width, height) = (surface.width(), surface.height());
    let Some(mut canvas) = Canvas::new(surface.pixels(), width, height) else {
        return Rect::default();
    };
    let base = theme.rgb(Token::Base);
    if whole {
        canvas.fill(canvas.bounds(), base);
        canvas.text(PADDING, PADDING, Size::Heading, theme.rgb(Token::Text), "Ticker");
        canvas.text(PADDING, PADDING + 28, Size::Body, theme.rgb(Token::Text2), "Counts once a second");
    }
    let mut digits: Buf<24> = Buf::new();
    let _ = write!(digits, "{n}");
    canvas.fill(COUNT, base);
    canvas.text(COUNT.x, COUNT.y, Size::Title, theme.rgb(Token::Cyan), digits.as_str());
    if whole { canvas.bounds() } else { COUNT }
}

/// With a window: the lines of Milestone 2, and the count on the surface.
fn windowed(mut window: Window) -> ! {
    let _ = window.ask();
    let mut surface: Option<Surface> = None;
    let mut contrast = false;
    let mut listening = true;
    let mut n = 0u64;
    let mut next = clock() + SECOND_NS;
    loop {
        // What must be drawn after this turn: nothing, the count, or all.
        let mut stale = None;
        if listening {
            // Until the next tick, `desktop` may say something.
            let _ = wait(window.channel(), READABLE | PEER_CLOSED, next);
            while let Some(event) = window.poll() {
                match event {
                    Event::Surface(Ok(new)) => {
                        contrast = new.contrast();
                        surface = Some(new);
                        stale = Some(true);
                    }
                    Event::Theme { contrast: now } => {
                        contrast = now;
                        stale = Some(true);
                    }
                    Event::Closed => {
                        listening = false;
                        break;
                    }
                    _ => {}
                }
            }
        } else {
            sleep(next.saturating_sub(clock()));
        }
        if clock() >= next {
            n += 1;
            next += SECOND_NS;
            out!("tick {}", n);
            stale = stale.or(Some(false));
        }
        if let (Some(whole), Some(surface)) = (stale, surface.as_mut()) {
            let part = draw(surface, theme(contrast), n, whole);
            let _ = window.present(part.x, part.y, part.w, part.h);
        }
    }
}

fn main() -> i32 {
    if let Some(window) = window() {
        windowed(window);
    }
    // Without a window this is the program of Milestone 2.
    let mut n = 0u64;
    loop {
        sleep(SECOND_NS);
        n += 1;
        out!("tick {}", n);
    }
}
