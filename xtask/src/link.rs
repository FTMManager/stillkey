//! The host's end of the model link (docs/13 sections 6 and 9.8): the second
//! serial port of the VM. What the guest sends is in `link.out`, a plain
//! file, which never pushes back; what the guest is sent goes into the named
//! pipe `link.in`. Here are that end and the echo back end of `m4-link`,
//! which frames nothing and sends what the test gives it.

use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::qemu;

/// `O_NONBLOCK` on Linux, where `xtask` runs its VMs (docs/07): a write to
/// a pipe that is full comes back at once.
const O_NONBLOCK: i32 = 0o4000;

/// The two parts of the echo test (docs/13 section 9.9): the bytes the
/// guest echoes as they come, and the bytes that are sent while it sleeps.
pub const FIRST: usize = 65_536;
pub const SECOND: usize = 16_384;

/// The host's end of the link of one run.
pub struct Host {
    /// The pipe QEMU reads from. It is open for reading too, which keeps
    /// the open from waiting for QEMU and the pipe from ending.
    pipe: fs::File,
    out: PathBuf,
    /// The bytes of `link.out` that `take` has given.
    taken: u64,
    log: fs::File,
}

/// Makes the link's pipe in the run directory and opens the host's end,
/// before QEMU starts: QEMU waits at its start until the pipe has a writer.
/// What a run before this one left is removed.
pub fn open(dir: &Path) -> Result<Host, String> {
    let (input, out) = (qemu::link_in(dir), qemu::link_out(dir));
    let _ = fs::remove_file(&input);
    let _ = fs::remove_file(&out);
    let made = Command::new("mkfifo").arg(&input).status().map_err(|e| format!("mkfifo: {e}"))?;
    if !made.success() {
        return Err(format!("mkfifo {}: {made}", input.display()));
    }
    let pipe = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(&input)
        .map_err(|e| format!("{}: {e}", input.display()))?;
    let record = dir.join("link.log");
    let log = fs::File::create(&record).map_err(|e| format!("{}: {e}", record.display()))?;
    Ok(Host { pipe, out, taken: 0, log })
}

impl Host {
    /// Sends the bytes to the guest. A pipe that is full is waited for,
    /// until `over` says that the VM is gone.
    pub fn send(&mut self, bytes: &[u8], over: &AtomicBool) -> Result<(), String> {
        let mut sent = 0;
        while sent < bytes.len() {
            match self.pipe.write(&bytes[sent..]) {
                Ok(count) => sent += count,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if over.load(Ordering::Relaxed) {
                        return Err(format!("the VM ended with {sent} of {} bytes sent", bytes.len()));
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("link.in: {e}")),
            }
        }
        Ok(())
    }

    /// The bytes the guest has sent since the last call.
    pub fn take(&mut self) -> Result<Vec<u8>, String> {
        let failed = |e: std::io::Error| format!("link.out: {e}");
        let mut file = match fs::File::open(&self.out) {
            Ok(file) => file,
            // QEMU has not made it yet.
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(failed(e)),
        };
        file.seek(SeekFrom::Start(self.taken)).map_err(failed)?;
        let mut new = Vec::new();
        file.read_to_end(&mut new).map_err(failed)?;
        self.taken += new.len() as u64;
        Ok(new)
    }

    /// Leaves out what the guest's side has sent up to now, and says how
    /// many bytes that is. Before the kernel runs it is the firmware that
    /// writes: OVMF sends its console text to every serial port.
    pub fn skip(&mut self) -> Result<usize, String> {
        Ok(self.take()?.len())
    }

    /// A line of `link.log` that says what happened.
    pub fn note(&mut self, text: &str) {
        let _ = writeln!(self.log, "# {text}");
    }
}

/// The bytes of the echo test: in step with no block, no ring and no chip,
/// and no two neighbours alike.
pub fn pattern(len: usize) -> Vec<u8> {
    (0..len as u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect()
}

/// Why `back` is not the start of `sent`, if it is not.
pub fn differs(sent: &[u8], back: &[u8]) -> Option<String> {
    if let Some(at) = sent.iter().zip(back).position(|(sent, back)| sent != back) {
        return Some(format!("byte {at} came back as {:#04x}, sent {:#04x}", back[at], sent[at]));
    }
    (back.len() > sent.len()).then(|| format!("{} bytes came back, {} were sent", back.len(), sent.len()))
}

/// How far an exchange is.
const RUNNING: u8 = 0;
const PASSED: u8 = 1;
const FAILED: u8 = 2;

/// The echo back end at work: a thread that sends the pattern in its two
/// parts and compares what comes back, byte for byte.
pub struct Echo {
    ready: Arc<AtomicBool>,
    over: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    thread: Option<JoinHandle<Result<(), String>>>,
    verdict: Option<Result<(), String>>,
}

impl Echo {
    /// Starts the thread, which sends nothing before `ready`: the host
    /// never speaks first. `first` and `second` are the lengths of the two
    /// parts.
    pub fn start(mut host: Host, first: usize, second: usize) -> Echo {
        let flag = || Arc::new(AtomicBool::new(false));
        let (ready, over, state) = (flag(), flag(), Arc::new(AtomicU8::new(RUNNING)));
        let (is_ready, is_over, ended) = (ready.clone(), over.clone(), state.clone());
        let thread = thread::spawn(move || {
            let result = exchange(&mut host, first, second, &is_ready, &is_over);
            ended.store(if result.is_ok() { PASSED } else { FAILED }, Ordering::Relaxed);
            // The pipe keeps its writer for as long as the VM runs.
            while !is_over.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(10));
            }
            result
        });
        Echo { ready, over, state, thread: Some(thread), verdict: None }
    }

    /// The guest said that it reads the link from now on.
    pub fn ready(&self) {
        self.ready.store(true, Ordering::Relaxed);
    }

    /// Whether the exchange has ended, well or not.
    #[cfg(test)]
    fn finished(&self) -> bool {
        self.state.load(Ordering::Relaxed) != RUNNING
    }

    /// Whether the exchange has ended with a failure.
    pub fn failed(&self) -> bool {
        self.state.load(Ordering::Relaxed) == FAILED
    }

    /// The VM is gone: how the exchange went. What was still owed then is
    /// a failure.
    pub fn end(&mut self) -> Result<(), String> {
        if let Some(thread) = self.thread.take() {
            self.over.store(true, Ordering::Relaxed);
            self.verdict = Some(thread.join().unwrap_or_else(|_| Err("the echo thread panicked".to_string())));
        }
        self.verdict.clone().unwrap_or_else(|| Err("the echo thread left no verdict".to_string()))
    }
}

impl Drop for Echo {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

fn exchange(host: &mut Host, first: usize, second: usize, ready: &AtomicBool, over: &AtomicBool) -> Result<(), String> {
    while !ready.load(Ordering::Relaxed) {
        if over.load(Ordering::Relaxed) {
            return Err("the VM ended before the guest read the link".to_string());
        }
        thread::sleep(Duration::from_millis(10));
    }
    // The guest has sent nothing yet: what is there is the firmware's.
    let before = host.skip()?;
    host.note(&format!("ECHO before bytes={before}"));
    let all = pattern(first + second);
    let mut back = Vec::new();
    for (from, to) in [(0, first), (first, first + second)] {
        host.send(&all[from..to], over)?;
        host.note(&format!("ECHO sent bytes={}", to - from));
        loop {
            // What was there when the VM ended is still read.
            let last = over.load(Ordering::Relaxed);
            back.extend(host.take()?);
            if let Some(why) = differs(&all[..to], &back) {
                host.note(&format!("ECHO {why}"));
                return Err(why);
            }
            if back.len() == to {
                break;
            }
            if last {
                return Err(format!("the VM ended with {} of {to} bytes back", back.len()));
            }
            thread::sleep(Duration::from_millis(10));
        }
        host.note(&format!("ECHO back bytes={to}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// A run directory of its own for a test.
    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sk-link-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn append(path: &Path, bytes: &[u8]) {
        let mut file = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    /// Whether `done` held within five seconds.
    fn within(done: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while !done() {
            if start.elapsed() > Duration::from_secs(5) {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// A guest that reads `total` bytes from the link and sends back what
    /// `change` makes of each: the byte, another, none, or the byte twice.
    fn guest(dir: &Path, total: usize, change: fn(usize, u8) -> Vec<u8>) -> JoinHandle<()> {
        let (input, out) = (qemu::link_in(dir), qemu::link_out(dir));
        thread::spawn(move || {
            let mut pipe = fs::File::open(input).unwrap();
            let (mut at, mut chunk) = (0, [0u8; 700]);
            while at < total {
                let count = pipe.read(&mut chunk[..(total - at).min(700)]).unwrap();
                let back: Vec<u8> = chunk[..count].iter().enumerate().flat_map(|(i, &b)| change(at + i, b)).collect();
                append(&out, &back);
                at += count;
            }
        })
    }

    #[test]
    fn the_pattern_is_in_step_with_no_block_and_no_ring() {
        let bytes = pattern(FIRST + SECOND);
        assert_eq!((FIRST, SECOND, bytes.len()), (65_536, 16_384, 81_920));
        assert_eq!(bytes, pattern(FIRST + SECOND));
        assert_eq!(pattern(100), bytes[..100]);
        for period in [1, 16, 256, 1024, 4096, 16_384] {
            assert_ne!(bytes[..period], bytes[period..2 * period], "{period}");
        }
        // A byte that is lost shows at its place: no two neighbours are alike.
        assert!(bytes.windows(2).all(|pair| pair[0] != pair[1]));
        let mut seen = [false; 256];
        bytes.iter().for_each(|&byte| seen[usize::from(byte)] = true);
        assert!(seen.iter().all(|&value| value));
    }

    #[test]
    fn what_came_back_is_the_start_of_what_was_sent_or_the_first_difference_is_named() {
        let sent = [7u8, 8, 9, 10];
        assert_eq!(differs(&sent, &[]), None);
        assert_eq!(differs(&sent, &[7, 8]), None);
        assert_eq!(differs(&sent, &sent), None);
        assert_eq!(differs(&sent, &[7, 9]).unwrap(), "byte 1 came back as 0x09, sent 0x08");
        assert_eq!(differs(&sent, &[0xFF]).unwrap(), "byte 0 came back as 0xff, sent 0x07");
        assert_eq!(differs(&sent, &[7, 8, 9, 10, 10]).unwrap(), "5 bytes came back, 4 were sent");
        assert_eq!(differs(&[], &[1]).unwrap(), "1 bytes came back, 0 were sent");
    }

    #[test]
    fn the_host_s_end_is_open_before_the_vm_and_sees_each_byte_once() {
        let dir = dir("host");
        let mut host = open(&dir).unwrap();
        let never = AtomicBool::new(false);
        // QEMU's open of the pipe does not wait: a writer is there.
        let mut vm = fs::File::open(qemu::link_in(&dir)).unwrap();
        host.send(b"SK\x01", &never).unwrap();
        let mut got = [0u8; 3];
        vm.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"SK\x01");

        // QEMU has not made the file yet; then it grows.
        assert_eq!(host.take().unwrap(), b"");
        append(&qemu::link_out(&dir), b"abc");
        assert_eq!(host.take().unwrap(), b"abc");
        assert_eq!(host.take().unwrap(), b"");
        append(&qemu::link_out(&dir), b"de");
        assert_eq!(host.take().unwrap(), b"de");
        host.note("ECHO sent bytes=3");
        drop(host);
        assert_eq!(fs::read_to_string(dir.join("link.log")).unwrap(), "# ECHO sent bytes=3\n");

        // The next run in the directory starts with nothing of this one.
        let mut host = open(&dir).unwrap();
        assert!(!qemu::link_out(&dir).exists());
        assert_eq!(host.take().unwrap(), b"");
        assert_eq!(fs::read_to_string(dir.join("link.log")).unwrap(), "");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn nothing_is_sent_before_the_guest_reads_and_every_byte_that_comes_back_is_compared() {
        let dir = dir("echo");
        let mut echo = Echo::start(open(&dir).unwrap(), 3000, 1000);
        // The host never speaks first: a byte that arrives while the kernel
        // checks the port would make the port look absent.
        let nonblocking = fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open(qemu::link_in(&dir));
        let mut early = [0u8; 1];
        thread::sleep(Duration::from_millis(50));
        let read = nonblocking.unwrap().read(&mut early);
        assert_eq!(read.unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(!echo.finished());

        // What the port's file holds before the guest speaks is not the
        // guest's: the firmware sends its console text to every serial port.
        let firmware = b"\x1b[2J\x1b[001;001HBdsDxe: loading Boot0002\r\n";
        append(&qemu::link_out(&dir), firmware);
        let guest = guest(&dir, 4000, |_, byte| vec![byte]);
        echo.ready();
        assert!(within(|| echo.finished()));
        assert_eq!((echo.failed(), echo.end()), (false, Ok(())));
        // Asked again, it says the same.
        assert_eq!(echo.end(), Ok(()));
        guest.join().unwrap();
        assert_eq!(fs::read(qemu::link_out(&dir)).unwrap(), [&firmware[..], &pattern(4000)].concat());
        let record = fs::read_to_string(dir.join("link.log")).unwrap();
        assert_eq!(
            record.lines().collect::<Vec<_>>(),
            [
                "# ECHO before bytes=40",
                "# ECHO sent bytes=3000",
                "# ECHO back bytes=3000",
                "# ECHO sent bytes=1000",
                "# ECHO back bytes=4000"
            ]
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_byte_that_is_changed_lost_or_doubled_fails_the_exchange_at_its_place() {
        let sent = pattern(4000);
        let faults: [(&str, fn(usize, u8) -> Vec<u8>, String); 3] = [
            ("changed", |at, byte| vec![if at == 3500 { !byte } else { byte }], {
                format!("byte 3500 came back as {:#04x}, sent {:#04x}", !sent[3500], sent[3500])
            }),
            ("lost", |at, byte| if at == 100 { vec![] } else { vec![byte] }, {
                format!("byte 100 came back as {:#04x}, sent {:#04x}", sent[101], sent[100])
            }),
            ("doubled", |at, byte| if at == 10 { vec![byte, byte] } else { vec![byte] }, {
                format!("byte 11 came back as {:#04x}, sent {:#04x}", sent[10], sent[11])
            }),
        ];
        for (name, change, why) in faults {
            let dir = dir(name);
            let mut echo = Echo::start(open(&dir).unwrap(), 3000, 1000);
            let guest = guest(&dir, if name == "changed" { 4000 } else { 3000 }, change);
            echo.ready();
            assert!(within(|| echo.finished()), "{name}");
            assert_eq!((echo.failed(), echo.end()), (true, Err(why)), "{name}");
            // Each part was sent whole before a byte of it was compared.
            guest.join().unwrap();
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn an_exchange_ends_when_the_vm_is_gone_whatever_it_waited_for() {
        // Before the guest said that it reads.
        let dir = dir("early");
        let mut echo = Echo::start(open(&dir).unwrap(), 3000, 1000);
        assert_eq!(echo.end().unwrap_err(), "the VM ended before the guest read the link");
        assert!(echo.failed());

        // With the last byte still owed.
        let mut echo = Echo::start(open(&dir).unwrap(), 3000, 1000);
        let guest = guest(&dir, 3000, |at, byte| if at == 2999 { vec![] } else { vec![byte] });
        echo.ready();
        guest.join().unwrap();
        assert!(within(|| fs::read(qemu::link_out(&dir)).is_ok_and(|bytes| bytes.len() == 2999)));
        assert!(!echo.finished());
        assert_eq!(echo.end().unwrap_err(), "the VM ended with 2999 of 3000 bytes back");

        // With a pipe that is full and that nobody reads: the send gives up.
        let mut echo = Echo::start(open(&dir).unwrap(), 300_000, 1000);
        echo.ready();
        thread::sleep(Duration::from_millis(50));
        assert!(!echo.finished());
        let why = echo.end().unwrap_err();
        assert!(why.starts_with("the VM ended with ") && why.ends_with(" of 300000 bytes sent"), "{why}");
        let _ = fs::remove_dir_all(dir);
    }
}
