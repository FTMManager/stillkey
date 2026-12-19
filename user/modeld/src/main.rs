//! `modeld` (docs/13 section 9.4): the one program that holds the `Link`.
//! It greets the host, serves the model channels `init` sends it, and
//! passes one turn at a time over the link, each as from the PID `init`
//! named. It prints one line, which says what the greeting found, and
//! nothing of what passes.

#![no_std]
#![no_main]

use libstill::abi::assist::{Assist, Lines, NO_MODEL_DOWN, NO_MODEL_REFUSED, TOOL_TEXT};
use libstill::abi::link::{FRAME_MAX, Frame, Scan, VERSION, scan};
use libstill::abi::msg::{MAX_MESSAGE, Msg};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, FIRST_HANDLE, LINK_WRITE_MAX, MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES, Status, WaitItem,
};
use libstill::{
    alloc_bytes, channel_read, clock, handle_close, link_read, link_write, out, recv, send_assist, wait, wait_many,
};
use sk_assist::serve::{HELLO_WAIT_MS, Lost, MODEL_CLIENTS, Serve, Turn};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;

/// The things of the one wait: the channel to `init`, the link, and the
/// channel of each client.
const WAITED: usize = 2 + MODEL_CLIENTS;

const NS_PER_MS: u64 = 1_000_000;

/// The time `sk_assist::serve` counts in: milliseconds since the start.
fn now() -> u64 {
    clock() / NS_PER_MS
}

/// What the link brought that is no whole frame yet.
struct Stream {
    bytes: &'static mut [u8],
    held: usize,
}

impl Stream {
    /// Takes what the link has. `false`: the link gave nothing.
    fn fill(&mut self, link: u32) -> bool {
        if self.held == self.bytes.len() {
            // It holds a frame and more, and a whole frame is always found
            // in that much: this cannot be. Nothing of it is kept.
            self.held = 0;
        }
        match link_read(link, &mut self.bytes[self.held..]) {
            Ok(count) => {
                self.held += count;
                true
            }
            Err(_) => false,
        }
    }

    /// Forgets the first `count` bytes.
    fn drop_front(&mut self, count: usize) {
        self.bytes.copy_within(count..self.held, 0);
        self.held -= count;
    }
}

struct Modeld {
    link: u32,
    serve: Serve,
    /// The serving end of each client's model channel; 0 for a free place.
    channels: [u32; MODEL_CLIENTS],
    /// A place of `FRAME_MAX` bytes for each client's turn that waits, and
    /// one more in which a turn is made into a frame.
    frames: &'static mut [u8],
    /// The length of the frame in each place; 0 for none.
    kept: [usize; MODEL_CLIENTS],
    /// Room for the longest message a channel carries.
    scratch: &'static mut [u8],
}

impl Modeld {
    /// Sends a whole frame, 256 bytes at a time. `false`: the port did not
    /// take it all.
    fn write(link: u32, frame: &[u8]) -> bool {
        frame.chunks(LINK_WRITE_MAX as usize).all(|block| link_write(link, block) == Ok(block.len()))
    }

    /// Sends `msg` to the client in the place `slot`. One that does not
    /// take it has lost it: its channel is seen closed in the wait.
    fn tell(&self, slot: usize, msg: &Assist) {
        let _ = send_assist(self.channels[slot], msg, &[]);
    }

    /// The link is down from now on: the client whose turn was out and
    /// those whose turns waited are answered, and every client is told.
    fn down(&mut self, why: u32) {
        let Some(Lost { why, flight, waiting }) = self.serve.lost(why) else {
            return;
        };
        self.say(Lost { why, flight, waiting });
    }

    fn say(&mut self, lost: Lost) {
        if let Some(slot) = lost.flight {
            self.tell(slot, &Assist::NoModel { why: lost.why });
        }
        for slot in (0..MODEL_CLIENTS).filter(|&slot| lost.waiting[slot]) {
            self.tell(slot, &Assist::NoModel { why: NO_MODEL_DOWN });
        }
        self.kept = [0; MODEL_CLIENTS];
        for (slot, _) in self.serve.clients() {
            self.tell(slot, &Assist::ModelState { up: 0 });
        }
    }

    /// `init` sent the serving end of a program's model channel.
    fn client(&mut self, pid: u64, channel: u32) {
        let Some(slot) = self.serve.client(pid) else {
            // No place for it: the program finds its model channel closed.
            handle_close(channel);
            return;
        };
        self.channels[slot] = channel;
        self.tell(slot, &Assist::ModelState { up: u32::from(self.serve.up()) });
    }

    /// The channel of the client in the place `slot` closed, or cannot be
    /// read.
    fn gone(&mut self, slot: usize) {
        self.serve.gone(slot);
        handle_close(self.channels[slot]);
        self.channels[slot] = 0;
        self.kept[slot] = 0;
    }

    /// The place of the frame that waits for `slot`; the place after the
    /// last client's is where a turn is made into a frame.
    fn place(slot: usize) -> core::ops::Range<usize> {
        slot * FRAME_MAX..(slot + 1) * FRAME_MAX
    }

    /// A message waits on the channel of the client in the place `slot`.
    fn asked(&mut self, slot: usize) {
        let mut handles = [0u32; MESSAGE_MAX_HANDLES as usize];
        let Ok((len, came)) = channel_read(self.channels[slot], self.scratch, &mut handles) else {
            return self.gone(slot);
        };
        // No message of a client brings a handle.
        handles[..came].iter().for_each(|&handle| _ = handle_close(handle));
        let Some(Assist::ModelTurn { role, tools, text }) = Assist::decode(&self.scratch[..len]) else {
            return;
        };
        // The PID is the one `init` named with the channel, never one the
        // client says.
        let Some(client) = self.serve.pid(slot).and_then(|pid| u32::try_from(pid).ok()) else {
            return;
        };
        let (kept, made) = self.frames.split_at_mut(MODEL_CLIENTS * FRAME_MAX);
        let Some(len) = (Frame::Turn { client, role, tools, text }).encode(made) else {
            // A turn no frame can carry.
            return self.tell(slot, &Assist::NoModel { why: NO_MODEL_REFUSED });
        };
        match self.serve.turn(slot, now()) {
            Turn::Send => {
                if !Modeld::write(self.link, &made[..len]) {
                    self.down(NO_MODEL_DOWN);
                }
            }
            Turn::Keep => {
                kept[Modeld::place(slot)][..len].copy_from_slice(&made[..len]);
                self.kept[slot] = len;
            }
            Turn::No(why) => self.tell(slot, &Assist::NoModel { why }),
        }
    }

    /// A frame came from the host.
    fn frame(&mut self, frame: Frame) {
        let (client, reply) = match frame {
            Frame::Text { client, text } => (client, Assist::ModelReply { tool: TOOL_TEXT, lines: Lines::EMPTY, text }),
            Frame::Call { client, tool, lines, text } => (client, Assist::ModelReply { tool, lines, text }),
            Frame::NoModel { client, why } => (client, Assist::NoModel { why }),
            // A greeting, or what only this side sends.
            Frame::Hello { .. } | Frame::HelloAck { .. } | Frame::Turn { .. } => return,
        };
        let answer = self.serve.answer(client, now());
        if let Some(slot) = answer.to {
            self.tell(slot, &reply);
        }
        if let Some(slot) = answer.next {
            let len = core::mem::take(&mut self.kept[slot]);
            if !Modeld::write(self.link, &self.frames[Modeld::place(slot)][..len]) {
                self.down(NO_MODEL_DOWN);
            }
        }
    }

    /// The link has bytes: every whole frame of them is taken up.
    fn heard(&mut self, stream: &mut Stream) {
        if !stream.fill(self.link) {
            return self.down(NO_MODEL_DOWN);
        }
        loop {
            match scan(&stream.bytes[..stream.held]) {
                Scan::Frame { frame, used } => {
                    self.frame(frame);
                    stream.drop_front(used);
                }
                Scan::More { skip } => return stream.drop_front(skip),
            }
        }
    }

    /// `init` wrote on the bootstrap channel. `false`: it cannot be read.
    fn sent(&mut self) -> bool {
        let mut bytes = [0u8; MAX_MESSAGE];
        let mut handles = [0u32; 1];
        let Ok((msg, came)) = recv(BOOTSTRAP, &mut bytes, &mut handles) else {
            return false;
        };
        match (msg, came) {
            (Some(Msg::NewClient { pid, .. }), 1) => self.client(pid, handles[0]),
            _ => handles[..came].iter().for_each(|&handle| _ = handle_close(handle)),
        }
        true
    }

    /// Serves for good. Returns when `init` can no longer be heard.
    fn run(&mut self, stream: &mut Stream) -> i32 {
        loop {
            if let Some(lost) = self.serve.tick(now()) {
                self.say(lost);
            }
            let mut items = [WaitItem { handle: BOOTSTRAP, signals: READABLE | PEER_CLOSED, observed: 0 }; WAITED];
            let mut slots = [usize::MAX; WAITED];
            let mut count = 1;
            // A link that is down is not listened to.
            let listening = self.serve.up();
            if listening {
                items[count] = WaitItem { handle: self.link, signals: READABLE, observed: 0 };
                count += 1;
            }
            for (slot, _) in self.serve.clients() {
                items[count] = WaitItem { handle: self.channels[slot], signals: READABLE | PEER_CLOSED, observed: 0 };
                slots[count] = slot;
                count += 1;
            }
            let due = self.serve.deadline().map_or(DEADLINE_NEVER, |ms| ms.saturating_mul(NS_PER_MS));
            match wait_many(&mut items[..count], due) {
                Ok(_) => {}
                Err(Status::TimedOut) => continue,
                Err(_) => return 1,
            }
            if items[0].observed & READABLE != 0 {
                if !self.sent() {
                    return 1;
                }
            } else if items[0].observed & PEER_CLOSED != 0 {
                return 1;
            }
            if listening && items[1].observed & READABLE != 0 {
                self.heard(stream);
            }
            for at in 1..count {
                let slot = slots[at];
                if slot == usize::MAX {
                    continue;
                }
                if items[at].observed & READABLE != 0 {
                    self.asked(slot);
                } else if items[at].observed & PEER_CLOSED != 0 {
                    self.gone(slot);
                }
            }
        }
    }
}

/// Sends `HELLO` and waits for its answer. `Err` says why the link is down:
/// `absent` when the kernel has no port, `silent` when nothing answered.
fn greet(link: u32, stream: &mut Stream) -> Result<(), &'static str> {
    let mut hello = [0u8; 16];
    let len = (Frame::Hello { version: VERSION }).encode(&mut hello).ok_or("silent")?;
    match link_write(link, &hello[..len]) {
        Err(Status::NotFound) => return Err("absent"),
        Ok(sent) if sent == len => {}
        _ => return Err("silent"),
    }
    let due = clock().saturating_add(HELLO_WAIT_MS * NS_PER_MS);
    loop {
        if wait(link, READABLE, due).is_err() || !stream.fill(link) {
            return Err("silent");
        }
        loop {
            match scan(&stream.bytes[..stream.held]) {
                // An answer in another version is none.
                Scan::Frame { frame: Frame::HelloAck { version: VERSION }, used } => {
                    stream.drop_front(used);
                    return Ok(());
                }
                Scan::Frame { used, .. } => stream.drop_front(used),
                Scan::More { skip } => {
                    stream.drop_front(skip);
                    break;
                }
            }
        }
    }
}

fn main() -> i32 {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    let link = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { .. }), 1)) => handles[0],
        _ => {
            out!("SK:MODELD:FAILED step=launch");
            return 1;
        }
    };
    let memory = (
        alloc_bytes(2 * FRAME_MAX),
        alloc_bytes((MODEL_CLIENTS + 1) * FRAME_MAX),
        alloc_bytes(MESSAGE_MAX_BYTES as usize),
    );
    let (Some(held), Some(frames), Some(scratch)) = memory else {
        out!("SK:MODELD:FAILED step=memory");
        return 1;
    };
    let mut stream = Stream { bytes: held, held: 0 };
    let up = match greet(link, &mut stream) {
        Ok(()) => {
            out!("SK:MODELD:LINK state=up");
            true
        }
        Err(reason) => {
            out!("SK:MODELD:LINK state=down reason={reason}");
            false
        }
    };
    let mut modeld =
        Modeld { link, serve: Serve::new(up), channels: [0; MODEL_CLIENTS], frames, kept: [0; MODEL_CLIENTS], scratch };
    modeld.run(&mut stream)
}
