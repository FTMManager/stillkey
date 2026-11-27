//! Following a VM that does not end by itself (docs/10 section 10): the
//! harness reads the serial log while the VM runs, and ends the VM through
//! the monitor once a test has seen enough.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use crate::qemu::{self, Vm};
use crate::script::Runner;
use crate::tests::sk_lines;

/// What a test makes of the `SK:` lines so far.
pub enum Verdict {
    Waiting,
    /// Everything the test waits for is there.
    Done,
    /// The test cannot pass any more; the text says why.
    Failed(String),
}

/// A serial log up to its last line end. The bytes after it are a line
/// that is still being written, or that was cut when the VM was ended.
pub fn whole(raw: &[u8]) -> &[u8] {
    &raw[..raw.iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1)]
}

/// The whole `SK:` lines of a serial log.
pub fn whole_lines(raw: &[u8]) -> Vec<String> {
    sk_lines(whole(raw)).0
}

/// Gives every line that has no time yet the time `now`: when the harness
/// first saw the line whole, counted from the start of the VM.
pub fn note_arrivals(seen: &mut Vec<Duration>, lines: usize, now: Duration) {
    if lines > seen.len() {
        seen.resize(lines, now);
    }
}

/// The harness's end of the guest's serial console (`Serial::Socket`).
/// What the guest writes is read and dropped, for `serial.log` has it: a
/// socket nobody reads fills up, and the guest then waits for room with
/// its interrupts off.
fn connect(vm: &Vm) -> Option<UnixStream> {
    let console = UnixStream::connect(qemu::socket_path(vm.dir)).ok()?;
    let mut guest = console.try_clone().ok()?;
    std::thread::spawn(move || {
        let mut bytes = [0u8; 4096];
        while guest.read(&mut bytes).is_ok_and(|count| count > 0) {}
    });
    Some(console)
}

/// Types the texts the script has for `lines`, each as a line that ends
/// with CR, as a terminal sends it.
fn type_next(console: &mut UnixStream, script: &mut Runner, lines: &[String]) -> Result<(), String> {
    for text in script.advance(lines)? {
        console.write_all(format!("{text}\r").as_bytes()).map_err(|e| format!("serial console: {e}"))?;
    }
    Ok(())
}

/// Starts the VM and calls `step` with the `SK:` lines every 50 ms until it
/// says `Done` or `Failed`; then sends `at_end` to the monitor. `seen`
/// gets the time at which each of those lines was first there. Returns
/// QEMU's exit status: 0 if the harness ended the VM, the guest's own
/// status if the guest ended first, 124 or 137 if the time limit did.
/// `Failed` comes back as the error, after the VM has ended.
///
/// With a `script`, `vm` has its serial port on a socket, and the harness
/// types there what the script has for the lines so far.
pub fn follow(
    vm: &Vm,
    mut script: Option<&mut Runner>,
    step: &mut dyn FnMut(&[String]) -> Verdict,
    at_end: &str,
    seen: &mut Vec<Duration>,
) -> Result<i32, String> {
    let mut child = qemu::spawn_monitored(vm)?;
    let start = Instant::now();
    let serial_log = vm.dir.join("serial.log");
    let mut failure = None;
    let mut console = None;
    loop {
        let lines = whole_lines(&fs::read(&serial_log).unwrap_or_default());
        note_arrivals(seen, lines.len(), start.elapsed());
        let mut verdict = step(&lines);
        if let Some(script) = script.as_deref_mut() {
            // QEMU makes the socket a moment after it starts.
            if console.is_none() {
                console = connect(vm);
            }
            if let (Verdict::Waiting, Some(console)) = (&verdict, console.as_mut()) {
                if let Err(why) = type_next(console, script, &lines) {
                    verdict = Verdict::Failed(why);
                }
            }
        }
        if !matches!(verdict, Verdict::Waiting) {
            if let Verdict::Failed(why) = verdict {
                failure = Some(why);
            }
            // The monitor reads its commands from standard input.
            let mut monitor = child.stdin.take().ok_or("QEMU has no standard input")?;
            monitor.write_all(at_end.as_bytes()).map_err(|e| format!("QEMU monitor: {e}"))?;
            break;
        }
        // The time limit, or a guest that ended the VM by itself.
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    match failure {
        Some(why) => Err(why),
        None => Ok(status.code().unwrap_or(-1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_is_still_being_written_is_left_out() {
        assert_eq!(whole_lines(b"SK:A one\nSK:B tw"), ["SK:A one"]);
        assert_eq!(whole_lines(b"SK:A one\nSK:B two\n"), ["SK:A one", "SK:B two"]);
    }

    #[test]
    fn a_log_is_cut_after_its_last_line_end() {
        assert_eq!(whole(b"SK:A one\r\nSK:APP:OUT pid=3 name=inspector | table cha"), b"SK:A one\r\n");
        assert_eq!(whole(b"SK:A one\r\n"), b"SK:A one\r\n");
        assert_eq!(whole(b"SK:A on"), b"");
    }

    #[test]
    fn each_line_keeps_the_time_it_was_first_seen() {
        let mut seen = Vec::new();
        note_arrivals(&mut seen, 2, Duration::from_millis(50));
        note_arrivals(&mut seen, 2, Duration::from_millis(100));
        note_arrivals(&mut seen, 3, Duration::from_millis(150));
        assert_eq!(seen, [50, 50, 150].map(Duration::from_millis));
    }

    #[test]
    fn a_log_without_a_line_end_has_no_lines() {
        assert!(whole_lines(b"SK:A on").is_empty());
        assert!(whole_lines(b"").is_empty());
    }
}
