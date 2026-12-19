//! The VM launch command of docs/07 section 6.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::check::{OVMF_CODE, OVMF_VARS, kvm_usable, report_once};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Accel {
    Kvm,
    Tcg,
}

impl Accel {
    pub fn as_str(self) -> &'static str {
        match self {
            Accel::Kvm => "kvm",
            Accel::Tcg => "tcg",
        }
    }

    /// `kvm` if this user can open `/dev/kvm`, otherwise `tcg`.
    pub fn default_for_host() -> Accel {
        if kvm_usable() { Accel::Kvm } else { Accel::Tcg }
    }

    pub fn parse(text: &str) -> Result<Accel, String> {
        match text {
            "kvm" => Ok(Accel::Kvm),
            "tcg" => Ok(Accel::Tcg),
            other => Err(format!("--accel {other}: expected kvm or tcg")),
        }
    }
}

/// Where the guest's serial port goes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Serial {
    /// `serial.log` in the run directory.
    File,
    /// The terminal.
    Stdio,
    /// `serial.log` in the run directory, and typed bytes from the named
    /// pipe `input_path` (docs/11 section 6, D-W-9). What the guest writes
    /// never goes to something that can push back: QEMU writes bytes twice
    /// when it does.
    Typed,
}

/// The named pipe of `Serial::Typed` for a run directory. QEMU waits at its
/// start until somebody has the pipe open for writing.
pub fn input_path(dir: &Path) -> PathBuf {
    dir.join("serial.in")
}

/// The files of the model link for a run directory (docs/13 section 6):
/// the named pipe QEMU reads what the guest is sent from, and the plain
/// file it writes what the guest sends to.
pub fn link_in(dir: &Path) -> PathBuf {
    dir.join("link.in")
}

pub fn link_out(dir: &Path) -> PathBuf {
    dir.join("link.out")
}

/// QEMU's arguments for the model link.
fn link_args(out: &str, input: &str) -> Vec<String> {
    vec![
        "-chardev".into(),
        format!("file,id=link0,path={out},input-path={input}"),
        "-serial".into(),
        "chardev:link0".into(),
    ]
}

/// QEMU's arguments for the guest's serial ports: the console, and after
/// it the link (its output file and its pipe), which is then COM2. Without
/// a link the machine has no second port.
fn ports(serial: Serial, log: &str, typed: &str, link: Option<(&str, &str)>) -> Vec<String> {
    let mut args = serial_args(serial, log, typed);
    if let Some((out, input)) = link {
        args.extend(link_args(out, input));
    }
    args
}

/// QEMU's arguments for the guest's serial port.
fn serial_args(serial: Serial, log: &str, typed: &str) -> Vec<String> {
    match serial {
        Serial::File => vec!["-serial".into(), format!("file:{log}")],
        Serial::Stdio => ["-serial", "stdio"].map(String::from).to_vec(),
        Serial::Typed => vec![
            "-chardev".into(),
            format!("file,id=ser0,path={log},input-path={typed}"),
            "-serial".into(),
            "chardev:ser0".into(),
        ],
    }
}

pub struct Vm<'a> {
    pub dir: &'a Path,
    pub accel: Accel,
    /// Seconds; `None` runs until QEMU ends by itself or by Ctrl-C.
    pub timeout: Option<u64>,
    pub serial: Serial,
    pub gui: bool,
    pub monitor: bool,
    pub trace: bool,
    pub gdb: bool,
    /// `false`: the machine has no 8042 (docs/12 section 8.2).
    pub keyboard: bool,
    /// `true`: the machine has a second serial port, the model link
    /// (docs/13 section 6). `link::open` has made its pipe and holds it
    /// open, so that QEMU does not wait for a writer at its start.
    pub link: bool,
}

/// The program and arguments of docs/07 section 6 for `vm`. Also puts a fresh
/// variable store in the run directory and removes the previous serial log.
fn command(vm: &Vm) -> Result<(String, Vec<String>), String> {
    let dir = vm.dir;
    let vars = dir.join("vars.fd");
    fs::copy(OVMF_VARS, &vars).map_err(|e| format!("{OVMF_VARS}: {e}"))?; // fresh variables every run
    let serial_log = dir.join("serial.log");
    let _ = fs::remove_file(&serial_log);

    let mut args: Vec<String> = Vec::new();
    let mut program = "qemu-system-x86_64".to_string();
    if let Some(seconds) = vm.timeout {
        program = "timeout".to_string();
        args.extend(["-k".into(), "5".into(), seconds.to_string(), "qemu-system-x86_64".into()]);
    }
    let path = |p: &Path| p.to_str().map(str::to_string).ok_or("path is not UTF-8".to_string());
    let machine = if vm.keyboard { "q35" } else { "q35,i8042=off" };
    args.extend(
        [
            "-machine", machine, "-accel", vm.accel.as_str(), "-cpu", "max", "-smp", "1", "-m", "256M",
            "-nodefaults", "-no-user-config",
        ]
        .map(String::from),
    );
    args.push("-drive".into());
    args.push(format!("if=pflash,format=raw,unit=0,readonly=on,file={OVMF_CODE}"));
    args.push("-drive".into());
    args.push(format!("if=pflash,format=raw,unit=1,file={}", path(&vars)?));
    args.push("-drive".into());
    args.push(format!("if=none,id=disk0,format=raw,file={}", path(&dir.join("disk.img"))?));
    args.extend(["-device", "virtio-blk-pci,drive=disk0", "-device", "VGA"].map(String::from));
    args.extend(["-display", if vm.gui { "gtk" } else { "none" }].map(String::from));
    let typed = input_path(dir);
    if vm.serial == Serial::Typed {
        let _ = fs::remove_file(&typed); // of a run before this one
        let made = Command::new("mkfifo").arg(&typed).status().map_err(|e| format!("mkfifo: {e}"))?;
        if !made.success() {
            return Err(format!("mkfifo {}: {made}", typed.display()));
        }
    }
    let link = if vm.link { Some((path(&link_out(dir))?, path(&link_in(dir))?)) } else { None };
    let link = link.as_ref().map(|(out, input)| (out.as_str(), input.as_str()));
    args.extend(ports(vm.serial, &path(&serial_log)?, &path(&typed)?, link));
    if vm.monitor {
        args.extend(["-monitor", "stdio"].map(String::from));
    }
    args.extend(
        ["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04", "-nic", "none", "-no-reboot"]
            .map(String::from),
    );
    if vm.trace {
        args.extend(["-d", "int,cpu_reset,guest_errors"].map(String::from));
    }
    if vm.gdb {
        args.extend(["-S", "-gdb", "tcp:127.0.0.1:1234"].map(String::from));
    }
    Ok((program, args))
}

/// Starts `qemu.log` with its header (docs/07 section 5): the `setup-check`
/// tool versions and firmware hashes, the accelerator and the command. QEMU's
/// own messages follow it.
fn open_log(vm: &Vm, program: &str, args: &[String]) -> Result<fs::File, String> {
    let mut log = fs::File::create(vm.dir.join("qemu.log")).map_err(|e| e.to_string())?;
    for line in report_once() {
        writeln!(log, "{line}").map_err(|e| e.to_string())?;
    }
    writeln!(log, "accel={}", vm.accel.as_str()).map_err(|e| e.to_string())?;
    writeln!(log, "command: {program} {}", args.join(" ")).map_err(|e| e.to_string())?;
    Ok(log)
}

/// Boots `dir/disk.img` and returns QEMU's exit status (124 or 137 after a
/// timeout, -1 if it was ended by a signal).
pub fn run(vm: &Vm) -> Result<i32, String> {
    let (program, args) = command(vm)?;
    let log = open_log(vm, &program, &args)?;
    let status = Command::new(&program)
        .args(&args)
        .stdin(if vm.serial == Serial::Stdio || vm.monitor { Stdio::inherit() } else { Stdio::null() })
        .stderr(log)
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    Ok(status.code().unwrap_or(-1))
}

/// Boots `dir/disk.img`, waits until the serial log contains `marker`, has
/// QEMU write the screen to `ppm`, and ends the VM. Returns QEMU's exit
/// status: 0 after the capture, 124 or 137 if the marker never came and the
/// time limit ended the VM.
///
/// `vm` must have a time limit, the serial port in a file and the monitor on.
/// The guest is expected to stay up after the marker: it is not booted with
/// `qemu_exit=on`.
pub fn capture_screen(vm: &Vm, marker: &str, ppm: &Path) -> Result<i32, String> {
    let ppm_text = ppm.to_str().ok_or("path is not UTF-8")?;
    let _ = fs::remove_file(ppm);
    after_marker(vm, marker, &format!("screendump {ppm_text}\nquit\n"))
}

/// Starts the VM, waits until `marker` is in the serial log and ends the VM
/// through the monitor (D-W-7). Returns QEMU's exit status: 0 if the harness
/// ended it, the guest's own status if the guest ended first.
pub fn quit_after(vm: &Vm, marker: &str) -> Result<i32, String> {
    after_marker(vm, marker, "quit\n")
}

/// Starts a VM whose monitor reads from the returned child's standard
/// input. `vm` must have a time limit, a serial port that leaves
/// `serial.log` and the monitor on.
pub fn spawn_monitored(vm: &Vm) -> Result<Child, String> {
    if vm.timeout.is_none() || vm.serial == Serial::Stdio || !vm.monitor {
        return Err("this run needs a time limit, a serial log and the monitor".to_string());
    }
    let (program, args) = command(vm)?;
    let log = open_log(vm, &program, &args)?;
    Command::new(&program)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .spawn()
        .map_err(|e| format!("{program}: {e}"))
}

/// Starts the VM and sends `commands` to the monitor once `marker` is in
/// the serial log.
/// True once `marker` is in a complete line of the serial log. The bytes
/// after the last line end are a line the guest is still writing: ending
/// the VM there would cut it, and the test would read half a line.
fn marker_seen(log: &[u8], marker: &[u8]) -> bool {
    crate::follow::whole(log).windows(marker.len()).any(|window| window == marker)
}

fn after_marker(vm: &Vm, marker: &str, commands: &str) -> Result<i32, String> {
    let mut child = spawn_monitored(vm)?;

    let serial_log = vm.dir.join("serial.log");
    let marker = marker.as_bytes();
    loop {
        let seen = fs::read(&serial_log).is_ok_and(|bytes| marker_seen(&bytes, marker));
        if seen {
            // The monitor reads its commands from standard input.
            let mut monitor = child.stdin.take().ok_or("QEMU has no standard input")?;
            monitor.write_all(commands.as_bytes()).map_err(|e| format!("QEMU monitor: {e}"))?;
            break;
        }
        // The time limit, or a guest that ended the VM by itself.
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok(status.code().unwrap_or(-1))
}

#[cfg(test)]
mod tests {
    use super::{Serial, link_args, marker_seen, ports, serial_args};

    #[test]
    fn what_the_guest_writes_goes_to_a_plain_file_also_when_somebody_types() {
        // A socket pushes back when its reader lags, and QEMU then writes
        // bytes twice (docs/records/milestone-3-review.md, section 5). A
        // plain file never pushes back.
        let args = serial_args(Serial::Typed, "/run/serial.log", "/run/serial.in");
        assert_eq!(
            args,
            ["-chardev", "file,id=ser0,path=/run/serial.log,input-path=/run/serial.in", "-serial", "chardev:ser0"]
        );
    }

    #[test]
    fn the_link_is_the_second_serial_port_and_what_the_guest_sends_goes_to_a_plain_file() {
        let link = link_args("/run/link.out", "/run/link.in");
        assert_eq!(
            link,
            ["-chardev", "file,id=link0,path=/run/link.out,input-path=/run/link.in", "-serial", "chardev:link0"]
        );
        // After the first `-serial`, so that the port is COM2. Without a
        // link the machine has the console's port and no other.
        for serial in [Serial::File, Serial::Typed] {
            let console = serial_args(serial, "/run/serial.log", "/run/serial.in");
            let both = ports(serial, "/run/serial.log", "/run/serial.in", Some(("/run/link.out", "/run/link.in")));
            assert_eq!(both, [console.clone(), link.clone()].concat());
            assert_eq!(ports(serial, "/run/serial.log", "/run/serial.in", None), console);
        }
    }

    #[test]
    fn a_marker_counts_only_in_a_line_that_is_complete() {
        // The guest is still writing the line: ending the VM now would cut it.
        assert!(!marker_seen(b"SK:A one\r\nSK:KERNEL:TIMER_OK ticks=1", b"SK:KERNEL:TIMER_OK"));
        assert!(marker_seen(b"SK:A one\r\nSK:KERNEL:TIMER_OK ticks=100\r\n", b"SK:KERNEL:TIMER_OK"));
        assert!(marker_seen(b"SK:KERNEL:PANIC_END\r\nSK:B", b"SK:KERNEL:PANIC_END\r\n"));
        assert!(!marker_seen(b"SK:A one\r\n", b"SK:KERNEL:TIMER_OK"));
    }
}
