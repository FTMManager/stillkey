//! A list of lines from a program declared Outside (docs/13 section 9.2):
//! what each line asks, which lines never reach a person, and what the
//! person's answer means for each. Beside it what `permd` looks up at its
//! start, writes in the log and tells the desktop.

use stillkey_abi::assist::{LINES_MAX, Lines, LinesBuf, TARGET_MAX};
use stillkey_abi::launcher::{self, REGISTRY};
use stillkey_abi::{action, reason};

use crate::Path;

/// What one line asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// To read the file at this path.
    Read(Path),
    /// One of the four actions over the app at this row of the registry.
    App { action: u32, row: u32 },
}

/// What a line asks, or the reason it is refused before anybody is asked: a
/// path that is not well formed, or a target that is not the process name of
/// an app that can be delegated (docs/13 section 4).
pub fn judge(code: u32, target: &[u8]) -> Result<What, u32> {
    if code == action::READ {
        return Path::of(target).map(What::Read).ok_or(reason::BAD_PATH);
    }
    match launcher::row_of_process(target) {
        Some(row) if action::over_app(code) && launcher::delegable(row) => Ok(What::App { action: code, row }),
        _ => Err(reason::NOT_DELEGABLE),
    }
}

/// Whether the lines are a list: one to eight of them, each with an action
/// that exists. What a line names is judged line by line, later.
pub fn well_formed(lines: Lines<'_>) -> bool {
    let count = lines.count() as usize;
    (1..=LINES_MAX).contains(&count) && lines.iter().filter(|line| action::name(line.action).is_some()).count() == count
}

/// What becomes of one line of a list that the person has answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// The list has no such line.
    None,
    /// Refused before anybody was asked, for this reason.
    Refused(u32),
    /// The person did not allow it.
    Denied,
    /// Allowed, and `desktop` could not serve it, or the control ends that
    /// came are not those the answer speaks of.
    Unserved,
    /// Allowed: the file at this path is to be opened and granted.
    Read(Path),
    /// Allowed: the control end at place `end` of those that came is to be
    /// wrapped in a grant for this action over the app at this row.
    Wrap { action: u32, row: u32, end: usize },
}

/// A well-formed list as a client sent it.
#[derive(Clone, Copy, Debug)]
pub struct List {
    /// It came as a plain request for one file, and is answered as one.
    pub plain: bool,
    buf: LinesBuf,
}

impl PartialEq for List {
    fn eq(&self, other: &List) -> bool {
        self.plain == other.plain && self.lines() == other.lines()
    }
}

impl Eq for List {}

impl List {
    /// `None` for lines that are no list.
    pub fn of(lines: Lines<'_>, plain: bool) -> Option<List> {
        if !well_formed(lines) {
            return None;
        }
        let mut buf = LinesBuf::new(LINES_MAX);
        let kept = lines.iter().filter(|line| buf.push(line.action, line.target)).count();
        (kept == lines.count() as usize).then_some(List { plain, buf })
    }

    pub fn count(&self) -> usize {
        self.buf.lines().count() as usize
    }

    /// Every line, in the order the client sent them.
    pub fn lines(&self) -> Lines<'_> {
        self.buf.lines()
    }

    /// Why the line at `index` is refused before anybody is asked; `None`
    /// for a line that is put to the person, and for no line.
    pub fn refused(&self, index: usize) -> Option<u32> {
        let line = self.lines().get(index)?;
        judge(line.action, line.target).err()
    }

    /// The lines that are put to the person: each with its place in the
    /// list and what it asks.
    pub fn asked(&self) -> impl Iterator<Item = (usize, What)> + '_ {
        let lines = self.lines().iter().enumerate();
        lines.filter_map(|(index, line)| Some((index, judge(line.action, line.target).ok()?)))
    }

    /// The same lines as `AskList` carries them.
    pub fn asked_lines(&self) -> LinesBuf {
        let mut asked = LinesBuf::new(LINES_MAX);
        for line in self.lines().iter().filter(|line| judge(line.action, line.target).is_ok()) {
            asked.push(line.action, line.target);
        }
        asked
    }

    /// What the person's answer means for each line. The bits of `allow` and
    /// of `unserved` count the lines that were asked, not the lines of the
    /// list, and bits above them mean nothing. `ends` is how many control
    /// ends came with the answer: one for each line that is allowed, served
    /// and over an app, in their order. When it is another number none of
    /// them is wrapped; a file does not depend on what came.
    pub fn answered(&self, allow: u32, unserved: u32, ends: usize) -> [Fate; LINES_MAX] {
        let mut fates = [Fate::None; LINES_MAX];
        let (mut asked, mut wraps) = (0u32, 0usize);
        for (fate, line) in fates.iter_mut().zip(self.lines().iter()) {
            *fate = match judge(line.action, line.target) {
                Err(why) => Fate::Refused(why),
                Ok(what) => {
                    let bit = 1u32 << asked;
                    asked += 1;
                    match what {
                        _ if allow & bit == 0 => Fate::Denied,
                        _ if unserved & bit != 0 => Fate::Unserved,
                        What::Read(path) => Fate::Read(path),
                        What::App { action, row } => {
                            wraps += 1;
                            Fate::Wrap { action, row, end: wraps - 1 }
                        }
                    }
                }
            };
        }
        if wraps != ends {
            for fate in fates.iter_mut().filter(|fate| matches!(fate, Fate::Wrap { .. })) {
                *fate = Fate::Unserved;
            }
        }
        fates
    }
}

/// The image entries of the registry's rows, which `permd` looks up at its
/// start as `init` does: a client is known by the entry of its image, and a
/// grant over an app names the entry of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entries([Option<u32>; REGISTRY.len()]);

impl Entries {
    /// `look` gives the entry of the image at a path, when the boot image
    /// has it.
    pub fn of(mut look: impl FnMut(&'static str) -> Option<u32>) -> Entries {
        let mut entries = [None; REGISTRY.len()];
        for (entry, row) in entries.iter_mut().zip(&REGISTRY) {
            *entry = look(row.image);
        }
        Entries(entries)
    }

    /// The image entry of the row.
    pub fn entry(&self, row: u32) -> Option<u32> {
        *self.0.get(row as usize)?
    }

    /// The row whose image is at this entry.
    pub fn row(&self, entry: u32) -> Option<u32> {
        self.0.iter().position(|&found| found == Some(entry)).map(|row| row as u32)
    }

    /// Whether the program of this image entry is declared Outside.
    pub fn outside(&self, entry: u32) -> bool {
        self.row(entry).and_then(launcher::row).is_some_and(|row| row.outside)
    }
}

/// The room for the object of a note about a line.
pub const OBJECT_MAX: usize = APP.len() + TARGET_MAX;
const APP: &[u8] = b"app:";

/// What an entry of the audit log names after the action word: the path of
/// a `read`, and `app:` with the target of every other line. The kernel
/// keeps as much of it as an entry holds.
pub fn object<'a>(code: u32, target: &'a [u8], out: &'a mut [u8; OBJECT_MAX]) -> &'a [u8] {
    if code == action::READ {
        return target;
    }
    let target = &target[..target.len().min(TARGET_MAX)];
    out[..APP.len()].copy_from_slice(APP);
    out[APP.len()..APP.len() + target.len()].copy_from_slice(target);
    &out[..APP.len() + target.len()]
}

/// What `desktop` is told of a list that was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// No line was allowed: the person knows what they answered.
    Nothing,
    /// Every line that was allowed was granted.
    Granted,
    /// Nothing was granted, and only because the paths name no file.
    NoFile,
    /// A line that was allowed came to nothing.
    Failed,
}

/// The lines of one answered list that were allowed, counted by how they
/// came out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    granted: u32,
    no_file: u32,
    failed: u32,
}

impl Tally {
    /// An allowed line was granted and its handle sent.
    pub fn granted(&mut self) {
        self.granted += 1;
    }

    /// An allowed line came to nothing, for this reason.
    pub fn failed(&mut self, why: u32) {
        match why {
            reason::NO_FILE => self.no_file += 1,
            _ => self.failed += 1,
        }
    }

    pub fn told(&self) -> Told {
        match (self.granted, self.no_file, self.failed) {
            (0, 0, 0) => Told::Nothing,
            (_, 0, 0) => Told::Granted,
            (0, _, 0) => Told::NoFile,
            _ => Told::Failed,
        }
    }
}
