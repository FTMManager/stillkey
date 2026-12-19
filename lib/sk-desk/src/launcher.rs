//! The launcher and the shelf as a model (docs/05 section 3.1, docs/12
//! section 9.3): the rows of the registry, the filter, the selection, the
//! tiles of the programs with a window, and what is in front.
//!
//! A program has two numbers here. Its registry id is the place of its image
//! in the boot filesystem, which `init` and the kernel use. Its row is its
//! place in `stillkey_abi::launcher::REGISTRY`. An `Entry` message of `init`
//! joins the two, and nothing else does.

use sk_ui::buf::Buf;
use stillkey_abi::keys::{ALT, BACKSPACE, CTRL, DELETE, DOWN, ENTER, ESC, LEFT, RIGHT, STATE_DOWN, STATE_UP, TAB, UP};
use stillkey_abi::launcher::{REGISTRY, Row, WORKBENCH, startable};

use crate::keys::KeyEvent;

/// How many programs `init` can name.
pub const ENTRIES_MAX: usize = 8;
/// How many programs can have a window: `init` has that many children.
pub const TILES_MAX: usize = 16;
/// The longest text of the filter.
pub const FILTER_MAX: usize = 24;

/// What a row of the launcher says of its program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    /// `init` was asked to start it, and its window is not there yet.
    Starting,
    Running,
    /// It runs, and a request of it waits for an answer.
    Asks,
    Crashed,
}

impl State {
    /// The word of the text copy.
    pub const fn word(self) -> &'static str {
        match self {
            State::Stopped => "stopped",
            State::Starting => "starting",
            State::Running => "running",
            State::Asks => "asks",
            State::Crashed => "crashed",
        }
    }
}

/// What is in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    Launcher,
    /// The app of this PID.
    App(u64),
    Workbench,
}

/// Where the launcher's keys go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    List,
    Shelf,
}

/// A program with a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub pid: u64,
    /// Its registry id.
    pub id: u32,
    /// It crashed, and its tile stays until it is dismissed.
    pub crashed: bool,
    /// How many of its requests wait for an answer.
    pub asking: u32,
    /// How many files it can read now.
    pub files: u32,
    /// It asked for its surface (docs/12 section 8.5).
    pub surface: bool,
}

/// The last crash of a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crash {
    pub time_ms: u64,
    pub vector: u32,
    pub addr: u64,
}

/// One row of the list as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowView {
    /// The registry id.
    pub id: u32,
    pub row: &'static Row,
    pub state: State,
    /// The PID of the program when it runs; otherwise 0.
    pub pid: u64,
    pub files: u32,
    pub crash: Option<Crash>,
}

/// What a key of the launcher asks of `desktop`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    None,
    /// Ask `init` to start the program of this registry id.
    Start(u32),
    /// What `F12` does.
    Workbench,
}

#[derive(Clone, Copy)]
struct Entry {
    id: u32,
    /// The place of its row in `REGISTRY`.
    row: u32,
    starting: bool,
    /// It was asked for through a delegation: its window does not come to
    /// the front by itself (docs/13 section 8.5).
    quiet: bool,
    crash: Option<Crash>,
}

const NO_ENTRY: Entry = Entry { id: 0, row: 0, starting: false, quiet: false, crash: None };
const NO_TILE: Tile = Tile { pid: 0, id: 0, crashed: false, asking: 0, files: 0, surface: false };

/// Whether `name` has `part` in it, whatever the case of the letters.
fn contains(name: &str, part: &str) -> bool {
    let (name, part) = (name.as_bytes(), part.as_bytes());
    part.is_empty() || name.windows(part.len()).any(|window| window.eq_ignore_ascii_case(part))
}

pub struct Launcher {
    /// In the order of the registry.
    entries: [Entry; ENTRIES_MAX],
    entry_count: usize,
    /// The Workbench first, then in the order the windows arrived.
    tiles: [Tile; TILES_MAX],
    tile_count: usize,
    filter: Buf<FILTER_MAX>,
    /// The selected row, among those the filter leaves.
    selected: usize,
    details: bool,
    focus: Focus,
    /// The selected tile.
    shelf: usize,
    front: Front,
    /// What was in front when the Workbench was put there.
    behind: Front,
    stamp: u32,
}

impl Default for Launcher {
    fn default() -> Launcher {
        Launcher::new()
    }
}

impl Launcher {
    pub const fn new() -> Launcher {
        Launcher {
            entries: [NO_ENTRY; ENTRIES_MAX],
            entry_count: 0,
            tiles: [NO_TILE; TILES_MAX],
            tile_count: 0,
            filter: Buf::new(),
            selected: 0,
            details: false,
            focus: Focus::List,
            shelf: 0,
            front: Front::Launcher,
            behind: Front::Launcher,
            stamp: 0,
        }
    }

    /// A number that changes whenever what the launcher or the shelf shows
    /// may have changed.
    pub const fn stamp(&self) -> u32 {
        self.stamp
    }

    fn touch(&mut self) {
        self.stamp = self.stamp.wrapping_add(1);
    }

    fn entries(&self) -> &[Entry] {
        &self.entries[..self.entry_count]
    }

    fn entry_of(&self, id: u32) -> Option<usize> {
        self.entries().iter().position(|entry| entry.id == id)
    }

    /// The registry id of the Workbench, once `init` has named it.
    fn workbench_id(&self) -> Option<u32> {
        self.entries().iter().find(|entry| entry.row == WORKBENCH).map(|entry| entry.id)
    }

    /// The entries that are rows of the list now.
    fn listed(&self) -> impl Iterator<Item = &Entry> {
        let filter = self.filter.as_str();
        self.entries().iter().filter(move |entry| {
            let row = &REGISTRY[entry.row as usize];
            row.listed && contains(row.name, filter)
        })
    }

    /// The tile of the program of this registry id: the one that runs, or
    /// else the one that crashed.
    fn tile_for(&self, id: u32) -> Option<&Tile> {
        let of = |crashed: bool| self.tiles().iter().rev().find(move |tile| tile.id == id && tile.crashed == crashed);
        of(false).or_else(|| of(true))
    }

    fn state_of(&self, entry: &Entry) -> State {
        match self.tile_for(entry.id) {
            Some(tile) if !tile.crashed => {
                if tile.asking > 0 {
                    State::Asks
                } else {
                    State::Running
                }
            }
            _ if entry.starting => State::Starting,
            Some(_) => State::Crashed,
            None => State::Stopped,
        }
    }

    // ---- What `init` says ----------------------------------------------

    /// `init` names a program: its registry id and its row. `false`, and
    /// nothing changes, for a row the registry does not have, for a second
    /// name of the same id or row, or when there is no room.
    pub fn entry(&mut self, id: u32, row: u32) -> bool {
        let known = self.entries().iter().any(|entry| entry.id == id || entry.row == row);
        if known || row as usize >= REGISTRY.len() || self.entry_count == ENTRIES_MAX {
            return false;
        }
        let at = self.entries().iter().position(|entry| entry.row > row).unwrap_or(self.entry_count);
        self.entries.copy_within(at..self.entry_count, at + 1);
        self.entries[at] = Entry { id, row, ..NO_ENTRY };
        self.entry_count += 1;
        self.touch();
        true
    }

    /// A program has a window. A program a person asked for comes to the
    /// front when the launcher is in front and no sheet is open; any other,
    /// and one that was started through a delegation, gets its tile only.
    /// `false`, and nothing changes, when there is no room for a tile or the
    /// PID has one already.
    pub fn client(&mut self, pid: u64, id: u32, sheet_open: bool) -> bool {
        if pid == 0 || self.tile_count == TILES_MAX || self.tiles().iter().any(|tile| tile.pid == pid) {
            return false;
        }
        let asked = match self.entry_of(id) {
            Some(at) => {
                let entry = &mut self.entries[at];
                let quiet = core::mem::take(&mut entry.quiet);
                core::mem::take(&mut entry.starting) && !quiet
            }
            None => false,
        };
        let tile = Tile { pid, id, ..NO_TILE };
        if self.workbench_id() == Some(id) {
            self.tiles.copy_within(0..self.tile_count, 1);
            self.tiles[0] = tile;
            if self.tile_count > 0 {
                self.shelf += 1;
            }
        } else {
            self.tiles[self.tile_count] = tile;
        }
        self.tile_count += 1;
        if asked && self.front == Front::Launcher && !sheet_open {
            self.front = Front::App(pid);
        }
        self.touch();
        true
    }

    /// The program `pid` asks for its surface: `true` the first time, and
    /// never again, whatever becomes of the surface it is made then.
    pub fn surface_asked(&mut self, pid: u64) -> bool {
        let tiles = &mut self.tiles[..self.tile_count];
        match tiles.iter_mut().find(|tile| tile.pid == pid && !tile.crashed) {
            Some(tile) => !core::mem::replace(&mut tile.surface, true),
            None => false,
        }
    }

    /// `init` could not start the program.
    pub fn start_failed(&mut self, id: u32) {
        if let Some(at) = self.entry_of(id) {
            (self.entries[at].starting, self.entries[at].quiet) = (false, false);
            self.touch();
        }
    }

    /// A start through a delegation (docs/13 section 8.5): the registry id
    /// to ask `init` for, when the row is one `init` starts and its program
    /// neither runs nor is starting. Its window will not come to the front,
    /// unless a person asks for the program meanwhile.
    pub fn quiet_start(&mut self, row: u32) -> Option<u32> {
        let at = self.entries().iter().position(|entry| entry.row == row).filter(|_| startable(row))?;
        let id = self.entries[at].id;
        if !matches!(self.state_of(&self.entries[at]), State::Stopped | State::Crashed) {
            return None;
        }
        self.begin(id);
        self.entries[at].quiet = true;
        self.touch();
        Some(id)
    }

    /// A new start of the program `id`: it takes the place of the tile that
    /// crashed.
    fn begin(&mut self, id: u32) {
        while let Some(at) = self.tiles().iter().position(|tile| tile.id == id && tile.crashed) {
            self.remove(at);
        }
        if let Some(at) = self.entry_of(id) {
            self.entries[at].starting = true;
        }
    }

    /// A program's window is gone. One that crashed keeps its tile until it
    /// is dismissed; any other loses it. The launcher comes to the front
    /// when the program was there.
    pub fn gone(&mut self, pid: u64, crashed: bool) {
        let Some(at) = self.tiles().iter().position(|tile| tile.pid == pid) else {
            return;
        };
        let workbench = self.workbench() == Some(pid);
        if self.front == Front::App(pid) || (workbench && self.front == Front::Workbench) {
            self.front = Front::Launcher;
        }
        if self.behind == Front::App(pid) {
            self.behind = Front::Launcher;
        }
        if crashed {
            self.tiles[at] = Tile { crashed: true, asking: 0, files: 0, ..self.tiles[at] };
        } else {
            self.remove(at);
        }
        self.touch();
    }

    fn remove(&mut self, at: usize) {
        self.tiles.copy_within(at + 1..self.tile_count, at);
        self.tile_count -= 1;
        if self.shelf > at || self.shelf >= self.tile_count {
            self.shelf = self.shelf.saturating_sub(1);
        }
        if self.tile_count == 0 {
            self.focus = Focus::List;
        }
    }

    // ---- What `desktop` counts ------------------------------------------

    /// How many files the program can read now.
    pub fn set_files(&mut self, pid: u64, files: u32) {
        if let Some(at) = self.tiles().iter().position(|tile| tile.pid == pid && !tile.crashed && tile.files != files) {
            self.tiles[at].files = files;
            self.touch();
        }
    }

    /// How many requests of the program wait for an answer.
    pub fn set_asking(&mut self, pid: u64, asking: u32) {
        let differs = |tile: &Tile| tile.pid == pid && !tile.crashed && tile.asking != asking;
        if let Some(at) = self.tiles().iter().position(differs) {
            self.tiles[at].asking = asking;
            self.touch();
        }
    }

    /// The last crash of the program whose process has this name.
    pub fn set_crash(&mut self, process: &[u8], crash: Crash) {
        let named = |entry: &Entry| REGISTRY[entry.row as usize].process.as_bytes() == process;
        if let Some(at) = self.entries().iter().position(named)
            && self.entries[at].crash != Some(crash)
        {
            self.entries[at].crash = Some(crash);
            self.touch();
        }
    }

    // ---- Keys -------------------------------------------------------------

    /// A key of the launcher or of the shelf: a press or a repeat. Only a
    /// press starts, switches, opens or dismisses.
    pub fn key(&mut self, event: KeyEvent) -> Act {
        if event.state == STATE_UP {
            return Act::None;
        }
        let first = event.state == STATE_DOWN;
        let act = match self.focus {
            Focus::List => self.list_key(event.key, event.mods, first),
            Focus::Shelf => self.shelf_key(event.key, first),
        };
        self.touch();
        act
    }

    fn select(&mut self, index: usize) {
        self.selected = index.min(self.rows().saturating_sub(1));
    }

    fn clear(&mut self) {
        self.filter.clear();
        self.select(0);
    }

    fn list_key(&mut self, key: u32, mods: u32, first: bool) -> Act {
        match key {
            UP => self.select(self.selected.saturating_sub(1)),
            DOWN => self.select(self.selected + 1),
            BACKSPACE => {
                self.filter.pop();
                self.select(0);
            }
            RIGHT if first => self.details = true,
            LEFT if first => self.details = false,
            ESC if first => self.clear(),
            TAB if first && self.tile_count > 0 => self.focus = Focus::Shelf,
            ENTER if first => return self.enter_row(),
            0x20..=0x7E if mods & (CTRL | ALT) == 0 && self.filter.len() < FILTER_MAX => {
                self.filter.push(char::from_u32(key).unwrap_or(' '));
                self.select(0);
            }
            _ => {}
        }
        Act::None
    }

    fn enter_row(&mut self) -> Act {
        let Some(view) = self.row(self.selected) else {
            return Act::None;
        };
        if view.row.system {
            return if self.workbench_id() == Some(view.id) { Act::Workbench } else { Act::None };
        }
        match view.state {
            State::Running | State::Asks => {
                self.front = Front::App(view.pid);
                Act::None
            }
            State::Starting => {
                // `init` was asked already. A start that was quiet is now
                // one the person asked for.
                if let Some(at) = self.entry_of(view.id) {
                    self.entries[at].quiet = false;
                }
                Act::None
            }
            State::Stopped | State::Crashed => {
                self.begin(view.id);
                Act::Start(view.id)
            }
        }
    }

    fn shelf_key(&mut self, key: u32, first: bool) -> Act {
        match key {
            LEFT => self.shelf = self.shelf.saturating_sub(1),
            RIGHT => self.shelf = (self.shelf + 1).min(self.tile_count.saturating_sub(1)),
            TAB if first => self.focus = Focus::List,
            ESC if first => self.clear(),
            DELETE if first && self.tiles().get(self.shelf).is_some_and(|tile| tile.crashed) => {
                self.remove(self.shelf);
            }
            ENTER if first => return self.enter_tile(),
            _ => {}
        }
        Act::None
    }

    fn enter_tile(&mut self) -> Act {
        let Some(tile) = self.tiles().get(self.shelf).copied() else {
            return Act::None;
        };
        if tile.crashed {
            return Act::None;
        }
        if self.workbench_id() == Some(tile.id) {
            return Act::Workbench;
        }
        self.front = Front::App(tile.pid);
        Act::None
    }

    /// `F9`: the next app, from the launcher or the Workbench the first, and
    /// after the last the first. The Workbench's tile and the tiles of
    /// programs that crashed are passed by.
    pub fn next_app(&mut self) {
        let workbench = self.workbench_id();
        let from = match self.front {
            Front::App(pid) => self.tiles().iter().position(|tile| tile.pid == pid).map_or(0, |at| at + 1),
            _ => 0,
        };
        let count = self.tile_count;
        let app = |at: &usize| !self.tiles[*at].crashed && Some(self.tiles[*at].id) != workbench;
        let next = (0..count).map(|step| (from + step) % count).find(app);
        if let Some(at) = next {
            self.front = Front::App(self.tiles[at].pid);
            self.touch();
        }
    }

    /// `F11`: the launcher comes to the front.
    pub fn show_launcher(&mut self) {
        self.front = Front::Launcher;
        self.touch();
    }

    /// `F12`: the Workbench comes to the front. `false` when it does not
    /// run.
    pub fn show_workbench(&mut self) -> bool {
        if self.workbench().is_none() {
            return false;
        }
        if self.front != Front::Workbench {
            self.behind = self.front;
            self.front = Front::Workbench;
            self.touch();
        }
        true
    }

    /// The Workbench's `Leave`: what was in front before it is there again,
    /// or the launcher when that app is gone.
    pub fn leave(&mut self) {
        if self.front != Front::Workbench {
            return;
        }
        self.front = match self.behind {
            Front::App(pid) if self.tile_of(pid).is_some_and(|tile| !tile.crashed) => Front::App(pid),
            _ => Front::Launcher,
        };
        self.touch();
    }

    // ---- What is shown ----------------------------------------------------

    pub const fn front(&self) -> Front {
        self.front
    }

    /// What was in front when the Workbench was put there.
    pub const fn behind(&self) -> Front {
        self.behind
    }

    pub const fn focus(&self) -> Focus {
        self.focus
    }

    pub fn filter(&self) -> &str {
        self.filter.as_str()
    }

    pub const fn details(&self) -> bool {
        self.details
    }

    /// The selected row, among those the filter leaves.
    pub const fn selected(&self) -> usize {
        self.selected
    }

    /// How many rows the filter leaves.
    pub fn rows(&self) -> usize {
        self.listed().count()
    }

    /// Row `index` of those the filter leaves.
    pub fn row(&self, index: usize) -> Option<RowView> {
        let entry = self.listed().nth(index)?;
        let tile = self.tile_for(entry.id).filter(|tile| !tile.crashed);
        Some(RowView {
            id: entry.id,
            row: &REGISTRY[entry.row as usize],
            state: self.state_of(entry),
            pid: tile.map_or(0, |tile| tile.pid),
            files: tile.map_or(0, |tile| tile.files),
            crash: entry.crash,
        })
    }

    /// The tiles of the shelf, in their order.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles[..self.tile_count]
    }

    /// The selected tile.
    pub const fn shelf_selected(&self) -> usize {
        self.shelf
    }

    pub fn tile_of(&self, pid: u64) -> Option<&Tile> {
        self.tiles().iter().find(|tile| tile.pid == pid)
    }

    /// The registry's row of a registry id, when `init` has named it.
    pub fn registry(&self, id: u32) -> Option<&'static Row> {
        self.entry_of(id).map(|at| &REGISTRY[self.entries[at].row as usize])
    }

    /// The registry id of the program at `row` of the registry, when
    /// `init` has named it.
    pub fn id_of_row(&self, row: u32) -> Option<u32> {
        self.entries().iter().find(|entry| entry.row == row).map(|entry| entry.id)
    }

    /// The tile of the program at `row` of the registry, while it runs.
    pub fn running_of(&self, row: u32) -> Option<&Tile> {
        let id = self.id_of_row(row)?;
        self.tiles().iter().rev().find(|tile| tile.id == id && !tile.crashed)
    }

    /// The PID of the Workbench, while it runs.
    pub fn workbench(&self) -> Option<u64> {
        let id = self.workbench_id()?;
        self.tiles().iter().find(|tile| tile.id == id && !tile.crashed).map(|tile| tile.pid)
    }

    /// How many programs with a window run.
    pub fn running(&self) -> u32 {
        self.tiles().iter().filter(|tile| !tile.crashed).count() as u32
    }

    /// How many requests wait for an answer.
    pub fn asking(&self) -> u32 {
        self.tiles().iter().map(|tile| tile.asking).sum()
    }
}
