//! `init` (docs/11 section 9): the first program, and the only one the
//! kernel starts. It reads the kernel's one message, starts the programs of
//! the row that the boot command line selects, sends each its launch
//! message, and then passes on what the programs tell it. The system cannot
//! be without it: its end stops the kernel.

#![no_std]
#![no_main]

use libstill::abi::msg::{
    EVENT_FLOOD_IN_PLACE, EVENT_KILL_BROKER, EVENT_REVOKE_WELCOME, LAUNCH_SELF_TEST, MAX_MESSAGE, Msg, SCENARIO_M3,
    SCENARIO_M3_BROKERKILL, SCENARIO_M3_BROKERLOOP, SCENARIO_M3_DUP, SCENARIO_M3_PROBER, SCENARIO_NONE,
};
use libstill::abi::rights::{EXECUTE, GRANT, INSPECT, LOOKUP, READ, TRANSFER, WRITE};
use libstill::abi::signals::{EXITED, PEER_CLOSED, READABLE};
use libstill::abi::{DEADLINE_NEVER, FIRST_HANDLE, HandleItem, Status, WaitItem, actor};
use libstill::{
    Dir, channel_create, channel_read, exit, file_stat, handle_close, handle_duplicate, out, process_kill,
    process_spawn, recv, send, wait, wait_many,
};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: the channel that
/// holds the kernel's message.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The longest boot command line the loader hands over.
const CMDLINE_MAX: usize = 1024;
/// The programs `init` listens to. One `wait_many` takes 16 items, and one
/// is kept for `permd`'s process.
const CHILDREN_MAX: usize = 15;
/// The rights a channel end is handed on with.
const BOTH_WAYS: u32 = READ | WRITE;
/// How often `init` starts `permd` again in one boot. At the next end of
/// `permd` it gives up (D-S-9).
const RESTARTS_MAX: u32 = 5;

/// What a program is to `init`, which decides what its launch message brings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Its end of a request channel, when `permd` runs.
    App,
    /// A `Diag` handle that reads the system's diagnostics.
    Inspector,
    /// The root, a `Diag` to write audit notes with, and its ends of the
    /// prompt channel and the grant-admin channel.
    Permd,
    /// The console, a `Diag` to read, and the other ends of those channels.
    Shell,
}

#[derive(Clone, Copy)]
struct Program {
    path: &'static str,
    role: Role,
    /// The flags of its launch message.
    flags: u32,
    /// The programs a row holds back are started when this one has ended.
    awaited: bool,
}

const fn program(path: &'static str, role: Role) -> Program {
    Program { path, role, flags: 0, awaited: false }
}

const fn app(path: &'static str) -> Program {
    program(path, Role::App)
}

/// An app that runs its self-test.
const fn tested(path: &'static str) -> Program {
    Program { flags: LAUNCH_SELF_TEST, ..app(path) }
}

/// An app whose end the rest of its row waits for.
const fn awaited(path: &'static str) -> Program {
    Program { awaited: true, ..app(path) }
}

const INSPECTOR: Program = program("bin/inspector", Role::Inspector);
const PERMD: Program = program("bin/permd", Role::Permd);
const SHELL: Program = program("bin/shell", Role::Shell);

/// A row of the table: the `test=` word that selects it, the scenario its
/// launch messages name, the programs it starts, in this order, and those
/// it starts later: when every program it waits for has ended and one that
/// stays has said that its flood is in place (docs/11 section 9).
struct Row {
    name: &'static str,
    scenario: u32,
    programs: &'static [Program],
    later: &'static [Program],
}

/// Runs without a `test=` word that names a row: `permd` has no policy, and
/// a person decides at the shell.
const DEFAULT: Row = Row {
    name: "default",
    scenario: SCENARIO_NONE,
    programs: &[PERMD, SHELL, app("bin/ticker"), app("bin/notes")],
    later: &[],
};

/// `init` starts nothing, says so and ends (docs/11 section 10).
const EXIT: &str = "m3-initexit";

/// The grant runs: a test policy decides, and `notes` checks itself.
const GRANT_RUN: &[Program] = &[PERMD, SHELL, app("bin/ticker"), tested("bin/notes")];

const ROWS: &[Row] = &[
    Row { name: "m3", scenario: SCENARIO_M3, programs: GRANT_RUN, later: &[] },
    Row { name: "m3-dup", scenario: SCENARIO_M3_DUP, programs: GRANT_RUN, later: &[] },
    Row { name: "m3-brokerkill", scenario: SCENARIO_M3_BROKERKILL, programs: GRANT_RUN, later: &[] },
    Row { name: "m3-brokerloop", scenario: SCENARIO_M3_BROKERLOOP, programs: GRANT_RUN, later: &[] },
    // Three probes run into their limits. `notes` checks itself when two
    // have ended and the third holds all it could take.
    Row {
        name: "m3-prober",
        scenario: SCENARIO_M3_PROBER,
        programs: &[
            PERMD,
            SHELL,
            app("bin/ticker"),
            awaited("bin/prober-copyout"),
            app("bin/prober-chan-flood"),
            awaited("bin/prober-ask-flood"),
        ],
        later: &[tested("bin/notes")],
    },
    Row { name: EXIT, scenario: SCENARIO_NONE, programs: &[], later: &[] },
    // More programs than a boot has room for: with `init` these are 65.
    Row { name: "m3-table", scenario: SCENARIO_NONE, programs: &[app("bin/hello"); 64], later: &[] },
    // The scenarios of Milestone 2 (docs/10 section 9), which `init` starts
    // now (D-K-20).
    Row {
        name: "m2",
        scenario: SCENARIO_NONE,
        programs: &[app("bin/ticker"), app("bin/faulter"), INSPECTOR],
        later: &[],
    },
    Row { name: "m2-hello", scenario: SCENARIO_NONE, programs: &[app("bin/hello")], later: &[] },
    Row {
        name: "m2-preempt",
        scenario: SCENARIO_NONE,
        programs: &[app("bin/ticker"), app("bin/spinner"), INSPECTOR],
        later: &[],
    },
    Row {
        name: "m2-prober",
        scenario: SCENARIO_NONE,
        programs: &[
            app("bin/ticker"),
            app("bin/prober-kread"),
            app("bin/prober-hlt"),
            app("bin/prober-in"),
            app("bin/prober-out"),
            app("bin/prober-cli"),
            app("bin/prober-sse"),
            app("bin/prober-x87"),
            app("bin/prober-twin-a"),
            app("bin/prober-twin-b"),
            app("bin/prober-memcap"),
            app("bin/prober-badptr"),
            app("bin/prober-handles"),
            app("bin/prober-forge"),
            app("bin/prober-edge"),
            app("bin/prober-wtext"),
            app("bin/prober-xstack"),
            app("bin/prober-xheap"),
            app("bin/memshare"),
            // An image the kernel must refuse to start.
            app("bin/bad-elf"),
        ],
        later: &[],
    },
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

/// A program `init` started and listens to.
#[derive(Clone, Copy)]
struct Child {
    pid: u64,
    /// `init`'s end of the program's bootstrap channel; 0 once it is closed.
    channel: u32,
    role: Role,
    /// The index of the program's entry in the image, which `permd` is told.
    registry_id: u32,
    /// Whether the programs held back wait for the end of this one.
    awaited: bool,
}

/// The place of a program that was not started yet.
const NO_CHILD: Child = Child { pid: 0, channel: 0, role: Role::App, registry_id: 0, awaited: false };

/// Where a start went wrong, and how.
type Failed = (&'static str, Status);

struct Init {
    /// What the kernel's message brought (docs/11 section 7). The console
    /// is 0 once the shell has it.
    root: Dir,
    diag: u32,
    console: u32,
    scenario: u32,
    /// The shell's ends of the prompt channel and the grant-admin channel,
    /// from when `permd` got its own until the shell starts.
    for_shell: Option<(u32, u32)>,
    /// Where `permd` is among the children, once it was started.
    permd: Option<usize>,
    /// The handle to the process of the `permd` that runs; 0 when none does.
    permd_process: u32,
    /// How often `permd` was started again.
    restarts: u32,
    /// The programs of the row that are not started yet.
    later: &'static [Program],
    /// Whether a program has said that its flood is in place.
    flooded: bool,
    children: [Child; CHILDREN_MAX],
    count: usize,
}

impl Init {
    /// `init`'s end of `permd`'s bootstrap channel, while `permd` runs.
    fn permd_channel(&self) -> Option<u32> {
        self.permd.map(|index| self.children[index].channel).filter(|&channel| channel != 0)
    }

    /// A second handle to the diagnostics, to hand on with `rights`.
    fn diag_with(&self, rights: u32) -> Result<u32, Failed> {
        handle_duplicate(self.diag, rights | TRANSFER).map_err(|status| ("duplicate", status))
    }

    /// Makes what goes with the launch message of a program in `role`, in
    /// the order of docs/11 section 8.11. Gives how many handles that is.
    fn gifts(&mut self, role: Role, pid: u64, registry_id: u32, items: &mut [HandleItem; 4]) -> Result<usize, Failed> {
        let channel = || channel_create().map_err(|status| ("channel", status));
        match role {
            Role::Inspector => {
                items[0] = HandleItem { handle: self.diag_with(INSPECT)?, rights: INSPECT };
                Ok(1)
            }
            Role::Permd => {
                let for_permd = LOOKUP | READ | GRANT;
                let root = self.root.duplicate(for_permd | TRANSFER).map_err(|status| ("duplicate", status))?;
                let diag = self.diag_with(WRITE)?;
                let (ask, decide) = channel()?;
                let (admin, shell_admin) = channel()?;
                self.for_shell = Some((decide, shell_admin));
                *items = [
                    HandleItem { handle: root.release(), rights: for_permd },
                    HandleItem { handle: diag, rights: WRITE },
                    HandleItem { handle: ask, rights: BOTH_WAYS },
                    HandleItem { handle: admin, rights: BOTH_WAYS },
                ];
                Ok(4)
            }
            Role::Shell => {
                // The shell decides for `permd`: it comes after it in a row.
                let (decide, admin) = self.for_shell.take().ok_or(("order", Status::InvalidArgs))?;
                *items = [
                    HandleItem { handle: self.console, rights: READ },
                    HandleItem { handle: self.diag_with(INSPECT)?, rights: INSPECT },
                    HandleItem { handle: decide, rights: BOTH_WAYS },
                    HandleItem { handle: admin, rights: BOTH_WAYS },
                ];
                Ok(4)
            }
            Role::App => match self.connect(pid, registry_id)? {
                Some(request) => {
                    items[0] = HandleItem { handle: request, rights: BOTH_WAYS };
                    Ok(1)
                }
                None => Ok(0),
            },
        }
    }

    /// A request channel for the app `pid`: `permd` is sent the serving end,
    /// and the other end is for the app. `None` while no `permd` runs.
    fn connect(&self, pid: u64, registry_id: u32) -> Result<Option<u32>, Failed> {
        let Some(permd) = self.permd_channel() else {
            return Ok(None);
        };
        // `permd` has the serving end before the app can ask, so the end
        // holds no message when it is sent (D-K-23).
        let (request, serving) = channel_create().map_err(|status| ("channel", status))?;
        let serving = HandleItem { handle: serving, rights: BOTH_WAYS };
        if send(permd, &Msg::NewClient { pid, registry_id }, &[serving]) != Status::Ok {
            // Nobody serves: the app finds its request end closed.
            handle_close(serving.handle);
        }
        Ok(Some(request))
    }

    /// Starts the program and sends it its launch message. The `Process`
    /// handle and this side of the bootstrap channel stay with `init` for as
    /// long as it runs.
    fn start(&mut self, program: &Program) -> Result<(), Failed> {
        let file = self.root.file(program.path.as_bytes(), READ | EXECUTE).map_err(|status| ("open", status))?;
        let registry_id = file_stat(file.value()).map_err(|status| ("stat", status))?.entry;
        let (mine, theirs) = channel_create().map_err(|status| ("channel", status))?;
        let (process, pid) = match process_spawn(file.value(), theirs) {
            Ok((process, pid)) => (process, u64::from(pid)),
            Err(status) => {
                handle_close(mine);
                handle_close(theirs);
                return Err(("spawn", status));
            }
        };
        let child = Child { pid, channel: mine, role: program.role, registry_id, awaited: program.awaited };
        match (program.role, self.permd) {
            // A `permd` that is started again takes the place of the last.
            (Role::Permd, Some(index)) => self.children[index] = child,
            _ if self.count < CHILDREN_MAX => {
                if program.role == Role::Permd {
                    self.permd = Some(self.count);
                }
                self.children[self.count] = child;
                self.count += 1;
            }
            _ => {}
        }
        if program.role == Role::Permd {
            self.permd_process = process;
        }

        let mut items = [HandleItem::default(); 4];
        let count = self.gifts(program.role, pid, registry_id, &mut items)?;
        let launch = Msg::Launch { scenario: self.scenario, flags: program.flags, registry_id };
        match send(mine, &launch, &items[..count]) {
            Status::Ok => {
                if program.role == Role::Shell {
                    self.console = 0;
                }
                Ok(())
            }
            status => {
                // Nothing was sent. What the program was to get is closed,
                // but for the console, of which there is one.
                for item in items[..count].iter().filter(|item| item.handle != self.console) {
                    handle_close(item.handle);
                }
                // A program that has ended already: the kernel's log says how.
                if status == Status::PeerClosed { Ok(()) } else { Err(("launch", status)) }
            }
        }
    }

    /// Starts the program and says so when that fails in a way the kernel's
    /// log does not explain.
    fn launch(&mut self, program: &Program) {
        match self.start(program) {
            // An image the kernel refuses: its `SPAWN_REFUSED` line says why.
            Ok(()) | Err(("spawn", Status::InvalidArgs)) => {}
            Err((step, status)) => {
                out!("SK:INIT:FAILED path={} step={} status={}", program.path, step, status.name())
            }
        }
    }

    /// Starts the programs the row holds back, once every program they wait
    /// for has ended and the flood is in place.
    fn go_on(&mut self) {
        let waiting = self.children[..self.count].iter().any(|child| child.awaited && child.channel != 0);
        if self.later.is_empty() || !self.flooded || waiting {
            return;
        }
        for program in core::mem::take(&mut self.later) {
            self.launch(program);
        }
    }

    /// Stops listening to a program.
    fn forget(&mut self, index: usize) {
        if self.children[index].channel != 0 {
            handle_close(self.children[index].channel);
            self.children[index].channel = 0;
        }
    }

    /// `permd` has ended. A new one takes its place, with a new root and new
    /// channels to the shell, which is told first; then every app that runs
    /// gets a new request channel, `permd`'s end before its own. At the
    /// sixth end `init` gives up, and the kernel stops with it (D-S-9).
    fn restart(&mut self) {
        handle_close(self.permd_process);
        self.permd_process = 0;
        if let Some(index) = self.permd {
            self.forget(index);
        }
        if self.restarts == RESTARTS_MAX {
            out!("SK:INIT:PERMD_LOST restarts={}", self.restarts);
            exit(1);
        }
        self.restarts += 1;
        self.launch(&PERMD);

        let shell = self.children[..self.count].iter().find(|child| child.role == Role::Shell && child.channel != 0);
        if let Some((decide, admin)) = self.for_shell.take() {
            let ends = [decide, admin].map(|handle| HandleItem { handle, rights: BOTH_WAYS });
            if shell.is_none_or(|shell| send(shell.channel, &Msg::NewChannels, &ends) != Status::Ok) {
                ends.iter().for_each(|end| _ = handle_close(end.handle));
            }
        }
        for index in 0..self.count {
            let app = self.children[index];
            if app.role != Role::App || app.channel == 0 {
                continue;
            }
            if let Ok(Some(request)) = self.connect(app.pid, app.registry_id) {
                let end = HandleItem { handle: request, rights: BOTH_WAYS };
                if send(app.channel, &Msg::NewChannels, &[end]) != Status::Ok {
                    handle_close(request);
                }
            }
        }
    }

    /// A test event from a program. It counts only under a test.
    fn event(&mut self, from: Child, code: u32) {
        if self.scenario == SCENARIO_NONE {
            return;
        }
        match code {
            EVENT_REVOKE_WELCOME => {
                if let Some(permd) = self.permd_channel() {
                    // The PID is the one `init` started on this channel; the
                    // message could not name another.
                    let _ = send(permd, &Msg::TestCue { pid: from.pid, code }, &[]);
                }
            }
            EVENT_FLOOD_IN_PLACE => self.flooded = true,
            // The test run has the broker ended, in `init`'s name.
            EVENT_KILL_BROKER if self.permd_process != 0 => {
                let _ = process_kill(self.permd_process, actor::INIT);
            }
            _ => {}
        }
    }

    /// Something happened on a program's bootstrap channel.
    fn hear(&mut self, index: usize, observed: u32) {
        let child = self.children[index];
        if observed & READABLE == 0 {
            // The program has ended, and nothing more comes from it.
            return self.forget(index);
        }
        let mut bytes = [0u8; MAX_MESSAGE];
        match recv(child.channel, &mut bytes, &mut []) {
            Ok((Some(Msg::TestEvent { code }), _)) => self.event(child, code),
            // No message that `init` takes: it is dropped.
            Ok(_) => {}
            // A message that is too long or brings handles. Closing the end
            // closes what its queue holds.
            Err(_) => self.forget(index),
        }
    }

    /// Listens to the programs, and watches `permd`, for as long as the
    /// system runs.
    fn serve(&mut self) -> ! {
        loop {
            let mut items = [WaitItem::default(); CHILDREN_MAX + 1];
            let mut who = [0usize; CHILDREN_MAX + 1];
            let mut count = 0;
            if self.permd_process != 0 {
                items[0] = WaitItem { handle: self.permd_process, signals: EXITED, observed: 0 };
                count = 1;
            }
            let watched = count;
            for (index, child) in self.children[..self.count].iter().enumerate() {
                if child.channel != 0 {
                    items[count] = WaitItem { handle: child.channel, signals: READABLE | PEER_CLOSED, observed: 0 };
                    who[count] = index;
                    count += 1;
                }
            }
            if count == 0 {
                rest();
            }
            if let Err(status) = wait_many(&mut items[..count], DEADLINE_NEVER) {
                out!("SK:INIT:FAILED step=wait status={}", status.name());
                rest();
            }
            if watched == 1 && items[0].observed & EXITED != 0 {
                // What was seen on the channels in the same moment is taken
                // up at the next turn: the places have changed.
                self.restart();
                continue;
            }
            for (item, &index) in items[watched..count].iter().zip(&who[watched..count]) {
                if item.observed != 0 {
                    self.hear(index, item.observed);
                }
            }
            self.go_on();
        }
    }
}

/// Nothing is left to do. The far end of the bootstrap channel is the
/// kernel's and never closes, so this waits for good.
fn rest() -> ! {
    loop {
        let _ = wait(BOOTSTRAP, PEER_CLOSED, DEADLINE_NEVER);
    }
}

fn main() -> i32 {
    // The kernel's message: the boot command line, the three handles of
    // Milestone 3, the keyboard as the fourth and, when there is a screen
    // to hand out, the framebuffer as the fifth (docs/12 section 8.2). The
    // last two stay open here.
    let mut cmdline = [0u8; CMDLINE_MAX];
    let mut handles = [0u32; 5];
    let len = match channel_read(BOOTSTRAP, &mut cmdline, &mut handles) {
        Ok((len, 4 | 5)) => len,
        other => {
            out!("SK:INIT:FAILED step=message result={:?}", other);
            return 1;
        }
    };

    let row = row_of(&cmdline[..len]);
    out!("SK:INIT:SCENARIO name={} programs={}", row.name, row.programs.len());
    if row.name == EXIT {
        out!("SK:INIT:EXITING");
        return 0;
    }

    let mut init = Init {
        root: Dir::of(handles[0]),
        diag: handles[1],
        console: handles[2],
        scenario: row.scenario,
        for_shell: None,
        permd: None,
        permd_process: 0,
        restarts: 0,
        later: row.later,
        flooded: false,
        children: [NO_CHILD; CHILDREN_MAX],
        count: 0,
    };
    for program in row.programs {
        init.launch(program);
    }
    out!("SK:INIT:RUNNING");

    if init.permd.is_none() {
        // Nothing started later needs what the kernel handed over.
        let Init { root, diag, console, .. } = init;
        drop(root);
        handle_close(diag);
        handle_close(console);
        rest();
    }
    // With `permd` in the row, `init` keeps the root and the diagnostics: a
    // `permd` that is started again needs them.
    init.serve()
}
