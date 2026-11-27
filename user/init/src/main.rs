//! `init` (docs/11 section 9): the first program, and the only one the
//! kernel starts. It reads the kernel's one message, starts the programs of
//! the row that the boot command line selects, and sends each its launch
//! message. The system cannot be without it: its end stops the kernel.

#![no_std]
#![no_main]

use libstill::abi::msg::{MAX_MESSAGE, Msg, SCENARIO_NONE};
use libstill::abi::rights::{EXECUTE, INSPECT, READ, TRANSFER};
use libstill::abi::signals::PEER_CLOSED;
use libstill::abi::{DEADLINE_NEVER, FIRST_HANDLE, HandleItem, Status};
use libstill::{
    channel_create, channel_read, channel_write, dir_open, file_stat, handle_close, handle_duplicate, out,
    process_spawn, wait,
};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: the channel that
/// holds the kernel's message.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The longest boot command line the loader hands over.
const CMDLINE_MAX: usize = 1024;

/// What a program gets with its launch message.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gets {
    Nothing,
    /// A `Diag` handle that reads the system's diagnostics.
    Diag,
}

/// A row of the table: the `test=` word that selects it and the programs it
/// starts, in this order.
struct Row {
    name: &'static str,
    programs: &'static [(&'static str, Gets)],
}

const fn plain(path: &'static str) -> (&'static str, Gets) {
    (path, Gets::Nothing)
}

/// Runs without a `test=` word that names a row.
const DEFAULT: Row = Row { name: "default", programs: &[plain("bin/ticker")] };

/// `init` starts nothing, says so and ends (docs/11 section 10).
const EXIT: &str = "m3-initexit";

/// The scenarios of Milestone 2 (docs/10 section 9), which `init` starts
/// now (D-K-20).
const ROWS: &[Row] = &[
    Row { name: "m2", programs: &[plain("bin/ticker"), plain("bin/faulter"), ("bin/inspector", Gets::Diag)] },
    Row { name: "m2-hello", programs: &[plain("bin/hello")] },
    Row { name: "m2-preempt", programs: &[plain("bin/ticker"), plain("bin/spinner"), ("bin/inspector", Gets::Diag)] },
    Row {
        name: "m2-prober",
        programs: &[
            plain("bin/ticker"),
            plain("bin/prober-kread"),
            plain("bin/prober-hlt"),
            plain("bin/prober-in"),
            plain("bin/prober-out"),
            plain("bin/prober-cli"),
            plain("bin/prober-sse"),
            plain("bin/prober-x87"),
            plain("bin/prober-twin-a"),
            plain("bin/prober-twin-b"),
            plain("bin/prober-memcap"),
            plain("bin/prober-badptr"),
            plain("bin/prober-handles"),
            plain("bin/prober-forge"),
            plain("bin/prober-edge"),
            plain("bin/prober-wtext"),
            plain("bin/prober-xstack"),
            plain("bin/prober-xheap"),
            // An image the kernel must refuse to start.
            plain("bin/bad-elf"),
        ],
    },
    Row { name: EXIT, programs: &[] },
];

/// The first `test=` word that names a row selects it. Other `test=` words
/// are for the loader or the kernel.
fn row_of(cmdline: &[u8]) -> &'static Row {
    cmdline
        .split(|&byte| byte == b' ')
        .filter_map(|word| word.strip_prefix(b"test="))
        .find_map(|name| ROWS.iter().find(|row| row.name.as_bytes() == name))
        .unwrap_or(&DEFAULT)
}

/// What the kernel's message brought (docs/11 section 7).
struct Given {
    root: u32,
    diag: u32,
    console: u32,
}

/// Where a start went wrong, and how.
type Failed = (&'static str, Status);

/// Starts the program in `file` and sends it its launch message. The
/// `Process` handle and this side of the bootstrap channel stay with `init`
/// for as long as it runs.
fn start_file(given: &Given, file: u32, gets: Gets) -> Result<(), Failed> {
    let registry_id = file_stat(file).map_err(|status| ("stat", status))?.entry;
    let (mine, theirs) = channel_create().map_err(|status| ("channel", status))?;
    if let Err(status) = process_spawn(file, theirs) {
        handle_close(mine);
        handle_close(theirs);
        return Err(("spawn", status));
    }

    let mut items = [HandleItem::default(); 1];
    let mut count = 0;
    if gets == Gets::Diag {
        let diag = handle_duplicate(given.diag, INSPECT | TRANSFER).map_err(|status| ("duplicate", status))?;
        items[0] = HandleItem { handle: diag, rights: INSPECT };
        count = 1;
    }
    let mut bytes = [0u8; MAX_MESSAGE];
    let launch = Msg::Launch { scenario: SCENARIO_NONE, flags: 0, registry_id };
    let len = launch.encode(&mut bytes).unwrap_or(0);
    match channel_write(mine, &bytes[..len], &items[..count]) {
        Status::Ok => Ok(()),
        // The program has ended already, and the kernel's log says how.
        // What it was to get stays here.
        Status::PeerClosed => {
            items[..count].iter().for_each(|item| _ = handle_close(item.handle));
            Ok(())
        }
        status => Err(("launch", status)),
    }
}

fn start(given: &Given, path: &str, gets: Gets) -> Result<(), Failed> {
    let file = dir_open(given.root, path.as_bytes(), READ | EXECUTE).map_err(|status| ("open", status))?;
    let started = start_file(given, file, gets);
    handle_close(file);
    started
}

fn main() -> i32 {
    // The kernel's message: the boot command line and three handles.
    let mut cmdline = [0u8; CMDLINE_MAX];
    let mut handles = [0u32; 3];
    let len = match channel_read(BOOTSTRAP, &mut cmdline, &mut handles) {
        Ok((len, 3)) => len,
        other => {
            out!("SK:INIT:FAILED step=message result={:?}", other);
            return 1;
        }
    };
    let given = Given { root: handles[0], diag: handles[1], console: handles[2] };

    let row = row_of(&cmdline[..len]);
    out!("SK:INIT:SCENARIO name={} programs={}", row.name, row.programs.len());
    if row.name == EXIT {
        out!("SK:INIT:EXITING");
        return 0;
    }

    for &(path, gets) in row.programs {
        match start(&given, path, gets) {
            // An image the kernel refuses: its `SPAWN_REFUSED` line says why.
            Ok(()) | Err(("spawn", Status::InvalidArgs)) => {}
            Err((step, status)) => out!("SK:INIT:FAILED path={} step={} status={}", path, step, status.name()),
        }
    }
    // Nothing started later needs what the kernel handed over.
    for handle in [given.root, given.diag, given.console] {
        handle_close(handle);
    }
    out!("SK:INIT:RUNNING");

    // The far end of the bootstrap channel is the kernel's and never
    // closes, so this waits for good.
    loop {
        let _ = wait(BOOTSTRAP, PEER_CLOSED, DEADLINE_NEVER);
    }
}
