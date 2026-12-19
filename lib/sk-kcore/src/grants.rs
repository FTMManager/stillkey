//! Grants (docs/11 section 8.6; docs/13 section 8.2; docs/04 section 4): the
//! record the kernel keeps of each, and what every event does to it. The
//! kernel calls in here when a grant is made, when its handle enters a table,
//! is duplicated or closes, and when it is revoked; what comes back is what
//! the audit log is to be told and, for a grant over a channel end, the end
//! the kernel is to close.

use alloc::vec::Vec;

use stillkey_abi::diag::{GRANT_ACTIVE, GRANT_RELEASED, GRANT_REVOKED, GrantRecord};
use stillkey_abi::{GRANT_RECORDS, action, actor, reason};

use crate::objects::{End, GrantRef};
pub use crate::objects::NoMemory;

/// Bytes of a grant's label: the action word, a space, and the path of the
/// file or `app:` and the name of the program.
pub const LABEL_MAX: usize = 112;

/// What a grant is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// A file of the image.
    File,
    /// One end of a channel, which the grant holds while it is Active: the
    /// end has no handle in any table (docs/13 section 8.2).
    End(End),
}

/// One grant, Active or ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    /// Counts from 1 and is never used again (D-K-28).
    pub id: u64,
    /// The entry of the image the grant is about: the file it reads, or the
    /// program its action is over.
    pub target: u32,
    pub over: Over,
    /// What the grant allows, as `stillkey_abi::action` numbers it.
    pub action: u32,
    /// Messages sent through a grant over a channel end.
    pub uses: u64,
    pub rights: u32,
    /// Who decided, as `grant_create` was told.
    pub actor: u32,
    pub creator: u64,
    /// The first process other than the creator whose table the handle
    /// entered; 0 until then.
    pub grantee: u64,
    pub created_ms: u64,
    /// When it was revoked, or released without a revocation; 0 while Active.
    pub ended_ms: u64,
    /// When it was revoked; 0 if it never was. A release keeps it.
    pub revoked_ms: u64,
    /// `GRANT_ACTIVE`, `GRANT_REVOKED` or `GRANT_RELEASED`.
    pub state: u32,
    /// Handles in tables and in queued messages that refer to the grant. The
    /// control handle does not count.
    pub handles: u32,
    pub label: [u8; LABEL_MAX],
}

impl Grant {
    /// What `diag_read` shows of the grant.
    pub fn record(&self) -> GrantRecord {
        GrantRecord {
            id: self.id,
            grantee_pid: self.grantee,
            creator_pid: self.creator,
            created_ms: self.created_ms,
            ended_ms: self.ended_ms,
            revoked_ms: self.revoked_ms,
            state: self.state,
            rights: self.rights,
            actor: self.actor,
            handles: self.handles,
            uses: self.uses,
            action: self.action,
            target: self.target,
            label: self.label,
        }
    }

    fn note(&self, actor: u32, reason: u32) -> Note {
        Note { id: self.id, grantee: self.grantee, actor, reason, label: self.label }
    }

    /// The end an Active grant holds.
    fn held(&self) -> Option<End> {
        match self.over {
            Over::End(end) if self.state == GRANT_ACTIVE => Some(end),
            _ => None,
        }
    }
}

/// What `grant_create` decided, for [`Grants::create`].
#[derive(Clone, Copy, Debug)]
pub struct New<'a> {
    pub over: Over,
    /// The entry of the image: the file, or the program the action is over.
    pub target: u32,
    pub rights: u32,
    pub actor: u32,
    pub creator: u64,
    /// `action::READ` for a file; what the delegation allows for an end.
    pub action: u32,
    /// The file's path in the image, without the leading `/`, or the name
    /// of the program.
    pub name: &'a str,
    pub now_ms: u64,
}

/// Who revokes, and why when the actor alone does not say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct How {
    pub actor: u32,
    pub reason: u32,
}

/// What the audit log is told about a grant: that it was granted, revoked
/// or released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: u64,
    /// The subject of the entry; 0 for a grant nobody received.
    pub grantee: u64,
    pub actor: u32,
    pub reason: u32,
    pub label: [u8; LABEL_MAX],
}

/// What a revocation or a closed handle did to a grant.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// What the audit log is told, if anything.
    pub note: Option<Note>,
    /// The channel end the grant held until now. The kernel wakes whoever
    /// waits for it and closes it; it comes back once in a grant's life.
    pub end: Option<End>,
}

impl Change {
    const NONE: Change = Change { note: None, end: None };
}

/// The records of the last [`GRANT_RECORDS`] grants (D-K-28).
pub struct Grants {
    /// A place holds a record or is free. The store grows to `limit` places.
    places: Vec<Option<Grant>>,
    limit: usize,
    last_id: u64,
}

impl Default for Grants {
    fn default() -> Self {
        Grants::new()
    }
}

impl Grants {
    pub const fn new() -> Grants {
        Grants::with_limit(GRANT_RECORDS)
    }

    /// At most `limit` records: for tests, and for a kernel without memory.
    pub const fn with_limit(limit: usize) -> Grants {
        assert!(limit <= u16::MAX as usize + 1);
        Grants { places: Vec::new(), limit, last_id: 0 }
    }

    /// The place for one more record: a free one; else a new one while the
    /// store may grow and memory allows; else that of the oldest grant that
    /// is not Active. When every record is of an Active grant there is none.
    fn place(&mut self) -> Result<usize, NoMemory> {
        if let Some(free) = self.places.iter().position(Option::is_none) {
            return Ok(free);
        }
        if self.places.len() < self.limit && self.places.try_reserve(1).is_ok() {
            self.places.push(None);
            return Ok(self.places.len() - 1);
        }
        self.places
            .iter()
            .enumerate()
            .filter_map(|(place, grant)| grant.as_ref().filter(|g| g.state != GRANT_ACTIVE).map(|g| (g.id, place)))
            .min()
            .map(|(_, place)| place)
            .ok_or(NoMemory)
    }

    /// A new Active grant with one handle, the creator's, and no grantee.
    /// Returns its reference and its id. A call that is refused changes
    /// nothing and uses no id.
    pub fn create(&mut self, new: New<'_>) -> Result<(GrantRef, u64), NoMemory> {
        let place = self.place()?;
        self.last_id += 1;
        let id = self.last_id;
        let mut label = [0; LABEL_MAX];
        let word = action::name(new.action).unwrap_or("?");
        let between: &[u8] = if matches!(new.over, Over::End(_)) { b" app:" } else { b" /" };
        let text = word.bytes().chain(between.iter().copied()).chain(new.name.bytes());
        for (slot, byte) in label.iter_mut().zip(text) {
            *slot = byte;
        }
        self.places[place] = Some(Grant {
            id,
            target: new.target,
            over: new.over,
            action: new.action,
            uses: 0,
            rights: new.rights,
            actor: new.actor,
            creator: new.creator,
            grantee: 0,
            created_ms: new.now_ms,
            ended_ms: 0,
            revoked_ms: 0,
            state: GRANT_ACTIVE,
            handles: 1,
            label,
        });
        // The serial is the id as far as it fits: a reference to a grant
        // whose place a newer grant has taken names nothing.
        Ok((GrantRef { slot: place as u16, serial: id as u32 }, id))
    }

    pub fn get(&self, grant: GrantRef) -> Option<&Grant> {
        self.places.get(usize::from(grant.slot))?.as_ref().filter(|kept| kept.id as u32 == grant.serial)
    }

    fn get_mut(&mut self, grant: GrantRef) -> Option<&mut Grant> {
        self.places.get_mut(usize::from(grant.slot))?.as_mut().filter(|kept| kept.id as u32 == grant.serial)
    }

    fn active(&self, grant: GrantRef) -> Option<&Grant> {
        self.get(grant).filter(|kept| kept.state == GRANT_ACTIVE)
    }

    /// Whether a handle to the grant still does anything: only while it is
    /// Active.
    pub fn usable(&self, grant: GrantRef) -> bool {
        self.active(grant).is_some()
    }

    /// The file an Active grant of a file is for.
    pub fn file(&self, grant: GrantRef) -> Option<u32> {
        self.active(grant).filter(|kept| kept.over == Over::File).map(|kept| kept.target)
    }

    /// The channel end an Active grant over one holds.
    pub fn end(&self, grant: GrantRef) -> Option<End> {
        self.active(grant)?.held()
    }

    /// A message went through the grant. Counts it, and says so, only for
    /// an Active grant over a channel end.
    pub fn used(&mut self, grant: GrantRef) -> bool {
        match self.get_mut(grant).filter(|kept| kept.held().is_some()) {
            Some(kept) => {
                kept.uses += 1;
                true
            }
            None => false,
        }
    }

    /// `handle_duplicate` made a second handle to the grant.
    pub fn duplicated(&mut self, grant: GrantRef) {
        if let Some(kept) = self.get_mut(grant) {
            kept.handles += 1;
        }
    }

    /// A handle to the grant entered the table of `pid`. The first process
    /// that is not the creator becomes the grantee, if the grant is still
    /// Active: a handle that arrives dead gives nobody anything.
    pub fn entered(&mut self, grant: GrantRef, pid: u64) -> Option<Note> {
        let kept = self.get_mut(grant)?;
        if kept.state != GRANT_ACTIVE || kept.grantee != 0 || pid == kept.creator {
            return None;
        }
        kept.grantee = pid;
        Some(kept.note(kept.actor, reason::NONE))
    }

    /// `grant_revoke`, or the control handle closed. Only an Active grant
    /// is revoked, so this reports once, and gives the end it held back.
    pub fn revoke(&mut self, grant: GrantRef, how: How, now_ms: u64) -> Change {
        let Some(kept) = self.get_mut(grant).filter(|kept| kept.state == GRANT_ACTIVE) else {
            return Change::NONE;
        };
        let end = kept.held();
        kept.state = GRANT_REVOKED;
        kept.ended_ms = now_ms;
        kept.revoked_ms = now_ms;
        Change { note: Some(kept.note(how.actor, how.reason)), end }
    }

    /// One handle to the grant closed. With the last, a grant that has a
    /// grantee is Released, and one that never had is forgotten (D-K-29).
    /// Either way a grant that was still Active gives the end it held back.
    pub fn handle_closed(&mut self, grant: GrantRef, now_ms: u64) -> Change {
        let Some(kept) = self.get_mut(grant).filter(|kept| kept.handles > 0) else {
            return Change::NONE;
        };
        kept.handles -= 1;
        if kept.handles > 0 {
            return Change::NONE;
        }
        let end = kept.held();
        if kept.grantee == 0 {
            self.places[usize::from(grant.slot)] = None;
            return Change { note: None, end };
        }
        // A revoked grant keeps the time of its revocation.
        if kept.state == GRANT_ACTIVE {
            kept.ended_ms = now_ms;
        }
        kept.state = GRANT_RELEASED;
        Change { note: Some(kept.note(actor::KERNEL, reason::NONE)), end }
    }

    /// Every record kept, in no order.
    pub fn records(&self) -> impl Iterator<Item = &Grant> {
        self.places.iter().flatten()
    }

    /// The kept record with the lowest id that is at least `id`: a reader
    /// goes through the records in id order with it, whatever was replaced
    /// in between.
    pub fn next_from(&self, id: u64) -> Option<&Grant> {
        self.records().filter(|kept| kept.id >= id).min_by_key(|kept| kept.id)
    }
}

#[cfg(test)]
mod tests {
    use stillkey_abi::diag::text_of;
    use stillkey_abi::{action, actor, reason, rights};

    use super::*;
    use crate::objects::{End, Object, Ref};

    const PERMD: u64 = 2;
    const APP: u64 = 5;
    const LABEL: &[u8] = b"read /docs/welcome.txt";
    const BY_SHELL: How = How { actor: actor::SHELL, reason: reason::NONE };
    const BROKER_GONE: How = How { actor: actor::KERNEL, reason: reason::BROKER_EXIT };

    fn new(now_ms: u64) -> New<'static> {
        New {
            over: Over::File,
            target: 7,
            rights: rights::READ,
            actor: actor::SHELL,
            creator: PERMD,
            action: action::READ,
            name: "docs/welcome.txt",
            now_ms,
        }
    }

    fn label() -> [u8; LABEL_MAX] {
        let mut label = [0; LABEL_MAX];
        label[..LABEL.len()].copy_from_slice(LABEL);
        label
    }

    fn note(id: u64, grantee: u64, actor: u32, reason: u32) -> Note {
        Note { id, grantee, actor, reason, label: label() }
    }

    /// A grant that `APP` received.
    fn given(grants: &mut Grants, now_ms: u64) -> GrantRef {
        let (grant, _) = grants.create(new(now_ms)).unwrap();
        grants.entered(grant, APP).expect("a first grantee");
        grant
    }

    #[test]
    fn a_new_grant_is_active_with_one_handle_and_no_grantee() {
        let mut grants = Grants::new();
        let (grant, id) = grants.create(new(100)).unwrap();
        assert_eq!(id, 1);
        assert!(grants.usable(grant));
        assert_eq!(grants.file(grant), Some(7));
        let record = grants.get(grant).unwrap().record();
        assert_eq!((record.id, record.grantee_pid, record.creator_pid), (1, 0, PERMD));
        assert_eq!((record.created_ms, record.ended_ms, record.revoked_ms), (100, 0, 0));
        assert_eq!((record.state, record.rights), (GRANT_ACTIVE, rights::READ));
        assert_eq!((record.actor, record.handles), (actor::SHELL, 1));
        // The action word, a space, and the path with its leading `/`.
        assert_eq!(text_of(&record.label), LABEL);
    }

    #[test]
    fn the_first_process_that_is_not_the_creator_is_the_grantee_and_is_reported_once() {
        let mut grants = Grants::new();
        let (grant, _) = grants.create(new(100)).unwrap();
        assert_eq!(grants.entered(grant, PERMD), None, "the creator's own table");
        assert_eq!(grants.entered(grant, APP), Some(note(1, APP, actor::SHELL, reason::NONE)));
        assert_eq!(grants.entered(grant, APP), None);
        assert_eq!(grants.entered(grant, 9), None);
        assert_eq!(grants.get(grant).unwrap().grantee, APP);
    }

    #[test]
    fn revoke_twice_gives_one_event() {
        let mut grants = Grants::new();
        let grant = given(&mut grants, 100);
        assert_eq!(grants.revoke(grant, BY_SHELL, 250).note, Some(note(1, APP, actor::SHELL, reason::NONE)));
        assert_eq!(grants.revoke(grant, BROKER_GONE, 300).note, None);
        let kept = grants.get(grant).unwrap();
        assert_eq!((kept.state, kept.ended_ms), (GRANT_REVOKED, 250));
        assert_eq!(kept.record().revoked_ms, 250, "the first revocation's time, not the second's");
        assert!(!grants.usable(grant));
        assert_eq!(grants.file(grant), None);
    }

    #[test]
    fn a_revocation_carries_who_and_why() {
        let mut grants = Grants::new();
        let grant = given(&mut grants, 100);
        assert_eq!(grants.revoke(grant, BROKER_GONE, 250).note, Some(note(1, APP, actor::KERNEL, reason::BROKER_EXIT)));
    }

    #[test]
    fn a_duplicate_refers_to_the_same_grant_and_both_stop_at_revoke() {
        let mut grants = Grants::new();
        let grant = given(&mut grants, 100);
        grants.duplicated(grant);
        assert_eq!(grants.get(grant).unwrap().handles, 2);
        assert!(grants.usable(grant));
        // One revocation: neither handle reads any more.
        assert!(grants.revoke(grant, BY_SHELL, 250).note.is_some());
        assert!(!grants.usable(grant));
        // The grant is released with the last of them, not the first.
        assert_eq!(grants.handle_closed(grant, 300).note, None);
        assert_eq!(grants.get(grant).unwrap().state, GRANT_REVOKED);
        assert_eq!(grants.handle_closed(grant, 310).note, Some(note(1, APP, actor::KERNEL, reason::NONE)));
    }

    #[test]
    fn released_is_reported_once() {
        let mut grants = Grants::new();
        let grant = given(&mut grants, 100);
        assert_eq!(grants.handle_closed(grant, 400).note, Some(note(1, APP, actor::KERNEL, reason::NONE)));
        let kept = grants.get(grant).unwrap();
        assert_eq!((kept.state, kept.ended_ms, kept.handles), (GRANT_RELEASED, 400, 0));
        assert_eq!(kept.record().revoked_ms, 0, "released, and never revoked");
        assert!(!grants.usable(grant));
        // No handle is left to close, and a control handle that closes later
        // finds nothing to revoke.
        assert_eq!(grants.handle_closed(grant, 500).note, None);
        assert_eq!(grants.revoke(grant, BROKER_GONE, 600).note, None);
        let kept = grants.get(grant).unwrap();
        assert_eq!((kept.state, kept.ended_ms, kept.revoked_ms), (GRANT_RELEASED, 400, 0));
    }

    #[test]
    fn a_revoked_grant_keeps_its_revocation_time_when_it_is_released() {
        let mut grants = Grants::new();
        let grant = given(&mut grants, 100);
        let _ = grants.revoke(grant, BY_SHELL, 250);
        assert!(grants.handle_closed(grant, 300).note.is_some());
        let kept = grants.get(grant).unwrap();
        assert_eq!((kept.state, kept.ended_ms), (GRANT_RELEASED, 250));
        // That it was revoked is still to be read when it is Released.
        assert_eq!(kept.record().revoked_ms, 250);
    }

    #[test]
    fn a_grant_without_grantee_leaves_no_record_and_no_event() {
        let mut grants = Grants::new();
        let (grant, _) = grants.create(new(100)).unwrap();
        assert_eq!(grants.handle_closed(grant, 200).note, None);
        assert_eq!(grants.get(grant), None);
        assert_eq!(grants.records().count(), 0);
        assert!(!grants.usable(grant));
    }

    #[test]
    fn a_grant_revoked_before_anyone_received_it_names_no_grantee_and_takes_none() {
        let mut grants = Grants::new();
        let (grant, _) = grants.create(new(100)).unwrap();
        assert_eq!(grants.revoke(grant, BY_SHELL, 150).note, Some(note(1, 0, actor::SHELL, reason::NONE)));
        // The handle arrives dead: nobody was given anything.
        assert_eq!(grants.entered(grant, APP), None);
        assert_eq!(grants.get(grant).unwrap().grantee, 0);
        assert_eq!(grants.handle_closed(grant, 200).note, None);
        assert_eq!(grants.get(grant), None);
    }

    #[test]
    fn the_257th_active_grant_is_refused_and_the_oldest_ended_record_is_replaced_first() {
        let mut grants = Grants::new();
        let refs: Vec<GrantRef> = (0..256).map(|i| given(&mut grants, i)).collect();
        assert_eq!(grants.create(new(999)), Err(NoMemory));
        assert_eq!(grants.records().count(), 256);
        // Two end: the ninth, then the fifth. The older one makes room first.
        for index in [8, 4] {
            let _ = grants.revoke(refs[index], BY_SHELL, 1000);
        }
        let (newer, id) = grants.create(new(1001)).unwrap();
        assert_eq!(id, 257, "the refused call used no id");
        assert_eq!(grants.get(refs[4]), None, "the record of grant 5 was given away");
        assert_eq!(grants.get(refs[8]).unwrap().id, 9);
        assert_eq!(newer.slot, refs[4].slot);
        assert_ne!(newer.serial, refs[4].serial);
        // The handle the grantee of grant 5 still holds names nothing now.
        assert!(!grants.usable(refs[4]));
        grants.duplicated(refs[4]);
        assert_eq!(grants.entered(refs[4], 9), None);
        assert_eq!(grants.revoke(refs[4], BY_SHELL, 1002).note, None);
        assert_eq!(grants.handle_closed(refs[4], 1002).note, None);
        let kept = grants.get(newer).unwrap();
        assert_eq!((kept.id, kept.handles, kept.grantee, kept.state), (257, 1, 0, GRANT_ACTIVE));

        let (_, id) = grants.create(new(1003)).unwrap();
        assert_eq!(id, 258);
        assert_eq!(grants.get(refs[8]), None);
        assert_eq!(grants.create(new(1004)), Err(NoMemory));
        assert_eq!(grants.records().count(), 256);
    }

    #[test]
    fn a_dropped_record_makes_room_before_any_record_is_replaced() {
        let mut grants = Grants::with_limit(3);
        let first = given(&mut grants, 1);
        let (second, _) = grants.create(new(2)).unwrap();
        given(&mut grants, 3);
        let _ = grants.revoke(first, BY_SHELL, 10);
        // The second never had a grantee: its record goes with its handle.
        let _ = grants.handle_closed(second, 11);
        let (fourth, id) = grants.create(new(12)).unwrap();
        assert_eq!((id, fourth.slot), (4, second.slot));
        assert_eq!(grants.get(first).unwrap().state, GRANT_REVOKED, "the revoked record is still kept");
    }

    #[test]
    fn ids_never_repeat() {
        let mut grants = Grants::with_limit(4);
        let mut last = 0;
        for round in 0..1000 {
            let (grant, id) = grants.create(new(round)).unwrap();
            assert_eq!(id, last + 1);
            last = id;
            // Some are released, some dropped, some only revoked.
            match round % 3 {
                0 => {
                    grants.entered(grant, APP);
                    let _ = grants.handle_closed(grant, round);
                }
                1 => {
                    let _ = grants.handle_closed(grant, round);
                }
                _ => {
                    let _ = grants.revoke(grant, BY_SHELL, round);
                }
            }
        }
    }

    #[test]
    fn records_are_read_in_id_order_from_a_cursor() {
        let mut grants = Grants::with_limit(3);
        let first = given(&mut grants, 1);
        given(&mut grants, 2);
        given(&mut grants, 3);
        let _ = grants.revoke(first, BY_SHELL, 10);
        // Grant 4 takes the place of grant 1, the first place of the store.
        grants.create(new(11)).unwrap();
        let ids = |from: u64| {
            let (mut at, mut seen) = (from, Vec::new());
            while let Some(grant) = grants.next_from(at) {
                seen.push(grant.id);
                at = grant.id + 1;
            }
            seen
        };
        assert_eq!(ids(0), [2, 3, 4]);
        assert_eq!(ids(3), [3, 4]);
        assert_eq!(ids(5), [0u64; 0]);
    }

    #[test]
    fn a_label_that_does_not_fit_is_cut() {
        let mut grants = Grants::new();
        let path = "p".repeat(200);
        let (grant, _) = grants.create(New { name: &path, ..new(1) }).unwrap();
        let label = grants.get(grant).unwrap().label;
        assert_eq!(&label[..7], b"read /p");
        assert!(label.iter().all(|&byte| byte != 0), "the field is full");
    }

    #[test]
    fn a_store_without_memory_refuses_the_first_grant() {
        let mut grants = Grants::with_limit(0);
        assert_eq!(grants.create(new(1)), Err(NoMemory));
        assert_eq!(grants.create(new(2)), Err(NoMemory));
        let mut grants = Grants::with_limit(1);
        assert_eq!(grants.create(new(3)).unwrap().1, 1, "a refused call used no id");
    }

    const CONTROL: End = End { channel: Ref { index: 4, generation: 2 }, side: 1 };
    const BY_PROMPT: How = How { actor: actor::PROMPT, reason: reason::NONE };

    /// `type app:notes`, over the far end of a control channel.
    fn delegation(now_ms: u64) -> New<'static> {
        New {
            over: Over::End(CONTROL),
            target: 9,
            rights: rights::READ | rights::WRITE,
            actor: actor::PROMPT,
            creator: PERMD,
            action: action::TYPE,
            name: "notes",
            now_ms,
        }
    }

    fn delegated(grants: &mut Grants, now_ms: u64) -> GrantRef {
        let (grant, _) = grants.create(delegation(now_ms)).unwrap();
        grants.entered(grant, APP).expect("a first grantee");
        grant
    }

    #[test]
    fn a_grant_over_a_channel_end_names_the_action_and_the_app_and_reads_no_file() {
        let mut grants = Grants::new();
        let (grant, id) = grants.create(delegation(100)).unwrap();
        assert!(grants.usable(grant));
        assert_eq!((grants.end(grant), grants.file(grant)), (Some(CONTROL), None));
        let record = grants.get(grant).unwrap().record();
        assert_eq!(text_of(&record.label), b"type app:notes");
        assert_eq!((record.id, record.action, record.target, record.uses), (id, action::TYPE, 9, 0));
        let both = rights::READ | rights::WRITE;
        assert_eq!((record.rights, record.actor, record.state), (both, actor::PROMPT, GRANT_ACTIVE));
    }

    #[test]
    fn a_grant_of_a_file_says_read_and_its_entry_and_holds_no_end() {
        let mut grants = Grants::new();
        let (grant, _) = grants.create(new(100)).unwrap();
        assert_eq!((grants.file(grant), grants.end(grant)), (Some(7), None));
        let record = grants.get(grant).unwrap().record();
        assert_eq!((record.action, record.target, record.uses), (action::READ, 7, 0));
        // No event of a file's grant gives an end back.
        grants.entered(grant, APP);
        assert_eq!(grants.revoke(grant, BY_SHELL, 200).end, None);
        assert_eq!(grants.handle_closed(grant, 300).end, None);
    }

    #[test]
    fn every_action_has_its_word_in_the_label() {
        let mut grants = Grants::new();
        let all = [
            (action::START, "start app:ticker"),
            (action::SEE, "see app:ticker"),
            (action::TYPE, "type app:ticker"),
            (action::END, "end app:ticker"),
        ];
        for (code, want) in all {
            let (grant, _) = grants.create(New { action: code, name: "ticker", ..delegation(1) }).unwrap();
            assert_eq!(text_of(&grants.get(grant).unwrap().label), want.as_bytes());
        }
        // A name that does not fit is cut, as a path is.
        let long = "n".repeat(200);
        let (grant, _) = grants.create(New { name: &long, ..delegation(1) }).unwrap();
        let label = grants.get(grant).unwrap().label;
        assert_eq!(&label[..10], b"type app:n");
        assert!(label.iter().all(|&byte| byte != 0), "the field is full");
    }

    #[test]
    fn a_revoked_delegation_gives_its_end_back_once() {
        let mut grants = Grants::new();
        let grant = delegated(&mut grants, 100);
        let change = grants.revoke(grant, BY_PROMPT, 250);
        assert_eq!(change.end, Some(CONTROL));
        assert_eq!(change.note.map(|note| (note.id, note.grantee, note.actor)), Some((1, APP, actor::PROMPT)));
        // It is no longer Active: the handle reaches no end.
        assert_eq!((grants.end(grant), grants.usable(grant)), (None, false));
        // A second revocation, and the release that follows, give nothing back.
        assert_eq!(grants.revoke(grant, BROKER_GONE, 300), Change { note: None, end: None });
        let change = grants.handle_closed(grant, 400);
        assert_eq!((change.note.is_some(), change.end), (true, None));
    }

    #[test]
    fn a_released_delegation_gives_its_end_back_once() {
        let mut grants = Grants::new();
        let grant = delegated(&mut grants, 100);
        let change = grants.handle_closed(grant, 400);
        assert_eq!(change.end, Some(CONTROL));
        assert_eq!(change.note.map(|note| (note.actor, note.reason)), Some((actor::KERNEL, reason::NONE)));
        assert_eq!(grants.get(grant).unwrap().state, GRANT_RELEASED);
        assert_eq!(grants.end(grant), None);
        // The control handle that closes later finds nothing to revoke and nothing to close.
        assert_eq!(grants.revoke(grant, BROKER_GONE, 500), Change { note: None, end: None });
        assert_eq!(grants.handle_closed(grant, 600), Change { note: None, end: None });
    }

    #[test]
    fn a_delegation_nobody_received_is_forgotten_and_still_gives_its_end_back() {
        let mut grants = Grants::new();
        let (grant, _) = grants.create(delegation(100)).unwrap();
        // No grantee: no entry in the log, no record, and the end all the same.
        assert_eq!(grants.handle_closed(grant, 200), Change { note: None, end: Some(CONTROL) });
        assert_eq!(grants.get(grant), None);
        assert_eq!(grants.handle_closed(grant, 300), Change { note: None, end: None });
        assert_eq!(grants.revoke(grant, BY_PROMPT, 300), Change { note: None, end: None });
    }

    #[test]
    fn a_delegation_revoked_before_anyone_received_it_gives_its_end_back_at_the_revocation() {
        let mut grants = Grants::new();
        let (grant, _) = grants.create(delegation(100)).unwrap();
        assert_eq!(grants.revoke(grant, BY_PROMPT, 150).end, Some(CONTROL));
        assert_eq!(grants.entered(grant, APP), None, "the handle arrives dead");
        assert_eq!(grants.handle_closed(grant, 200), Change { note: None, end: None });
        assert_eq!(grants.get(grant), None);
    }

    #[test]
    fn the_end_is_held_until_the_last_handle_of_an_active_delegation_closes() {
        let mut grants = Grants::new();
        let grant = delegated(&mut grants, 100);
        grants.duplicated(grant);
        assert_eq!(grants.handle_closed(grant, 200), Change { note: None, end: None });
        assert_eq!(grants.end(grant), Some(CONTROL));
        assert_eq!(grants.handle_closed(grant, 300).end, Some(CONTROL));
    }

    #[test]
    fn uses_count_the_messages_sent_through_an_active_delegation_and_nothing_else() {
        let mut grants = Grants::new();
        let grant = delegated(&mut grants, 100);
        for _ in 0..3 {
            assert!(grants.used(grant));
        }
        assert_eq!(grants.get(grant).unwrap().record().uses, 3);
        // A file's grant has no uses.
        let file = given(&mut grants, 100);
        assert!(!grants.used(file));
        assert_eq!(grants.get(file).unwrap().record().uses, 0);
        // What was counted stays to be read when the delegation ended; nothing is added.
        let _ = grants.revoke(grant, BY_PROMPT, 200);
        assert!(!grants.used(grant));
        assert_eq!(grants.get(grant).unwrap().record().uses, 3);
        // A reference that names nothing counts nothing.
        assert!(!grants.used(GrantRef { slot: 200, serial: 1 }));
    }

    #[test]
    fn a_record_that_is_given_to_a_newer_grant_holds_no_end_of_the_older_one() {
        let mut grants = Grants::with_limit(1);
        let old = delegated(&mut grants, 1);
        // While it is Active its record is not given away, so its end is never lost.
        assert_eq!(grants.create(new(2)), Err(NoMemory));
        assert_eq!(grants.end(old), Some(CONTROL));
        assert_eq!(grants.revoke(old, BY_PROMPT, 3).end, Some(CONTROL));
        let (newer, _) = grants.create(new(4)).unwrap();
        assert_eq!((grants.end(old), grants.end(newer)), (None, None));
        assert_eq!(grants.handle_closed(old, 5), Change { note: None, end: None });
        assert!(!grants.used(old));
    }

    #[test]
    fn whoever_waits_for_the_end_is_woken_by_what_the_revocation_gives_back() {
        use crate::sched::Tid;
        use crate::waits::Waits;
        use stillkey_abi::signals::READABLE;

        let mut grants = Grants::new();
        let grant = delegated(&mut grants, 100);
        // A thread that reads through the Grant handle waits for the end itself.
        let mut waits = Waits::<8>::new();
        waits.block(Tid(3), &[(Object::Channel(grants.end(grant).unwrap()), READABLE)], u64::MAX);
        waits.block(Tid(5), &[(Object::Channel(CONTROL.peer()), READABLE)], u64::MAX);
        let end = grants.revoke(grant, BY_PROMPT, 250).end.expect("the end of an Active delegation");
        let woken: Vec<u32> = waits.wake_on(Object::Channel(end)).map(|tid| tid.0).collect();
        assert_eq!(woken, [3], "the other side is told when the end closes, not here");
        // Woken, its call starts over and finds the grant revoked.
        assert!(!grants.usable(grant));
    }
}
