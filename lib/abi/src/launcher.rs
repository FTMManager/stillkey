//! The launcher registry (docs/12 section 5, docs/13 section 4): the programs the desktop
//! knows by name. A row is not a right: `init` starts what `desktop` asks
//! for only when its row is listed and of class App, and what a row declares
//! is text for the launcher's details.

/// One program of the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// The path of its image in the boot filesystem.
    pub image: &'static str,
    /// The name of its process, which has no spaces and stands in lines of
    /// text.
    pub process: &'static str,
    /// The name a person reads.
    pub name: &'static str,
    /// One line that says what it does.
    pub about: &'static str,
    /// Class System; otherwise App.
    pub system: bool,
    /// The requests it declares, as text. Declaring grants nothing.
    pub requests: &'static str,
    /// Whether the launcher has a row for it.
    pub listed: bool,
    /// Whether it talks to a model outside the machine. `init` gives a
    /// model channel to such a program and to no other.
    pub outside: bool,
}

/// The rows, by their place in `REGISTRY`.
pub const NOTES: u32 = 0;
pub const TICKER: u32 = 1;
pub const FAULTER: u32 = 2;
pub const WORKBENCH: u32 = 3;
pub const IMPOSTER: u32 = 4;
pub const ASSISTANT: u32 = 5;
pub const ASSIST_PROBE: u32 = 6;

pub const REGISTRY: [Row; 7] = [
    Row {
        image: "bin/notes",
        process: "notes",
        name: "Notes",
        about: "Shows one text file",
        system: false,
        requests: "Asks to read /docs/welcome.txt",
        listed: true,
        outside: false,
    },
    Row {
        image: "bin/ticker",
        process: "ticker",
        name: "Ticker",
        about: "Counts once a second",
        system: false,
        requests: "Asks for nothing",
        listed: true,
        outside: false,
    },
    Row {
        image: "bin/faulter",
        process: "faulter",
        name: "Faulter",
        about: "Crashes on purpose",
        system: false,
        requests: "Asks for nothing",
        listed: true,
        outside: false,
    },
    Row {
        image: "bin/workbench",
        process: "workbench",
        name: "Workbench",
        about: "See what apps do and reach",
        system: true,
        requests: "Part of the system",
        listed: true,
        outside: false,
    },
    Row {
        image: "bin/imposter",
        process: "imposter",
        name: "Imposter",
        about: "Imitates the request sheet",
        system: false,
        requests: "Asks to read /docs/secret.txt",
        listed: false,
        outside: false,
    },
    Row {
        image: "bin/assistant",
        process: "assistant",
        name: "Assistant",
        about: "Asks for what the model wants to do",
        system: false,
        requests: "Asks to start, see, type in and end apps, and to read files",
        listed: true,
        outside: true,
    },
    Row {
        image: "bin/assist-probe",
        process: "assist-probe",
        name: "Assist probe",
        about: "Tries what a delegate must not reach",
        system: false,
        requests: "Asks to type in Notes and to read /docs/secret.txt",
        listed: false,
        outside: true,
    },
];

/// The row at `index`, when there is one.
pub fn row(index: u32) -> Option<&'static Row> {
    REGISTRY.get(index as usize)
}

/// The place of the row whose image is at `path`.
pub fn row_of_image(path: &[u8]) -> Option<u32> {
    REGISTRY.iter().position(|row| row.image.as_bytes() == path).map(|index| index as u32)
}

/// The place of the row whose process has exactly the name `process`.
pub fn row_of_process(process: &[u8]) -> Option<u32> {
    REGISTRY.iter().position(|row| row.process.as_bytes() == process).map(|index| index as u32)
}

/// Whether the row at `index` can be the target of a delegation: it is
/// listed, of class App and not Outside (docs/13 section 4). This is the
/// one place that says so.
pub fn delegable(index: u32) -> bool {
    row(index).is_some_and(|row| row.listed && !row.system && !row.outside)
}

/// Whether `init` starts the row at `index` when the desktop asks for it:
/// it is listed and of class App (docs/12 section 8.5).
pub fn startable(index: u32) -> bool {
    row(index).is_some_and(|row| row.listed && !row.system)
}
