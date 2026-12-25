//! `init` (docs/11 section 9): the first program, and the only one the
//! kernel starts. It reads the kernel's one message, starts the programs of
//! the row that the boot command line selects, sends each its launch
//! message, and then passes on what the programs tell it. The system cannot
//! be without it: its end stops the kernel.

#![no_std]
#![no_main]

use libstill::abi::launcher::{self, REGISTRY};
use libstill::abi::msg::{
    EVENT_FLOOD_IN_PLACE, EVENT_KILL_BROKER, EVENT_KILL_MODELD, EVENT_REVOKE_WELCOME, LAUNCH_CONTRAST, LAUNCH_DEBUG,
    LAUNCH_DESKTOP, LAUNCH_MODEL, LAUNCH_PROBE, LAUNCH_SELF_TEST, LAUNCH_WINDOW, MAX_MESSAGE, Msg, SCENARIO_M3,
    SCENARIO_M3_BROKERKILL, SCENARIO_M3_BROKERLOOP, SCENARIO_M3_DUP, SCENARIO_M3_PROBER, SCENARIO_M4,
    SCENARIO_M4_ASSIST, SCENARIO_M4_ASSIST_HOSTILE, SCENARIO_M4_ASSIST_NOLINK, SCENARIO_M4_CHGRANT,
    SCENARIO_M4_CONTRAST, SCENARIO_M4_DEBUG, SCENARIO_M4_DESKTOPKILL, SCENARIO_M4_IMPOSTER, SCENARIO_M4_LINK,
    SCENARIO_M4_MODE, SCENARIO_M4_TWOGRANTS, SCENARIO_M4_WBPROBE, SCENARIO_NONE,
};
use libstill::abi::rights::{EXECUTE, GRANT, INSPECT, INSPECT_REGISTERS, LOOKUP, MAP, READ, TRANSFER, WRITE};
use libstill::abi::signals::{EXITED, PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, FIRST_HANDLE, HandleItem, MODELD_RESTARTS_MAX, Status, WAIT_MANY_MAX, WaitItem, actor,
};
use libstill::{
    Dir, Handle, channel_create, channel_read, exit, file_stat, handle_close, handle_duplicate, out, process_kill,
    process_spawn, recv, send, wait, wait_many,
};
use sk_init::{After, CHILDREN_MAX, CONTRAST, Child, Children, Modeld, Role, Watch, has_option};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: the channel that
/// holds the kernel's message.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The longest boot command line the loader hands over.
const CMDLINE_MAX: usize = 1024;
/// What one wait of `init` holds: `permd`'s process, `modeld`'s process,
/// the process-control channel, and one thing of each child.
const WAITS: usize = CHILDREN_MAX + 3;
const _: () = assert!(WAITS as u64 <= WAIT_MANY_MAX);
/// The rights a channel end is handed on with.
const BOTH_WAYS: u32 = READ | WRITE;
/// How often `init` starts `permd` again in one boot. At the next end of
/// `permd` it gives up (D-S-9).
const RESTARTS_MAX: u32 = 5;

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

/// The program of a row of the launcher registry: an app, Outside when
/// its row says so.
const fn of_row(row: u32) -> Program {
    let row = &REGISTRY[row as usize];
    program(row.image, Role::app(row.outside))
}

const INSPECTOR: Program = program("bin/inspector", Role::Inspector);
/// Started when the first Outside program is, and not in a row (D-A-10).
const MODELD: Program = program("bin/modeld", Role::Modeld);
const PERMD: Program = program("bin/permd", Role::Permd);
const SHELL: Program = program("bin/shell", Role::Shell);
const DESKTOP: Program = program("bin/desktop", Role::Desktop);
/// `permd` beside the desktop: who answered is the desktop's prompt (D-S-11).
const PERMD_DESKTOP: Program = Program { flags: LAUNCH_DESKTOP, ..PERMD };
const WORKBENCH: Program = program(REGISTRY[launcher::WORKBENCH as usize].image, Role::Workbench);
/// The Workbench with its probe switch (docs/12 section 9.5).
const WORKBENCH_PROBE: Program = Program { flags: LAUNCH_PROBE, ..WORKBENCH };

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

/// The desktop (docs/12 section 9.1): `permd` has no policy, and a person
/// decides at the prompt. The Workbench comes last: its window is what the
/// desktop's first frame waits for.
const DESKTOP_RUN: &[Program] = &[PERMD_DESKTOP, DESKTOP, WORKBENCH];

/// Runs without a `test=` word that names a row.
const DEFAULT: Row = Row { name: "default", scenario: SCENARIO_NONE, programs: DESKTOP_RUN, later: &[] };

/// What a boot without `test=` started in Milestone 3 (D-W-11): a person
/// decides at the shell. It is also what runs when there is no screen to
/// hand out, whatever row was asked for.
const SHELL_RUN: Row = Row {
    name: "m3-shell",
    scenario: SCENARIO_NONE,
    programs: &[PERMD, SHELL, app("bin/ticker"), app("bin/notes")],
    later: &[],
};

/// `init` starts nothing, says so and ends (docs/11 section 10).
const EXIT: &str = "m3-initexit";

/// The grant runs: a test policy decides, and `notes` checks itself.
const GRANT_RUN: &[Program] = &[PERMD, SHELL, app("bin/ticker"), tested("bin/notes")];

const ROWS: &[Row] = &[
    Row { name: "m4", scenario: SCENARIO_M4, programs: DESKTOP_RUN, later: &[] },
    // The walk again, with an option of its own each (docs/12 section 9.1).
    Row { name: "m4-contrast", scenario: SCENARIO_M4_CONTRAST, programs: DESKTOP_RUN, later: &[] },
    Row { name: "m4-debug", scenario: SCENARIO_M4_DEBUG, programs: DESKTOP_RUN, later: &[] },
    Row { name: "m4-twogrants", scenario: SCENARIO_M4_TWOGRANTS, programs: DESKTOP_RUN, later: &[] },
    Row { name: "m4-imposter", scenario: SCENARIO_M4_IMPOSTER, programs: DESKTOP_RUN, later: &[] },
    // The Workbench probes what it holds, and `init` starts Faulter once the
    // desktop's first frame is on the screen: a crash for the probe to see.
    Row {
        name: "m4-wbprobe",
        scenario: SCENARIO_M4_WBPROBE,
        programs: &[PERMD_DESKTOP, DESKTOP, WORKBENCH_PROBE],
        later: &[],
    },
    // `init` ends the desktop once its first frame is on the screen.
    Row { name: "m4-desktopkill", scenario: SCENARIO_M4_DESKTOPKILL, programs: DESKTOP_RUN, later: &[] },
    // The desktop in the mode that `mode=` asks the loader for (docs/12 section 10).
    Row { name: "m4-mode", scenario: SCENARIO_M4_MODE, programs: DESKTOP_RUN, later: &[] },
    // The probe alone: it puts grants over channel ends (docs/13 section 9.9).
    // The same program under an entry without the flag for that is refused.
    Row {
        name: "m4-chgrant",
        scenario: SCENARIO_M4_CHGRANT,
        programs: &[program("bin/sysprobe", Role::Probe), program("bin/sysprobe-plain", Role::Probe)],
        later: &[],
    },
    // The probe alone, in the role of `modeld`: it sends back what the link
    // brings (docs/13 section 9.9).
    Row { name: "m4-link", scenario: SCENARIO_M4_LINK, programs: &[program("bin/sysprobe", Role::Modeld)], later: &[] },
    // The assistant (docs/13 section 10): what `m4` starts. Under the second
    // `init` starts the probe once the desktop's first frame is on the screen.
    Row { name: "m4-assist", scenario: SCENARIO_M4_ASSIST, programs: DESKTOP_RUN, later: &[] },
    Row { name: "m4-assist-hostile", scenario: SCENARIO_M4_ASSIST_HOSTILE, programs: DESKTOP_RUN, later: &[] },
    Row { name: "m4-assist-nolink", scenario: SCENARIO_M4_ASSIST_NOLINK, programs: DESKTOP_RUN, later: &[] },
    SHELL_RUN,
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

/// What an item of `init`'s wait is about.
#[derive(Clone, Copy)]
enum Heard {
    /// `permd`'s process.
    Permd,
    /// `modeld`'s process.
    Modeld,
    /// The process-control channel.
    Control,
    /// The channel of the child in this place.
    Channel(usize),
    /// The process of the child in this place, whose channel is closed.
    Process(usize),
}

/// Where a start went wrong, and how.
type Failed = (&'static str, Status);

struct Init {
    /// What the kernel's message brought (docs/11 section 7, docs/12 section
    /// 8.2, docs/13 section 7). The console is 0 once the shell has it; the
    /// keyboard and the framebuffer are 0 once the desktop has them, and
    /// the framebuffer also when there is none. The link stays here:
    /// `modeld` gets a second handle, and `init` neither reads nor writes
    /// it (docs/13 D-A-11).
    root: Dir,
    diag: u32,
    console: u32,
    input: u32,
    link: u32,
    screen: u32,
    scenario: u32,
    /// Whether the row is the desktop's: `permd` is then started, and
    /// started again, with `LAUNCH_DESKTOP`.
    desktop: bool,
    /// What the launch messages of `desktop` and of the Workbench say of
    /// the boot: `LAUNCH_CONTRAST`, `LAUNCH_DEBUG`, both or neither.
    options: u32,
    /// The other ends of the prompt channel and the grant-admin channel,
    /// from when `permd` got its own until the shell or the desktop starts.
    for_shell: Option<(u32, u32)>,
    /// Beside the desktop: the other end of the grant-admin channel, which
    /// waits here for the Workbench; 0 when there is none.
    for_workbench: u32,
    /// `init`'s end of the process-control channel, once the Workbench has
    /// the other; 0 before, and when the Workbench has ended.
    control: u32,
    /// The registry id of each row of the launcher registry whose image is
    /// in the boot filesystem, once the desktop was told (docs/12 section
    /// 8.5).
    names: [Option<u32>; REGISTRY.len()],
    /// The place of `permd` among the children, once it was started.
    permd: Option<usize>,
    /// The handle to the process of the `permd` that runs; 0 when none does.
    permd_process: u32,
    /// How often `permd` was started again.
    restarts: u32,
    /// Whether `modeld` runs, and how often it was started again (D-A-10).
    modeld: Modeld,
    /// The place of `modeld` among the children, while it has one.
    modeld_place: Option<usize>,
    /// The handle to the process of the `modeld` that runs; 0 when none does.
    modeld_process: u32,
    /// The programs of the row that are not started yet.
    later: &'static [Program],
    /// Whether a program has said that its flood is in place.
    flooded: bool,
    /// The programs `init` listens to, each in a place it keeps until it has
    /// ended.
    children: Children,
}

impl Init {
    /// `init`'s end of `permd`'s bootstrap channel, while `permd` runs.
    fn permd_channel(&self) -> Option<u32> {
        let permd = self.permd.and_then(|place| self.children.get(place));
        permd.map(|child| child.channel).filter(|&channel| channel != 0)
    }

    /// `init`'s end of `modeld`'s bootstrap channel, while `modeld` runs.
    fn modeld_channel(&self) -> Option<u32> {
        let modeld = self.modeld_place.and_then(|place| self.children.get(place));
        modeld.map(|child| child.channel).filter(|&channel| channel != 0)
    }

    /// `init`'s end of the desktop's bootstrap channel, while the desktop
    /// runs.
    fn desktop_channel(&self) -> Option<u32> {
        let desktop = |child: &Child| child.role == Role::Desktop && child.channel != 0;
        self.children.iter().map(|(_, child)| child).find(desktop).map(|child| child.channel)
    }

    /// A second handle to the diagnostics, to hand on with `rights`.
    fn diag_with(&self, rights: u32) -> Result<u32, Failed> {
        handle_duplicate(self.diag, rights | TRANSFER).map_err(|status| ("duplicate", status))
    }

    /// Makes what goes with the launch message of a program in `role`, in
    /// the order of docs/11 section 8.11 and docs/12 section 8.5. `desktop`
    /// is the channel to the desktop, while it runs. Gives how many handles
    /// that is, and the flags of the launch message that say which an app
    /// was given.
    fn gifts(
        &mut self,
        role: Role,
        pid: u64,
        registry_id: u32,
        desktop: Option<u32>,
        items: &mut [HandleItem; 4],
    ) -> Result<(usize, u32), Failed> {
        let channel = || channel_create().map_err(|status| ("channel", status));
        match role {
            Role::Inspector => {
                items[0] = HandleItem { handle: self.diag_with(INSPECT)?, rights: INSPECT };
                Ok((1, 0))
            }
            Role::Probe => Ok((0, 0)),
            Role::Modeld => {
                // A second handle, which `modeld` can neither copy nor send on.
                let both = READ | WRITE;
                let link = handle_duplicate(self.link, both | TRANSFER).map_err(|status| ("duplicate", status))?;
                items[0] = HandleItem { handle: link, rights: both };
                Ok((1, 0))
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
                Ok((4, 0))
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
                Ok((4, 0))
            }
            Role::Desktop => {
                // The desktop decides for `permd`: it comes after it in a row.
                let (decide, admin) = self.for_shell.take().ok_or(("order", Status::InvalidArgs))?;
                self.keep_for_workbench(admin);
                *items = [
                    HandleItem { handle: self.screen, rights: MAP | READ | WRITE },
                    HandleItem { handle: self.input, rights: READ },
                    HandleItem { handle: self.diag_with(INSPECT)?, rights: INSPECT },
                    HandleItem { handle: decide, rights: BOTH_WAYS },
                ];
                Ok((4, 0))
            }
            Role::Workbench => {
                // The Workbench comes after the desktop in a row. Whatever
                // can fail comes before the desktop is told of the window.
                let desktop = desktop.filter(|_| self.for_workbench != 0).ok_or(("order", Status::InvalidArgs))?;
                // Only in debug mode can the Workbench read the registers
                // of a crash (docs/04 section 6).
                let inspect = if self.options & LAUNCH_DEBUG != 0 { INSPECT | INSPECT_REGISTERS } else { INSPECT };
                let diag = Handle::of(self.diag_with(inspect)?);
                let (control, theirs) = channel()?;
                let (control, theirs) = (Handle::of(control), Handle::of(theirs));
                let window = self.window(desktop, pid, registry_id)?;
                if self.control != 0 {
                    handle_close(self.control);
                }
                self.control = control.release();
                *items = [
                    HandleItem { handle: window, rights: BOTH_WAYS },
                    HandleItem { handle: diag.release(), rights: inspect },
                    HandleItem { handle: core::mem::take(&mut self.for_workbench), rights: BOTH_WAYS },
                    HandleItem { handle: theirs.release(), rights: BOTH_WAYS },
                ];
                Ok((4, 0))
            }
            Role::App | Role::Outside => {
                let (mut count, mut flags) = (0, 0);
                if let Some(request) = self.connect(pid, registry_id)? {
                    items[count] = HandleItem { handle: request, rights: BOTH_WAYS };
                    count += 1;
                }
                // A program declared Outside, and no other, has a model
                // channel while `modeld` runs (docs/13 section 9.1).
                if let Some(model) = role.model().then(|| self.model(pid, registry_id)).flatten() {
                    items[count] = HandleItem { handle: model, rights: BOTH_WAYS };
                    count += 1;
                    flags |= LAUNCH_MODEL;
                }
                // Beside the desktop an app has a window channel: the last
                // handle of its launch message.
                if let Some(desktop) = desktop {
                    match self.window(desktop, pid, registry_id) {
                        Ok(window) => items[count] = HandleItem { handle: window, rights: BOTH_WAYS },
                        Err(failed) => {
                            items[..count].iter().for_each(|item| _ = handle_close(item.handle));
                            return Err(failed);
                        }
                    }
                    count += 1;
                    flags |= LAUNCH_WINDOW;
                }
                Ok((count, flags))
            }
        }
    }

    /// A model channel for the Outside program `pid`: `modeld` is sent the
    /// serving end, with the PID that it names the program's turns by, and
    /// the other end is for the program. `None` while no `modeld` runs, and
    /// when it could not be told: the program then has no model.
    fn model(&self, pid: u64, registry_id: u32) -> Option<u32> {
        let modeld = self.modeld_channel()?;
        let (model, serving) = channel_create().ok()?;
        let end = HandleItem { handle: serving, rights: BOTH_WAYS };
        if send(modeld, &Msg::NewClient { pid, registry_id }, &[end]) != Status::Ok {
            handle_close(serving);
            handle_close(model);
            return None;
        }
        Some(model)
    }

    /// A window channel for the program `pid`: the desktop is sent the
    /// serving end, and the other end is for the program.
    fn window(&self, desktop: u32, pid: u64, registry_id: u32) -> Result<u32, Failed> {
        let (window, serving) = channel_create().map_err(|status| ("channel", status))?;
        let end = HandleItem { handle: serving, rights: BOTH_WAYS };
        match send(desktop, &Msg::NewClient { pid, registry_id }, &[end]) {
            Status::Ok => Ok(window),
            status => {
                handle_close(serving);
                handle_close(window);
                Err(("window", status))
            }
        }
    }

    /// Tells the desktop, on its channel, the registry id of every row of
    /// the launcher registry whose image is in the boot filesystem. This
    /// comes before any `NewClient` (docs/12 section 8.5).
    fn name_rows(&mut self, desktop: u32) {
        for (row, entry) in REGISTRY.iter().enumerate() {
            let stat = self.root.file(entry.image.as_bytes(), READ).and_then(|file| file_stat(file.value()));
            let Ok(stat) = stat else {
                continue;
            };
            self.names[row] = Some(stat.entry);
            let _ = send(desktop, &Msg::Entry { registry_id: stat.entry, row: row as u32 }, &[]);
        }
    }

    /// Tells the probe, on its channel, two entries of the image that it
    /// cannot look up itself (docs/13 section 9.9): Notes, which is an app,
    /// and a text that is no program.
    fn name_entries(&self, probe: u32) {
        let named = [(REGISTRY[launcher::NOTES as usize].image, launcher::NOTES), ("docs/welcome.txt", u32::MAX)];
        for (path, row) in named {
            let stat = self.root.file(path.as_bytes(), READ).and_then(|file| file_stat(file.value()));
            if let Ok(stat) = stat {
                let _ = send(probe, &Msg::Entry { registry_id: stat.entry, row }, &[]);
            }
        }
    }

    /// Keeps the end of a new grant-admin channel for the Workbench, in the
    /// place of the last.
    fn keep_for_workbench(&mut self, admin: u32) {
        if self.for_workbench != 0 {
            handle_close(self.for_workbench);
        }
        self.for_workbench = admin;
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
    /// handle and this side of the bootstrap channel stay with `init` until
    /// the program has ended.
    fn start(&mut self, program: &Program) -> Result<(), Failed> {
        // `modeld` is started with the first Outside program, before it, and
        // again before the next when it has ended (D-A-10). When it does not
        // start, the program has no model channel.
        if program.role.model() && self.modeld.wanted() {
            self.launch(&MODELD);
        }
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
        // The processes of `permd` and of `modeld` are watched apart.
        let kept = if matches!(program.role, Role::Permd | Role::Modeld) { 0 } else { process };
        let child =
            Child { pid, channel: mine, process: kept, role: program.role, registry_id, awaited: program.awaited };
        match (program.role, self.permd) {
            // A `permd` that is started again takes the place of the last.
            (Role::Permd, Some(place)) => _ = self.children.replace(place, child),
            (Role::Permd, None) => self.permd = self.children.add(child),
            (Role::Modeld, _) => self.modeld_place = self.children.add(child),
            // A row with more programs than places: the rest run unheard.
            _ => _ = self.children.add(child),
        }
        match program.role {
            Role::Permd => self.permd_process = process,
            Role::Modeld => {
                self.modeld_process = process;
                self.modeld.started();
            }
            _ => {}
        }

        let desktop = self.desktop_channel();
        let mut items = [HandleItem::default(); 4];
        let (count, given) = self.gifts(program.role, pid, registry_id, desktop, &mut items)?;
        let told = matches!(program.role, Role::Desktop | Role::Workbench);
        let flags = if told { program.flags | self.options } else { program.flags };
        // An app is told which of its channels it has: a window beside the
        // desktop, and the model's when it is Outside and `modeld` runs.
        let flags = flags | given;
        let launch = Msg::Launch { scenario: self.scenario, flags, registry_id };
        match send(mine, &launch, &items[..count]) {
            Status::Ok => {
                match program.role {
                    Role::Shell => self.console = 0,
                    Role::Desktop => {
                        (self.screen, self.input) = (0, 0);
                        self.name_rows(mine);
                    }
                    Role::Probe => self.name_entries(mine),
                    _ => {}
                }
                Ok(())
            }
            status => {
                // Nothing was sent. What the program was to get is closed,
                // but for the console, the keyboard and the framebuffer, of
                // which there is one each.
                let only = [self.console, self.input, self.screen];
                for item in items[..count].iter().filter(|item| !only.contains(&item.handle)) {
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
        let Err((step, status)) = self.start(program) else {
            return;
        };
        // An image the kernel refuses: its `SPAWN_REFUSED` line says why.
        if (step, status) != ("spawn", Status::InvalidArgs) {
            out!("SK:INIT:FAILED path={} step={} status={}", program.path, step, status.name());
        }
        // The desktop draws its first frame when it knows of the Workbench's
        // window, or that there is none (docs/12 section 8.5).
        if program.role == Role::Workbench
            && let Some(desktop) = self.desktop_channel()
        {
            let registry_id = self.names[launcher::WORKBENCH as usize].unwrap_or(u32::MAX);
            let _ = send(desktop, &Msg::StartFailed { registry_id, status: status as u32 }, &[]);
        }
    }

    /// The desktop asks for the program of a registry id (docs/12 section
    /// 8.5). `init` starts it when its row of the registry is listed and of
    /// class App and the table has a place for it, and for `modeld` when an
    /// Outside program has that started first; and tells the desktop when
    /// it did not start.
    fn asked(&mut self, desktop: Child, registry_id: u32) {
        let row = self.names.iter().position(|&name| name == Some(registry_id));
        let program = row.filter(|&row| launcher::startable(row as u32)).map(|row| of_row(row as u32));
        // An Outside program that `modeld` is started for needs two places.
        let with_modeld = program.is_some_and(|program| program.role.model()) && self.modeld.wanted();
        let places = if with_modeld { 2 } else { 1 };
        let status = match program {
            // It would run unheard, and nobody could have it ended.
            Some(_) if self.children.room() < places => Status::NoMemory,
            Some(program) => match self.start(&program) {
                Ok(()) => return,
                Err((_, status)) => status,
            },
            None => Status::AccessDenied,
        };
        let _ = send(desktop.channel, &Msg::StartFailed { registry_id, status: status as u32 }, &[]);
    }

    /// The desktop asks for the end of a process, for a delegation (docs/13
    /// section 8.3). Only an app that `init` started and still lists is
    /// ended, in the assistant's name; the answer says how it went.
    fn end_asked(&mut self, desktop: Child, pid: u64) {
        let status = match self.children.end_of(pid) {
            Some(process) => process_kill(process, actor::ASSISTANT),
            None => Status::AccessDenied,
        };
        let _ = send(desktop.channel, &Msg::EndResult { pid, status: status as u32 }, &[]);
    }

    /// Starts the programs the row holds back, once every program they wait
    /// for has ended and the flood is in place.
    fn go_on(&mut self) {
        let waiting = self.children.iter().any(|(_, child)| child.awaited && child.channel != 0);
        if self.later.is_empty() || !self.flooded || waiting {
            return;
        }
        for program in core::mem::take(&mut self.later) {
            self.launch(program);
        }
    }

    /// Stops listening to a program. Its end is waited for next.
    fn forget(&mut self, place: usize) {
        if let Some(channel) = self.children.hang_up(place) {
            handle_close(channel);
        }
    }

    /// The program in `place` has ended: its place is free for the next,
    /// and what `init` held of it is closed.
    fn ended(&mut self, place: usize) {
        if let Some(child) = self.children.remove(place) {
            for handle in [child.channel, child.process] {
                if handle != 0 {
                    handle_close(handle);
                }
            }
        }
    }

    /// Sends the Workbench that runs the end of the grant-admin channel
    /// that waits for it. Without a Workbench the end goes on waiting.
    fn rewire_workbench(&mut self) {
        let runs = |child: &Child| child.role == Role::Workbench && child.channel != 0;
        let Some(workbench) = self.children.iter().map(|(_, child)| child).find(runs) else {
            return;
        };
        if self.for_workbench == 0 {
            return;
        }
        let end = HandleItem { handle: self.for_workbench, rights: BOTH_WAYS };
        if send(workbench.channel, &Msg::NewChannels, &[end]) == Status::Ok {
            self.for_workbench = 0;
        }
    }

    /// `permd` has ended. A new one takes its place, with a new root and new
    /// channels to the shell, or to the desktop and the Workbench, which are
    /// told first; then every app that runs gets a new request channel,
    /// `permd`'s end before its own. At the sixth end `init` gives up, and
    /// the kernel stops with it (D-S-9).
    fn restart(&mut self) {
        handle_close(self.permd_process);
        self.permd_process = 0;
        if let Some(place) = self.permd {
            self.forget(place);
        }
        if self.restarts == RESTARTS_MAX {
            out!("SK:INIT:PERMD_LOST restarts={}", self.restarts);
            exit(1);
        }
        self.restarts += 1;
        self.launch(if self.desktop { &PERMD_DESKTOP } else { &PERMD });

        let decides = |child: &Child| matches!(child.role, Role::Shell | Role::Desktop) && child.channel != 0;
        let heir = self.children.iter().map(|(_, child)| child).find(decides);
        if let Some((decide, admin)) = self.for_shell.take() {
            let both = [decide, admin].map(|handle| HandleItem { handle, rights: BOTH_WAYS });
            // The shell gets both ends. The desktop gets the deciding end,
            // and the other is the Workbench's.
            let ends = if self.desktop { &both[..1] } else { &both[..] };
            if self.desktop {
                self.keep_for_workbench(admin);
                self.rewire_workbench();
            }
            if heir.is_none_or(|heir| send(heir.channel, &Msg::NewChannels, ends) != Status::Ok) {
                ends.iter().for_each(|end| _ = handle_close(end.handle));
            }
        }
        for (_, app) in self.children.iter() {
            if !app.role.is_app() || app.channel == 0 {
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

    /// `modeld` has ended (docs/13 section 9.1). While an Outside program
    /// runs a new one is started at once, and each of those programs is
    /// sent a new model channel, `modeld`'s end before its own; else the
    /// next start of an Outside program starts one. After the last start
    /// that a boot has, `init` says so and goes on, and the programs find
    /// their model channels closed.
    fn model_ended(&mut self) {
        handle_close(self.modeld_process);
        self.modeld_process = 0;
        if let Some(place) = self.modeld_place.take() {
            self.ended(place);
        }
        match self.modeld.ended() {
            After::Lost(restarts) => out!("SK:INIT:MODELD_LOST restarts={}", restarts),
            // No `modeld` waits without a client.
            After::Again if self.children.outside().next().is_none() => {}
            After::Again => {
                self.launch(&MODELD);
                for app in self.children.outside() {
                    let Some(model) = self.model(app.pid, app.registry_id) else {
                        continue;
                    };
                    let end = HandleItem { handle: model, rights: BOTH_WAYS };
                    if send(app.channel, &Msg::NewChannels, &[end]) != Status::Ok {
                        handle_close(model);
                    }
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
            // And `modeld`, which is started again (docs/13 section 9.6).
            EVENT_KILL_MODELD if self.modeld_process != 0 => {
                let _ = process_kill(self.modeld_process, actor::INIT);
            }
            _ => {}
        }
    }

    /// The desktop's first frame is on the screen.
    fn ready(&mut self, desktop: Child) {
        // The test run has the desktop ended, in `init`'s name: the kernel
        // must stop, and take the screen back (docs/12 section 9.1).
        if self.scenario == SCENARIO_M4_DESKTOPKILL && desktop.process != 0 {
            let _ = process_kill(desktop.process, actor::INIT);
        }
        // The test run has an app that nobody asked for: it gets a window
        // and a tile, and the launcher stays in front (docs/12 section 9.1).
        if self.scenario == SCENARIO_M4_IMPOSTER {
            self.launch(&app(REGISTRY[launcher::IMPOSTER as usize].image));
        }
        // The test run has a crash that the Workbench's probe asks about.
        if self.scenario == SCENARIO_M4_WBPROBE {
            self.launch(&app(REGISTRY[launcher::FAULTER as usize].image));
        }
        // The test run has an Outside program that tries what a delegate
        // must not reach (docs/13 section 9.6), and `modeld` before it.
        if self.scenario == SCENARIO_M4_ASSIST_HOSTILE {
            self.launch(&of_row(launcher::ASSIST_PROBE));
        }
    }

    /// Something happened on a program's bootstrap channel.
    fn hear(&mut self, place: usize, observed: u32) {
        let Some(child) = self.children.get(place) else {
            return;
        };
        if observed & READABLE == 0 {
            // The program closed its end, and nothing more comes from it.
            return self.forget(place);
        }
        let mut bytes = [0u8; MAX_MESSAGE];
        match recv(child.channel, &mut bytes, &mut []) {
            Ok((Some(Msg::TestEvent { code }), _)) => self.event(child, code),
            Ok((Some(Msg::Ready), _)) if child.role == Role::Desktop => self.ready(child),
            Ok((Some(Msg::Start { registry_id }), _)) if child.role == Role::Desktop => self.asked(child, registry_id),
            Ok((Some(Msg::EndProcess { pid }), _)) if child.role == Role::Desktop => self.end_asked(child, pid),
            // No message that `init` takes: it is dropped.
            Ok(_) => {}
            // A message that is too long or brings handles. Closing the end
            // closes what its queue holds.
            Err(_) => self.forget(place),
        }
    }

    /// Something happened on the process-control channel: the Workbench
    /// asks for the end of a process (docs/12 section 8.5). Only an app
    /// that `init` started and still lists is ended, in the Workbench's
    /// name; the answer says how it went.
    fn controlled(&mut self, observed: u32) {
        let mut bytes = [0u8; MAX_MESSAGE];
        let asked = (observed & READABLE != 0).then(|| recv(self.control, &mut bytes, &mut []));
        match asked {
            Some(Ok((Some(Msg::EndProcess { pid }), _))) => {
                let status = match self.children.end_of(pid) {
                    Some(process) => process_kill(process, actor::WORKBENCH),
                    None => Status::AccessDenied,
                };
                let _ = send(self.control, &Msg::EndResult { pid, status: status as u32 }, &[]);
            }
            // No message that `init` takes: it is dropped.
            Some(Ok(_)) => {}
            // The Workbench has ended, or sent what no message is.
            Some(Err(_)) | None => {
                handle_close(self.control);
                self.control = 0;
            }
        }
    }

    /// Listens to the programs and to the Workbench's requests, and watches
    /// `permd`, for as long as the system runs. Of each child it waits for
    /// one thing: a message on its channel, and once that is closed its end.
    fn serve(&mut self) -> ! {
        loop {
            let mut items = [WaitItem::default(); WAITS];
            let mut who = [Heard::Permd; WAITS];
            let mut count = 0;
            let mut watch = |handle: u32, signals: u32, heard: Heard| {
                items[count] = WaitItem { handle, signals, observed: 0 };
                who[count] = heard;
                count += 1;
            };
            if self.permd_process != 0 {
                watch(self.permd_process, EXITED, Heard::Permd);
            }
            if self.modeld_process != 0 {
                watch(self.modeld_process, EXITED, Heard::Modeld);
            }
            if self.control != 0 {
                watch(self.control, READABLE | PEER_CLOSED, Heard::Control);
            }
            for (place, _) in self.children.iter() {
                match self.children.watch(place) {
                    Some(Watch::Channel(channel)) => watch(channel, READABLE | PEER_CLOSED, Heard::Channel(place)),
                    Some(Watch::Process(process)) => watch(process, EXITED, Heard::Process(place)),
                    None => {}
                }
            }
            if count == 0 {
                rest();
            }
            if let Err(status) = wait_many(&mut items[..count], DEADLINE_NEVER) {
                out!("SK:INIT:FAILED step=wait status={}", status.name());
                rest();
            }
            let seen = || items[..count].iter().zip(who).filter(|(item, _)| item.observed != 0);
            if seen().any(|(_, heard)| matches!(heard, Heard::Permd)) {
                // What was seen elsewhere in the same moment is taken up at
                // the next turn: the channels have changed.
                self.restart();
                continue;
            }
            if seen().any(|(_, heard)| matches!(heard, Heard::Modeld)) {
                // The same: its place may be another program's by now.
                self.model_ended();
                continue;
            }
            for (item, heard) in seen() {
                match heard {
                    Heard::Permd | Heard::Modeld => {}
                    Heard::Control => self.controlled(item.observed),
                    Heard::Channel(place) => self.hear(place, item.observed),
                    Heard::Process(place) => self.ended(place),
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
    // Milestone 3, the keyboard as the fourth, the model link as the fifth
    // and, when there is a screen to hand out, the framebuffer as the sixth
    // (docs/12 section 8.2, docs/13 section 7). The last three stay open
    // here.
    let mut cmdline = [0u8; CMDLINE_MAX];
    let mut handles = [0u32; 6];
    let (len, count) = match channel_read(BOOTSTRAP, &mut cmdline, &mut handles) {
        Ok((len, count @ (5 | 6))) => (len, count),
        other => {
            out!("SK:INIT:FAILED step=message result={:?}", other);
            return 1;
        }
    };

    let mut row = row_of(&cmdline[..len]);
    let for_desktop = |row: &Row| row.programs.iter().any(|program| program.role == Role::Desktop);
    if count == 5 && for_desktop(row) {
        // No screen to hand out (D-K-35): there is no desktop to start.
        out!("SK:INIT:NO_SCREEN");
        row = &SHELL_RUN;
    }
    out!("SK:INIT:SCENARIO name={} programs={}", row.name, row.programs.len());
    if row.name == EXIT {
        out!("SK:INIT:EXITING");
        return 0;
    }

    // What `desktop` and the Workbench are told of the boot (docs/12 section
    // 9.1). Debug mode is not a word `init` reads: it is on when the kernel
    // made the diagnostics with the right to read registers, which it does
    // under `debug=registers` and never else. A second handle with that
    // right can be made only of one that has it.
    let mut options = 0;
    if for_desktop(row) {
        if has_option(&cmdline[..len], CONTRAST) {
            options |= LAUNCH_CONTRAST;
        }
        if let Ok(registers) = handle_duplicate(handles[1], INSPECT_REGISTERS) {
            handle_close(registers);
            options |= LAUNCH_DEBUG;
        }
    }

    let mut init = Init {
        root: Dir::of(handles[0]),
        diag: handles[1],
        console: handles[2],
        input: handles[3],
        link: handles[4],
        screen: if count == 6 { handles[5] } else { 0 },
        scenario: row.scenario,
        desktop: for_desktop(row),
        options,
        for_shell: None,
        for_workbench: 0,
        control: 0,
        names: [None; REGISTRY.len()],
        permd: None,
        permd_process: 0,
        restarts: 0,
        modeld: Modeld::new(MODELD_RESTARTS_MAX),
        modeld_place: None,
        modeld_process: 0,
        later: row.later,
        flooded: false,
        children: Children::new(),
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
