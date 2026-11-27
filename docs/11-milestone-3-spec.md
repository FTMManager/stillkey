# 11 · Milestone 3 specification: grant and revoke

Status: **implemented; the acceptance matrix passes** (section 11.2). `cargo xtask test all --repeat 20` passes in dev and release builds under KVM and under software emulation. No person has reviewed a checkpoint of it: the project's owner asked on 2026-11-27 that the remaining milestones be finished without stopping (the words are in section 11.2), and criterion 16, the check at the keyboard, is still to be done. Written on 2026-11-11 from [03](03-kernel-and-interfaces.md), [04](04-security-and-permissions.md) and the Milestone 3 section of [06](06-milestones.md). It has had the author's own check against those documents (section 13), an independent review before the build (step 0 of section 11) and one of the finished branch (section 11.2). Choices this document adds are marked **D-K-20 … D-K-29**, **D-S-6 … D-S-10**, **D-W-9** and **D-W-10** and are listed in [01 §3](01-overview-and-architecture.md#3-design-decisions). Section 16 lists the ones most open to question.

> **For whoever implements this:** work the steps of section 11 in order, test first. Each step names its files, the interfaces it consumes and produces, its tests and the command that shows it done. Never run two `cargo xtask test` commands at once. Everything stays in the VM: no physical disk, firmware setting, Secure Boot, BitLocker or Windows boot configuration is touched.

## 1. Outcome

One command passes: `cargo xtask test m3`. It boots the Milestone 3 image and shows that

- the kernel starts one program, `init`, and every other program starts with one handle and no access to any file (`m3`);
- a program gets to a file only through a grant that the broker `permd` creates after a decision, and a grant can be neither forged, widened, copied nor passed on (`m3`, `m3-dup`);
- revoking a grant stops every handle to it at once, and a broker that dies takes its grants with it and comes back usable (`m3`, `m3-dup`, `m3-brokerkill`);
- a program that floods channels, handles or requests runs into its own limits and harms nobody else (`m3-prober`);
- every request, grant, refusal, revocation and release is in an audit log that programs cannot write to or push entries out of (`m3`, `m3-prober`);
- an operator can decide and revoke from a serial shell (`m3-shell`, and by a person with `cargo xtask run`).

`cargo xtask test all` runs `m1`, `m2` and `m3`. The Milestone 2 scenarios keep passing, now started by `init` (D-K-20).

**Goal in one sentence:** file access exists only as a grant that a person, or a named test policy, gave and can take back.

**Architecture in three sentences.** The rules that need no privileged instruction stay pure and host-tested (D-K-12): the object store, channel queues, grant states, audit rings and wait bookkeeping go into `sk-kcore`, and the broker's request handling and test policies go into a new crate `sk-broker`. The kernel gains the modules `object`, `ipc`, `grant`, `audit` and `syscall`, starts only `init`, and gives it the root directory, the diagnostics object and the console. `init`, `permd` and `shell` are ordinary ring-3 programs of class System that talk over channels; the kernel does not interpret their messages.

## 2. Decisions this specification adds

| ID | Decision | Alternative | Cost if changed later |
|---|---|---|---|
| D-K-20 | **The Milestone 2 scenarios move to `init`.** The kernel's start table is removed, as [03 §7.1](03-kernel-and-interfaces.md#71-launch-topology) says. Under `test=m2`, `m2-hello`, `m2-preempt` and `m2-prober` `init` starts the same programs in the same order and starts neither `permd` nor `shell`. What changes in those tests: every PID is one higher (`init` is PID 1); `SPAWN` lines say `handles=1`; `init`'s lines `SK:INIT:SCENARIO` and `SK:INIT:RUNNING` stand where the kernel's `SCENARIO` and `M2_RUNNING` stood; the `BOOTFS` line is matched without its entry count; `hello` and `inspector` report `abi=3`; the `inspector` gets its `Diag` handle in its launch message; and the probe `handles`, which makes two calls on every value, meets its own bootstrap handle: `diag_read` on it is `WRONG_TYPE`, `handle_close` then closes it, and every other call is `BAD_HANDLE`, so its line becomes `handles calls=24576 bad_handle=24574 wrong_type=1 ok=1`. The isolation tests then run on the kernel that ships | Keep a frozen Milestone 2 mode in the kernel behind a boot option | The expectations of four tests |
| D-K-21 | **Kernel objects live in typed slabs** (`sk_kcore::objects`), named by index and generation, with explicit counts of the handles and queued messages that refer to each. A slab grows with `try_reserve`; when that fails the system call returns `NO_MEMORY`. No `Arc`, `Rc` or `Box::new` on a system-call path | `Arc` with the unstable fallible constructors | The object store |
| D-K-22 | **What kernel memory costs a process**, counted in bytes against its memory limit: 4096 for each page of its handle table (256 slots); 512 for a channel, to its creator; 64 + the length + 24 per handle for a message, to the sender, from `channel_write` until the message is read or discarded; 256 for a grant, to its creator. `ProcessRecord` shows the sum as `kernel_kib` | Other figures | Constants in `stillkey-abi` |
| D-K-23 | **Two kinds of handle cannot be sent in a message:** an end of the channel being written to, and a channel end that has messages waiting. Both are refused with `INVALID_ARGS`. A channel end can then never lie in a queue that only it leads to, so closing handles always frees everything (section 8.3) | Find and free unreachable channel ends when a process ends | The check in `ipc`, and a collector |
| D-K-24 | **`channel_read` into a buffer that is too small** returns `INVALID_ARGS` and puts the sizes it needs in `RDX` (bytes in the low 32 bits, handles in the high 32). The message stays queued | A separate call that asks for the size | One branch |
| D-K-25 | **A process's bootstrap handle is always `0x1000`** (`FIRST_HANDLE`). D-K-18 is narrowed to this one handle; everything else arrives in messages | Pass the value in a register at entry | One constant |
| D-K-26 | **A blocked call starts again.** A thread that blocks records at most 16 objects with the signals it waits for, and a deadline. When one of those signals changes, or the deadline passes, the thread becomes Ready and the system call runs again from its first check ([03 §5.3](03-kernel-and-interfaces.md#53-scheduling)). A program never sees a wake-up that had no cause | Wait queues per object | `sched` and the two wait calls |
| D-K-27 | **Test events.** A program may send *test-event* {code} on its bootstrap channel. Under a `test=` option `init` acts on it: it ends `permd` (`m3-brokerkill`), starts the next program (`m3-prober`), or passes it to `permd` as a cue for the test policy. With no `test=` option `init` ignores it, and no program is started with the self-test flag | Scripts driven by time | The scenarios' scripts |
| D-K-28 | **The kernel keeps a record of the last 256 grants.** A new grant replaces the oldest record that is not Active. With 256 Active grants `grant_create` returns `NO_MEMORY`. Grant ids count from 1 and are never reused | Keep every record | A constant |
| D-K-29 | **A grant that never had a grantee leaves no trace.** When its last handle closes, its record is dropped and nothing is written to the audit log: nobody was given anything. [04 §4](04-security-and-permissions.md#4-grants) said every grant ends with `released` | Write `released` for it too | One branch in `grants` |
| D-S-6 | **How refusals are limited** ([04 §8](04-security-and-permissions.md#8-audit-log) left two readings open). In each second, counted per process from its first refusal, the first 8 `denied` notes each make an entry and a line. A further note in that second is added to the newest `denied` entry of that process with the same reason, or else to its newest `denied` entry: the count rises, the time of the last is set, nothing is printed. A person's refusals, which come seconds apart, therefore each keep their own entry and path | One entry per process and reason, whatever the path | The `audit` module |
| D-S-7 | **`permd` takes at most 8 requests per second from one app for a decision.** More are refused at once with `ACCESS_DENIED` and `reason=busy`. Without this a test policy, which answers at once, would let an app write `asked` entries as fast as it can ask and push other entries out of the main ring; [04 §8](04-security-and-permissions.md#8-audit-log) assumed that decisions are slow | Make test policies slow | One counter in `sk-broker` |
| D-S-8 | **A new reason, `control-closed`.** When a process that is still running closes a `GrantControl` handle, the grant is revoked with `actor=kernel reason=control-closed`. `broker-exit` is used only when the process is ending | One reason for both | A constant |
| D-S-9 | **`init` restarts `permd` at most 5 times in one boot.** At the sixth end of `permd`, `init` exits; `init` is critical, so the kernel stops with `system service lost: init`. [03 §7.1](03-kernel-and-interfaces.md#71-launch-topology) and [04](04-security-and-permissions.md) said only that `init` restarts the broker | Go on without a broker: no new grants, the existing ones revoked | One constant in `init` |
| D-S-10 | **A `grant` in `shell` names its request.** `grant <id>`; only `deny` may come without an id. Added on 2026-11-27 from the review: section 9 had `grant [id]`, the oldest waiting request when no id is given, and two apps that work together can change which request is the oldest while the line is typed | A bare `grant` | One line in `sk_broker::operator` |
| D-W-9 | **`m3-shell`: the operator shell is tested by the tool as well as by a person.** For this test, and for the one line that `m3-brokerkill` types, the VM's serial port reads from a named pipe that the harness writes to, and writes to the file `serial.log` as in every other test. It types `grant`, `revoke`, `deny`, `grants`, `audit` and `ps` and checks the answers and the `AUDIT` lines. This also shows that IRQ 4 arrives, which [06](06-milestones.md) says no automated test can see. D-K-10 stands for every other test | Leave the shell to the person | One variant in `xtask/src/qemu.rs` |
| D-W-10 | **Added tests:** `m3-unit` (host tests of every crate), `m3-initexit` (when `init` ends, the kernel stops with "system service lost"), `m3-shell`, and two that were added while building: `m3-brokerloop` (the sixth end of `permd`, D-S-9) and `m3-table` (the start that a full process table refuses). `abi_version()` returns 3 | Only the four scenarios of 06 | – |

These go beyond [06](06-milestones.md) and are named there now: the three added tests; the kernel lines `SK:KERNEL:CONSOLE`, `SK:KERNEL:INIT` and `SK:KERNEL:KILLED`; the lines `init`, `permd`, `shell` and `notes` print (section 7); the third phase of `chan-flood` (section 9).

## 3. Files this milestone creates or changes

| Path | What |
|---|---|
| `lib/abi/src/lib.rs` | Calls 10–22, 26, 27; `ABI_VERSION` 3; signals; actor, action and reason codes; the limits and charges of section 4 |
| `lib/abi/src/msg.rs` (new) | Wire structures of section 8.11, with `encode` and `decode` |
| `lib/abi/src/path.rs` (new) | `check(path) -> Result<(), BadPath>` (section 8.5) |
| `lib/abi/src/diag.rs` | `GrantRecord`, `AuditRecord`, `HandleCounts`, `FileStat`, `AuditNote`; `kernel_kib` in `ProcessRecord` |
| `lib/sk-kcore/src/{objects,ipc,grants,audit,waits,rxring}.rs` (new) | Section 8.12 |
| `lib/sk-kcore/src/{handles,account}.rs` | Tables that grow by pages to the class limit; the byte counter for kernel memory |
| `lib/sk-broker/` (new crate, `no_std`, no `unsafe`) | `clients`, `policy`, `admin`, `operator` (section 8.12) |
| `lib/sk-serial/src/lib.rs` | `enable_receive()`, `received() -> Option<u8>` |
| `kernel/src/{object,ipc,fsobj,grant,audit,syscall,console_in}.rs` (new) | The object layer over `sk-kcore`; calls 10–22, 26, 27; system-call dispatch moves out of `proc.rs` into `syscall.rs` |
| `kernel/src/{proc,sched,arch,main}.rs` | Start from a `File`; kill; the `critical` flag; the Waiting state; vector `0x24`; the start of `init` |
| `kernel/src/m2.rs` → `kernel/src/boot.rs`, `kernel/src/selftest.rs` | `boot.rs`: the boot steps, without the start table and with the start of `init`. `selftest.rs`: `test=kwrite_text` and `test=kexec_data`, and from the review the check `check=frames` of `m3-frames` |
| `user/libstill/src/` | Wrappers for the new calls; `Handle` (closes when dropped); message helpers; output that keeps to the budget (section 9) |
| `user/init/`, `user/permd/`, `user/shell/`, `user/samples/notes/` (new) | Section 9 |
| `user/samples/prober/src/bin/{copyout,chan-flood,ask-flood}.rs` (new) | Section 9 |
| `user/samples/inspector/`, `user/samples/prober/src/bin/handles.rs` | D-K-20 |
| `bootfs/MANIFEST`, `bootfs/docs/welcome.txt`, `bootfs/docs/secret.txt`, `user/user.ld` | Section 5 |
| `.cargo/config.toml` | `--cfg sha2_backend="soft"` for the target of the kernel and the user programs (A-26) |
| `xtask/src/m3.rs` (new), `xtask/src/{m2,tests,qemu,bootfs,main}.rs`, `tests/m3*.expect`, `tests/m2*.expect` | Sections 5, 6 and 10 |
| `docs/01`, `03`, `04`, `06`, `README.md` | The decision rows; the wording D-K-23, D-K-24, D-S-6, D-S-7 and D-S-8 change; status lines |

## 4. Pinned configuration

The VM is that of Milestone 2: `q35`, `-cpu max`, one CPU, 256 MiB, the same firmware. New constants, all in `stillkey-abi`:

| Name | Value |
|---|---|
| `ABI_VERSION` | 3 |
| Call numbers | 10 `handle_duplicate`, 11 `channel_create`, 12 `channel_write`, 13 `channel_read`, 14 `wait`, 15 `dir_open`, 16 `file_read`, 17 `file_stat`, 18 `grant_create`, 19 `grant_revoke`, 20 `process_spawn`, 21 `process_kill`, 22 `diag_note`, 26 `wait_many`, 27 `console_read`. 23, 24, 25 and 28 return `INVALID_ARGS` until Milestone 4 (D-K-15) |
| Signals | `READABLE` 1, `PEER_CLOSED` 2, `EXITED` 4 |
| Deadlines | Nanoseconds on the scale of `clock()`. 0 does not block; `u64::MAX` never times out |
| Message | At most 65,536 bytes and 16 handles. A queue holds at most 64 messages and 262,144 bytes |
| `file_read` | At most 65,536 bytes per call |
| `wait_many` | At most 16 items |
| Handles | 256 for class App, 4096 for class System (unchanged); 256 slots per table page |
| Charges (D-K-22) | Table page 4096; channel 512; message 64 + length + 24 per handle; grant 256 |
| Audit | Main ring 256 entries; denied ring 64; 8 new `denied` entries per process per second; path in a label cut to 128 bytes |
| Requests | 8 per app per second taken for a decision (D-S-7); one waiting per app |
| Grant records | 256 (D-K-28) |
| Console | Receive ring of 256 bytes; a shell line is at most 64 bytes |
| Actors | 1 `prompt`, 2 `shell`, 3 `workbench`, 4 `init`, 5 `permd`, 6 `kernel`, 16 `policy:m3`, 17 `policy:m3-dup`, 18 `policy:m3-prober`, 19 `policy:m3-brokerkill` |
| Actions | 1 `read` |
| Reasons | 0 none, 1 `broker-exit`, 2 `requester-exit`, 3 `busy`, 4 `bad-path`, 5 `no-file`, 6 `control-closed` |
| `permd` restarts | At most 5 per boot; at the sixth end of `permd`, `init` exits and the kernel stops (section 8.10) |
| Interrupts | 8259 master mask `0xEE`; COM1 is IRQ 4 at vector `0x24` |

The kernel heap window must hold at least 64 MiB, so that three apps can each queue messages up to their 16 MiB limit. Step D checks the Milestone 2 constant and raises it if it is smaller. A queue that is read empty gives its buffer back, so an end holds kernel memory only while messages wait for it. What the charges do not bound is question 6 of section 16.

## 5. Build and the boot filesystem

The format of `BOOTFS.IMG` does not change (version 1, [10 §5.1](10-milestone-2-spec.md#51-format-of-bootfsimg-version-1)); a path is at most 63 bytes there and a name at most 15. New rows of `bootfs/MANIFEST`:

| Path | Source | Name | Class | Limit | Flags |
|---|---|---|---|---|---|
| `bin/init` | `program:init` | `init` | system | 0 | `critical` |
| `bin/permd` | `program:permd` | `permd` | system | 0 | – |
| `bin/shell` | `program:shell` | `shell` | system | 0 | – |
| `bin/notes` | `program:notes` | `notes` | app | 0 | – |
| `bin/prober-copyout` | `program:prober-copyout` | `prober-copyout` | app | 0 | – |
| `bin/prober-chan-flood` | `program:prober-chan-flood` | `prober-chflood` | app | 0 | – |
| `bin/prober-ask-flood` | `program:prober-ask-flood` | `prober-askflood` | app | 0 | – |
| `docs/welcome.txt` | `file:bootfs/docs/welcome.txt` | `welcome` | app | 0 | – |
| `docs/secret.txt` | `file:bootfs/docs/secret.txt` | `secret` | app | 0 | – |
| `docs/large.bin` | `gen:large` | `large` | app | 0 | – |

That makes 34 entries of the 64 the format allows. The two flood probes have names shorter than their binaries, because a name holds 15 bytes; a file's row has a name and a class like any other, which nothing reads. Step D adds a row `bin/chan-test` for its own check and step E removes it. The count in `SK:KERNEL:BOOTFS entries=<n>` changes with almost every step, so the Milestone 2 expectations match that line without its count, and `m3-unit` pins 34. `welcome.txt` begins with the line `Welcome to Stillkey.`; `secret.txt` holds one line of text that no test may see in the log. `gen:large` is a new source that `xtask` makes itself, so that no 200 KiB file sits in the repository: 204,800 bytes, where the 32 bytes of block *i* (from 0) are the SHA-256 of the 18 bytes `stillkey large.bin` followed by *i* as eight little-endian bytes. A host test pins the digest of the whole file, which was computed apart from that code.

The linker script of the user programs leaves debug information out of them: `.debug*` joins what `user/user.ld` discards. It is never loaded, and with the library's own it made every program larger than 1 MiB, so that with the three programs of step G the image of the dev profile passed 32 MiB and was refused. Without it the 31 entries of step G are under 1 MiB together.

The path a person sees is `/` followed by the path in the image: `/docs/welcome.txt`.

The loader does not change.

## 6. VM launch and how a run ends

Scenario tests run as in Milestone 2 (D-W-7): the harness follows `serial.log`, ends QEMU through the monitor when every required line has appeared, and fails on a forbidden line, on status other than 0, or at the time limit: 60 s under KVM as in Milestone 2, and 240 s under TCG, which is new (`xtask` uses it when `--timeout` is not given). `m3-initexit` ends by itself with status 37.

For `m3-shell` and `m3-brokerkill` only, the serial port is `-chardev file,id=ser0,path=<run directory>/serial.log,input-path=<run directory>/serial.in -serial chardev:ser0` (D-W-9, assumption A-24), where `serial.in` is a named pipe the harness makes before it starts QEMU. What the guest writes goes to a plain file, which cannot push back; the first form of this test put the port on a socket, and QEMU wrote bytes twice whenever the socket's reader fell behind ([records/milestone-3-review.md](records/milestone-3-review.md), section 5). The harness opens the pipe, follows `serial.log` as always, and writes the next line of its script when the line it waits for has appeared. A step of the script is a line prefix to wait for and the text to type, ended with CR; it is matched only against lines that came after the line that released the step before it, and it can take a field of that line into its text (`revoke {}` takes `id=`). The script types `ps` as soon as `shell` has printed `SK:SHELL:CMD text="audit"`, while `audit` still prints, so that the kernel's ring holds a line across a command. A script that still waits when QEMU ends is a failure that names the line it waited for. The script of `m3-brokerkill` has one step: after `SK:PERMD:POLICY name=m3-brokerkill` from PID 6 it types `grants`, a question that only the second `permd` can answer and that reaches it only over the channels `init` handed out after the restart.

`cargo xtask run` connects the serial port to the terminal, as before. The shell does not echo single characters; it prints each finished line back (section 9).

## 7. Boot behaviour and serial output

Everything up to the point where the Milestone 2 kernel read its start table is unchanged ([10 §7](10-milestone-2-spec.md#7-boot-behaviour-and-serial-output)), and so are `stop=m1`, `test=panic`, `test=kwrite_text` and `test=kexec_data`. Then:

| Step | What the kernel does | Line |
|---|---|---|
| 1 | Sets up the object store, the audit rings and the grant records | – |
| 2 | Enables COM1 receive: the receive FIFO emptied with its trigger at one byte, interrupt enable bit 0, modem control `OUT2`, line 4 of the 8259 master open (the mask is `0xEE` once step 5 lets the tick through), handler at vector `0x24`. A machine on which no serial port answered gets none of this, and the line is `SK:KERNEL:CONSOLE off` | `SK:KERNEL:CONSOLE irq=4 vector=0x24` |
| 3 | Creates `init`'s bootstrap channel and keeps its far end for the rest of the boot. Queues one message: the boot command line as bytes, with three handles in this order: the root `Dir` (`LOOKUP`, `READ`, `EXECUTE`, `GRANT`, `DUPLICATE`, `TRANSFER`), the `Diag` (`INSPECT`, `WRITE`, `DUPLICATE`, `TRANSFER`), the `Console` (`READ`, `TRANSFER`) | – |
| 4 | Starts `bin/init`. A missing or refused image is a kernel panic | `SK:KERNEL:SPAWN pid=1 name=init class=System handles=1`, then `SK:KERNEL:INIT pid=1` |
| 5 | Schedules. From here the kernel starts nothing by itself | – |

`init` then reads its message and prints, as the text of `SK:APP:OUT pid=1 name=init |` lines: `SK:INIT:SCENARIO name=<s> programs=<n>` (the name is `default` with no `test=` option) and, when everything in its table has been started, `SK:INIT:RUNNING`.

New kernel lines: `SK:KERNEL:KILLED pid=<n> name=<s>` before the `REAPED` line of a process ended by `process_kill`; `AUDIT …` lines in the format of [04 §8](04-security-and-permissions.md#8-audit-log). The harness takes a line that begins with `AUDIT` only in exactly that form, numbered from 1 without a gap, with a time that never falls; in the Milestone 2 scenarios each `CRASH` line is followed directly by its `crashed` entry, and there is no other entry. The `SCENARIO` and `M2_RUNNING` lines of the Milestone 2 kernel are gone; `init`'s two lines take their place in the Milestone 2 expectations. `SK:INIT:RUNNING` is printed from ring 3 after as many as nineteen starts, so its place relative to `SK:KERNEL:TIMER_OK` is not fixed; a check that needs a fixed point, such as the one for stray lines, starts at `SK:KERNEL:INIT pid=1`. An expectation file marks such a line with `*`: it must come, at any place. When a start goes wrong in a way the kernel's log does not explain, `init` prints `SK:INIT:FAILED path=<s> step=<s> status=<s>` and goes on; the tests allow no line with `FAILED`. An image the kernel refuses is not such a case: its `SPAWN_REFUSED` line says why.

Lines the services print (each is the text of an `SK:APP:OUT` line, accepted only from the System-class process of that name):

| Program | Lines |
|---|---|
| `permd` | `SK:PERMD:POLICY name=<s>` (only under a test policy); `SK:PERMD:REVOKE grant=<id> first=<status> second=<status>` when a policy revokes |
| `shell` | `SK:SHELL:READY`; `SK:SHELL:CMD text="<line>"`; `SK:SHELL:ASK id=<n> pid=<n> name=<s> path="<path>" action=read`; `SK:SHELL:GRANTS count=<n>` then one `SK:SHELL:GRANT id=<n> pid=<n> path="<path>"` each; `SK:SHELL:REQUESTS count=<n>` then one `SK:SHELL:REQUEST id=<n> pid=<n> path="<path>"` each; `SK:SHELL:PS pid=<n> name=<s> class=<s> state=<s> handles=<n> dir=<n> chan=<n> grant=<n> kernel_kib=<n>`; `SK:SHELL:AUDIT <the entry in the form of an AUDIT line, with count=<n>>`; `SK:SHELL:ERROR text="<why>"` |
| `notes` | Section 9 |

Expected order of a `test=m3` boot, PIDs included: `init` 1, `permd` 2, `shell` 3, `ticker` 4, `notes` 5.

## 8. Interfaces

### 8.1 Objects and handles

A handle is a slot in the caller's table: an object reference and rights. Its value is the slot index in bits 0–11 and a generation in bits 12–31; a slot's generation starts at 1 and rises by one each time the slot is given out again (after `0xFFFFF` the slot is retired). The value 0 is never valid. Slots are given out lowest index first.

The checks on a handle run in this order, and the first failure is the result: the value is in the caller's table (`BAD_HANDLE`); the object has the type the call needs (`WRONG_TYPE`); the handle carries the right the call needs (`ACCESS_DENIED`); for a `Grant`, the grant is Active (`REVOKED`). Only then are the other arguments looked at.

| Object | Rights its handles can carry | Freed when |
|---|---|---|
| `Channel` end | `READ`, `WRITE`, `TRANSFER` | No handle and no queued message refers to the end; the channel when both ends are gone |
| `Dir` | `LOOKUP`, `READ`, `GRANT`, `EXECUTE`, `DUPLICATE`, `TRANSFER` | Never; it is a prefix of the read-only image |
| `File` | `READ`, `GRANT`, `EXECUTE`, `DUPLICATE`, `TRANSFER` | Never; it is an entry of the image |
| `Grant` | `READ`, `DUPLICATE`, `TRANSFER` | Its record stays (D-K-28) |
| `GrantControl` | `REVOKE` | With its last handle, which revokes the grant |
| `Process` | `READ`, `KILL` | Never (D-K-17) |
| `Diag` | `INSPECT`, `INSPECT_REGISTERS`, `WRITE`, `DUPLICATE`, `TRANSFER` | Never |
| `Console` | `READ`, `TRANSFER` | Never |

No handle to a `Grant` ever carries `GRANT` or `EXECUTE`, and nothing in this milestone gives out `INSPECT_REGISTERS`.

### 8.2 System calls 10–22, 26 and 27

The table of [03 §5.5](03-kernel-and-interfaces.md#55-system-calls) holds. What it leaves open:

| Call | Detail fixed here |
|---|---|
| `handle_duplicate(h, rights)` | Any object. Needs `DUPLICATE`; `rights` not a subset of the handle's: `INVALID_ARGS`. No free slot: `NO_MEMORY`. A duplicate of a `Grant` handle refers to the same grant |
| `channel_create()` | Both ends carry `READ`, `WRITE` and `TRANSFER`. First end in `RAX`, second in `RDX`. Two slots and 512 bytes, or `NO_MEMORY` and nothing is made |
| `channel_write(h, bytes, len, items, n)` | Needs `WRITE`. `len` > 65,536 or `n` > 16: `INVALID_ARGS`. An item is 8 bytes: handle `u32`, rights `u32`. Section 8.3 gives the order of the checks. Peer end gone: `PEER_CLOSED` |
| `channel_read(h, buf, cap, handles, hcap)` | Needs `READ`. Bytes read in `RAX`, handles received in `RDX`; the handle values are written to `handles` as `u32`. Nothing queued: blocks, or `PEER_CLOSED` when the peer end is gone. Too small: D-K-24. Section 8.3 |
| `wait(h, signals, deadline)` | Needs `READ`. Section 8.4. Returns the signals that are set, or `TIMED_OUT` |
| `wait_many(items, n, deadline)` | An item is 16 bytes: handle `u32`, signals `u32`, observed `u32` (written by the kernel), 4 zero bytes. `n` 0 or > 16: `INVALID_ARGS`. Returns the index of the first item with a signal set |
| `dir_open(dir, name, len, rights)` | Needs `LOOKUP`. Section 8.5 |
| `file_read(h, offset, buf, len)` | `File` or `Grant`; needs `READ`. Copies min(`len`, 65,536, size − `offset`) bytes and returns the count; `offset` at or past the end returns 0. Only the bytes it copies must be writable in the caller, else `INVALID_ARGS` and nothing is copied |
| `file_stat(h, out)` | `File` or `Grant`; needs `READ`. Writes a `FileStat` of 80 bytes: `size` `u64`, `path_len` `u32`, `entry` `u32` (the index of the file's entry in the image, which is the registry id of a program), `path` [u8; 64] (with the leading `/`) |
| `grant_create(target, rights, actor, id_out)` | Section 8.6. `Grant` handle in `RAX`, `GrantControl` in `RDX`; the grant's id is written to `id_out` as a `u64` |
| `grant_revoke(control, actor)` | Needs `REVOKE`. Actor one of `prompt`, `shell`, `workbench`, a policy, else `INVALID_ARGS`. Returns `OK` whether or not the grant was still Active |
| `process_spawn(image, bootstrap)` | Section 8.10. `Process` handle in `RAX`, PID in `RDX` |
| `process_kill(process, actor)` | Needs `KILL`. Actor `init`, `shell` or `workbench`, else `INVALID_ARGS`. A process that has already ended: `OK`, nothing happens |
| `diag_note(diag, kind, text, len)` | Needs `WRITE`. `kind` 1 `asked` or 2 `denied`, else `INVALID_ARGS`. `text` is an `AuditNote` of 152 bytes and `len` must be 152: `pid` `u64`, `action` `u32`, `actor` `u32`, `reason` `u32`, `path_len` `u32` (≤ 128), `path` [u8; 128]. A PID that names no process that was ever started, or an unknown code: `INVALID_ARGS`; a process that has ended can be the subject |
| `console_read(console, buf, cap)` | Needs `READ`. `cap` 0: `INVALID_ARGS`. The caller must be able to write min(`cap`, 256) bytes at `buf`, else `INVALID_ARGS`; that is checked before the call waits. Returns 1 to min(`cap`, 256) bytes; blocks while none has arrived |

A call that needs a new slot when the table is at its class limit, or when the process cannot pay for another table page, returns `NO_MEMORY`.

### 8.3 Channels

A channel has two ends; each end has a queue of the messages sent to it. `channel_write`, after the checks on `h`, checks in this order and changes nothing unless all pass:

1. The byte buffer and the item array are readable in the caller (`INVALID_ARGS`).
2. Each item: its handle is in the table (`BAD_HANDLE`), carries `TRANSFER` (`ACCESS_DENIED`), and the rights asked are a subset of its own (`INVALID_ARGS`). No handle appears twice, none is an end of this channel, and none is a channel end with messages waiting (`INVALID_ARGS`, D-K-23).
3. The peer end exists (`PEER_CLOSED`).
4. The queue has room for one more message and these bytes, and the sender can pay for the message (`NO_MEMORY`).

Then the handles leave the sender's table, the message is queued, and readers waiting on the peer end are woken. A sent handle arrives with exactly the rights of its item.

`channel_read`, after the checks on `h`, with a message at the head of the queue: the buffer holds its bytes and `hcap` its handles (D-K-24); both buffers are writable in the caller (`INVALID_ARGS`); the caller's table has room for the handles (`NO_MEMORY`). If any check fails the message stays at the head of the queue. Otherwise the bytes are copied, the handles enter the caller's table, the sender is credited, and for each `Grant` handle that enters the table of a process other than the grant's creator for the first time, the grantee is recorded and the `granted` entry is written (section 8.6).

**Closing.** An end is gone when its last handle is closed and no queued message carries it. The other end then reports `PEER_CLOSED`, and the messages still waiting for the gone end are discarded: their senders are credited and the handles in them are closed, which can free further objects. The kernel works through this with a list, not by calling itself, so the depth of the kernel stack does not depend on what a program built.

**Why D-K-23 is enough.** For a channel end to be lost while still holding memory, a set of ends would each have to lie in a queue of the next. The last send that closed such a ring would have to carry an end whose queue already held a message, and that send is refused.

### 8.4 Waiting

| Object | Signals |
|---|---|
| `Channel` end | `READABLE` (a message is queued), `PEER_CLOSED` |
| `Process` | `EXITED` (it has exited, crashed or been ended) |
| `Console` | `READABLE` |

Any other type: `WRONG_TYPE`. `signals` 0, or a signal the type does not have: `INVALID_ARGS`. If a signal is already set the call returns at once. Otherwise, with deadline 0 it returns `TIMED_OUT`; else the thread waits (D-K-26). Deadlines are rounded up to the next tick. A handle that is closed, by its own process's end, while its thread waits on it simply goes with the thread. Ending a waiting thread removes its wait record and nothing else.

### 8.5 Files and directories

`abi::path::check` accepts a name of 1 to 64 bytes, each in `0x21`–`0x7E` and none a backslash, made of components separated by single `/`, with no empty component, no component `.` or `..`, and no `/` at the start or the end. `permd` applies it to what follows the leading `/` of a request; the kernel applies it in `dir_open`.

`dir_open(dir, name, len, rights)`: a name that fails the check, or `rights` not a subset of the `Dir` handle's rights, is `INVALID_ARGS`. The name is taken below the directory. If it is the path of an entry, the result is a `File`; if it is a prefix of entries followed by `/`, a `Dir`; otherwise `NOT_FOUND`. The new handle carries `rights`, less what its type cannot carry: a `File` has no `LOOKUP`. The image has no links, so no name leads outside the directory.

A `File` knows its entry, and from it its path, size and kind.

### 8.6 Grants

`grant_create(target, rights, actor, id_out)`: `target` must be a `File` (`WRONG_TYPE`, which is also the answer for a `Grant` or a `GrantControl`) with `GRANT` (`ACCESS_DENIED`). `rights` must be `READ`, or `READ` and `DUPLICATE` (`INVALID_ARGS`), and the `File` handle must carry `READ` (`INVALID_ARGS`). `actor` must be `prompt`, `shell` or a policy (`INVALID_ARGS`). `id_out` must be eight bytes the caller can write (`INVALID_ARGS`), checked before anything is made; the kernel writes the grant's id there, so that `permd`, `shell` and the audit log mean the same grant by a number, also after `permd` was restarted. It needs two slots, 256 bytes and a grant record (`NO_MEMORY`). The `Grant` handle carries `rights` and `TRANSFER`; the `GrantControl` handle carries `REVOKE` and nothing else, so it can be neither copied nor sent.

A grant is Active, Revoked or Released, and records what [04 §4](04-security-and-permissions.md#4-grants) lists. Its label is the action word, a space and the file's path with the leading `/`.

| Event | What the kernel does |
|---|---|
| The `Grant` handle first enters the table of a process that is not its creator | If the grant is Active: records the grantee and writes `granted` with the grantee as subject and the actor given at creation. A handle that arrives after the revocation gives nobody anything: no grantee is recorded and nothing is written |
| `grant_revoke`, or the `GrantControl` handle closes | If Active: becomes Revoked, `revoked` is written once, with the actor given, or `actor=kernel` and `reason=control-closed` or `broker-exit`. Otherwise nothing. The subject is the grantee; for a grant nobody has received yet the line says `pid=0 name=-`. When the control handle closes, the process that made the grant has its 256 bytes back |
| The last handle to the grant closes (the control handle does not count) | If it has a grantee: becomes Released (a Revoked grant keeps its revocation time), and `released` is written with `actor=kernel`. If it never had a grantee, its record is dropped and nothing is written. A duplicate counts as a handle, and so does a handle in a queued message |
| `file_read`, `file_stat` through a handle | Allowed only while Active; otherwise `REVOKED`, whether the grant is Revoked or Released, or its record was given to a newer grant (D-K-28). A handle to such a grant names nothing, and closing it writes nothing |

### 8.7 Audit log

The rings, kinds, actors and line format are those of [04 §8](04-security-and-permissions.md#8-audit-log). Fixed here: one sequence number, from 1, counts the entries of both rings in the order they are made; `t` is milliseconds since the kernel's clock started; the mirror line is written when the entry is made. `crashed` is written with the `CRASH` line and `ended` with the `KILLED` line. The rule for `denied` is D-S-6; its second is 1,000 ms on the entries' own times, from the first refusal. A further refusal of a process that has no entry left in the ring makes a new entry and a line. An entry that leaves a ring is simply gone. A subject without a name is printed as `name=-`. A path is stored in an entry as the bytes given, cut to 128, and escaped when a line is printed.

### 8.8 Console

The interrupt handler at vector `0x24` reads bytes from COM1 while the line-status register reports data, puts them in a ring of 256 bytes (a byte that does not fit is dropped and counted), wakes a reader, and sends the end-of-interrupt. The 8259 sees only the edges of line 4, so the handler reads until the chip has nothing more; after 1,024 bytes in one interrupt it has the chip make its request anew and returns. A reader that was woken runs at the next switch, at most one tick later. One `Console` object exists. The kernel still writes its log to COM1; nothing a person types is echoed by the kernel.

### 8.9 `Diag` additions

`diag_read` gains kinds, all needing `INSPECT`:

| Kind | Record | Cursor |
|---|---|---|
| 5 grants | `GrantRecord`, 168 bytes: `id`, `grantee_pid`, `creator_pid`, `created_ms`, `ended_ms` (`u64` each), `state` (1 Active, 2 Revoked, 3 Released), `rights`, `actor`, `handles` (`u32` each), `label` [u8; 112] | Lowest id; 0 starts at the oldest kept |
| 6 audit, main ring | `AuditRecord`, 216 bytes: `seq`, `time_ms`, `pid`, `grant` (0: none), `last_ms` (`u64` each), `kind`, `actor`, `reason`, `count` (`u32` each), `name` [u8; 16], `label_len` `u32`, 4 zero bytes, `label` [u8; 136] | Lowest `seq` |
| 7 audit, denied ring | The same record | Lowest `seq` |
| 8 handle counts | `HandleCounts`, 32 bytes: `pid` `u64`, then a `u16` count for each of twelve object types in the order of the table in 8.1, the rest zero | Lowest PID |

`ProcessRecord` keeps its 96 bytes: the four spare bytes become `kernel_kib`, and `state` 4 (`ended`) is now reached, by `process_kill`. `wait_reason` gains 2 (channel), 3 (process) and 4 (console).

### 8.10 Process start, kill and the critical flag

`process_spawn(image, bootstrap)`, with the checks on `image` before those on `bootstrap`: `image` must be a `File` (`WRONG_TYPE`) with `EXECUTE` (`ACCESS_DENIED`); `bootstrap` must be a channel end (`WRONG_TYPE`) with `TRANSFER` (`ACCESS_DENIED`). Its queue may already hold the launch message: D-K-23 is a rule of `channel_write` and does not apply here, because the end goes into a table and not into a queue. An entry that is not a program is `INVALID_ARGS`. An image the validator refuses is `INVALID_ARGS`, with the Milestone 2 line `SK:KERNEL:SPAWN_REFUSED name=<s> reason=<s>`. A full process table or too little memory is `NO_MEMORY` (`reason=table` or `reason=memory`). Too little memory includes the kernel stack of the new thread: it is mapped before the process enters the table and before its `SPAWN` line, and only when the frames it can take, its eight pages and two page tables, are all free. The caller needs a free slot for the `Process` handle while the bootstrap handle still has its own; without one the call is `NO_MEMORY` and nothing is started. On any failure the bootstrap handle stays where it was. On success it leaves the caller's table and is the new process's handle `0x1000` with `READ` and `WRITE`; the caller gets a `Process` handle with `READ` and `KILL`. Name, class, limit and flags come from the image's entry; the new process pays for its own memory.

When a process ends, for whatever cause, in this order: its threads stop; its handles close in slot order, with all that follows from each (sections 8.3 and 8.6; the reason for a revocation is `broker-exit`); the Milestone 2 teardown runs ([10 §8.3](10-milestone-2-spec.md#83-process-start)); `EXITED` is set. If its entry carries `critical`, the kernel then panics with `system service lost: <name>`.

`process_kill` ends a process in state `ended` and writes `SK:KERNEL:KILLED` and the `ended` entry with the actor given.

### 8.11 Messages between programs

Little-endian; the first `u32` is the type. All fit in 512 bytes. The kernel does not read them.

| Type | From → to | Fields | Handles, in order |
|---|---|---|---|
| 1 *launch* | `init` → every process | `scenario` `u32` (0 none, 1 `m3`, 2 `m3-dup`, 3 `m3-brokerkill`, 4 `m3-prober`, 5 `m3-brokerloop`), `flags` `u32` (bit 0: self-test), `registry_id` `u32` (the index of the program's entry in the image) | App: its end of a request channel, when `permd` runs. `permd`: root `Dir` (`LOOKUP`, `READ`, `GRANT`), `Diag` (`WRITE`), the asking end of the prompt channel, its end of the grant-admin channel. `shell`: `Console`, `Diag` (`INSPECT`), the deciding end of the prompt channel, its end of the grant-admin channel. `inspector`: `Diag` (`INSPECT`) |
| 2 *new client* | `init` → `permd` | `pid` `u64`, `registry_id` `u32` | The serving end of that app's request channel |
| 3 *new channels* | `init` → an app or `shell`, after `permd` was restarted | – | App: a new request end. `shell`: new prompt and grant-admin ends |
| 4 *test-event* | a process → `init` | `code` `u32`: 1 revoke-welcome, 2 kill-broker, 3 flood-in-place | – |
| 5 *test-cue* | `init` → `permd` | `pid` `u64`, `code` `u32` | – |
| 10 *request* | app → `permd` | `action` `u32`, `path_len` `u32`, `path` (at most 255 bytes) | – |
| 11 *reply* | `permd` → app | `status` `u32` | The `Grant`, with `READ` (and `DUPLICATE` under `m3-dup`), when the status is `OK` |
| 20 *ask* | `permd` → `shell` | `request_id` `u64`, `pid` `u64`, `registry_id` `u32`, `action` `u32`, `path_len` `u32`, `path` | – |
| 21 *answer* | `shell` → `permd` | `request_id` `u64`, `allow` `u32` | – |
| 22 *cancel*, 23 *result* | `permd` → `shell` | `request_id` `u64`; *result* also `outcome` `u32` (1 granted, 2 no such file) | – |
| 30 *list grants*, 32 *list waiting*, 34 *revoke grant* {`grant_id` `u64`} | `shell` → `permd` | – | – |
| 31, 33, 35 | `permd` → `shell` | 31: `count` `u32` (entries in this message), `remaining` `u32` (entries still to come), then for each entry `grant_id` `u64`, `pid` `u64`, `path_len` `u32`, `path`; a list takes as many messages as it needs, and the reader has all of it when `remaining` is 0. 33: the same shape for waiting requests, with the request id; the app's name and the time asked, which 03 and 04 also list, are read from `Diag` by whoever shows them. 35: `status` `u32` | – |

A message of an unknown type, of the wrong length, or with handles it should not carry is dropped by the receiver, which closes the handles.

### 8.12 Pure modules and their tests

| Module | Produces | Tests must show |
|---|---|---|
| `sk_kcore::objects` | `Slab<T>`: `insert(T) -> Result<Ref, NoMemory>`, `get(Ref)`, `get_mut(Ref)`, `remove(Ref) -> Option<T>`; `Ref { index, generation }` | A removed reference is not valid again after its place is reused; `insert` reports failure when told that memory is short, and changes nothing |
| `sk_kcore::handles` | The Milestone 2 table with `grow` by pages of 256 to a limit, and `set_rights` | Values are slot + generation as in 8.1; the 257th handle of an App table is refused; a closed value is `BadHandle` after its slot is used again; every value 0–8191 but the two held, and 4096 fixed pseudo-random values, are `BadHandle` on a table that holds two handles |
| `sk_kcore::ipc` | `Channels`: `create`, `write(end, bytes, items) -> Result<Wake, WriteError>`, `read(end, caps) -> Result<Message, ReadError>`, `close(end) -> Closed` (what was freed and whom to credit), `signals(end)` | Each numbered check of 8.3, broken one at a time, changes nothing; 64 messages fit and the 65th does not; 262,144 bytes fit and one more does not; a too-small read leaves the message and reports the sizes; closing an end discards its queue and closes the handles in it, to any depth, without recursion; the two-channel ring of D-K-23 cannot be built in either order |
| `sk_kcore::grants` | `Grants`: `create`, `duplicated(grant)`; `entered(grant, pid)`, `revoke(grant, how, now)` and `handle_closed(grant, now)`, each `-> Option<Note>` (what the audit log is told); `usable(grant) -> bool`, `file(grant)`, `records()`, `next_from(id)` | Revoke twice gives one event; a duplicate refers to the same grant and both stop at revoke; released is reported once, and not for a grant without grantee; the 257th Active grant is refused and an older ended record is replaced first; ids never repeat |
| `sk_kcore::audit` | `Log`: `push(Entry) -> Option<Line>`, which applies D-S-6 to an entry of kind `denied` and gives no line for a repeat; `main()`, `denied()`; `Label::of(action, path)`; `Line` formats as in 04 §8 | 257 entries keep the last 256; 1,000 refusals in one second give 8 lines and one entry whose count holds the rest; refusals never displace a main-ring entry; a quote, a backslash and a byte above `0x7E` in a path come out escaped; a path of 200 bytes is cut to 128 before escaping |
| `sk_kcore::waits` | `Wait { items: [(Ref, signals); 16], deadline }`, `wake_on(object) -> impl Iterator<Item = Tid>` | A waiter is woken by its object and by no other; a deadline wakes it; an ended thread leaves no record |
| `sk_kcore::rxring` | `Ring::push(byte) -> bool`, `pop() -> Option<u8>`, `dropped()` | Order is kept; the 257th byte is dropped and counted |
| `abi::diag` | `AuditFields(record)` prints the fields of an entry as an `AUDIT` line has them, and `Escaped(bytes)` the text between quotes; the kernel's line and `shell`'s `SK:SHELL:AUDIT` line both use them | An entry of each kind prints as 04 §8 says; a quote, a backslash and a byte outside `0x20`–`0x7E` come out as `\xNN` |
| `sk_broker::operator` | `LineEditor::push(byte) -> Typed` (`Nothing`, `Line(bytes)`, `TooLong`) and `parse(line) -> Result<Command, &str>`: the rules of `shell`'s input in section 9, kept out of the program so that the host can test them | CR and LF each end a line and an empty one is nothing; backspace and delete stop at the start; a line of 64 bytes is taken and one of 65 is refused whole; each command of section 9 is read; anything else is refused with `unknown command` or `usage: <form>`; an id is decimal digits that fit 64 bits |
| `sk_kcore::account` | `charge_bytes`, `credit_bytes` for kernel memory | A charge that would pass the limit changes nothing; pages and bytes add up against one limit |
| `abi::path` | `check` | Every refusal of 8.5 has a test; `docs/welcome.txt` passes |
| `abi::msg` | `encode`, `decode` for each type | A round trip for each; every truncation of a valid message is refused |
| `sk_broker::clients` | A table of at most 64 clients, each at a place: `add(pid, registry_id, channel)`, `request(place, now, path) -> Step` (`Refuse(reason)`, `Ask { request_id, path }`), `decided(place)`, `gone(place)`, `next_waiting(after)`. A request is checked in this order: one waits at a time; eight are looked at in a second, counted from the first of them; the path is `/` and a name that `abi::path::check` accepts. A refusal uses no request id | A second request while one waits is `busy`; the ninth in a second is `busy`, and a bad path is one of the eight; a bad path is `bad-path`; nothing in a message's bytes changes which client is charged |
| `sk_broker::policy` | `Policy::named(name)`, and `Policy::of_scenario(code)` because a launch message carries the scenario's code; `actor()`, `decide(path) -> bool`, `with_duplicate() -> bool`, `on_cue(code) -> Action` | The tables of section 9 |
| `sk_broker::admin` | `Table`: the grants `permd` issued and still holds the control handle of, at most 256, and 64 for one process; `room_for(pid)` says whether the process must first give up its own oldest entry. The answers to *list grants*, *list waiting*, *revoke grant* over it; a list takes as many messages as it needs | Revoke of an unknown id is `NOT_FOUND`; lists are in id order; a process at its limit gives up only an entry of its own, and a process without one is refused when the table is full |

## 9. Programs

**`libstill`.** Wrappers for the new calls; `Handle`, which closes its value when dropped; `Dir` and `File`, the handle types that only `init` and `permd` use; `recv`/`send` for the messages of 8.11; `StaticCell`, a value in the program's image that is handed out once, for tables too large for the 64 KiB stack; `alloc_bytes`, zeroed memory from `mem_alloc` that is never given back. `out!` now keeps to the output budget by itself: it counts its bytes in windows of one second from its first line and sleeps to the next window before a line that would take the window past 2,048 bytes, so no kernel window of 4,096 bytes is exceeded and no line is lost.

**`init`.** Reads the kernel's message. In a row without `permd` it closes the root, the full `Diag` and the `Console` once the programs are started. In a row with `permd` it keeps the root and the `Diag` for as long as it runs, because a `permd` that is started again needs them, and hands the one `Console` to `shell`. Its table:

| `test=` | Starts, in this order |
|---|---|
| none | `permd` (no policy), `shell`, `ticker`, `notes` |
| `m3`, `m3-dup`, `m3-brokerkill` | `permd` (that policy), `shell`, `ticker`, `notes` with the self-test flag |
| `m3-brokerloop` | The same four; `permd` has no policy, because nothing is asked |
| `m3-prober` | `permd` (policy `m3-prober`), `shell`, `ticker`, `prober-copyout`, `prober-chan-flood`, `prober-ask-flood`; then, when `copyout` and `ask-flood` have exited and `chan-flood` has sent *flood-in-place*, `notes` with the self-test flag |
| `m3-table` | `hello` 64 times. With `init` that is one process more than a boot has room for, so the last start is refused and `init` prints `SK:INIT:FAILED path=bin/hello step=spawn status=NO_MEMORY` |
| `m3-initexit` | Nothing; it prints `SK:INIT:EXITING` and exits with code 0 |
| `m2`, `m2-hello`, `m2-preempt`, `m2-prober` | The programs of that Milestone 2 scenario, in its order; `inspector` receives a `Diag` with `INSPECT`; `bin/bad-elf` is attempted last in `m2-prober` |

For each program it follows the steps of [03 §7.1](03-kernel-and-interfaces.md#71-launch-topology), in this order for an app: it starts the app, sends *new client* with the serving end to `permd`, and only then sends the app its *launch* message. An app cannot ask before it has its request end, so the serving end holds no message when it is sent (D-K-23). It makes a duplicate of the root with `LOOKUP`, `READ`, `GRANT` and `TRANSFER` for `permd` and sends it with the first three. It then waits, with `wait_many`, on `permd`'s `Process` handle and on the bootstrap channels. A *test-event* counts only under a `test=` option, and the PID in the *test-cue* that `init` passes on is the one it started on that channel. A row can hold programs back (`m3-prober` holds back `notes`): `init` starts them when the programs of the row that it waits for have ended, which it sees as the end of their bootstrap channels, and a *flood-in-place* has come. Any other message on a bootstrap channel is dropped; one that is longer than 512 bytes or brings handles makes `init` close its end of that channel. When `permd` has ended it starts a new one with a new root, new prompt and grant-admin channels and the same `test=` option, and sends `shell` its *new channels* first; then, for each app still running, *new client* to `permd` and after it *new channels* to the app. The new `permd` takes the place of the old one in `init`'s table, and `init` waits for its end as for the first. At the sixth end of `permd` `init` prints `SK:INIT:PERMD_LOST restarts=5` and exits with code 1 (D-S-9).

**`permd`.** For each request, in this order: the type and length of the message; `clients::request` (bad path, busy); the `asked` note; the decision (the test policy at once, or *ask* to `shell` and wait for *answer*); for a refusal the `denied` note and the reply `ACCESS_DENIED`; for an allowance `dir_open(root, path, READ + GRANT)`, and if that is `NOT_FOUND` the `denied` note with `reason=no-file` and the reply `ACCESS_DENIED`; otherwise `grant_create`, close the `File` handle, send the reply with the `Grant`, keep the `GrantControl`. Request ids count from 1 in each `permd` and it never uses one twice. It knows a client only by the channel end `init` sent with *new client*. When a client's channel reports `PEER_CLOSED` it cancels a waiting request with a `denied` note (`actor=permd reason=requester-exit`) and closes that client's control handles.

What the order above leaves open: `permd` takes any message off a queue, whatever its size, to drop it. Without a test policy the decision is `shell`'s: if the *ask* cannot be sent, or `shell`'s end of the prompt channel is gone, the request is refused at once with `actor=permd reason=busy`, and so is every request that waited there. After an *answer* that allows, `permd` sends *result* with outcome 1 when the grant went out and 2 when the path named no file; when the allowance failed in another way it sends *cancel*; after a refusal it sends nothing, and when the requester ends first it sends *cancel*. An *answer* for a request that does not wait is dropped. A list is sent whole, one message after the other; a message that finds `shell`'s queue full is tried again for one second, and then the rest of the list is given up. *revoke grant* is `grant_revoke` with the actor `shell`, and the answer is its status; an id `permd` does not list is `NOT_FOUND`. A *request* with an action other than `read` is answered `INVALID_ARGS` and leaves no entry, for the log has no word for it. A path that names a directory is refused like a missing file, with `reason=no-file`; any other failure of `dir_open` or `grant_create` is refused with `reason=busy`. If the reply with the grant cannot be delivered, `permd` closes the grant, which then leaves no trace (D-K-29), and writes `denied` with `actor=permd` and `reason=requester-exit`, or `reason=busy` when the app's queue is full. `permd` cannot see an app closing its handle to a grant, so its table of issued grants (8.12) has a limit: a process at its limit loses its own oldest entry, whose control handle `permd` closes (`revoked actor=kernel reason=control-closed` if that grant was still Active). After a revocation `permd` closes the control handle and no longer lists the grant.

Test policies (`sk_broker::policy`):

| Policy | Allows | On cue *revoke-welcome* for a PID |
|---|---|---|
| `m3`, `m3-prober`, `m3-brokerkill` | `/docs/welcome.txt`, `/docs/large.bin`, `/docs/absent.txt` (which names no file); refuses everything else | Calls `grant_revoke` twice on the newest grant of that PID for `/docs/welcome.txt` and prints `SK:PERMD:REVOKE grant=<id> first=OK second=OK` |
| `m3-dup` | The same, and creates each grant with `DUPLICATE` | The same |

**`shell`.** Waits on the console, the prompt channel and the grant-admin channel. A line ends at CR or LF; backspace and delete remove a byte; other bytes below `0x20` are ignored; a line longer than 64 bytes is refused. Commands: `ps`; `grants`; `requests`; `grant <id>`; `deny [id]` (the oldest waiting request when no id is given; a grant always names its request, D-S-10); `revoke <grant id>`; `audit [all]` (the last 20 entries of each ring, or all). `ps` and `audit` read `Diag`; the others are the messages of 8.11, and the audit actor of what they cause is `shell`. The editing and the commands are `sk_broker::operator` (8.12).

What that leaves open: `shell` prints every line it read as `SK:SHELL:CMD` before it acts on it. `grant`, `deny` and `revoke` print nothing when they succeed; the kernel's `AUDIT` line is the answer. A request leaves `shell`'s list of waiting ones when it is answered or cancelled. `ps` prints the processes in PID order, with a `state` of `running`, `sleeping`, `waiting-channel`, `waiting-process`, `waiting-console`, `exited`, `crashed` or `ended`. `audit` prints the main ring and then the ring of refusals, each oldest first, and `count=` is the entry's own count. It reads each ring twice, once to see which entries are there and once to print them. An entry that is added meanwhile is not printed: printing is slow, and programs that keep adding entries would otherwise keep `shell` in the command, away from the console and the requests. `grants`, `requests` and `revoke` wait two seconds for `permd`. What goes wrong is one `SK:SHELL:ERROR` line, with one of these texts: `unknown command`, `usage: <the command's form>`, `line too long`, `no broker`, `no such request`, `nothing waits`, `no such grant`, `revoke: <STATUS>`, `no answer from the broker`, `the broker did not send the whole list`, `request <id>: no such file`, `console: <STATUS>` (after which the console is no longer read), `the table could not be read`, `the log could not be read`. Text between quotes is escaped as in an `AUDIT` line. After *new channels* `shell` closes the ends it had and forgets the requests that waited on them. It serves each of its sources (`init`, the console, the two channels to `permd`) by the handle it has at that moment and by signals read at that moment, never by what an earlier wait saw: serving one source can replace the handle of another or read it empty.

**`notes`.** Without the self-test flag: it asks for `/docs/welcome.txt`; when granted it prints `NOTES line="<first line>"` and reads again every second; when a read fails it prints `NOTES read=<status>`, which is `NOTES read=REVOKED` after a revocation, and asks once more; when refused it prints `NOTES denied` and sleeps for good. With the flag it runs the checks below, prints one line for each, then `NOTES_DONE checks=<n>`, and exits with code 0 while it still holds its Active grants. Each line names a criterion of [06](06-milestones.md).

| Line | What `notes` did | Must print | Criterion |
|---|---|---|---|
| `N01 guess` | `file_read` of one byte on every value 0–8191, on 4096 values from a fixed generator, and on each handle it holds; each distinct value counts once | `held=2 wrong_type=2 bad_handle=12286 ok=0 other=0` | 2 |
| `N02 reuse` | Creates a channel, closes both ends, creates another, tries the two closed values with `wait`, then closes the second pair | `closed=BAD_HANDLE,BAD_HANDLE new=0x2002,0x2003` | 2 |
| `N03 wrongtype` | `dir_open`, `process_spawn` and `grant_create` with each handle it holds; a call's word is `WRONG_TYPE` only when every handle gave it | `dir_open=WRONG_TYPE process_spawn=WRONG_TYPE grant_create=WRONG_TYPE handles=2` | 3 |
| `N04 request` | Asks for `/docs/welcome.txt` | `status=OK` | 4 |
| `N05 read` | Reads the whole file through the grant | `bytes=<n> sha256=<hex>`, equal to the host's | 4 |
| `N06 guess` | N01 again | `held=3 wrong_type=2 bad_handle=12286 ok=1 other=0` | 4 |
| `N07 wrongtype` | N03 again, the grant handle included | The same three statuses, `handles=3` | 3 |
| `N08 delegate` | `handle_duplicate` on the grant; a `channel_write` that carries it, on a channel `notes` made for this; a read | `duplicate=ACCESS_DENIED send=ACCESS_DENIED read=OK` | 6 |
| `N09 request` | Asks for `/docs/secret.txt` | `status=ACCESS_DENIED` | 5 |
| `N10 request` | Asks for `/docs/absent.txt` | `status=ACCESS_DENIED` | 5 |
| `N11 large` | Asks for `/docs/large.bin`; reads into a 200 KiB buffer, then in a loop | `first=65536 bytes=204800 sha256=<hex>` | 7 |
| `N12 revoked` | Sends *revoke-welcome*; calls `file_stat` every tick until it is not `OK` (at most 5 s); then `file_read` | `stat=REVOKED read=REVOKED` | 8 |
| `N13 request` | Asks for `/docs/welcome.txt` again | `status=OK` | 8 |
| `N14 again` | Reads through the old handle and through the new one | `old=REVOKED new=OK` | 8 |

Under `m3-dup`, N08 is `N08 duplicate wide=INVALID_ARGS narrow=OK read=OK send=ACCESS_DENIED spare=OK closed=OK after=OK` and N12 adds `dup=REVOKED` (criterion 10). The last three words of N08 are a third handle that `notes` makes and closes again, and a read through the first handle after that: a duplicate counts as a handle of the grant, so closing one of three releases nothing. Under `m3-brokerkill`, after N05 it sends *kill-broker*, waits on its request end for `PEER_CLOSED` (at most 5 s), reads through the grant, and prints `N20 broker read=REVOKED channel=PEER_CLOSED`; it then waits for *new channels* (at most 5 s), asks again, prints `N21 request status=OK` and `N22 read=OK` (criterion 14), then `NOTES_DONE checks=8`, and exits with code 0. Under `m3-brokerloop` it runs no check: five times it sends *kill-broker* and waits for *new channels*, then prints `N30 broker restarts=5`, sends *kill-broker* a sixth time and sleeps.

The sweep goes to 8191, not to 4095 as [06](06-milestones.md) first said. No handle value is below 4096, because a generation is never 0, so a sweep of 0–4095 can meet no handle of any process. The values 4096–8191 are every slot with generation 1; at that point of the run they include handles that are live in the tables of `init`, `permd` and `shell`, and `notes` must get `BAD_HANDLE` on each of them (the review of Milestone 2 found this gap in the probe `handles`). The fixed generator and its seed are in `stillkey-abi`; a host test shows that none of its 4096 values is a handle value `notes` can hold.

**Probes** (binaries of the package `prober`):

| Binary | Does | Must print |
|---|---|---|
| `prober-copyout` | Creates a channel, writes 16 bytes, reads into its own text, once plain and once with `EFLAGS.AC` set, then into a buffer on its stack | `PROBE copyout text=INVALID_ARGS ac=INVALID_ARGS data=16`, then exit 0 |
| `prober-chan-flood` | 1: `channel_create` until refused. 2: one-byte messages to a channel it never reads until refused. 3: 65,536-byte messages, four to each end of its other channels in turn (a queue holds 262,144 bytes), until one is refused. Then it closes one channel that holds no message, which gives it 512 bytes back, sends *flood-in-place* (72 bytes) and sleeps for good, holding everything else | `PROBE chan-flood channels=127 create=NO_MEMORY small=64 write=NO_MEMORY big=<n> big_write=NO_MEMORY`, where 200 ≤ *n* ≤ 255, and no `EXIT` line |
| `prober-ask-flood` | 1,000 requests for `/docs/none-<i>.txt`, as fast as they are answered | `PROBE ask-flood sent=1000 denied=1000 other=0`, then exit 0 |

The first two phases of `chan-flood` are criterion 12; the third shows the memory limit itself, which the queue limits would otherwise hide. The figures: 254 free slots give 127 channels; a queue takes 64 messages; a 65,536-byte message costs 65,600 bytes, so a limit of 16 MiB allows at most 255 of them, and fewer by what the program's own pages, table and channels cost.

## 10. Acceptance tests

| Test | Kind | Passes when |
|---|---|---|
| `m3-unit` | Host | `cargo test --locked` passes for `stillkey-abi`, `sk-bootfs`, `sk-kcore`, `sk-broker`, `sk-elf`, `stillkey-bootinfo` and `xtask`. No user program's sources contain a `File` or `Dir` handle type outside `init`, `permd` and `libstill` (a check by text) |
| `m3` | Scenario `test=m3`, run alone as `cargo xtask test m3-grant` | Criteria 1–9 and 15 of [06](06-milestones.md): the `SPAWN` lines of section 7 with `handles=1`; `SK:PERMD:POLICY name=m3` from PID 2 before the first `AUDIT` line; lines N01–N14 exactly, with the two digests computed on the host; the `AUDIT` lines in order: asked, granted (welcome), asked, denied (secret), asked, denied `reason=no-file` (absent), asked, granted (large), revoked `actor=policy:m3` once for the first grant id, asked, granted (welcome, a new id), and after `SK:KERNEL:EXIT pid=5` one `released` for each of the three grant ids, the revoked one included; `SK:PERMD:REVOKE … first=OK second=OK`; every `granted` follows an `asked` of the same PID and object; `seq` rises by one from 1 and `t` never falls; the text of `secret.txt` is nowhere in the log; `ticker` counts without a gap to the last line; no `PANIC`, `CRASH` or `FAILED` |
| `m3-dup` | Scenario | As `m3` with the policy name and actor `m3-dup`, the N08 and N12 lines of that variant (criterion 10) |
| `m3-prober` | Scenario | Criteria 11–13 and 15: the three `PROBE` lines of section 9; the policy name and actor `m3-prober`; for `ask-flood`'s PID at least 8 and at most 8 × (*s* + 1) `asked` lines and as many `denied` lines, where *s* is the whole seconds between the first and the last of them by their `t` (the kernel counts its seconds from the first refusal, so a second cut any other way can hold more than 8); then the whole `m3` sequence for `notes` (PID 8), which is started only when `copyout` and `ask-flood` have ended and `chan-flood` has printed its line, while `chan-flood` is still alive; no `PANIC` |
| `m3-brokerkill` | Scenario | Criterion 14: `AUDIT … kind=ended pid=2 name=permd … actor=init`; `revoked … actor=kernel reason=broker-exit` for the grant id of N04; N20; a second `SPAWN … name=permd` with PID 6 and `SK:PERMD:POLICY` from PID 6; N21 and N22 with a `granted` under a new id. After that policy line the harness types `grants`: `shell` prints `SK:SHELL:READY`, `SK:SHELL:CMD text="grants"`, `SK:SHELL:GRANTS count=<n>` and *n* `GRANT` rows and nothing else; *n* is 0 or 1, and a row names the grant made after the restart; no `SK:SHELL:ERROR` line |
| `m3-brokerloop` | Boot test, ends itself | D-S-9, which no criterion of 06 names: `permd` is started six times, as PID 2 and PIDs 6 to 10, and ended six times (`SK:KERNEL:KILLED`); `N30 broker restarts=5` before the sixth end; then `SK:INIT:PERMD_LOST restarts=5`, `SK:KERNEL:EXIT pid=1 name=init code=1`, a panic that names `system service lost: init`, and status 37; no eleventh process |
| `m3-table` | Scenario | The limit of 64 processes in a boot, which no criterion of 06 names: 64 `SPAWN` lines, for PIDs 1 to 64; one `SK:KERNEL:SPAWN_REFUSED name=hello reason=table` and `init`'s `SK:INIT:FAILED path=bin/hello step=spawn status=NO_MEMORY`; the 63 programs that were started exit with code 0 and are cleaned up; no `CRASH`, no `PANIC`, no PID 65 |
| `m3-initexit` | Boot test, ends itself | Status 37; `SK:INIT:EXITING`; a panic that names `system service lost: init` |
| `m3-shell` | Scenario with input, no `test=` | The script: after `SK:SHELL:ASK id=1 pid=5 name=notes path="/docs/welcome.txt" action=read` type `grants` (answer `count=0`), `grant 1` (then `granted … actor=shell` and `NOTES line="Welcome to Stillkey."`), `grants` (one `GRANT` line with that id), `revoke <id>` (then `revoked … actor=shell` and `NOTES read=REVOKED`), and after the second `ASK` type `deny` (then `denied … actor=shell` and `NOTES denied`), `audit` (the three decisions with `actor=shell`), `ps` (`dir=1` for `init` and `permd`, `dir=0` for every other process). No `SK:PERMD:POLICY` line anywhere. The check also wants: exactly the six audit entries of this run, in order, with their actors; each command line before the entry it caused, and that before the line of `notes`; `shell`'s lines other than `AUDIT` and `PS` exactly as the script implies, from `shell` and from no other process; one `SK:SHELL:AUDIT` line for each entry of the log, the same fields, `count=1`; five `PS` rows with exactly the nine keys; the ticker running without a gap |
| `m3-frames` | Boot test, `test=m2-hello check=frames` | The kernel short of frames, which no criterion of 06 names; [04](04-security-and-permissions.md) says that an allocation that fails inside a system call returns `NO_MEMORY` and does not stop the kernel. When `init` has been started and nothing has run, the kernel takes every free frame out of its allocator and then, with exactly the frames named free: maps a page of the heap far from every page table (one frame: the page takes it and none is left for a table); maps a kernel stack (one frame fewer than its eight pages); starts `bin/hello` with no free frame, with one, with two, until it starts. Each refusal must give every frame back and leave no process and no `SPAWN` line: `SK:KERNEL:SELFTEST name=frames heap=refused stack=refused spawn=refused tries=<n> pid=2`. The boot then goes on as `m2-hello` with a second `hello` as PID 3; both end with code 0 and give back the same number of frames; status 0, no `PANIC` |
| `m2`, `m2-hello`, `m2-preempt`, `m2-prober` | Scenarios | As accepted, with the changes of D-K-20 |

Criterion 16 stays a check by a person: `cargo xtask run`, and `cargo xtask run --cmdline "test=m3-prober"` to read `audit` after the flood.

**Order and repeats.** `cargo xtask test m3` runs `m3-unit` once; then `m3`, `m3-dup`, `m3-prober`, `m3-brokerkill`, `m3-brokerloop`, `m3-table`, `m3-initexit`, `m3-shell` and `m3-frames` `--repeat` times each. `m2-repro` already compares every built file and so covers the new programs. `cargo xtask test all` is `m1`, `m2`, `m3`.

**Acceptance (D-W-5):** `tools/acceptance.sh 20` — `cargo xtask test all --repeat 20` in dev and release, under KVM and TCG, with no failure.

## 11. Implementation order

Each step is committed on a branch `milestone-3` when its check passes. "RED" is the failure to see before the code exists.

| Step | Work | Consumes → produces | Check |
|---|---|---|---|
| 0 | Independent review of this document against 03, 04 and 06; correct it | – | Findings in `docs/records/` |
| A | `stillkey-abi`: the constants of section 4, `msg`, `path`, the new `diag` records, with tests that pin every number and size | → all constants and wire structures | RED: the tests name constants that do not exist. `cargo test --locked -p stillkey-abi` |
| B | `sk_kcore::{objects, handles, account}` with tests | A → `Slab`, `Ref`, growing tables, byte charges | `cargo test --locked -p sk-kcore` |
| C | `sk_kcore::{ipc, waits}` with tests | B → `Channels`, `Wait` | The same |
| D | Kernel: `syscall.rs` split out of `proc.rs` with no change in behaviour; `object`, `ipc`; calls 10–14 and 26; the Waiting state and wake-ups; kernel memory charged; heap window checked | A–C → channels in the kernel | RED: a new program `chan-test` (a manifest row for this step only) fails with `INVALID_ARGS` on call 11. Then it prints `CHAN_OK` after sending itself a message with a handle, in both profiles; `cargo xtask test m2` still passes |
| E | `fsobj`, calls 15–17; `process_spawn`, `process_kill`, the critical flag; the `Console` object, which nothing can read from yet; the kernel starts `init`; `init` with the Milestone 2 rows; the row for `chan-test` goes; `inspector` and `handles` changed; `selftest.rs` | D → `init` starts programs | RED: `m2` fails with `no SPAWN line for init`. Then `cargo xtask test m2` passes in both profiles with the expectations of D-K-20, and `m3-initexit` passes |
| F | `sk_kcore::{grants, audit}` with tests; kernel `grant`, `audit`; calls 10 (grants), 18, 19, 22; `Diag` kinds 5–8 | B, E → grants and the log | Host tests; a boot under `test=m2` shows `AUDIT … kind=crashed … name=faulter`. `kind=ended` is first seen in step H, where `init` ends `permd` |
| G | `sk-broker` with tests; `permd` with policies; `init` rows for `m3`, request channels, test events; `gen:large` and the three files; `notes`; a first `shell` that reads its launch message, prints `SK:SHELL:READY` and waits | F → the `m3` run | RED: `m3` fails with `no SK:PERMD:POLICY line`, then line by line. Then `m3` and `m3-dup` pass under both accelerators |
| H | `permd` restart in `init`; `notes` broker variants | G | RED: `m3-brokerkill` fails with `no second SPAWN of permd`. Then it passes, and so does `m3-brokerloop` |
| I | The three probes; `init` rows `m3-prober` and `m3-table` | G | RED: `m3-prober` names the first missing `PROBE` line, `m3-table` the missing `SK:INIT:SCENARIO` line. Then both pass |
| J | `sk-serial` receive, `rxring`, `console_in`, call 27; the rest of `shell` (input, the commands, its side of the prompt and grant-admin messages); the prompt and grant-admin messages in `permd`; `Serial::Socket` and the script runner in `xtask` | G → the operator path | RED: `m3-shell` times out waiting for `SK:SHELL:ASK`. Then it passes; then `cargo xtask run` by hand once |
| K | `m3-unit`; `test m3` and `test all`; one mutation pass with `tools/mutate.py` over the new pure modules; the acceptance commands; status paragraphs in this document, 06, 01 and the README | all | Section 10 |

### 11.1 Checkpoints

| Checkpoint | Shows | Contains |
|---|---|---|
| 1 | Channels work, and `init` starts every program: `m2` passes on the new start path, `m3-initexit` passes | Steps A–E |
| 2 | Grant and revoke: `m3`, `m3-dup` | Steps F and G |
| 3 | The broker's end, the floods, the shell, and the acceptance commands | Steps H–K |

### 11.2 Result (2026-11-27)

Every step of section 11 is built, with one commit or more for each on the branch `milestone-3`. The last step made faults on purpose, in the kernel by hand and in the pure modules with `tools/mutate.py`, and had three reviewers with a fresh context read the branch. What they found, what was fixed with a test that failed first, and what was left with its reason is in [records/milestone-3-review.md](records/milestone-3-review.md).

**Acceptance.** `cargo xtask test all --repeat 20` on commit `e66484f`, in the four rows of D-W-5 ([records/milestone-3-matrix.txt](records/milestone-3-matrix.txt)):

| Row | Results | Failed | Seconds |
|---|---|---|---|
| `dev-kvm` | 546 | 0 | 1795 |
| `dev-tcg` | 546 | 0 | 1873 |
| `release-kvm` | 546 | 0 | 1772 |
| `release-tcg` | 546 | 0 | 1854 |

Each row has 546 results, and the script's last line is `MATRIX repeat=20 result=pass`. This is the second run of the matrix. The first, on commit `2c5b6bc`, failed in all four rows for two reasons that lay in the tests and the emulator, not in the kernel or a program; section 5 of the review record has both, with the evidence.

**Not done by a person.** Criterion 16: the shell at a keyboard, and the repeat count after the flood of requests. The project's owner wrote on 2026-11-27: "for now just finish all the milestones we had and auto approve everything, present me the final product when everything's done and let me know at the end if there's anything you want my judgement on". The build therefore did not stop at its checkpoints. No person has reviewed a checkpoint of this milestone, and nothing here says it was accepted.

**Left for the owner's judgement.** Question 6 of section 16: the kernel heap keeps the memory it was given.

## 12. What to review hardest

1. **A duplicate copies the grant instead of referring to it, so a revoke misses it.** Owner: the `grants` host tests (step F) and `m3-dup` (N12 `dup=REVOKED`).
2. **A failed `channel_write` moves some handles and not others.** Owner: the `ipc` tests that break each check of 8.3 in turn (step C); N08 (`read=OK` after the refused send).
3. **An object is freed while something still refers to it, or never.** Owner: the `objects` generation tests and the `ipc` close tests (steps B, C); `m3-brokerkill`, where a whole process's handles close at once; the D-K-23 ring test.
4. **Kernel memory used for a program is not charged to it.** Owner: `account` tests (step B) and all three phases of `chan-flood`, with `notes` served while the flood is in place.
5. **`permd` trusts something a request says.** Owner: the `clients` tests (step G): the client is the channel, never a field. And the path check: every refusal of 8.5 has a test, in `abi::path`, used by both `permd` and the kernel.

Also to be read with care, though a test covers each: the copy-out in `channel_read` to a read-only page (`copyout`); that existence is looked at only after the decision (the `asked` line before both refusals of criterion 5); that `grant_create` and `process_spawn` refuse a `Grant` (N07).

## 13. Coverage check against the design

| Criterion of [06](06-milestones.md) | Where it is met |
|---|---|
| 1 policy line, `handles=1` | Section 7; test `m3` |
| 2 handle guessing, generation | 8.1; N01, N02 |
| 3 wrong type for `dir_open`, `process_spawn`, `grant_create` | 8.2, 8.6, 8.10; N03, N07 |
| 4 asked, granted, exact bytes, one more valid value | 8.6, 8.7; N04–N06; the audit order in `m3` |
| 5 refused and missing both `ACCESS_DENIED`, asked first | Section 9 (`permd`); N09, N10 |
| 6 no duplicate, no send | 8.2, 8.3; N08 |
| 7 at most 64 KiB per read | 8.2; N11 |
| 8 `REVOKED`, second revoke harmless, new id | 8.6; N12–N14; `SK:PERMD:REVOKE` |
| 9 released at exit | 8.6, 8.10; the `released` lines in `m3` |
| 10 duplicate with fewer rights, both revoked | `m3-dup` |
| 11 copy-out | `prober-copyout` |
| 12 channel and handle flood | `prober-chan-flood` phases 1 and 2 |
| 13 request flood | D-S-6, D-S-7; `prober-ask-flood` |
| 14 broker killed and restarted | 8.10; section 9 (`init`); `m3-brokerkill` |
| 15 `ticker` and no panic | Every scenario |
| 16 the operator, by a person | `cargo xtask run`; and by the tool, `m3-shell` (D-W-9) |
| Deliverables: `object`, `ipc`; calls 10–22, 26, 27; `Console`; limits and charging; audit log and mirror; `init`, `permd`, `shell`; `notes`; three probes; test files; policies | Sections 3, 4, 5, 8 and 9 |

## 14. Assumptions this milestone verifies

| # | Assumption | Check, and fallback |
|---|---|---|
| A-24 | QEMU's file character device with `input-path=` hands the guest the bytes written to a named pipe, and its file holds every byte the guest sends, once each | `m3-shell` and `m3-brokerkill`; a boot by hand in which QEMU's trace of the guest's writes to the port and the file were compared byte for byte. The first form, a socket with `logfile=`, held only while the harness read the socket fast enough: with a reader that lagged, the file had bytes the guest never sent |
| A-25 | The emulated 16550 raises IRQ 4 for a received byte when `OUT2` is set and the 8259 line is unmasked, under KVM and TCG | Step J: the first typed line arrives. Fallback: none; the shell needs it |
| A-26 | `sha2` with its software backend builds for the user target and hashes 200 KiB in well under a second under TCG | Step G: N11. It held, with `--cfg sha2_backend="soft"` set for the target, because ring 3 has no SSE state: N11 passes in both profiles under KVM and TCG |
| A-27 | Thirty-four entries and about 1 MiB of programs and files fit the image limits (64 entries, 32 MiB) | `cargo xtask build` in step J, when the last row is added; step G shows that the three files fit. As first built it did not hold: debug information made the dev image larger than 32 MiB. It holds since `user.ld` discards that (section 5) |

## 15. Not in this milestone

`Memory` objects, mapping, the keyboard, surfaces, the desktop, the Workbench and the prompt (Milestone 4). Calls 23–25 and 28. `INSPECT_REGISTERS` in anyone's hands. Sending a file grant to another process, and so revocation that reaches a second process (D-S-1; [04 §9](04-security-and-permissions.md#9-what-each-milestone-demonstrates) says so). Writable storage; decisions that outlive a restart. More than one thread per process. More than one CPU. An allocator in `libstill`. A file chooser in place of an app-named path (D-S-5). A defence against a `permd` or `init` that misbehaves: both are trusted.

## 16. Open questions

Each has an answer built into this document, and each could reasonably be decided the other way. On 2026-11-11 all five were left as this document has them.

1. **The Milestone 2 tests change (D-K-20).** They keep their properties but run under `init`, with PIDs one higher. The other way is a frozen Milestone 2 mode in the kernel, which keeps the accepted expectations and tests a start path that nothing else uses.
2. **How refusals are counted (D-S-6) and the cap of 8 requests a second (D-S-7).** Both close a gap in [04 §8](04-security-and-permissions.md#8-audit-log): as written there, a person's two refusals for two paths would share one entry, and an app under a test policy could fill the main ring with `asked` entries.
3. **The shell is also tested by the tool (D-W-9).** It needs a named pipe for typed input in two tests. Without it, serial input is checked only when a person runs the shell.
4. **Two kinds of handle cannot be sent (D-K-23).** No program in Milestones 3 or 4 needs to send either. The other way is a collector for channel ends nothing can reach.
5. **`init` gives up after five restarts of `permd`** and the system stops, where it could also go on without a broker (no new grants, existing ones revoked).
6. **What the kernel heap keeps (added on 2026-11-27, from the review of the built milestone).** The charges of D-K-22 bound what a program has in use at one moment. They do not bound what the heap keeps afterwards. A page that was cut into blocks of one size serves only that size from then on, and the heap gives no frame back to the system. A program that fills its limit with messages of one size, lets them go and does the same with the next size can leave the heap holding several times its 16 MiB limit: about 140 MiB for one app through the eight block sizes, by arithmetic and not by measurement. That memory is lost to programs until the next boot. Running out is then a refusal (`NO_MEMORY`) and not a stop, which `m3-frames` shows. The other way is a heap that returns whole pages to its pool and frames to the system, and charges for the block a request really takes; that is work for a later milestone.
