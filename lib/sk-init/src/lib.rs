//! What `init` keeps of the programs it started, without its system calls
//! (docs/12 sections 8.5 and 9.1): the table of its children, in which a
//! child has its place for as long as it is listed and gives it back when it
//! has ended, which of them may be ended for the Workbench or for a
//! delegation, and whether `modeld` is to be started (docs/13 section 9.1).

#![no_std]
#![forbid(unsafe_code)]

/// The programs `init` listens to at a time. Its one wait holds `permd`'s
/// process, `modeld`'s process, the process-control channel and one thing
/// of each child: 17 of the 32 items a `wait_many` takes.
pub const CHILDREN_MAX: usize = 14;

/// The boot option that starts the desktop in its other theme (docs/12
/// section 9.1).
pub const CONTRAST: &[u8] = b"ui.contrast=high";

/// Whether `option` is a word of the boot command line. The words are what
/// lies between its spaces.
pub fn has_option(cmdline: &[u8], option: &[u8]) -> bool {
    !option.is_empty() && cmdline.split(|&byte| byte == b' ').any(|word| word == option)
}

/// What a program is to `init`, which decides what its launch message brings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Its end of a request channel, when `permd` runs, and beside the
    /// desktop its end of a window channel (docs/12 section 9.1).
    App,
    /// An app whose row of the registry declares it Outside: what an app
    /// gets, and between the two its end of a model channel, while `modeld`
    /// runs (docs/13 section 9.1).
    Outside,
    /// A `Diag` handle that reads the system's diagnostics.
    Inspector,
    /// The root, a `Diag` to write audit notes with, and its ends of the
    /// prompt channel and the grant-admin channel.
    Permd,
    /// The console, a `Diag` to read, and the other ends of those channels.
    Shell,
    /// The framebuffer, the keyboard, a `Diag` to read, and the deciding
    /// end of the prompt channel (docs/12 section 8.5).
    Desktop,
    /// Its end of a window channel, a `Diag` to read, the other end of the
    /// grant-admin channel and its end of a process-control channel.
    Workbench,
    /// A System program of the tests (docs/13 section 9.9): no handle, and
    /// after its launch message the image entries it cannot look up itself.
    Probe,
    /// The model's back end (docs/13 section 3, D-A-11): a second handle to
    /// the `Link`, to read and to write, which it can neither copy nor send
    /// on.
    Modeld,
}

impl Role {
    /// The role of an app of the registry, whose row says whether it is
    /// Outside.
    pub const fn app(outside: bool) -> Role {
        if outside { Role::Outside } else { Role::App }
    }

    /// An app, Outside or not: a program a person starts and may have ended.
    pub const fn is_app(self) -> bool {
        matches!(self, Role::App | Role::Outside)
    }

    /// Whether the program is given a model channel while `modeld` runs
    /// (docs/04 I12): one declared Outside, and no other.
    pub const fn model(self) -> bool {
        matches!(self, Role::Outside)
    }
}

/// A program `init` started and listens to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Child {
    pub pid: u64,
    /// `init`'s end of the program's bootstrap channel; 0 once it is closed.
    pub channel: u32,
    /// The handle to the program's process; 0 for `permd` and for `modeld`,
    /// whose handles are kept apart.
    pub process: u32,
    pub role: Role,
    /// The index of the program's entry in the image, which `permd` is told.
    pub registry_id: u32,
    /// Whether the programs held back wait for the end of this one.
    pub awaited: bool,
}

/// What `init` waits for of a child: one thing at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watch {
    /// A message on its channel, or the end of that channel.
    Channel(u32),
    /// The end of its process: its channel is closed, and the program may
    /// live on.
    Process(u32),
}

/// The children, each in a place it keeps.
pub struct Children {
    places: [Option<Child>; CHILDREN_MAX],
}

impl Default for Children {
    fn default() -> Self {
        Children::new()
    }
}

impl Children {
    pub const fn new() -> Children {
        Children { places: [None; CHILDREN_MAX] }
    }

    /// Whether one more child has a place.
    pub fn has_room(&self) -> bool {
        self.room() != 0
    }

    /// The free places. An Outside program that `modeld` is started for
    /// needs two.
    pub fn room(&self) -> usize {
        self.places.iter().filter(|place| place.is_none()).count()
    }

    /// Puts the child in the first free place and says which. `None`: every
    /// place is taken, and the child is not listed.
    pub fn add(&mut self, child: Child) -> Option<usize> {
        let place = self.places.iter().position(Option::is_none)?;
        self.places[place] = Some(child);
        Some(place)
    }

    /// Puts the child in a place that is taken: the `permd` that was started
    /// again has the place of the last. `false` for a place that is free.
    pub fn replace(&mut self, place: usize, child: Child) -> bool {
        match self.places.get_mut(place) {
            Some(taken @ Some(_)) => {
                *taken = Some(child);
                true
            }
            _ => false,
        }
    }

    pub fn get(&self, place: usize) -> Option<Child> {
        self.places.get(place).copied().flatten()
    }

    /// Every child with its place, in the order of the places.
    pub fn iter(&self) -> impl Iterator<Item = (usize, Child)> + '_ {
        self.places.iter().enumerate().filter_map(|(place, child)| Some((place, (*child)?)))
    }

    /// The Outside programs that `init` still listens to, in the order of
    /// the places: those a new model channel can be sent to.
    pub fn outside(&self) -> impl Iterator<Item = Child> + '_ {
        self.places.iter().flatten().copied().filter(|child| child.role == Role::Outside && child.channel != 0)
    }

    /// `init` stops listening to the child: its channel, which the caller
    /// closes. `None` when it was closed before.
    pub fn hang_up(&mut self, place: usize) -> Option<u32> {
        let child = self.places.get_mut(place)?.as_mut().filter(|child| child.channel != 0)?;
        Some(core::mem::take(&mut child.channel))
    }

    /// The child has ended: its place is free. The caller closes what the
    /// child still holds.
    pub fn remove(&mut self, place: usize) -> Option<Child> {
        self.places.get_mut(place)?.take()
    }

    /// What to wait for of the child in `place`: its channel while that is
    /// open, then its process. `None` for a free place, and for `permd` and
    /// `modeld` once their channels are closed.
    pub fn watch(&self, place: usize) -> Option<Watch> {
        match self.get(place)? {
            Child { channel, .. } if channel != 0 => Some(Watch::Channel(channel)),
            Child { process, .. } if process != 0 => Some(Watch::Process(process)),
            _ => None,
        }
    }

    /// The `Process` handle of the program the Workbench, or a delegation
    /// through `desktop`, may have ended (docs/12 section 8.5, docs/13
    /// section 8.3): an app that `init` started and that is still listed,
    /// Outside or not. `None` for every other PID.
    pub fn end_of(&self, pid: u64) -> Option<u32> {
        let listed = |child: &Child| child.pid == pid && child.role.is_app() && child.process != 0;
        self.places.iter().flatten().find(|child| listed(child)).map(|child| child.process)
    }
}

/// What `init` does when the `modeld` that ran has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// A new one may be started: at once while an Outside program runs,
    /// else before the next start of one.
    Again,
    /// `init` has given up, after this many starts beyond the first.
    Lost(u32),
}

/// Whether `modeld` is to be started (D-A-10): it is started with the first
/// Outside program and not at boot, and started again a limited number of
/// times in one boot.
pub struct Modeld {
    restarts_max: u32,
    /// The starts after the first.
    restarts: u32,
    /// One was started in this boot.
    ran: bool,
    runs: bool,
    lost: bool,
}

impl Modeld {
    pub const fn new(restarts_max: u32) -> Modeld {
        Modeld { restarts_max, restarts: 0, ran: false, runs: false, lost: false }
    }

    /// None runs and `init` has not given up: the next Outside program has
    /// one started first.
    pub fn wanted(&self) -> bool {
        !self.runs && !self.lost
    }

    pub fn runs(&self) -> bool {
        self.runs
    }

    /// `init` has given up: the programs find their model channels closed.
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// The starts after the first.
    pub fn restarts(&self) -> u32 {
        self.restarts
    }

    /// One was started. A start that failed is not told and counts nothing.
    pub fn started(&mut self) {
        if self.lost {
            return;
        }
        if self.ran {
            self.restarts += 1;
        }
        (self.ran, self.runs) = (true, true);
    }

    /// The one that ran has ended. An end while none runs counts nothing.
    pub fn ended(&mut self) -> After {
        if self.lost {
            return After::Lost(self.restarts);
        }
        if !core::mem::take(&mut self.runs) {
            return After::Again;
        }
        if self.restarts == self.restarts_max {
            self.lost = true;
            return After::Lost(self.restarts);
        }
        After::Again
    }
}
