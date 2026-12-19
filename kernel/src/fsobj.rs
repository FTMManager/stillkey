//! The files and directories of `BOOTFS.IMG` as objects (docs/11 section
//! 8.5): calls 15 to 17. The image is read-only and has no links, so a `Dir`
//! is a prefix of its paths and a `File` the place of one of its entries.

use sk_bootfs::{Entry, Image, Opened};
use sk_kcore::objects::{Dir, Object};
use stillkey_abi::diag::FileStat;
use stillkey_abi::path::{self, PATH_MAX};
use stillkey_abi::rights::{DUPLICATE, EXECUTE, GRANT, LOOKUP, READ, TRANSFER};
use stillkey_abi::{FILE_READ_MAX, Status};

use crate::arch::Global;
use crate::syscall::{self, Ret, held};
use crate::{grant, proc};

static IMAGE: Global<Option<Image<'static>>> = Global::new(None);

/// The rights a handle to a `File` can carry; a `Dir` can carry `LOOKUP`
/// besides (docs/11 section 8.1).
const FILE_RIGHTS: u32 = READ | GRANT | EXECUTE | DUPLICATE | TRANSFER;

/// The image that passed the parser, for the rest of the boot.
pub fn init(image: Image<'static>) {
    // SAFETY: one processor, interrupts off; set once.
    unsafe { *IMAGE.get() = Some(image) };
}

pub fn image() -> Image<'static> {
    // SAFETY: one processor, interrupts off; the image is a pair of numbers
    // and a reference to memory that nothing writes.
    unsafe { *IMAGE.get() }.expect("no BOOTFS.IMG yet")
}

/// The entry a `File` names. A `File` is made only by `dir_open`, from the
/// place of an entry.
pub fn entry(index: u32) -> Entry<'static> {
    image().entry(index as usize).expect("a File that names no entry")
}

/// The bytes of a file of the image.
pub fn data(entry: &Entry<'static>) -> &'static [u8] {
    image().data(entry)
}

/// Call 15.
pub fn dir_open(pid: u32, dir: u64, name: u64, len: u64, asked: u64) -> Ret {
    Ret::of(match open(pid, dir, name, len, asked) {
        Ok(handle) => u64::from(handle),
        Err(status) => status.as_return(),
    })
}

fn open(pid: u32, dir: u64, name: u64, len: u64, asked: u64) -> Result<u32, Status> {
    let (object, held_rights) = held(pid, dir)?;
    let Object::Dir(dir) = object else {
        return Err(Status::WrongType);
    };
    if held_rights & LOOKUP == 0 {
        return Err(Status::AccessDenied);
    }
    // The other arguments: the name, then the rights.
    if len == 0 || len > PATH_MAX as u64 {
        return Err(Status::InvalidArgs);
    }
    let process = proc::process(pid);
    let mut buffer = [0u8; PATH_MAX];
    let name_bytes = &mut buffer[..len as usize];
    syscall::copy_in(&process.space, name, name_bytes).map_err(|_| Status::InvalidArgs)?;
    path::check(name_bytes).map_err(|_| Status::InvalidArgs)?;
    // Every byte the check accepts is ASCII.
    let name = core::str::from_utf8(name_bytes).map_err(|_| Status::InvalidArgs)?;
    let asked = u32::try_from(asked).ok().filter(|asked| asked & !held_rights == 0).ok_or(Status::InvalidArgs)?;

    let prefix = &entry(u32::from(dir.entry)).path[..usize::from(dir.len)];
    // What the new handle can carry depends on what the name is.
    let (object, carried) = match image().open(prefix, name).ok_or(Status::NotFound)? {
        Opened::File(index) => (Object::File(index as u32), FILE_RIGHTS),
        Opened::Dir { entry, len } => (Object::Dir(Dir { entry: entry as u16, len: len as u8 }), FILE_RIGHTS | LOOKUP),
    };
    proc::reserve(process, 1, 0).map_err(|_| Status::NoMemory)?;
    Ok(process.handles.insert(object, asked & carried).expect("a slot that was reserved"))
}

/// The checks on the handle of calls 16 and 17, in the order of docs/11
/// section 8.1: it is in the table; it is a `File`, or a `Grant`, which can
/// stand for one; it carries `READ`; a grant is Active (`REVOKED`) and over
/// a file (`WRONG_TYPE`, docs/13 section 8.2). Gives the place of the entry
/// and the entry.
fn readable(pid: u32, handle: u64) -> Result<(u32, Entry<'static>), Status> {
    let (object, held_rights) = held(pid, handle)?;
    if !matches!(object, Object::File(_) | Object::Grant(_)) {
        return Err(Status::WrongType);
    }
    if held_rights & READ == 0 {
        return Err(Status::AccessDenied);
    }
    let index = match object {
        // Revoked or released, the handle stays in the table and reads
        // nothing.
        Object::Grant(grant) => grant::file_of(grant)?,
        Object::File(index) => index,
        _ => return Err(Status::WrongType),
    };
    Ok((index, entry(index)))
}

/// Call 16: copies what is left of the file from `offset`, at most `len`
/// and at most 65,536 bytes, and returns the count.
pub fn file_read(pid: u32, handle: u64, offset: u64, buf: u64, len: u64) -> Ret {
    let entry = match readable(pid, handle) {
        Ok((_, entry)) => entry,
        Err(status) => return Ret::status(status),
    };
    let bytes = data(&entry);
    let start = offset.min(bytes.len() as u64) as usize;
    let count = (len.min(FILE_READ_MAX) as usize).min(bytes.len() - start);
    // Only the bytes that are copied must be the program's to write.
    let space = proc::process(pid).space;
    match syscall::copy_out(&space, buf, &bytes[start..start + count]) {
        Ok(()) => Ret::of(count as u64),
        Err(_) => Ret::status(Status::InvalidArgs),
    }
}

/// Call 17: the size, the place in the image and the path of the file.
pub fn file_stat(pid: u32, handle: u64, out: u64) -> Ret {
    let (index, entry) = match readable(pid, handle) {
        Ok(found) => found,
        Err(status) => return Ret::status(status),
    };
    let stat = FileStat::new(entry.length, index, entry.path.as_bytes()).expect("a path of the image");
    let space = proc::process(pid).space;
    Ret::status(match syscall::copy_out(&space, out, &stat.encode()) {
        Ok(()) => Status::Ok,
        Err(_) => Status::InvalidArgs,
    })
}
