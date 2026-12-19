//! Stillkey host tool. Run it as `cargo xtask <command>` through
//! `tools/sk.sh` (WSL) or `tools/sk.ps1` (PowerShell).

mod assist;
mod bootfs;
mod build;
mod check;
mod follow;
mod font;
mod image;
mod inspect;
mod json;
mod link;
mod m2;
mod m3;
mod m4;
mod monitor;
mod png;
mod provider;
mod qemu;
mod screen;
mod script;
mod shell;
mod tests;
mod util;

use std::fs;
use std::process::ExitCode;

use qemu::{Accel, Serial, Vm};

const USAGE: &str = "\
usage: cargo xtask <command>
  setup-check
  build  [--release]
  font
  image  [--release] [--cmdline \"<boot options>\"]
  run    [--release] [--accel kvm|tcg] [--cmdline \"<boot options>\"] [--gui] [--gdb] [--monitor] [--trace]
         [--model scripted:<file>|anthropic]
  test   <m1-unit|m1-repro|m1-screen|m1-boot|m1-panic|m1-pge|m1-reject|m1-serial|m1-stalekey|m1|m2-unit|m2-repro|m2-screen|m2-hello|m2-crash|m2-preempt|m2-prober|m2-kwrite|m2-kexec|m2-badfs|m2|
          m3-unit|m3-grant|m3-dup|m3-prober|m3-brokerkill|m3-brokerloop|m3-table|m3-initexit|m3-shell|m3-frames|m3|
          m4-unit|m4-nokbd|m4-walk|m4-contrast|m4-debug|m4-twogrants|m4-imposter|m4-wbprobe|m4-desktopkill|
          m4-mode|m4-chgrant|m4-link|m4-assist|m4-assist-hostile|m4-assist-nolink|m4|all>
         [--release] [--repeat N] [--accel kvm|tcg] [--timeout SECONDS]
  clean";

#[derive(Default)]
struct Args {
    positional: Vec<String>,
    release: bool,
    accel: Option<Accel>,
    cmdline: Option<String>,
    timeout: Option<u64>,
    repeat: Option<u32>,
    gui: bool,
    gdb: bool,
    monitor: bool,
    trace: bool,
    model: Option<String>,
}

fn parse(raw: &[String]) -> Result<Args, String> {
    let mut args = Args::default();
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| it.next().cloned().ok_or(format!("{flag} needs a value"));
        match arg.as_str() {
            "--release" => args.release = true,
            "--gui" => args.gui = true,
            "--gdb" => args.gdb = true,
            "--monitor" => args.monitor = true,
            "--trace" => args.trace = true,
            "--accel" => args.accel = Some(Accel::parse(&value("--accel")?)?),
            "--cmdline" => args.cmdline = Some(value("--cmdline")?),
            "--model" => args.model = Some(value("--model")?),
            "--timeout" => {
                args.timeout =
                    Some(value("--timeout")?.parse().map_err(|_| "--timeout needs seconds")?)
            }
            "--repeat" => {
                args.repeat = Some(value("--repeat")?.parse().map_err(|_| "--repeat needs a count")?)
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}\n{USAGE}")),
            _ => args.positional.push(arg.clone()),
        }
    }
    Ok(args)
}

fn run_interactive(args: &Args) -> Result<(), String> {
    check::require_present()?;
    let needs_tcg = args.trace || args.gdb;
    if needs_tcg && args.accel == Some(Accel::Kvm) {
        return Err("--trace and --gdb use software emulation; drop --accel kvm".to_string());
    }
    let accel = if needs_tcg { Accel::Tcg } else { args.accel.unwrap_or_else(Accel::default_for_host) };
    if let Some(text) = &args.cmdline {
        image::check_cmdline(text)?;
    }
    // The model's script is read before anything is built.
    let model = match &args.model {
        Some(arg) => Some(link::Model::of(arg)?.core()?),
        None => None,
    };
    let art = build::build(args.release)?;
    let dir = util::cache_dir().join("run");
    image::make(&dir, &art, args.cmdline.as_deref(), true)?;
    let serial = if args.monitor { Serial::File } else { Serial::Stdio };
    if args.gdb {
        println!("QEMU is stopped and waits for: gdb build/artifacts/{}/KERNEL.ELF -x tools/gdb/kernel.gdb", art.profile);
    }
    // With a model the machine has the link, and the bridge answers on it (docs/13 section 9.8).
    let mut bridge = match model {
        Some((core, names)) => {
            let bridge = link::Bridge::start(link::open(&dir)?, core);
            // No walk releases a name here: nothing is held.
            names.iter().for_each(|name| bridge.release(name));
            Some(bridge)
        }
        None => None,
    };
    let status = qemu::run(&Vm {
        dir: &dir,
        accel,
        timeout: None,
        serial,
        gui: args.gui,
        monitor: args.monitor,
        trace: args.trace,
        gdb: args.gdb,
        keyboard: true,
        link: bridge.is_some(),
    })?;
    let ended = bridge.as_mut().map(link::Bridge::end);
    let keep = util::workspace_root().join("build").join("run");
    fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
    for file in ["qemu.log", "serial.log", "link.log"] {
        let _ = fs::copy(dir.join(file), keep.join(file));
    }
    let _ = fs::copy(&art.loader, keep.join("BOOTX64.EFI"));
    let _ = fs::copy(&art.kernel, keep.join("KERNEL.ELF"));
    println!("\nRESULT run accel={} status={status} logs={}", accel.as_str(), keep.display());
    match ended {
        Some(Ok(end)) => println!("RESULT link {end}"),
        Some(Err(why)) => println!("RESULT link failed: {why}"),
        None => {}
    }
    Ok(())
}

fn clean() -> Result<(), String> {
    let root = util::workspace_root();
    for dir in [root.join("build"), root.join("target"), util::cache_dir()] {
        if dir.exists() {
            // The cache directory holds Cargo's build directory, which contains
            // the running xtask binary; on Linux removing it while it runs is fine.
            fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            println!("removed {}", dir.display());
        }
    }
    Ok(())
}

fn dispatch(raw: &[String]) -> Result<(), String> {
    let args = parse(raw)?;
    let command = args.positional.first().map(String::as_str).ok_or(USAGE)?;
    match command {
        "setup-check" => check::setup_check(),
        "build" => build::build(args.release).map(|_| ()),
        "font" => font::generate(),
        "image" => {
            let art = build::build(args.release)?;
            let img = image::make(&util::cache_dir().join("image"), &art, args.cmdline.as_deref(), true)?;
            println!("{}", img.display());
            Ok(())
        }
        "run" => run_interactive(&args),
        "test" => {
            let name = args
                .positional
                .get(1)
                .ok_or_else(|| format!("test needs a name: {}", tests::NAMES))?;
            let accel = args.accel.unwrap_or_else(Accel::default_for_host);
            tests::run(
                name,
                &tests::TestOpts {
                    release: args.release,
                    accel,
                    timeout: args.timeout.unwrap_or_else(|| tests::default_timeout(accel)),
                    repeat: args.repeat.unwrap_or(1).max(1),
                },
            )
        }
        "clean" => clean(),
        other => Err(format!("unknown command {other}\n{USAGE}")),
    }
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&raw) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("xtask: {msg}");
            ExitCode::FAILURE
        }
    }
}
