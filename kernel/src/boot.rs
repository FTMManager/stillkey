//! The boot steps after the Milestone 1 checkpoint (docs/10 section 7), up
//! to the start of `init` (docs/11 section 7). From there the kernel starts
//! nothing by itself.
//!
//! Steps 9 to 12 run on the loader's tables and stack. The rest runs on the
//! kernel's own, where nothing of the first part's stack exists any more.

use alloc::vec::Vec;
use core::slice;

use sk_bootfs::Opened;
use sk_kcore::account::Account;
use sk_kcore::handles::Table;
use sk_kcore::ipc as rules;
use sk_kcore::objects::{Dir, Object};
use sk_kcore::paging::ADDRESS;
use sk_kcore::x86;
use stillkey_abi::rights::{
    DUPLICATE, EXECUTE, GRANT, INSPECT, INSPECT_REGISTERS, LOOKUP, MAP, READ, TRANSFER, WRITE,
};
use stillkey_abi::{HANDLE_PAGE_SLOTS, HandleItem};
use stillkey_bootinfo::{Accepted, DIRECT_MAP_BASE};

use crate::arch::{self, Global};
use crate::{
    console_in, fbcon, fsobj, input, link, log, memory, object, phys, proc, sched, selftest, tables, timer,
    virt,
};

/// The first program, and the only one the kernel starts.
const INIT: &str = "bin/init";

/// What the second part needs from the first. The handoff block itself is
/// loader memory that stays reserved and mapped.
struct Carried {
    info: Accepted<'static>,
    direct_map_regions: u64,
    stack_top: u64,
}

static CARRIED: Global<Option<Carried>> = Global::new(None);

pub fn run(info: &Accepted<'static>) -> ! {
    // ---- Step 9: descriptor tables and a gate for every vector ----
    tables::init(info.header.boot_stack.virt_top);
    log!("SK:KERNEL:ARCH gdt={} idt={} ist={}", x86::GDT_SLOTS, x86::IDT_GATES, x86::IST_STACKS);

    // ---- Step 10: control registers; the 8259 pair remapped and masked ----
    let features = arch::features();
    let cpu = arch::harden(&features);
    if cpu.smap {
        tables::smap_enabled();
    }
    log!(
        "SK:KERNEL:CPU wp={} nxe={} smep={} smap={} x2apic={} tsc_invariant={}",
        u8::from(cpu.wp),
        u8::from(cpu.nxe),
        u8::from(cpu.smep),
        u8::from(cpu.smap),
        u8::from(features.x2apic),
        u8::from(features.tsc_invariant)
    );
    assert!(cpu.wp && cpu.nxe, "write protection and no-execute must be on");
    timer::init_pic();

    // ---- Step 11: the frame allocator ----
    let frames = phys::init(info);
    log!("SK:KERNEL:FRAMES total={} free={} bitmap_pages={}", frames.total, frames.free, frames.bitmap_pages);

    // ---- Step 12: the kernel's own tables and stack ----
    let built = virt::build(info);
    tables::set_kernel_stack(built.stack_top);
    // SAFETY: one processor, interrupts off; set once.
    unsafe {
        *CARRIED.get() = Some(Carried {
            info: *info,
            direct_map_regions: built.direct_map_regions,
            stack_top: built.stack_top,
        });
    }
    // SAFETY: `build` made the tables and mapped the stack. Everything the
    // rest of the boot needs was copied into `CARRIED`; `info` and every
    // other value on the boot stack is not used again.
    unsafe { virt::enter(built.stack_top, on_own_tables) }
}

/// The boot option of debug mode (docs/12 section 9.1).
const DEBUG_REGISTERS: &[u8] = b"debug=registers";

/// Steps 3 and 4 of docs/11 section 7: `init`'s bootstrap channel, holding
/// the one message the kernel ever sends, and `init` itself. The message
/// carries the three handles of Milestone 3, then the keyboard, then the
/// model link, and then the framebuffer, when there is one to hand out
/// (docs/12 section 8.2, docs/13 section 7).
fn start_init(info: &Accepted<'static>) {
    let Some(Opened::File(index)) = fsobj::image().open("", INIT) else {
        panic!("{INIT} is not in BOOTFS.IMG");
    };
    // The far end stays with the kernel for the rest of the boot: `init`
    // never sees its bootstrap channel closed.
    let (near, far) = object::channels().create(0).expect("no memory for the channel of init");

    // The kernel sends as PID 0, which no process has, from a table and an
    // account that exist for this one message.
    let mut table = Table::new(HANDLE_PAGE_SLOTS);
    table.grow().expect("no memory for the kernel's message");
    let mut account = Account::new(1);
    let mut items = [HandleItem::default(); 6];
    let mut count = 0;
    let mut item = |object, rights| {
        let handle = table.insert(object, rights).expect("a table with one page");
        items[count] = HandleItem { handle, rights };
        count += 1;
    };
    item(Object::Dir(Dir::ROOT), LOOKUP | READ | EXECUTE | GRANT | DUPLICATE | TRANSFER);
    // Only a boot in debug mode has a handle that reads the registers of a
    // crash (docs/04 section 6): without the option the right is in no
    // table, and nothing can make it.
    let registers = if crate::has_option(info.cmdline(), DEBUG_REGISTERS) { INSPECT_REGISTERS } else { 0 };
    item(Object::Diag, INSPECT | registers | WRITE | DUPLICATE | TRANSFER);
    item(Object::Console, READ | TRANSFER);
    // There is one also when no controller answered (docs/12 section 8.2).
    item(Object::Input, READ | TRANSFER);
    // As the keyboard: there is one also when no port answered. `init`
    // keeps it and hands on a second handle with less (docs/13 D-A-11).
    item(Object::Link, READ | WRITE | DUPLICATE | TRANSFER);
    if let Some(screen) = memory::init(info.framebuffer()) {
        item(screen, MAP | READ | WRITE | TRANSFER);
    }
    let cmdline = info.cmdline();
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(cmdline.len()).expect("no memory for the kernel's message");
    bytes.extend_from_slice(cmdline);
    rules::write(object::channels(), &mut table, &mut account, far, 0, bytes, &items[..count])
        .expect("the kernel's message to init");

    match proc::spawn(index as u32, near) {
        Ok(pid) => log!("SK:KERNEL:INIT pid={}", pid),
        Err(reason) => {
            log!("SK:KERNEL:SPAWN_REFUSED name=init reason={}", reason);
            panic!("{INIT} cannot be started");
        }
    }
}

extern "C" fn on_own_tables() -> ! {
    // SAFETY: set by `run`; one processor, interrupts off. The reference is
    // to a static and nothing writes it again.
    let carried = unsafe { (*CARRIED.get()).as_ref() }.expect("nothing was carried over");
    let info = &carried.info;
    let root = arch::read_cr3() & ADDRESS;
    assert!(root == virt::kernel_space().root, "not on the kernel's own tables");
    log!(
        "SK:KERNEL:PAGING root={:#x} tables={} direct_map_regions={}",
        root,
        virt::table_pages(),
        carried.direct_map_regions
    );
    let released = virt::release_loader_memory(info);
    log!("SK:KERNEL:FRAMES released={} free={}", released, phys::free_count());
    log!("SK:KERNEL:PAGING_AUDIT pages={} wx=0 user=0", virt::audit());

    // ---- Step 13: the log on the screen, from the next line on ----
    match info.framebuffer().and_then(|screen| fbcon::init(&screen)) {
        Some((cols, rows)) => {
            log!("SK:KERNEL:FBCON on cols={} rows={}", cols, rows);
            fbcon::start();
        }
        None => log!("SK:KERNEL:FBCON off"),
    }

    // ---- Step 14: self-test, if selected ----
    selftest::run(info.cmdline());

    // ---- Step 15: the heap; the kernel half gets its final top level ----
    log!("SK:KERNEL:HEAP base={:#x}", sk_kcore::HEAP_BASE);
    log!("SK:KERNEL:KSPACE sealed tables={}", virt::seal());

    // ---- Steps 16-17: the local APIC and the tick, still masked ----
    let mode = timer::init_apic();
    log!("SK:KERNEL:APIC mode={} lint0=extint", mode);
    timer::init_pit();
    log!("SK:KERNEL:TIMER hz={} clock=ticks", timer::HZ);

    // ---- Step 17a: two kernel threads take turns ----
    sched::init(carried.stack_top);
    log!("SK:KERNEL:SCHED_OK switches={}", sched::self_check());

    // ---- Step 18: BOOTFS.IMG ----
    let Some(range) = info.bootfs() else {
        panic!("the loader handed over no BOOTFS.IMG");
    };
    // SAFETY: the handoff validation showed that the range is one reserved
    // range in loader memory, so the allocator never hands it out and
    // nothing writes to it; the direct map covers it.
    let bytes: &'static [u8] =
        unsafe { slice::from_raw_parts((DIRECT_MAP_BASE + range.base) as *const u8, range.size as usize) };
    let image = match sk_bootfs::parse(bytes) {
        Ok(image) => image,
        Err(reason) => {
            log!("SK:KERNEL:BOOTFS_REJECTED reason={}", reason.as_str());
            panic!("BOOTFS.IMG is refused");
        }
    };
    log!("SK:KERNEL:BOOTFS entries={} bytes={}", image.len(), image.size());

    // ---- Step 19: the image as objects, the process table, and `init` ----
    fsobj::init(image);
    proc::init();
    console_in::init();
    input::init();
    link::init();
    start_init(info);
    selftest::frames(info.cmdline());

    // The mappings made since step 12 obey the same rules.
    virt::audit();

    // ---- Step 20: the tick; this thread becomes the idle thread ----
    timer::start();
    sched::idle()
}
