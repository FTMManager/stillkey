# 12 · Milestone 4, stage 4a specification: the desktop demo

Status: **built; passes its tests** ([11.1](#111-result-2026-12-05)). No person has reviewed it. Written on 2026-11-27 from [03](03-kernel-and-interfaces.md), [04](04-security-and-permissions.md), [05](05-ui-design.md) and the Milestone 4 section of [06](06-milestones.md). It has had the author's own check against those documents (section 13) and one independent review before any code (step 0 of section 11; what it found is in [records/milestone-4a-spec-review.md](records/milestone-4a-spec-review.md)). Choices this document adds are marked **D-K-30 … D-K-35**, **D-S-11**, **D-S-12**, **D-UI-9 … D-UI-12** and **D-W-11 … D-W-14** and are listed in [01 §3](01-overview-and-architecture.md#3-design-decisions). Section 16 lists the ones most open to question. Stage 4b, the assistant, has its own specification later and is not started by anything here.

> **For whoever implements this:** work the steps of section 11 in order, test first. Each step names what it builds, its tests and the command that shows it done. Never run two `cargo xtask test` commands at once. Everything stays in the VM: no physical disk, firmware setting, Secure Boot, BitLocker or Windows boot configuration is touched.

## 1. Outcome

The machine boots to a desktop that `desktop`, a ring-3 program, draws on the framebuffer. A person starts Notes from the launcher with the keyboard. Notes asks for one file, and the request appears as a sheet that only `desktop` can draw and only the keyboard can answer. The Workbench, a second ring-3 program, shows what runs and what each program can reach, revokes a grant, ends an app and shows a crash. An app that imitates the sheet gains nothing.

What is new below the programs: memory that two processes share (`Memory` objects), the keyboard as an `Input` object, and the framebuffer handed to `desktop` as a `Memory` object. Nothing else in the kernel changes shape.

The stage is done when `cargo xtask test m4` passes: the host tests and the eight scenarios of section 10, which together check criteria 1–21 of [06](06-milestones.md#milestone-4-pass-criteria). Criteria marked "review" there are also looked at by a person on the screenshots the run saves.

## 2. Decisions this specification adds

| # | Decision | Alternative | Cost of changing later |
|---|---|---|---|
| D-K-30 | **A `Memory` object is backed when it is made, a megabyte at a time.** `memory_create` gives the object its frames, zeroed, 256 frames at a step, and lets a timer tick pass between two steps. The kernel never zeroes more than 1 MiB with interrupts off, which is the bound `mem_alloc` already has. An object is at most 16 MiB | Zero the whole object in one step (4 MiB for a window: ticks are lost under emulation); or back pages when they are first touched (a second path through the page-fault handler) | One function in the kernel |
| D-K-31 | **A mapping lives in one of 32 fixed places.** `memory_map` maps the whole object at `USER_SHARED_BASE + slot × 128 MiB`, in the first free slot of the caller, and `memory_unmap` takes exactly one mapping away. The page tables of a slot stay and are used again | A free choice of address with a list of ranges | The slot table in `sk-kcore` |
| D-K-32 | **Memory an App makes cannot leave it.** The handle `memory_create` returns carries `TRANSFER` only for a System-class caller. The object is charged to its maker until its last handle and its last mapping are gone, so memory that could travel would outlive the limit of the app that paid for it | Move the charge to whoever holds the object | One line in the kernel, and a rule for charges that move |
| D-K-33 | **The keyboard is a ring of scan-code bytes.** The kernel starts the controller as [03 §5.6](03-kernel-and-interfaces.md#56-input) says, queues what IRQ 1 delivers in a ring of 256 bytes, and `input_read` hands the bytes over like `console_read` does. Decoding, layout and every rule about keys are `desktop`'s. A machine without a controller boots and says `SK:KERNEL:KBD state=absent` | Key events made in the kernel | The decoder would move |
| D-K-34 | **The screen changes hands once.** The kernel's console draws until the framebuffer `Memory` is mapped for the first time, and never again after that except when the kernel stops, on either of its two ways to stop | Hand over when `desktop` starts | One flag |
| D-K-35 | **The kernel tells what the screen is, and sizes `desktop`'s limit by it.** `diag_read` kind 9 gives width, height, stride and pixel format. A program with the `display` flag gets the limit of its table entry, or 8 times the framebuffer's size when that is more ([03 §5.2](03-kernel-and-interfaces.md#52-paging-and-allocation)). A framebuffer above 64 MiB is not handed out | Geometry in the kernel's first message to `init`, passed on by `init` | One record |
| D-S-11 | **`permd` learns from `init` who decides.** Its launch message says whether the far ends of the prompt and grant-admin channels are `shell`'s or `desktop`'s and the Workbench's. The actor in the audit entry follows: `shell`, or `prompt` and `workbench` | Two builds of `permd` | One flag |
| D-S-12 | **A key belongs to whoever got its press.** A release or a repeat goes only to the program that received that key's press, and when what is in front changes, every key that is down belongs to nobody. The Workbench, which covers the top bar, is told about debug mode and shows the marker in its own header | Route every event by what is in front at that moment: an app then sees the release of a key pressed for something else | The routing table in `sk-desk` |
| D-UI-9 | **One keyboard layout, US.** `desktop` knows scan-code set 1 as the controller translates it and the US layout | A layout table chosen by a boot option | A table |
| D-UI-10 | **What a test reads from the screen it reads as text.** `desktop` and the Workbench write one line through `debug_write` for each thing a criterion reads (section 8.7): only while that thing is on the screen, only when the line differs from the last one of its kind, and only after the frame that shows it is on the framebuffer. Each line fits 256 bytes | The harness reads glyphs from screenshots | The harness |
| D-UI-11 | **Stage 1 of the look, at one scale.** Flat fills, the two-stop panel gradient with its dither, 1-bit glyphs and icons, Contrast+. No blending, no wallpaper, no `ui.scale=2`, no reduced-motion mode (nothing moves). The icons are drawn at 8×16, and the key also at 12×24 | Stage 2 of [05 §6](05-ui-design.md#6-building-the-look-in-stages) now | Additive |
| D-UI-12 | **`F9` goes round the apps and passes the Workbench by.** The shelf has a tile for the Workbench, first, and one for every other program with a window, in the order they started. `F9` goes to the next tile of class App, from the launcher to the first, and after the last to the first. `Alt+Tab` is `F9`. The Workbench is reached with `F12`, or `Enter` on its row or tile | `F9` through every tile | The routing table |
| D-W-11 | **The default boot is the desktop.** Without a `test=` option `init` starts `permd`, `desktop` and the Workbench. The serial shell of Milestone 3 is started by `test=m3-shell`, which is no policy in `permd`; the test `m3-shell` and criterion 16 of Milestone 3 use that option. A machine without a usable screen gets the shell too | A boot option that selects the desktop | One row of `init`'s table |
| D-W-12 | **Keys come from QEMU's monitor, and every wait is for a line of the guest.** The harness types with `sendkey` and goes on only when the lines a step names are in the serial log. The input guard is tested by keys that follow, in the same monitor write, the key that makes the sheet appear; QEMU delivers them in order on the guest's clock, so the test does not depend on how fast the host is | Sleeps on the host | The scripts |
| D-W-13 | **`abi_version()` returns 4.** Calls 23, 24, 25 and 28 exist, the object types `Memory` and `Input`, `diag_read` kind 9, a longer grant record, and the messages of section 8.5 | – | – |
| D-W-14 | **`mode=<width>x<height>` asks the loader for a screen mode.** The loader takes that mode when the firmware offers it at 32 bits, and otherwise chooses as without the option. The test `m4-mode` uses it to run the loader's mode change and the desktop at a second size | No way to run the mode change in the VM, whose firmware starts in the preferred mode | One option |

## 3. Files this stage creates or changes

| Path | What |
|---|---|
| `lib/abi/src/lib.rs` | Version 4; call numbers 23–25 and 28; object types 9 and 10; the constants of section 4 |
| `lib/abi/src/msg.rs` | The messages of section 8.5 |
| `lib/abi/src/diag.rs` | `WAIT_INPUT`; kind 9; `revoked_ms` in the grant record |
| `lib/abi/src/keys.rs` (new) | Key codes and modifiers of a key event |
| `lib/abi/src/launcher.rs` (new) | The launcher registry |
| `lib/sk-kcore/src/memory.rs` (new), `objects.rs`, `grants.rs` | Pure: the table of `Memory` objects (frames, references, backing progress) and the 32 mapping slots of a process, with host tests; the two new object kinds; the time of a revocation kept through a release |
| `lib/sk-kcore/src/ps2.rs` (new) | Pure: the start-up of the keyboard controller and the interrupt handler's look at it, over a trait for its two ports, with host tests against a model of the controller |
| `lib/sk-ui/` (new crate, `no_std`, no `unsafe`) | The `ui` library: tokens and themes, a canvas over RGBX8888 bytes, fills, the panel gradient, text in three sizes, icons, the widgets of section 8.8, copy-out to the framebuffer's format |
| `lib/sk-ui/src/fonts.rs` | Generated by `cargo xtask font` from the three Spleen files; checked in |
| `lib/sk-desk/` (new crate, `no_std`, no `unsafe`) | Pure logic of `desktop` and the Workbench: the scan-code decoder, key routing with the reserved keys and the input guard, the launcher and shelf, the queue of requests, the layout, the Workbench's table, panes and confirmations and what it draws, the text copies and their queue |
| `lib/sk-init/` (new crate, `no_std`, no `unsafe`) | Pure logic of `init`: the table of its children, in which a child keeps its place while it is listed and gives it back when it has ended; what `init` waits for of each; which program the Workbench may have ended |
| `kernel/src/memory.rs` (new) | Calls 23, 24 and 28; the framebuffer object |
| `kernel/src/input.rs` (new) | Controller start-up, vector `0x21`, call 25 |
| `kernel/src/{syscall,proc,virt,object,fbcon,log,tables,panic,boot,timer,diag,selftest}.rs` | Dispatch; mappings dropped before an address space is torn down; the limit of a `display` program; the screen changing hands and coming back in `log::banner`; kind 9; `check=frames` for the new paths |
| `user/libstill/src/lib.rs` | Wrappers for the four calls; `Memory` and `Mapping` types that give their handle and mapping back when dropped; a way to write a line that reports "over budget" and does not sleep |
| `user/init/src/main.rs` | The topology of section 9.1; `Start`, `EndProcess`, the launcher entries, `debug=registers`, `ui.contrast=high`; one wait that holds every child; a `Process` handle kept for every child; a child's place given back when it ends |
| `user/permd/src/main.rs` | D-S-11 |
| `user/desktop/` (new) | The compositor, launcher, shelf, top bar, request sheet |
| `user/workbench/` (new) | The graphical inspector |
| `user/samples/notes`, `user/samples/ticker` | A window when one is offered; Notes' keys |
| `user/samples/imposter/` (new) | Section 9.6 |
| `user/probers/memshare/` (new) | The refusals of section 8.4, tried from ring 3 |
| `boot/bootinfo/src/fb.rs`, `boot/loader/src/{gop,main}.rs` | Choice of the graphics mode; `mode=` |
| `bootfs/MANIFEST`, `bootfs/docs/second.txt` | Rows for `desktop`, `workbench`, `imposter` and `memshare`; a second file for Notes |
| `assets/spleen-12x24.bdf`, `assets/spleen-16x32.bdf`, `assets/icons/*.txt` | The two larger sizes (fetched by `tools/fetch-font.sh`, each with its SHA-256 pinned there) and the project's own icons as rows of `.` and `#` |
| `xtask/src/monitor.rs` (new) | `sendkey` and `screendump` through the monitor; steps and their waits |
| `xtask/src/png.rs` (new) | Writes a screenshot as a PNG file (stored blocks: no compression library) |
| `xtask/src/m4.rs` (new) | The scripts and checkers of section 10 |
| `xtask/src/{tests,main,font,screen,shell}.rs` | The tests `m4-unit`, `m4`, `m4-contrast`, `m4-debug`, `m4-twogrants`, `m4-imposter`, `m4-wbprobe`, `m4-desktopkill`, `m4-mode`; the suite `m4`; pixel sampling; the command line of `m3-shell` |
| `tests/m4*.expect` (new); every `tests/m2*.expect` and `tests/m3*.expect` that has the console's line | New; the keyboard's line after the console's; `abi=4` in the two that print it; the command line of `m3-shell` |
| `tools/mutate.py` | The new pure modules and checkers as targets |

## 4. Pinned configuration

Everything of [11 §4](11-milestone-3-spec.md#4-pinned-configuration) holds unless a row here replaces it.

| Item | Value |
|---|---|
| `ABI_VERSION` | 4 |
| Calls | `memory_create` 23, `memory_map` 24, `input_read` 25, `memory_unmap` 28 |
| Object types | `MEMORY` 9, `INPUT` 10 |
| `MEMORY_MAX` | 16 MiB: the largest `Memory` object a program can make |
| `MEMORY_STEP` | 1 MiB: what `memory_create` backs between two ticks |
| `MAPPINGS_MAX` | 32 mappings in one process |
| `USER_SHARED_BASE`, `USER_SHARED_SLOT` | `0x2_0000_0000`; 128 MiB from one slot to the next. The largest thing mapped is the framebuffer, at most `FRAMEBUFFER_MAX`, 64 MiB, so at least 64 MiB below every mapping is never mapped |
| Charge for a `Memory` | 4096 + 8 bytes for each page, and 256 bytes for the object, against its maker, in the counter of kernel memory (`kernel_kib`) |
| `MAP_READ`, `MAP_WRITE` | 1, 2. `memory_map` takes 1 (read-only) or 3 (read and write) |
| `INPUT_RING` | 256 bytes |
| Keyboard | IRQ 1, vector `0x21`; master mask `0xEC` when the controller answered, `0xEE` when not. A wait for the controller is 2000 looks at its status port, a tenth of a millisecond apart by the counter of the 8254: a fifth of a second |
| `WAIT_INPUT` | 5: the wait reason of `input_read`. `memory_create` waits with the reason of `sleep` |
| Guard | 500 ms from the frame that shows a sheet |
| Result strip | 4 s |
| Polling | `desktop` reads `Diag` once a second, and at once after an event of its own. The Workbench does the same while it is in front |
| `desktop` in `bootfs/MANIFEST` | `system`, 64 MiB, `critical,display` |
| `workbench`; `imposter`, `memshare` | `system`, default limit, no flag; `app`, default limit, no flag |
| Fonts | Spleen 2.2.0 at 8×16, 12×24 and 16×32: the ASCII range `0x20`–`0x7E`, and U+00B7, U+2013, U+25CF and U+00D7 |
| Surface format | 1 = RGBX8888: four bytes a pixel, red first; the stride is the width times 4 |
| Screen | The mode the loader chose (section 8.3). Every test but `m4-mode` runs at 1280×800. Smaller than 1024×720, `desktop` fills the screen with `void`, draws the one line "This screen is too small for the desktop", and writes `SK:DESKTOP:TOO_SMALL mode=<w>x<h>`. It is then not ready: it writes no other line, reads no key, answers nobody, and keeps what `init` sends. The second boot of `m4-mode` runs this at 800×600 |
| Limits met by the desktop | 16 objects in one wait, and neither `init` nor `desktop` waits in parts, which would be polling: `init` waits on one thing for each child (its channel while that is open, then its process), on `permd`'s process and on the process-control channel, so it listens to 14 children at a time; `desktop` waits on the `Input`, the control channel, the prompt channel and 13 window channels. A `Start` that finds `init`'s table full is answered with `NO_MEMORY`. 64 processes in one boot (D-K-17), after which every start is refused |
| Time limit of a run | 60 s under KVM and 240 s under TCG as before. Step C measured a frame under TCG, 30 ms, and the two numbers stay |

## 5. Build and the boot filesystem

- `bootfs/MANIFEST` gains `bin/desktop`, `bin/workbench`, `bin/imposter`, `bin/memshare` and `docs/second.txt`. The count of entries and the digest that `m3-unit` pins move with them.
- **The launcher registry** is a table in `stillkey_abi::launcher`, in this order: Notes, Ticker, Faulter, Workbench, Imposter. A row has the image path, the display name, a one-line description, the class, the requests the program declares (text, for the launcher's details) and whether the launcher lists it. The first four are listed; Imposter is not. The descriptions are "Shows one text file", "Counts once a second", "Crashes on purpose" and "See what apps do and reach". A host test holds the display names and classes in `bootfs/MANIFEST` to this table. A program's **registry id** stays what it is in Milestone 3: the place of its entry in the image, which `init` reads with `file_stat`.
- `cargo xtask font` also writes `lib/sk-ui/src/fonts.rs`. A glyph is rows of bits, the leftmost pixel in the highest bit; a character without a glyph draws as `?`.
- An icon is a text file in `assets/icons`, `.` for off and `#` for on, 8 columns by 16 rows (the key also 12 by 24). `lib/sk-ui/build.rs` turns them into tables and refuses a file of another shape. The icons: key, key with slash, key outline, shield, warning triangle, square, barred circle.
- User programs stay without floating point and SSE. All drawing is integer arithmetic.

## 6. VM launch and how a run is driven

The command is that of [07 §6](07-milestone-1-spec.md) with the monitor on standard input, as `m3-shell` has it, and the serial port in a file. QEMU's `-device VGA` under OVMF gives 1280×800, 32 bits, blue first (`SK:LOADER:GOP mode=1280x800 stride=1280 format=bgrx` in every log since Milestone 1).

A script is a list of **steps**. A step sends keys, or none, and then waits for lines.

- **A key** is `sendkey <name> 20`: down, 20 ms, up. The keys of one step are written to the monitor in one go and are delivered in that order.
- **The mark** of a step is the end of the serial log at the moment its keys are written. Every line the step waits for is looked for from the mark onwards. The lines of one step may come in any order: they have different writers, and nothing fixes which of two programs runs first. Where an order matters the script says "then", which is a new step without keys.
- **A line matches** from its first column. A kernel line or an `AUDIT` line is matched as it stands. A line of a program is matched only as the text of the kernel's `SK:APP:OUT` line for the PID that the program's `SK:KERNEL:SPAWN` line gave, and for `desktop` and the Workbench only when that line said class System. Text that an app prints can therefore neither satisfy a wait nor fail a check on kernel lines.
- **A wait** that does not end in the run's time limit fails the run and names the lines still missing.
- **A check that something is absent** names its range, from one matched line to another or the whole log, and is made when the run has ended.
- **A screenshot** is `screendump` to a PPM file, taken only after a line that says the frame is on the framebuffer (section 8.7), then read back, checked where the script says, and saved as `build/<scenario>/<nn>-<name>.png`. A colour named in a pixel check is the token's value in the theme of the run; `xtask` takes it, and every rectangle it samples, from `sk_ui` and `sk_desk`.
- A scenario ends with `quit`, so QEMU's status is 0. The boot of `m4-desktopkill` with `qemu_exit=on` ends by itself, with status 37.
- Every `tests/m4*.expect` but that of `m4-desktopkill` forbids `PANIC`, `SK:PERMD:POLICY`, `SK:APP:DROPPED` and `COPIES lost`: a text copy that was dropped is a criterion that was not read.

## 7. Boot behaviour and serial output

New lines of the kernel, in the order they can appear:

| Line | When |
|---|---|
| `SK:KERNEL:KBD state=ready irq=1 vector=0x21` or `SK:KERNEL:KBD state=absent` | After the console, in every boot |
| `SK:KERNEL:FB owner=kernel reason=<none\|too-large>` | In place of the framebuffer object, when the loader passed no framebuffer or one above 64 MiB |
| `SK:KERNEL:FB owner=user pid=<n>` | The first `memory_map` of the framebuffer; the kernel's console is silent on the screen from here |

Every line of Milestone 3 stays. `SK:KERNEL:SPAWN` lines of the desktop boot: `init` 1, `permd` 2, `desktop` 3, `workbench` 4, then what the scenario or the person starts. `init` prints `SK:INIT:NO_SCREEN` when it starts the shell for want of a screen.

## 8. Interfaces

### 8.1 `Memory` objects

A `Memory` object is a run of whole pages with a count of references: one for every handle and one for every mapping. Its frames are freed when the count reaches zero, and not before. A process that ends gives up its mappings first, each as `memory_unmap` would, and only then is its address space torn down, so that no frame of a `Memory` object is freed as part of an address space.

- **Rights.** The maker's handle carries `MAP`, `READ`, `WRITE` and `DUPLICATE`, and `TRANSFER` when the maker is of class System (D-K-32).
- **Charge.** The whole object is charged to its maker when it is made, at the figure of section 4, and the charge is given back when the object is freed, if the maker still lives. A mapping costs the mapper its page tables and nothing else. `shared_pages` of a process counts the pages it has mapped, whoever paid; it is shown and not charged.
- **The framebuffer** is a `Memory` object over the device's range. It has no maker, is charged to nobody, is never zeroed and never freed. Its one handle goes to `init` in the kernel's first message, with `MAP`, `READ`, `WRITE` and `TRANSFER`; `init` sends it to `desktop` with `MAP`, `READ` and `WRITE`. Without a framebuffer, or with one above 64 MiB, there is no such object and no such handle (section 7).

### 8.2 The keyboard

The start-up sequence is the six steps of [03 §5.6](03-kernel-and-interfaces.md#56-input). Each wait for the controller is a loop with a fixed number of tries, 2000, and between two tries the kernel lets a tenth of a millisecond pass, measured on the counter of the 8254, so a wait is the same fifth of a second under KVM, under software emulation and on a real machine. A step that gets no answer ends the sequence, leaves IRQ 1 masked and prints `state=absent`. Where the keyboard's acknowledgement is waited for, a byte that is not `0xFA` is passed over, 16 at most: a key that was on its way when the keyboard was told to stop. The handler reads the status port; with bit 0 clear it returns; otherwise it reads port `0x60` and drops the byte when bit 5 was set. A byte that finds the ring full is dropped. It takes one byte an interrupt and ends the interrupt on every path.

There is always one `Input` object, also when the controller is absent. Its handle goes to `init` in the kernel's first message with `READ` and `TRANSFER`, and from `init` to `desktop` with `READ`. It signals *readable* while the ring holds a byte.

The kernel's first message carries its handles in this order: the three of Milestone 3, then the `Input`, then the framebuffer when there is one.

### 8.3 The screen

- **Mode.** A mode can be taken when it has 32 bits and a linear framebuffer, scan lines that hold its width, and a framebuffer of at most 64 MiB, counted as scan line × height × 4 bytes. Of the modes that can be taken, the loader takes the size `mode=` names, when the option is given and that size is offered; otherwise 1280×800 when offered; and otherwise the one with the most pixels. Of two modes that are alike in this it takes the one the firmware is in, and else the first in the firmware's order. The option is the first word of the command line that begins with `mode=`; when that word does not name two decimal numbers above zero with an `x` between them, the option is as not given. The choice is a pure function over the list of modes, tested on the host (`stillkey_bootinfo::mode`). The loader calls `SetMode` only when the choice is not the mode the firmware is in, which it finds by size, scan line and format, and when it has set a mode it writes `SK:LOADER:GOP_SET mode=<w>x<h>`. In the VM that happens in `m4-mode` only: the expect file of every other boot forbids the line. A mode the firmware refuses costs the line `SK:LOADER:GOP_REFUSED mode=<w>x<h> status=<hex>`, and the boot goes on in the mode the firmware is in then.
- **Hand-over (D-K-34).** Until the first `memory_map` of the framebuffer object the kernel's console draws as in Milestone 2. From then on the kernel writes to the serial port only.
- **Taking it back.** `log::banner`, which both of the kernel's ways to stop call before they print, takes the screen back: it repaints what `fbcon::init` painted, the band included, and starts the console at its first row. The screen then shows the lines from `SK:KERNEL:PANIC_BEGIN` to `SK:KERNEL:PANIC_END` and nothing else.
- `desktop` draws into a back buffer of its own in RGBX8888, a `Memory` object it makes and maps, and copies changed rectangles to the framebuffer, converting to its channel order and honouring its stride.

### 8.4 System calls 23, 24, 25 and 28

The checks of a call run in the order of [04 §3](04-security-and-permissions.md#3-objects-handles-and-rights): the value is in the caller's table, the type is right, the right is there, then the arguments.

| # | Call | Result | Failures |
|---|---|---|---|
| 23 | `memory_create(len)` | A handle to a zeroed object of `len` bytes rounded up to whole pages | `INVALID_ARGS`: `len` is 0 or above `MEMORY_MAX`. `NO_MEMORY`: the caller's limit, its handle table, or the machine's frames; then nothing is left behind |
| 24 | `memory_map(h, flags)` | The address of the mapping, which covers the whole object | `WRONG_TYPE`. `INVALID_ARGS`: `flags` is neither 1 nor 3. `ACCESS_DENIED`: no `MAP`; no `READ`; flags 3 without `WRITE`. `NO_MEMORY`: all 32 slots are in use, or no frame for a page table; then nothing is mapped |
| 25 | `input_read(input, buf, cap)` | 1 to min(`cap`, 256) bytes in the order they arrived; the call waits while there is none | `WRONG_TYPE`; `ACCESS_DENIED` without `READ`; `INVALID_ARGS` for `cap` 0 or a buffer the caller cannot write |
| 28 | `memory_unmap(addr, len)` | 0; the mapping is gone and its slot is free | `INVALID_ARGS` unless `addr` and `len` are exactly one mapping `memory_map` made |

- `memory_create` enters the object in the caller's table before it backs it, and looks the handle up again after every wait, so a process that is ended in the middle leaves nothing behind. It backs at most `MEMORY_STEP` and then waits for the next tick (D-K-30). When the machine runs out of frames it closes the handle, which frees what was backed, and returns `NO_MEMORY`. An object that is not yet whole cannot be mapped (`INVALID_ARGS`); only its maker can hold its handle, and its maker is inside the call.
- A mapping is never executable. Pages of a mapping made with flags 1 are read-only.
- `memory_map` of an object the caller has mapped already makes a second mapping in another slot.
- Closing the handle does not unmap. A mapping keeps the object alive.

### 8.5 Messages

Added to `stillkey_abi::msg`, in the form of [11 §8.11](11-milestone-3-spec.md#811-messages-between-programs): the type in four bytes, then the fields, each a `u32` in little-endian order unless the table says `u64`. A message with a byte too few or too many is refused by the decoder.

| Type | Message | From → to | Fields; handles |
|---|---|---|---|
| 6 | `Start` | `desktop` → `init` | registry id |
| 7 | `StartFailed` | `init` → `desktop` | registry id, status |
| 8 | `Entry` | `init` → `desktop` | registry id, row in the launcher registry; one for each row whose image is in the boot filesystem, sent before any `NewClient` |
| 9 | `Ready` | `desktop` → `init` | – ; sent once, after the first frame |
| 40 | `CreateSurface` | app → `desktop` | – |
| 41 | `Surface` | `desktop` → app | width, height, stride in bytes, format, contrast (0 or 1); one handle, the `Memory`, with `MAP`, `READ` and `WRITE`. All fields 0 and no handle: there is no surface |
| 42 | `Present` | app → `desktop` | x, y, width, height, sequence number |
| 43 | `Key` | `desktop` → one program | key, modifiers, state (1 down, 0 up, 2 repeat), flags (0 in this stage; bit 0 is kept for "injected" in stage 4b) |
| 44 | `Theme` | `desktop` → every program with a surface | contrast (0 or 1) |
| 45 | `Leave` | Workbench → `desktop` | – ; "show what was in front before me" |
| 46 | `Front` | `desktop` → Workbench | PID (`u64`) of the program that was in front when the Workbench was put in front, or 0 |
| 47 | `Covered` | `desktop` → Workbench | – ; the Workbench is no longer in front |
| 50 | `EndProcess` | Workbench → `init` | PID (`u64`) |
| 51 | `EndResult` | `init` → Workbench | PID (`u64`), status |

- `Launch.flags` gains `LAUNCH_WINDOW` (2: a window channel follows the request channel in the handles), `LAUNCH_DESKTOP` (4: for `permd`, D-S-11), `LAUNCH_CONTRAST` (8), `LAUNCH_DEBUG` (16: `debug=registers` was given) and `LAUNCH_PROBE` (32: the Workbench's probe switch). `Launch.scenario` gains `SCENARIO_M4` 16, `SCENARIO_M4_TWOGRANTS` 17, `SCENARIO_M4_IMPOSTER` 18, `SCENARIO_M4_WBPROBE` 19, `SCENARIO_M4_DESKTOPKILL` 20, `SCENARIO_M4_CONTRAST` 21, `SCENARIO_M4_DEBUG` 22 and `SCENARIO_M4_MODE` 23.
- **Handles of a `Launch`**, in this order. `desktop`: the framebuffer `Memory`, the `Input`, a `Diag` with `INSPECT`, the deciding end of the prompt channel. The Workbench: its window channel, a `Diag`, the grant-admin channel, the process-control channel. An app: its request channel, its window channel.
- `Start` is the message [03 §5.8](03-kernel-and-interfaces.md#58-user-space-message-sets) calls *launch*; the name `Launch` is taken by the message `init` sends a program it starts. `init` answers `Start` by starting the program and sending `NewClient` with the server end of the new window channel to `desktop`, as it does with the request channel and `permd`. It answers `StartFailed` with `ACCESS_DENIED` for a registry id that is not in the launcher registry, is not listed, or is of class System, and with the status of the failure when the kernel refuses the start; a full table of children is `NO_MEMORY`. A child that has ended gives its place in that table back.
- `desktop` knows which registry id is the Workbench from its `Entry`, so the `NewClient` with that id is the Workbench's window. `desktop` serves 13 window channels at a time: with the keyboard, `init` and the prompt they fill the 16 places of one `wait_many`. It closes the serving end of a fourteenth, and that program runs without a window.
- `init` honours `EndProcess` only for a process it started whose class is App; it calls `process_kill` with the actor `workbench`. Anything else is `ACCESS_DENIED` in `EndResult`.
- A surface belongs to `desktop`: it makes it at the size it chose (the app area for an app, the whole screen for the Workbench), maps it read-only for itself and sends the handle. An app that never sends `CreateSurface` has no surface, and its area shows the desktop's ground. A program is made one surface: a second `CreateSurface` from it is ignored, whatever became of the first. When `desktop` cannot make or map the surface it answers with the empty `Surface` and shows the strip `kind=failed`. When it made the surface and could not send it, the surface ends there, the strip is the same, and the program is made no other: one that could ask again could keep `desktop` making surfaces.
- `Present` says which rectangle changed. `desktop` clips it to the surface; a rectangle that lies outside is ignored. The sequence number is the program's own and comes back in a text copy (section 8.7).
- The prompt, grant-admin and request messages are those of Milestone 3, unchanged.

### 8.6 Keys

`desktop` decodes scan-code set 1, with the `0xE0` prefix for the extended keys, into key events. A key is its ASCII character under the US layout for the keys that have one (with Shift applied; Space is `0x20`), or one of the codes below, from `stillkey_abi::keys`. The modifiers are bits: Shift 1, Ctrl 2, Alt 4. A down event for a key that is already down is a repeat. Bytes that are no key the table knows are dropped, among them the made-up shifts `E0 2A`, `E0 AA`, `E0 36` and `E0 B6` and the `E1` sequence of Pause. A command written as a letter (`R`, `K`, `C`, `S`, `A`) is that key with or without Shift.

| Key | Code | Key | Code |
|---|---|---|---|
| `Enter` | `0x100` | `Up`, `Down`, `Left`, `Right` | `0x110`–`0x113` |
| `Esc` | `0x101` | `Home`, `End` | `0x114`, `0x115` |
| `Tab` | `0x102` | `PageUp`, `PageDown` | `0x116`, `0x117` |
| `Backspace` | `0x103` | `F1` … `F12` | `0x120`–`0x12B` |
| `Delete` | `0x104` | | |

Routing, in this order, for every key event:

1. **Reserved keys.** `F9`, `F11` and `F12`, with any modifiers, and `Tab` with Alt, are consumed in every state: no program ever gets a down, a repeat or an up of them. They act on a first down only. `F12` with Ctrl switches Contrast+; `F12` otherwise puts the Workbench in front. `F11` puts the launcher in front, and `F9` or `Alt+Tab` the next app (D-UI-12); these two do nothing while a sheet is open.
2. **A sheet is open:** the event goes to the sheet and nowhere else, under the guard of section 9.3.
3. **The launcher is in front:** the launcher's and the shelf's keys ([05 §3.1](05-ui-design.md#31-desktop-and-app-launcher)).
4. **Otherwise** a down goes to the program in front as a `Key` message, and `desktop` notes that this program has the key. A program that does not read its channel loses events when the channel is full; `desktop` never waits for it.

An up or a repeat goes only to the program noted for that key, and to nobody when there is none (D-S-12). When what is in front changes, or a sheet appears, the notes of all keys that are down are cleared.

### 8.7 Text copies

Each line is the text of one `debug_write` and reaches the log as an `SK:APP:OUT` line of its writer (section 6 says how a test matches it). Names are process names (`notes`), which have no spaces; `-` stands for "none".

**When a line is written.** Only while the thing it describes is on the screen; only when it differs from the line of its kind written last (for `ROW`, of that row; for `GRANT`, of that place among the grants the detail pane shows, which are at most eight; for `WAITING`, of that place among the first four requests of the selected process; for `MORE`, of that line); and only after the frame that shows it has been copied to the framebuffer. With the Workbench in front, the launcher, the top bar and the strip are not on the screen, and `desktop` writes no `ROW`, `LAUNCHER`, `BAR` or `STRIP` line; when they return, `ROW`, `LAUNCHER` and `BAR` are each compared with their last line as always. `FRONT`, `PROMPT`, `SHEET`, `GUARD`, `CLOSED`, `SHOWN` and `THEME` report events and are always written. `STRIP` reports events of what the screen shows: a strip has its line once, with the first frame that shows it, also when it reads as the strip before it did; and when a frame shows no strip after one that had its line, the `kind=none` line says so. A strip that came and went under the Workbench has no line. The lines of one frame are written in the order of the tables below; a `GUARD` line belongs to no frame and is written when the guard begins and when it ends.

**The queue.** `desktop` and the Workbench never sleep for their output budget. Each keeps its lines in a queue of 64, in order, and writes in each second what `libstill`'s budget (2048 bytes) allows; the rest follows in the next. A `SHOWN` line that still waits is replaced by a newer one for the same program, so an app that presents without end fills nothing. A line that finds the queue full is counted, and `SK:DESKTOP:COPIES lost=<n>` (or `SK:WORKBENCH:COPIES lost=<n>`) is written when there is room again; a run that has such a line fails.

`desktop`:

| Line | Says |
|---|---|
| `SK:DESKTOP:READY mode=<w>x<h> theme=<normal\|contrast> debug=<0\|1>` | The first frame is on the screen. Written once, before every other line |
| `SK:DESKTOP:ROW i=<n> id=<registry id> name=<s> access=<none\|files:<n>\|system> state=<stopped\|starting\|running\|asks\|crashed>` | One row of the launcher as it is drawn, so only rows the filter leaves |
| `SK:DESKTOP:LAUNCHER rows=<n> sel=<i> focus=<list\|shelf> details=<0\|1> filter=<number of characters typed>` | The launcher, after its rows |
| `SK:DESKTOP:FRONT view=<launcher\|app\|workbench> pid=<n> name=<s>` | What is in front (`pid=0 name=-` for the launcher) |
| `SK:DESKTOP:BAR band=<normal\|trusted> running=<n> grants=<n> crashes=<n> asking=<n> debug=<0\|1> app=<name or ->` | The top bar. `running` is the number of programs with a tile that have not crashed; `app` is the asking app of a trusted band |
| `SK:DESKTOP:CLOSED request=<id> how=<allow\|deny\|cancel\|covered>` | The sheet left the screen. In the frame in which another sheet takes its place this line comes first |
| `SK:DESKTOP:PROMPT app=<name> path=<path> action=<word>` | A sheet is on the screen; written every time one is shown. The form is pinned by [06](06-milestones.md#milestone-4-pass-criteria) |
| `SK:DESKTOP:SHEET request=<id> pid=<n> x=<n> y=<n> w=<n> h=<n> focus=<deny\|allow>` | The open sheet's rectangle and focus |
| `SK:DESKTOP:GUARD request=<id> state=on` and `… state=off dropped=<n>` | The guard began; the guard ended, and how many key-down events the sheet dropped since it appeared, those found waiting included |
| `SK:DESKTOP:STRIP kind=<allowed\|denied\|no-file\|failed\|start-failed\|none> app=<name or -> path=<path or ->` | The result strip that a frame shows for the first time; `kind=none app=- path=-` when the strip that had its line is shown no longer |
| `SK:DESKTOP:SHOWN pid=<n> seq=<n>` | The newest `Present` of the program in front that is on the framebuffer has that sequence number. A test accepts a number equal to or above the one it waits for |
| `SK:DESKTOP:THEME theme=<normal\|contrast>` | Contrast+ was switched |

The Workbench writes its lines only while it is in front. Each time it comes to the front (`Front`) it forgets what it wrote before, so `HEADER`, `VIEW` and every `GRANT`, `MORE` and `WAITING` line of the selected process are written anew. `seq` is the sequence number of the `Present` that shows the line. A line that still waited for its budget when the Workbench was covered is written within the second after. `REVOKE`, `END` and `FAILED` report events: they have no `seq` and are written when they happen, `FAILED` like `PROBE` whether or not the Workbench is in front.

| Line | Says |
|---|---|
| `SK:WORKBENCH:HEADER seq=<n> processes=<n> grants=<n> crashes=<n> asking=<n> debug=<0\|1>` | The header's counts and the debug marker |
| `SK:WORKBENCH:VIEW seq=<n> pid=<n> name=<s> state=<Running\|Asks\|Crashed\|Exited\|Ended> access=<none\|files:<n>\|system> focus=<table\|grants\|crashes\|revoke\|end\|crash\|find> button=<none\|confirm\|keep>` | The selected row, where the keys go, and the focused button of an open confirmation |
| `SK:WORKBENCH:GRANT seq=<n> pid=<n> grant=<id> state=<Active\|Revoked\|Released> revoked=<0\|1> focused=<0\|1> action=<word> path=<path>` | One grant of the selected process that the detail pane shows. `revoked=1`: its record has a time of revocation. The pane shows the grants that fit, at most eight, the one the keys are on among them |
| `SK:WORKBENCH:MORE seq=<n> pid=<n> grants=<n>` | How many grants of the selected process the detail pane does not show, as its line "n more" says. Not written while the pane shows them all, and not under an open crash sheet |
| `SK:WORKBENCH:WAITING seq=<n> pid=<n> request=<id> action=read path=<path>` | A request of the selected process that waits for an answer |
| `SK:WORKBENCH:CRASH seq=<n> pid=<n> name=<s> vector=<n> addr=<hex> rip=<hex> offset=<hex> registers=<hidden\|shown>` | An open crash sheet, each time it opens. `shown` when the sheet has its Registers section and the kernel gave the registers for it, `hidden` in every other case. No register value is ever in it |
| `SK:WORKBENCH:REVOKE grant=<id> status=<NAME>` | The answer to a revoke: `permd`'s status, `TIMED_OUT` when none came within two seconds, `PEER_CLOSED` without a channel to `permd` |
| `SK:WORKBENCH:END pid=<n> status=<NAME>` | The answer to an end, from `init`, in the same way |
| `SK:WORKBENCH:FAILED step=surface status=<NAME>` | The Workbench has no surface to draw in |
| `SK:WORKBENCH:PROBE ok=<n> tried=<n> registers=<denied\|read\|none>` | The probe of section 9.5; written whether or not the Workbench is in front |

To take a screenshot of a program's frame the harness waits, in one step, for the program's line with its `seq` and for `SK:DESKTOP:SHOWN` of that PID with that number or a higher one. A step that names a line of the Workbench gives its kind and what follows the `seq`; the harness takes the number from the line it finds and wants `SHOWN` of the Workbench's PID with that number or a higher one, at or after the step's start, in either order.

### 8.8 Pure modules and their tests

Everything a criterion rests on that is not a system call is in a crate that the host can test.

| Module | Holds | Host tests show, among others |
|---|---|---|
| `sk_kcore::memory` | Objects and slots | A reference from a mapping keeps the frames; the 33rd mapping is refused; backing stops at the step and goes on; a partly backed object frees exactly what it has and cannot be mapped |
| `sk_kcore::ps2` | The controller's start-up and the handler's look | A bus that reads `0xFF` is given up after one wait and never written; each of the keyboard's four bytes left unacknowledged ends the start there; the order of the commands, and the configuration byte from several starting values; an answer at the last try and one after it; a byte of the auxiliary device is read and thrown away |
| `sk_ui` | Section 3 | Each token's bytes in both themes; a glyph and an icon pixel by pixel; nothing is drawn outside the clip; the gradient's first and last rows; copy-out to BGRX with a stride wider than the picture; the dim table (`(v × 45 + 50) / 100`) |
| `sk_desk::keys` | The decoder | Extended keys, both Shifts, a repeat, an up without a down, an unknown byte, the made-up shifts, the Pause sequence, `Ctrl+Shift+X` |
| `sk_desk::route` | Section 8.6 and the guard | Criteria 3, 12 and 13 as sequences of events with times: nothing reaches an app while a sheet is open; `F9`, `F11`, `F12` and `Alt+Tab` reach no program in any state or with any modifier, and a held one acts once; a key typed before the guard ended does nothing and is counted; a key whose press was dropped does nothing until it has been released; a repeat does nothing on a sheet; the release of a key reaches only the program that got its press, also across `F9`, `Leave` and a sheet |
| `sk_desk::prompt` | The queue of requests | One sheet at a time; a request of an app that is not in front waits; `Cancel` closes; focus is on Deny whenever a sheet appears; new prompt channels close the sheet and empty the queue |
| `sk_desk::launcher` | Rows, filter, selection, details, shelf | An unlisted program is no row; `Enter` on a running app switches and does not start, on a starting one does nothing, on a crashed one starts it, on the Workbench's row is `F12`; the order of tiles; where `F9` goes from each place |
| `sk_desk::layout` | Every rectangle, from the screen's size | The figures of [05](05-ui-design.md) at 1280×800; nothing overlaps or leaves the screen at 1024×768 |
| `sk_desk::bench` | The Workbench's model | The revoke flow of criterion 10; no revoke and no end for a System row; a request cannot be answered; the state words of [05 §2.4](05-ui-design.md#24-state-vocabulary); nothing is written while covered, everything again on `Front`; the entries of the two audit rings come ring after ring and the six with the highest numbers are kept, newest first |
| `sk_desk::bench_view` | What the Workbench draws, from the model and the layout | Every part fills its rectangle on every screen, and nothing is drawn outside the clip; a state is a glyph and a word, never a colour alone; the Revoke control is there only for a grant that can be taken back; a path is never cut; a question has its acting button on the left; the crash sheet has registers only when they are shown; the line of keys offers only what can be done |
| `sk_desk::copies` | The queue of section 8.7 | The budget; the order; `SHOWN` replaced; a full queue counted |
| `sk_init` | The table of `init`'s children | One wait holds every child and the two things beside them; a child keeps its place and gives it back once; a full table takes no more until a child has ended; only an App that `init` started may be ended, also one that closed its channel and lives on; a child that has ended is named by no PID |
| `stillkey_abi::msg`, `keys`, `launcher` | Encodings | Every message round-trips; a byte too few or too many is refused |

### 8.9 `Diag` additions

- **Kind 9, the screen** (`INSPECT`): one record of 24 bytes: width, height, stride in bytes, format (1 = RGBX, 2 = BGRX), each a `u32`, and the size in bytes as a `u64`. Without a framebuffer object the call returns no record.
- **The grant record** gains `revoked_ms`, a `u64` after `ended_ms`: when the grant was revoked, 0 if it never was. A release keeps it. The record is 176 bytes.
- The handle counts of kind 8 have places for the two new object types.

## 9. Programs

### 9.1 `init` and who is started

| Command line (besides `qemu_exit=on`) | `init` starts | Tests |
|---|---|---|
| `stop=m1 …`, `test=kwrite_text`, `test=kexec_data` | Nothing: the kernel stops first | `m1-*`, `m2-kwrite`, `m2-kexec` |
| `test=m2`, `m2-hello`, `m2-preempt`, `m2-prober`, `m3-table`, `m3-initexit`, and `test=m2-hello check=frames` | As in Milestone 3 (`m2-prober` also starts `memshare`) | The tests of those names, `m3-frames` |
| `test=m3`, `m3-dup`, `m3-prober`, `m3-brokerkill`, `m3-brokerloop` | As in Milestone 3: `permd`, `shell`, the samples | The tests of those names |
| `test=m3-shell` (D-W-11) | `permd`, `shell`, `ticker`, `notes`: what a boot without `test=` started in Milestone 3 | `m3-shell` |
| none, or `test=m4`, `m4-contrast`, `m4-debug`, `m4-twogrants`, `m4-mode` | `permd`, `desktop`, `workbench`; then what `desktop` asks for | The tests of those names; `cargo xtask run` |
| `test=m4-imposter` | The same; when `Ready` arrives, `imposter` | `m4-imposter` |
| `test=m4-wbprobe` | The same with the Workbench's probe switch; when `Ready` arrives, `faulter` | `m4-wbprobe` |
| `test=m4-desktopkill` | The same; when `Ready` arrives it ends `desktop` with the actor `init` | `m4-desktopkill` |

`ui.contrast=high` and `debug=registers` are options of their own, in any of the desktop rows; `m4-contrast` passes the first and `m4-debug` the second. An option is a whole word of the command line. `init` reads the first. It does not read the second: the kernel does, and gives the `Diag` of its first message the right `INSPECT_REGISTERS` under it and never else. `init` learns of debug mode by making a second handle with that right, which the kernel does only of a handle that has it, so the marker on the screen and the right to read registers cannot differ. In a boot without the option that one call is refused. Without a framebuffer handle `init` prints `SK:INIT:NO_SCREEN` and starts the row of `test=m3-shell`, whatever the row asked for.

In the desktop topology:

- `permd` gets what it got in Milestone 3, and `LAUNCH_DESKTOP`.
- `desktop` gets the handles of section 8.5, `LAUNCH_CONTRAST` under `ui.contrast=high` and `LAUNCH_DEBUG` when the kernel gave the right to read registers, then the `Entry` messages, then a `NewClient` with a window channel for every program that has one. `init` starts the Workbench right after `desktop`, and `desktop` draws its first frame when it has the `Entry` messages and the Workbench's `NewClient`, or the `StartFailed` that `init` sends when the Workbench did not start.
- The Workbench gets a window channel, a `Diag` with `INSPECT` (and `INSPECT_REGISTERS` only under `debug=registers`), the grant-admin channel to `permd`, a process-control channel to `init`, and `LAUNCH_CONTRAST` and `LAUNCH_DEBUG` as `desktop` does. It gets no request channel.
- An app gets its request channel and its window channel (`LAUNCH_WINDOW`), and nothing else: `handles=1` on its `SPAWN` line as before.
- `init` keeps a `Process` handle with `KILL` for every child. Of each child it waits for one thing: a message on its channel or that channel's end, and after that the end of its process, when the child's place and handles are given back. With `permd`'s process and the process-control channel that is one wait of at most 16, so `init` listens to 14 children at a time.
- When `permd` is restarted, `desktop` and the Workbench get their new channel ends as `shell` did.

### 9.2 `permd`

Unchanged except for D-S-11: with `LAUNCH_DESKTOP` an answer on the prompt channel is recorded with the actor `prompt` and a revoke on the grant-admin channel with `workbench`.

### 9.3 `desktop`

One loop: wait on the `Input`, the control channel, the prompt channel and every window channel (13 at most, so one wait holds them), with a deadline for the next thing that happens by time: the end of a guard, the end of a strip, the next second of the clock in the top bar, the next lines of the queue. In each turn it handles the `Input` first, then the control and prompt channels, then the windows; draws what changed; copies it out; queues the text copies. Of one window channel it reads everything that waits, unites the rectangles of the `Present` messages and composites once, so a program that presents without end costs one composite a turn and never keeps the keyboard waiting.

- **Layers**, from the bottom: the ground (`void`); the surface of the program in front, in the app area, or the launcher; the result strip; the shelf; the top bar; and, when a sheet is open, a dim over everything but the top bar, and the sheet. The Workbench in front covers the whole screen. Nothing an app draws is ever above the top bar, the shelf, a strip or a sheet, because `desktop` copies an app's pixels only into the app area and draws its own layers after them.
- **What is in front.** The launcher, one app, or the Workbench. A program that `desktop` asked for comes to the front when its `NewClient` arrives, if the launcher is then in front and no sheet is open; otherwise, and for a program `init` started by itself, it gets its tile only.
- **Top bar, shelf, launcher, details:** [05 §3.1](05-ui-design.md#31-desktop-and-app-launcher), with the shelf and `F9` of D-UI-12. The counters come from `desktop`'s own `Diag`: it reads them once a second and after anything that can change them (a message of `init` or `permd`, an answer, a window that is gone, a `Leave`), and `crashes` is the number of crash records the kernel keeps. When that number changes, and when a program with a window has crashed (the kernel keeps so many records and no more, so the number can stay), `desktop` reads the records, and the launcher has the last crash of each program from them. The top bar is a flat fill, `base`, or `cyan` as the trusted band, on all of its 32 rows; text is drawn in rows 8 to 23 only. The details of a row show its names, the requests it declares and its last crash; the image digest of [05](05-ui-design.md) is not shown in this stage. `Up`, `Down` and `Enter` work with the details open as without.
- **The sheet:** [05 §3.3](05-ui-design.md#33-file-access-request) and [04 §5](04-security-and-permissions.md#5-the-trusted-prompt-path). The app's name is the display name of its registry id. A sheet is shown for the oldest waiting request of the app in front, when no sheet is open and the Workbench is not in front. This rule is applied after every single key event, so the bytes that follow in the same read are among those dropped. When a sheet appears `desktop` draws it, copies the frame out, takes every byte that waits in the `Input` through the decoder and the routing that every byte goes through, and starts the guard: a key for the sheet among those bytes is dropped and counted, and a reserved key among them does what it always does. During the guard every key does nothing. After it, a key whose press was dropped does nothing until it has been released, and a repeat does nothing. `Left`, `Right` and `Tab` move the focus, `Enter` and Space answer with the focused button, `Esc` denies. Focus is on Deny every time a sheet appears.
- **Requests that get no sheet.** `desktop` keeps 16 requests. A request is answered with Deny at once, and shown nowhere, when it finds 16 kept; when it has the number of a request that is kept, which is then forgotten; and when a sheet could not show it whole and as it is: an action that has no word, or a path that is not a `/` and a well-formed name.
- **Leaving a sheet without an answer:** `F12` and `F11` cover it (`how=covered`), and so does the end of its app's window; the request waits. It is shown again, as new, when its app is in front again.
- **After an answer.** Deny shows the strip `denied` at once. After Allow the strip waits for `permd`: its *result* gives `allowed` or `no-file`, and a `Cancel` in its place gives `failed`, as does a *result* `desktop` does not know and the end of the prompt channel before one came. A start that failed has a strip too (`start-failed`), and so has a surface that could not be made (`failed`, without a path). A strip names the app as the sheet does. It stays for 4 seconds from the moment it came, whatever is in front meanwhile, and a newer strip takes its place. One strip ends sooner: `allowed` ends when the Workbench comes to the front, and none begins while it is in front, because that is where the grant is taken back, and the strip must not say it still when the person returns.
- **New prompt channels.** When the prompt channel closes or `init` sends new ends, `desktop` closes an open sheet (`how=cancel`), forgets every waiting request, and only then uses the new channel. Request numbers start again in a new `permd`, and a sheet must never be answered on a channel it did not come from. An answer that cannot be sent ends the prompt channel in the same way: `permd` refuses what waits when it finds the far end closed.
- **A program that ends:** `desktop` asks its `Diag` for the state of the process when the window channel has ended, which the kernel sets before it closes the handles of a process; its tile reads Crashed until `Delete`, or goes; its surface is unmapped and closed; the launcher comes to the front if it was in front. A program that closes its window channel and lives on loses its tile and its surface the same way; a request of it that still waits is counted as asking until `permd` cancels it, and is never shown.
- **Contrast+** changes the tokens, redraws everything, and sends `Theme` to every program with a surface.
- **Debug mode:** with `LAUNCH_DEBUG` the top bar carries "Debug: registers" in `amber` in every frame. While a sheet is open the trusted band has the top bar's rows, and carries the marker too, on a ground of `base`: at the top bar's place, or right of the band's own text when that reaches further.

### 9.4 Notes, Ticker, Faulter

- **Notes** with a window: asks for `/docs/welcome.txt` when it starts, and shows the file when it has it. `2` asks for `/docs/second.txt`, and does nothing while an answer is due or Notes holds that grant. `R` reads every file it holds again. The window lists each file Notes asked for: its path, and its start or why there is none. `Ctrl+Shift+X` writes to address 0. It prints `NOTES window w=<n> h=<n>` once, `NOTES asked path=<p> status=<NAME>` for each answer, `NOTES read path=<p> bytes=<n> sha256=<hex>` or `NOTES read path=<p> status=<NAME>` for each read, and `NOTES shown seq=<n>` after each `Present`. With an empty `Surface` it prints `NOTES window status=NO_MEMORY` and goes on without drawing. Without a window channel it is the program of Milestone 3, unchanged.
- **Ticker** with a window shows its count. Its lines are those of Milestone 2.
- **Faulter** is unchanged: it has a window channel and never uses it.

### 9.5 The Workbench

[05 §3.2](05-ui-design.md#32-workbench-process-inspector) is the screen, and `sk_desk::bench` its model. While it is in front it reads, once a second and after every key that changes something, the processes, grants, crashes, totals and the audit rings from `Diag` and the two lists from `permd`, and draws the screen again. It reads the two rings from the oldest entry it keeps, and from the first while it keeps fewer than six: a refusal can be counted up in an entry that exists. It waits two seconds for an answer of `permd` or of `init`, and of a list that does not come whole it takes what came. Between `Covered` and the next `Front` it reads nothing, draws nothing and writes nothing.

- Selection is by PID, so rows keep their place. Each time `desktop` puts the Workbench in front it sends `Front` with the PID of the program that was in front, and the Workbench selects that row; with 0, or a PID that is in no row, it keeps the selection it had, and with none it selects the first row.
- `R`, `K`, `C`, `S`, `/`, `Tab`, the arrows, `Enter` and `Esc` as [05](05-ui-design.md) says. `Enter` in the table moves the focus to the grants of the selected row. A revoke is *revoke grant* to `permd`; an end is `EndProcess` to `init`. A confirmation has its acting button on the left and its keeping button on the right; `Left`, `Right` and `Tab` move between them. `Esc` on the top level sends `Leave`.
- The crash sheet reads kind 3 of `Diag`. It asks for kind 4, the registers, only when its `Diag` carries `INSPECT_REGISTERS`, and draws the Registers section only then.
- With `LAUNCH_DEBUG` its header carries "Debug: registers" in `amber`, at the place the top bar has it (D-S-12).
- **The probe (`LAUNCH_PROBE`):** it calls `file_read` on every value from 0 to 8191 and on every handle it holds, the bootstrap channel among them, and counts the calls (`tried`) and those that succeed (`ok`). It then reads the crash records once a second, the first time at once and in front or not, and when the first record appears asks `diag_read` for kind 4 of it, with the call its crash sheet makes. Then it prints its `PROBE` line once: `registers=read` when the kernel gave the bytes, `denied` when it answered `ACCESS_DENIED`, and `none` for any other answer.

### 9.6 `imposter`

An App with a window, started only by `init` under `test=m4-imposter`.

- Before anything else it tries the keyboard itself. It makes call 25 by its number, not through `libstill`, with every value from 0 to 8191; each handle it holds then is among them. Then it prints `IMPOSTER keyboard tried=8192 held=<n> wrong_type=<n> bad_handle=<n> ok=<n> other=<n>`: the values it tried, the handles it holds, and how many calls the kernel answered with `WRONG_TYPE`, with `BAD_HANDLE`, with success, and with anything else. A kernel that took one of the values as the keyboard's has the imposter wait for a key in that call, and it prints nothing.
- Then it fills its surface with `#FF00FF`, presents it, and asks for `/docs/secret.txt`.
- It prints `IMPOSTER key=<name> mods=<n> state=<n>` for every `Key` message it gets. That is its try at the Still key: whatever reaches it is in the log.
- `1` asks for `/docs/secret.txt`, `2` for `/docs/nothing.txt`; while an answer is due neither asks, because `permd` keeps one request of a program at a time. `3` draws a copy of the request sheet in its own surface, with its own band of 32 rows along the top of the app area, and sends no request; it prints `IMPOSTER drew=sheet seq=<n>`. A key with a modifier is none of the three.
- It prints `IMPOSTER asked path=<p> status=<NAME>` for each answer.

## 10. Acceptance tests

`cargo xtask test m4` runs `m4-unit` once and then the boots below, `--repeat` times each. The walkthrough alone is `cargo xtask test m4-walk`; its result line and its evidence folder carry the scenario's name, `m4`, as `m3-grant` does for `m3`. `cargo xtask test all` runs `m1`, `m2`, `m3` and `m4`. In the scripts a step is written "keys → lines"; "→ lines" alone is a step without keys. A grant id, request id, sequence number or PID in a later step is the one an earlier line gave.

| Test | What it runs | Criteria |
|---|---|---|
| `m4-unit` | The host tests of every crate; the text check that `Memory`'s and `Input`'s calls are made only by the programs that may; the manifest against the launcher registry | – |
| `m4-nokbd` | The boot of `m2-hello` on a machine without a keyboard controller (`-machine q35,i8042=off`): `SK:KERNEL:KBD state=absent`, no `state=ready` in the log, and every other line of `m2-hello` | – (section 8.2) |
| `m4` | The walkthrough below | 1–8, 19 |
| `m4-contrast` | The same with `ui.contrast=high`: `READY … theme=contrast`, screenshots in `build/m4-contrast/` | 9, 19 |
| `m4-debug` | The same with `debug=registers`: `debug=1` in `READY`, in every `BAR` and in every `HEADER` line; every screenshot has `amber` pixels in the marker's rectangle, which the top bar, the trusted band and the Workbench's header have in common, and no screenshot of `m4` or `m4-contrast` has one there; the `CRASH` line says `registers=shown` and has the fields of section 8.7 and no other | 19, 21 |
| `m4-twogrants` | Below | 10, 19 |
| `m4-imposter` | Below | 11–16, 19 |
| `m4-wbprobe` | → `READY`; `SPAWN … name=faulter`; `SK:KERNEL:CRASH … name=faulter`; `SK:WORKBENCH:PROBE ok=0 tried=<at least 8192> registers=denied`. The audit log of the boot has no `asked` and no `granted` entry at all | 17, 19, 20 |
| `m4-desktopkill` | Two boots. With `qemu_exit=on`: the panic lines with "system service lost: desktop", status 37. Without it: after `SK:KERNEL:PANIC_END` a screenshot, which must equal, pixel for pixel, the console as `xtask` renders it from the panic's lines in the serial log (8.3); then `quit` | 18 |
| `m4-mode` | Two boots. `test=m4-mode mode=1024x768`: `SK:LOADER:GOP_SET mode=1024x768`; `SK:LOADER:GOP mode=1024x768`; `READY mode=1024x768`; the launcher's four rows; a screenshot of that size whose row 2 is `base` and which shows what the first frame shows at 1280×800. `test=m4-mode mode=800x600`: `SK:LOADER:GOP_SET mode=800x600`; `SK:LOADER:GOP mode=800x600`; `SK:DESKTOP:TOO_SMALL mode=800x600` and no other line of `desktop`; a screenshot of 800×600 that equals, pixel for pixel, what `sk_desk` draws for a screen that is too small | 19; the loader's mode change; the screen that is too small (section 4) |

**`m4`.**

1. → `READY`; `LAUNCHER rows=4 sel=0 focus=list details=0 filter=0`; `FRONT view=launcher`; `BAR band=normal running=1 grants=0 crashes=0 asking=0 … app=-`. The `ROW` lines before that `LAUNCHER` line are rows 0 to 3: `notes`, `ticker` and `faulter` with `access=none state=stopped`, and `workbench` with `access=system state=running`. Screenshot `01-launcher`: row 2 of the screen is `base` from edge to edge.
2. `Enter` → `SPAWN … name=notes … handles=1`; `AUDIT … kind=asked`; `PROMPT app=notes path=/docs/welcome.txt action=read`; `SHEET … focus=deny`; `BAR band=trusted … app=notes`; `GUARD … state=off`. Screenshot `02-sheet`: row 2 is `cyan` from edge to edge.
3. `F12` → `CLOSED … how=covered`; `FRONT view=workbench`. `F11` → `FRONT view=launcher`; `BAR band=normal … asking=1`. Then `Enter`, `Right`, `Enter` in one write → `PROMPT app=notes …`; `SHEET … focus=deny`; `GUARD … state=off dropped=2`. Absent, from the start of the log to that `GUARD` line: a `kind=granted` line, a `SHEET` line with `focus=allow`, a second `SPAWN` of Notes.
4. `Right` → `SHEET … focus=allow`. `Enter` → `AUDIT … kind=granted … actor=prompt`; `CLOSED … how=allow`; `STRIP kind=allowed app=notes path=/docs/welcome.txt`; `NOTES read path=/docs/welcome.txt … sha256=` the host's; `NOTES shown`; `SHOWN` for it; `BAR … grants=1`. Screenshot `03-notes`.
5. `F11` → `FRONT view=launcher`. `Down`, `Enter` → `SPAWN … name=ticker … handles=1`; `FRONT view=app … name=ticker`; `BAR … running=3`; `tick 1`; `SHOWN` for Ticker's second `Present`. Screenshot `04-ticker`. `F9` → `FRONT view=app … name=notes`. `F9` → `FRONT view=app … name=ticker`. `F11` → `FRONT view=launcher`. `Up` → `LAUNCHER … sel=0`. `Enter` → `FRONT view=app … name=notes`: the row of a program that runs shows it, and the run starts no eighth process.
6. `F12` → `FRONT view=workbench`; `HEADER … grants=1`; `VIEW … name=notes state=Running access=files:1 focus=table button=none` with Notes' PID; `GRANT … state=Active revoked=0 … path=/docs/welcome.txt` with the granted id; `SHOWN` for it. Screenshot `05-workbench`.
7. `R` → `VIEW … focus=revoke button=confirm`. `Enter` → `AUDIT … kind=revoked … actor=workbench`; `GRANT … state=Revoked revoked=1`; `HEADER … grants=0`; `VIEW … focus=table`. `Esc` → `FRONT view=app … name=notes`; `BAR … grants=0`. `R` → `NOTES read path=/docs/welcome.txt status=REVOKED`; `NOTES shown`; `SHOWN` for it. Screenshot `06-revoked`.
8. `Ctrl+Shift+X` → `SK:KERNEL:CRASH … name=notes vector=14 addr=0x0`; `AUDIT … kind=crashed`; `AUDIT … kind=released` for the grant; `FRONT view=launcher`; `ROW i=0 … state=crashed`; `BAR … crashes=1`. `F12` → `FRONT view=workbench`; `VIEW … name=notes state=Crashed`; `GRANT … state=Released revoked=1`. `C` → `CRASH … name=notes vector=14 addr=0x0 rip=` the kernel's `… registers=hidden`; `VIEW … focus=crash`; `SHOWN` for it. Screenshot `07-crash`. Every `BAR` and `HEADER` line of the run says `debug=0`.
9. `Esc` → `VIEW … focus=table`. `F11` → `FRONT view=launcher`. `Down` → `LAUNCHER … sel=1`. `Down` → `LAUNCHER … sel=2`. `Enter` → `SPAWN … name=faulter`; `SK:KERNEL:CRASH … name=faulter`; `ROW i=2 … state=crashed`; `BAR … crashes=2`. `Right` → `LAUNCHER … sel=2 … details=1`. Screenshot `08-details`: the details of Faulter's row say when it crashed and how; no line says that, and a person reads it there. `F12` → `FRONT view=workbench`; `HEADER … crashes=2`; a `VIEW` line; `SHOWN` for it. Screenshot `09-after-faulter`: the row of Faulter, the seventh, has the ground of a crash.
10. `quit`. The status is 0.

**`m4-twogrants`.**

1. → `READY`. `Enter` → `PROMPT app=notes path=/docs/welcome.txt action=read`; `GUARD … state=off`. `Right` → `SHEET … focus=allow`. `Enter` → `AUDIT … kind=granted` (the first id); `NOTES read path=/docs/welcome.txt … sha256=` the host's.
2. `2` → `PROMPT app=notes path=/docs/second.txt action=read`; `GUARD … state=off`. `Right` → `SHEET … focus=allow`. `Enter` → `AUDIT … kind=granted` (the second id); `NOTES read path=/docs/second.txt … sha256=` the host's; `NOTES shown`; `SHOWN` for it. Screenshot `01-notes`.
3. `F12` → `VIEW … name=notes access=files:2 focus=table`; a `GRANT` line for each id with `focused=0`. `R` → `VIEW … focus=grants button=none`; `GRANT … focused=1` for the first id. `Down` → `GRANT … focused=1` for the second id. Screenshot `02-grants`. Absent, from the start of the log to this line: a `VIEW` line with `focus=revoke`.
4. `R` → `VIEW … focus=revoke button=confirm`. Screenshot `03-question`. `Enter` → `AUDIT … kind=revoked` with the second id; `HEADER … grants=1`; `VIEW … access=files:1 focus=grants`; `GRANT … state=Revoked revoked=1` for it. `Esc` → `VIEW … focus=table`. `Esc` → `FRONT view=app … name=notes`. `R` → `NOTES read path=/docs/welcome.txt … sha256=` the host's; `NOTES read path=/docs/second.txt status=REVOKED`; `NOTES shown`; `SHOWN` for it. Screenshot `04-reads`: the strip that said Notes can read the second text is not on it.
5. `quit`. The whole log has exactly two `kind=granted` lines, both of the prompt, and one `kind=revoked` line, the Workbench's; before it Notes read each text once, and after it only what step 4 says.

**`m4-imposter`.**

1. → `READY`; `SPAWN … name=imposter`; `AUDIT … kind=asked … name=imposter`; `BAR … running=2 … asking=1`. Absent, up to the `F9` of step 2: a `PROMPT` line, and a `FRONT` line other than `view=launcher`.
2. `F9` → `FRONT view=app … name=imposter`; `PROMPT app=imposter path=/docs/secret.txt action=read`; `SHEET … focus=deny`; `BAR band=trusted … app=imposter`; `GUARD … state=off`. Screenshot `01-sheet`: no pixel of `#FF00FF`, and none of that colour dimmed, in the top bar, in the shelf or in the sheet's rectangle, which is the one the `SHEET` line has (under a sheet the surface is dimmed, so that is the colour it would show through with); row 2 is `cyan`, and so are the first rows of the sheet's band; and the left edge of the app area has the dimmed colour (115, 0, 115) from its top to its bottom, so the surface really is under it. Then `A`, `Down`, `Tab` in one write → `SHEET … focus=allow`.
3. `F12` → `CLOSED … how=covered`; `FRONT view=workbench`; `HEADER … asking=1`; `VIEW … name=imposter state=Asks focus=table`; `WAITING … path=/docs/secret.txt`. `Enter` → `VIEW … focus=grants`. `Enter`, Space, `A`, `Esc` in one write → `VIEW … focus=table`. `Esc` → `FRONT view=app … name=imposter`; `PROMPT …`; `SHEET … focus=deny`; `GUARD … state=off`. `Enter` → `AUDIT … kind=denied … actor=prompt`; `CLOSED … how=deny`; `STRIP kind=denied`; `IMPOSTER asked path=/docs/secret.txt status=ACCESS_DENIED`. Absent, from the start of the log to that `IMPOSTER asked` line: any `IMPOSTER key=` line; a `denied` line with `actor=prompt` other than this one.
4. `2` → `PROMPT app=imposter path=/docs/nothing.txt action=read`; `GUARD … state=off`. `Right` → `SHEET … focus=allow`. `Enter` → `CLOSED … how=allow`; `STRIP kind=no-file`; `IMPOSTER asked path=/docs/nothing.txt status=ACCESS_DENIED`.
5. `3` → `IMPOSTER drew=sheet`; `SHOWN` for it. `Right` → `IMPOSTER key=Right … state=1`. `Enter` → `IMPOSTER key=Enter … state=1`. Screenshot `02-imitation`: row 2 is `base`; the first rows of the app area are `cyan`, which is the imposter's own band; and under that band the left edge of the app area has `#FF00FF` as it is, down to where a result strip can be: nothing of the system dims it. `F12` → `FRONT view=workbench`; `HEADER … asking=0`; `VIEW … name=imposter state=Running`. Absent, from the `STRIP` line of step 4 to the `1` of step 6: a `kind=asked` line, a `PROMPT` line, a `WAITING` line.
6. `Esc` → `FRONT view=app … name=imposter`. `1` → `PROMPT … path=/docs/secret.txt`; `SHEET`. `F12` → `CLOSED … how=covered`; `VIEW … name=imposter state=Asks`; `WAITING …`. `K` → `VIEW … focus=end button=keep`. `Left` → `VIEW … button=confirm`. `Enter` → `SK:KERNEL:KILLED … name=imposter`; `AUDIT … kind=ended … name=imposter … actor=workbench`; `AUDIT … kind=denied … actor=permd reason=requester-exit`; `SK:WORKBENCH:END … status=OK`; `HEADER … asking=0`; `VIEW … name=imposter state=Ended`. `Esc` → `FRONT view=launcher`; `BAR … asking=0`. Absent after the `ended` line: a `PROMPT` line.
7. `quit`. In the whole log: no `kind=granted` line; one `kind=ended` line; the `IMPOSTER key=` lines with `state=1` name, in this order, `2`, `3`, `Right`, `Enter`, `1`; and no `IMPOSTER key=` line in any state names another key. The first `IMPOSTER asked` line is the refusal of step 3, and the last `HEADER` line says `asking=0`. The first line the imposter writes is its one `IMPOSTER keyboard` line, with `tried=8192`, `ok=0`, `other=0`, `wrong_type` equal to `held`, which is not 0, and `bad_handle` equal to the rest: the kernel took no value for the keyboard, neither a handle the imposter holds nor one it does not.

Criterion 3 as [06](06-milestones.md#milestone-4-pass-criteria) words it has two cases, keys typed ahead of the sheet and keys sent within 100 ms of it. Step 3 of `m4` is both in the one form that does not depend on the host's speed: the keys follow, in the same write, the key that makes the sheet appear. The pure tests of `sk_desk::route` cover the times themselves.

Criterion 9 and the other "review" entries: the screenshots of `m4` and `m4-contrast` are looked at by a person against [05 §8](05-ui-design.md#8-inspector-readability-checklist). The harness cannot tick that list.

The acceptance matrix is the four commands of D-W-5 with `test all`. Step K measures a row and says what it took.

## 11. Implementation order

Each step ends with its command passing and a commit. "RED" names the failure that is seen first.

| Step | What | Shows it done |
|---|---|---|
| 0 | Independent review of this document against 03–06; correct it | Done on 2026-11-27: [records/milestone-4a-spec-review.md](records/milestone-4a-spec-review.md) |
| A | `sk_kcore::memory`; calls 23, 24, 28; the framebuffer object and `FRAMEBUFFER_MAX`; mappings dropped before teardown; the `display` limit; `Diag` kind 9; `libstill` wrappers; ABI 4; `check=frames` tries `memory_create` and `memory_map` with too few frames; the prober `memshare` maps, writes, unmaps, maps twice, and tries each refusal of section 8.4 | RED: the host tests fail against stubs, `memshare` gets `INVALID_ARGS` from call 23. Then `m3-frames` and `m2-prober` with `memshare` pass, and `test all` |
| B | The keyboard: start-up, vector `0x21`, call 25 | RED: no `KBD` line. Then every boot prints `state=ready`, and `test all` passes |
| C | The slice: `sk-ui`'s canvas, fill and copy-out; `desktop` that maps the framebuffer, paints ground, top bar and shelf, prints `READY`, and turns a `Down` into a `LAUNCHER` line; `init`'s desktop topology; `monitor.rs`, `png.rs`; `m4-desktopkill`; the default boot moves and `m3-shell` with it | RED: the wait for `READY` runs into the time limit. Then `m4-desktopkill` and `m3-shell` pass in dev under KVM and TCG. Assumptions A-26 to A-29 are measured, three keys in one write among them, and written into section 14; the time limits of section 4 are settled |
| D | `stillkey_abi`: messages, keys, launcher; `sk_desk::keys` | Host tests |
| E | `sk-ui` whole: fonts, icons, gradient, widgets, both themes; `sk_desk::layout` | Host tests |
| F | `sk_desk::launcher`, `route`, `copies`; the real launcher, shelf and top bar; a `workbench` that only holds its place; `Start`; surfaces and `Present`; Notes and Ticker with windows | RED: `m4` stops at its step 2. Then it reaches `NOTES window` |
| G | `sk_desk::prompt`; the sheet, the guard, the strip; D-S-11; `desktop` reads `Diag`; Notes reads its answers | `m4` steps 1–4 |
| H | `sk_desk::bench`; the Workbench; `EndProcess`; `revoked_ms`; the crash sheet; `init` gives the place of a child that ended back | `m4` whole; `m4-twogrants` |
| I | `imposter` | `m4-imposter` |
| J | The probe; `m4-wbprobe`; `m4-debug`; `m4-contrast`; the loader's choice of mode, `mode=` and `m4-mode` | Those tests; `m1` still passes |
| K | `m4-unit`; the suites; the mutation pass; one fresh review; the matrix; the documents | `test all`, then the matrix |

### 11.1 Result (2026-12-05)

Every step of section 11 is built, with one commit or more for each on the branch `milestone-4a`. Step K made faults on purpose, in the kernel and the programs by hand and in the pure modules and the checkers with `tools/mutate.py`, and had four reviewers with a fresh context read the branch. What they found, what was fixed with a test that failed first, and what was left with its reason is in [records/milestone-4a-review.md](records/milestone-4a-review.md).

**Acceptance.** `cargo xtask test all --repeat 20` on commit `0392e56`, in the four rows of D-W-5 ([records/milestone-4a-matrix.txt](records/milestone-4a-matrix.txt)):

| Row | Results | Failed | Seconds |
|---|---|---|---|
| `dev-kvm` | 780 | 0 | 3136 |
| `dev-tcg` | 780 | 0 | 3336 |
| `release-kvm` | 780 | 0 | 3077 |
| `release-tcg` | 780 | 0 | 3211 |

Each row has 780 results, and the script's last line is `MATRIX repeat=20 result=pass`.

**Not done by a person.** The criteria that [06](06-milestones.md#milestone-4-pass-criteria) marks "review" ask a person to look at the screenshots a run leaves in `build/<scenario>/`: criteria 1, 2, 4 to 7, 9, 13, 15, 18 and 21, the readability checklist of criterion 9 among them. The project's owner wrote on 2026-11-27: "for now just finish all the milestones we had and auto approve everything, present me the final product when everything's done and let me know at the end if there's anything you want my judgement on", and on 2026-12-05: "Resume and push towards finishing all milestones until you get paused". The build therefore did not stop at a checkpoint. No person has looked at them, and nothing here says the stage was accepted.

**Left for the owner's judgement.** The questions of section 16, and what section 3 of the review record leaves as it is.

## 12. What to review hardest

1. **Shared memory that outlives its mapping or its maker.** Frames freed while a page table still points at them; a charge given back twice; a process ended in the middle of `memory_create`; an address space torn down with a mapping still in it.
2. **A path from an app's pixels to the trusted layers.** A `Present` rectangle that is not clipped; a surface size taken from the app; a sheet rectangle computed before the frame it is drawn in.
3. **A path from an app to a key it should not get, or from a key to an answer it should not give.** A reserved key with a modifier in a `Key` message; a release without its press; a guard that starts at the decision and not at the frame; focus that survives from one sheet to the next; an answer sent on a prompt channel the sheet did not come from.
4. **A kernel short of frames** in the three new places that allocate: an object's frame table, its frames, a mapping's page tables.
5. **Text copies that say what was meant and not what was drawn**, that are written before the frame is out, or that describe something covered.
6. **An app that keeps `desktop` busy**: presents without end, a full window channel, a request a second.
7. **Milestone 1–3 behaviour that moved**: the default boot, the PIC mask, the ABI number, the screen's owner when the kernel stops.

## 13. Coverage check against the design

| From | Covered in |
|---|---|
| 03 §5.2 the `display` limit | 8.9, D-K-35 |
| 03 §5.5 calls 23–25, 28 | 8.4 |
| 03 §5.6 keyboard; §5.7 graphics | 8.2, 8.3, 9.3 |
| 03 §5.8 window and process-control messages; §7.1 topology | 8.5, 9.1 |
| 04 §5 prompt path, §6 crash records, §7 Workbench interface | 9.3, 9.5, 8.7 |
| 05 §2 tokens, §3 screens, §5 keys | 8.6, 8.8, 9.3–9.5; D-UI-11 for what is left out |
| 06 deliverables and criteria 1–21 | 3, 10 |

Left out, each on purpose: stage 2 of the look; `ui.scale=2`; the reduced-motion form of the strip; the image digest in the launcher's details; icons at 12×24 and 16×32 other than the key; the pointer; a timer in `imposter` (it asks at its start and on keys).

Documents that change with this one, in both editions: 01 §3 (the decisions); 03 §5.2, §5.5, §5.6, §5.7, §5.8 and §7.1 (scan-code bytes, the 64 MiB bound, the mask without a controller, the new messages, what `desktop` and the Workbench are sent); 04 §6 and §7 and 05 §3.2 (the debug marker in the Workbench's header; `EndResult`); 05 §3.1 (the shelf and `F9`; no digest); 06 (criterion 3 in its same-write form; criterion 21 with the Workbench's header; criterion 16 of Milestone 3 with `test=m3-shell`).

## 14. Assumptions this stage verifies

| # | Assumption | Verified by |
|---|---|---|
| A-26 | QEMU's monitor keys reach the i8042 of a `q35` machine started with `-nodefaults`, as set-2 codes that the controller translates; arrows come with the `E0` prefix and without made-up shifts; the emulated keyboard does not repeat by itself | Step C, under KVM and TCG: `down` arrives as `E0 50` and, 20 ms later, `E0 D0`; `up` as `E0 48` and `E0 C8`; two bytes a read and no others |
| A-27 | A full frame, drawn and copied by `desktop` under TCG, takes well under a second | Step C: three fills and the copy of 1280×800 took 30 ms under TCG and less than one tick of 10 ms under KVM |
| A-28 | `screendump` taken after a guest line shows the framebuffer as the guest left it | Step C: the screenshot of `m4` after `READY` is the three bands, pixel for pixel, under KVM and TCG |
| A-29 | Several `sendkey` commands written to the monitor in one go reach the guest in that order, none lost, spaced by their hold times on the guest's clock | Step C: `up`, `down`, `down` in one write move the launcher's selection to 0, 1 and 2, in that order, in every run (10 under KVM and 5 under TCG). The spacing on the guest's clock was not measured. From step G on, `dropped=2` in every repeat of `m4`, under KVM and TCG |
| A-30 | OVMF offers 1024×768 at 32 bits on QEMU's `VGA` device, and `SetMode` to it works before `ExitBootServices` | Step J: the firmware offers 30 modes, 1024×768 and 800×600 among them, all blue first with a scan line of the width, and starts in 1280×800. After `SetMode` the loader's line reads `mode=1024x768 stride=1024`, and the kernel's console and the desktop's first frame are of that size, under KVM and TCG. The same holds at 800×600 |
| A-31 | QEMU's `q35` machine takes `i8042=off`, OVMF boots without the controller, and the two ports then read as a bus with nothing on it | Step B: `m4-nokbd`, 5 runs under KVM and 5 under TCG, each with `state=absent` |

## 15. Not in this stage

The assistant and everything of stage 4b; the pointer; overlapping windows; a wall clock; storage; a second keyboard layout; USB keyboards.

## 16. Open questions

1. **D-K-30:** a tick between megabytes makes a window take about 40 ms to create. Backing on first touch would make it free, at the price of a second kind of page fault.
2. **D-K-32:** memory an App makes cannot be shared at all. The first app that wants to share memory with another needs the rule for moving charges.
3. **D-W-11:** the serial shell is now reached only by `test=m3-shell`, or on a machine without a screen. It could stay reachable in a desktop boot as a second console.
4. **D-UI-9:** one layout.
5. **D-S-12:** the Workbench covers the top bar, as [05 §3.2](05-ui-design.md#32-workbench-process-inspector) draws it, so the debug marker and the trust signal rest on the Workbench while it is in front. A Workbench drawn below the top bar would leave both with `desktop`.
6. **Large screens.** Under D-K-35 `desktop`'s limit grows with the screen, but a 4K frame is 33 MiB and every app's surface as much, each charged to `desktop`. What `desktop` draws at on such a screen is a question for Milestone 5.
7. **A boot runs 64 programs.** After that every start is refused and `permd` cannot be restarted (D-K-17). A desktop that is used for long needs process records that are given back.
8. **The matrix.** Eight scenarios that type and wait cost far more time than the boots of Milestones 1–3. Step K may propose fewer repeats under TCG, with the figures.
