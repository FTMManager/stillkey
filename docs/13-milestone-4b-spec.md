# 13 · Milestone 4, stage 4b specification: the assistant

Status: **built; passes its tests** ([11.1](#111-result-2026-12-24)). No person has reviewed it. Written on 2026-12-05 from [03 §5.9](03-kernel-and-interfaces.md#59-assistant-stage-4b), [04 §11](04-security-and-permissions.md#11-delegation-to-an-assistant-stage-4b), [05 §3.4](05-ui-design.md#34-assistant-stage-4b) and the stage 4b section of [06](06-milestones.md#stage-4b--assistant), and from the code of stage 4a as it stands. It has had the author's own check against those documents (section 13). Choices this document adds are marked **D-A-10 … D-A-16**, **D-K-36 … D-K-38**, **D-K-45**, **D-S-13**, **D-S-14**, **D-UI-13**, **D-UI-14** and **D-W-15 … D-W-17** and are listed in [01 §3](01-overview-and-architecture.md#3-design-decisions). Section 16 lists the ones most open to question.

> **For whoever implements this:** work the steps of section 11 in order, test first. Never run two `cargo xtask test` commands at once. Everything stays in the VM. No API key is ever typed, stored, printed or put in a file of this repository; the provider back end of section 9.8 reads it from the host's environment and is run by the machine's owner only.

## 1. Outcome

The launcher has a row "Assistant", marked Outside. A person starts it, types a task, and a model outside the machine answers through a serial link that one program, `modeld`, holds. When the model wants to start an app, read its outline, type into it or end it, the assistant asks for exactly that, the request appears as one sheet with a line for each thing asked, and the person ticks what they allow. What was allowed is a kernel grant: it is listed in the Workbench with a count of uses, revoked there one at a time, and revoked all at once with `F10`. Keys the assistant sends reach the one app its grant names, marked as injected, and never a sheet, the launcher, the Workbench or a reserved key. A model that obeys hostile text gains nothing beyond the grants.

What is new below the programs: a second serial port as a `Link` object with two calls, a `Grant` that forwards to one end of a channel, and a wait that takes 32 things. Nothing else in the kernel changes shape.

The stage is done when `cargo xtask test m4` passes with the five scenarios of section 10 added, three of which together check criteria 22–37 of [06](06-milestones.md#stage-4b-pass-criteria), and every scenario of stage 4a still passes. The run against a real model that 06 asks of a person is left to a person at the machine; nothing here is tested against a real provider by the implementer, and the final report says so.

## 2. Decisions this specification adds

| # | Decision | Alternative | Cost of changing later |
|---|---|---|---|
| D-A-10 | **`modeld` is started when it is first needed.** `init` starts it before it starts the first program whose registry row declares Outside, and not at boot. "No 4a scenario starts `modeld`" is then a property of the system and not a branch on the scenario. When `modeld` ends, `init` starts it again as it does `permd` (five times in a boot; after that there is no model, and nothing stops) and sends every Outside program that runs a new model channel | Start it in every desktop boot (every PID of the 4a walks moves by one); or only under the assist scenarios (a system that is another one under test) | One function of `init` |
| D-A-11 | **`init` keeps the `Link` and hands `modeld` a second handle.** The kernel's first message brings the `Link` with `READ`, `WRITE`, `DUPLICATE` and `TRANSFER`, the last because a second handle can be sent only with `TRANSFER`, which it has only if the first has it; `modeld` gets a duplicate with `READ` and `WRITE` only, which it can neither copy nor send on. `init` never reads or writes it. I12 reads: only `init` and `modeld` hold the `Link` | One handle, moved to `modeld`: a `modeld` that is started again would have none | One line of `init` |
| D-A-12 | **The conversation is kept on the host.** The guest sends the bridge only what is new, the person's text or the result of a tool call, with the list of tools the assistant holds grants for at that moment. The bridge keeps the turns of each program and builds the provider's request from them. A frame of the link carries at most 4,096 bytes of text, and a longer text is cut and ends with the mark ` [cut]` | The whole conversation in every frame, as [04 §11](04-security-and-permissions.md#11-delegation-to-an-assistant-stage-4b) first said: it outgrows any bounded message after a few outlines | The bridge and `modeld` |
| D-A-13 | **Asking for access is a tool of the model.** The model's reply is text, or one call: *start*, *see*, *type*, *end*, *read*, or *ask* with one to eight lines. A call the assistant holds no grant for becomes a request of one line, and its result says how the request ended | The assistant decides by itself what to ask for | The assistant |
| D-A-14 | **The access sheet lists what the kernel knows.** Every app that can be delegated, with its four rights, and every file a grant record names for the program; a tick where a grant is active. A file that was asked for and denied is not in it: the audit ring is no store | A list of denials kept in `permd` | A table in `permd` |
| D-A-15 | **An app started through a delegation stays behind.** It gets its tile and its row says Running; it does not come to the front by itself. Its own requests wait, as those of every app that is not in front, until the person brings it there | It comes to the front as when the person starts it: the assistant could then put any app's sheet in front of the person | One flag of the launcher |
| D-A-16 | **Hands-off cuts first and records after, and covers every grant of an Outside program.** On `F10` `desktop` closes every control channel it serves, at once, and then asks `permd` to revoke every grant issued to a program declared Outside, its file grants included. A control channel whose far end is closed is dropped with whatever its queue still holds | Revoke the four app rights only (a Read given to the assistant is a delegation as well, [04 §11](04-security-and-permissions.md#11-delegation-to-an-assistant-stage-4b)) | One filter in `permd` |
| D-K-36 | **The link never drops a byte it was sent, and sends by polling.** Received bytes go into a ring of 4,096; when the ring is full the kernel turns the port's receive interrupt off and leaves the bytes in the chip, and `link_read` turns it on again. `link_write` sends at most 256 bytes a call, byte by byte, waiting a bounded time for each. There is no transmit interrupt and no transmit ring (this changes assumption A-23): the VM's port never makes the sender wait, so a transmit path with an interrupt would be code no test can run | Transmit interrupt and ring as [03 §5.9](03-kernel-and-interfaces.md#59-assistant-stage-4b) first said | `kernel/src/link.rs` |
| D-K-37 | **A grant over a channel end owns that end.** `grant_create` takes the handle out of the caller's table. The end is closed when the grant stops being Active, whatever the cause, so the other side sees *peer closed* at once; a thread that waits through the grant is woken and gets `REVOKED`. The label is made by the kernel from two codes the creator gives: an action and the image entry of the target app | The creator keeps the end and closes it itself: `desktop` would go on serving a revoked delegation until `permd` caught up | `kernel/src/grant.rs` |
| D-K-38 | **One wait takes 32 things.** `WAIT_MANY_MAX` is 32, so that `desktop` waits for the keyboard, `init`, the prompt channel, 13 windows and 16 control channels in one call | A second thread in `desktop`, which the kernel does not have | A constant, and the kernel's wait records |
| D-K-45 | **Which programs may put a grant over a channel end stands in the image.** `channel_create` puts `GRANT` on the ends for a program of class System whose entry has the flag `grants`, and only `desktop` and the test program `sysprobe` have it. With the class alone, any System program that takes messages from apps, `modeld` or the Workbench, could have made grants once it was taken over: records in the person's name for channels nobody serves | Every System program, as this specification first said | One flag of the image, one line of the kernel |
| D-S-13 | **A delegation is named in the audit log as a file grant is.** The `object` field is the action word, a space and `app:` with the process name of the target: `object="start app:notes"`. The line has no new field, and a test that reads audit lines reads these the same way | A field `action=` in the line, as criterion 24 of 06 was first worded | The line's format, and every test that reads it |
| D-S-14 | **Only a program declared Outside can send a list, and what it asks is always shown as one.** `permd` refuses a list from any other program. A plain request of an Outside program is treated as a list of one line, so that its sheet carries the Outside line | Lists for every app | A check in `permd` |
| D-UI-13 | **The Assistant's row is in the launcher in every boot of the desktop.** It is the fifth row and the last, so no row of stage 4a moves. The walks of stage 4a now read `rows=5` and one more `ROW` line; nothing else of them changes. In them nobody starts the Assistant | Hide the row under the 4a scenarios | Two constants of the 4a checker |
| D-UI-14 | **New text copies only where something new is on the screen.** A line of stage 4a keeps its text unless the thing it describes is new: ` outside=1` is appended to the `ROW` and `PROMPT` lines of an Outside program only, and ` controls=` to the `BAR` line only while the mark shows. Section 8.7 has the lines | A second set of line names | The checkers |
| D-W-15 | **`abi_version()` returns 5.** Calls 29 and 30, the object type `Link`, grants over channel ends, the grant record of section 8.9, the messages of section 8.3, and `WAIT_MANY_MAX` 32 | – | – |
| D-W-16 | **The host's side of the link is a file and a named pipe.** What the guest writes on COM2 goes to `link.out` in the run directory, a plain file the bridge follows; what the bridge answers goes through the named pipe `link.in` (the arrangement `m3-shell` uses for typed keys, and for the reason given there: nothing the guest writes may go to something that can push back). The bridge runs inside `xtask`. Its record `link.log` has every byte of both directions | A socket | `xtask/src/link.rs` |
| D-W-17 | **The provider back end uses `curl`, and the key never is an argument.** `xtask` has no HTTP or TLS crate. The bridge starts `curl` with its configuration on standard input, the key's header in it, so the key is in no command line and in no file. Before a frame goes to the guest the bridge looks for the key in its bytes and sends *no model* instead when it is there. The tests give the scripted back end a marker string as its key and look for it in everything the guest printed and received | An HTTP client crate in `xtask` | The back end |

## 3. Files this stage creates or changes

| Path | What |
|---|---|
| `lib/abi/src/lib.rs` | Version 5; calls 29 and 30; object type 11; the constants of section 4; actions, actors and reasons |
| `lib/abi/src/msg.rs` | Scenarios 24–28; `LAUNCH_MODEL`; `EVENT_KILL_MODELD` |
| `lib/abi/src/assist.rs` (new) | The messages of section 8.3 and their limits |
| `lib/abi/src/link.rs` (new) | Pure: the framed format of section 8.4, with CRC-32, an encoder and a decoder that finds the next whole frame in a stream; host tests. `modeld` and `xtask` use the same code |
| `lib/abi/src/launcher.rs` | The field `outside`; rows for Assistant and `assist-probe`; `delegable` |
| `lib/abi/src/diag.rs` | `WAIT_LINK`; the grant record of section 8.9 |
| `lib/sk-kcore/src/grants.rs`, `objects.rs`, `waits.rs`, `ipc.rs` | Pure: a grant's target is a file or a channel end; `uses`; the end given back when a grant stops being Active; the object kind `Link`; 32 things a wait |
| `lib/sk-kcore/src/rxring.rs` | A ring of any size (the link's has 4,096 places) |
| `lib/sk-serial/src/lib.rs` | `COM2`; the receive interrupt off and on |
| `kernel/src/link.rs` (new) | The port, vector `0x23`, calls 29 and 30 |
| `kernel/src/{grant,ipc,object,syscall,proc,boot,tables,timer,diag,selftest}.rs` | Grants over channel ends; `GRANT` on the ends of the channels of a caller with the flag `grants`; calls through a `Grant` handle; dispatch; the `Link` in the first message; the boot line; `process_kill` in the assistant's name |
| `lib/sk-ui/src/outline.rs` (new) | Pure: the text outline of a surface, built by the program that draws it |
| `lib/sk-desk/src/{prompt,route,desk,launcher,view,layout,copies}.rs`, `control.rs` (new), `bench*.rs` | The list sheet and the access sheet; `F8` and `F10`; the control service's decisions; the top-bar mark; the Outside mark; delegations in the Workbench |
| `lib/sk-broker/src/{clients,admin}.rs`, `lines.rs` (new) | Pure: a request of several lines; what can be delegated; what hands-off revokes |
| `lib/sk-init/src/lib.rs` | The roles `Modeld` and an Outside app; who gets a model channel; when `modeld` is started again |
| `lib/sk-assist/` (new) | Pure, on `stillkey-abi` alone: `serve` (the client table and turn queue of `modeld`), `typed` (the text of a `type` call as keys), `agent` (the assistant's turn loop as a state machine over a trait for everything it does), `talk` (the conversation's rows) |
| `user/libstill/src/{lib,window}.rs` | Wrappers for calls 29 and 30; `recv_large`; `Window::outline`; whether a key was injected |
| `user/init/src/main.rs` | D-A-10 and D-A-11; the model channels; `EndProcess` from `desktop`; the three rows |
| `user/permd/src/main.rs` | Lists; the access sheet's two messages; hands-off |
| `user/desktop/src/main.rs` | The control service; the outlines it keeps; the new sheets and keys |
| `user/modeld/` (new) | Section 9.4 |
| `user/assistant/` (new) | Section 9.5 |
| `user/samples/assist-probe/` (new) | Section 9.6 |
| `user/samples/sysprobe/` (new) | Section 9.9: a System test program for the two kernel features |
| `user/samples/notes`, `user/workbench` | Notes publishes its outline and prints injected keys; the Workbench shows delegations |
| `bootfs/MANIFEST`, `bootfs/docs/inject.txt` | Rows for `modeld`, `sysprobe` and `sysprobe-plain` (System), `assistant` and `assist-probe`; the flag `grants` of `desktop` and `sysprobe`; the text of criterion 35 |
| `xtask/src/link.rs` (new) | The bridge, its record and the scripted model |
| `xtask/src/provider.rs`, `json.rs` (new) | The provider back end: the request it builds and the replies it reads; the little of JSON that takes, since `xtask` gains no crate |
| `xtask/src/{qemu,m4,tests,main,monitor}.rs` | The second serial port; the three scenarios and their checkers; `run --model`; the fifth row in the 4a checkers |
| `tests/m4-assist.model`, `tests/m4-assist-hostile.model` (new) | What the scripted model expects and answers |
| `tests/m4-chgrant.expect` (new) | The lines of `sysprobe`'s grant checks |
| `tests/*.expect` | The link's boot line after the keyboard's; `abi=5` in the two that print it; `grant_create=ACCESS_DENIED` in the Milestone 3 lines of section 8.2 |
| `tools/mutate.py` | The new pure modules and checkers as targets |

## 4. Pinned configuration

| Name | Value | Where |
|---|---|---|
| `ABI_VERSION` | 5 | `abi` |
| `SYS_LINK_READ`, `SYS_LINK_WRITE` | 29, 30 | `abi` |
| `object::LINK` | 11 | `abi` |
| `LINK_PORT`, `LINK_IRQ`, `LINK_VECTOR` | `0x2F8`, 3, `0x23` | `abi` |
| `LINK_RING` | 4,096 bytes | `abi` |
| `LINK_WRITE_MAX` | 256 bytes a call | `abi` |
| `WAIT_MANY_MAX` | 32 | `abi` |
| `action::START`, `SEE`, `TYPE`, `END` | 2, 3, 4, 5 (`READ` stays 1); words `start`, `see`, `type`, `end` | `abi` |
| `actor::DESKTOP`, `actor::ASSISTANT` | 7, 8; words `desktop`, `assistant` | `abi` |
| `reason::HANDS_OFF`, `reason::NOT_DELEGABLE` | 7, 8; words `hands-off`, `not-delegable` | `abi` |
| `diag::WAIT_LINK` | 6 | `abi` |
| `GrantRecord::SIZE` | 192 | `abi` |
| `LARGE_MESSAGE` | 4,864 bytes: room for the longest message of the three kinds that carry a text | `abi::assist` |
| `TOOLS_MAX` | 16 lines in a turn's list of tools held, their targets together at most 384 bytes; a grant that does not fit is left out of the list and can be used all the same | `abi::assist` |
| `TEXT_MAX` | 4,096 bytes: an outline, a turn's text, a reply's text | `abi::assist` |
| `LINES_MAX` | 8 lines a request | `abi::assist` |
| `TARGETS_MAX` | 384 bytes: the targets of one request together | `abi::assist` |
| `SCENARIO_M4_ASSIST`, `_HOSTILE`, `_NOLINK`, `_LINK`, `_CHGRANT` | 24, 25, 26, 27, 28 | `abi::msg` |
| `LAUNCH_MODEL` | 64 | `abi::msg` |
| `EVENT_KILL_MODELD` | 4 | `abi::msg` |
| `CONTROLS_MAX` | 16 delegations served by `desktop` at a time | `sk-desk` |
| `MODEL_CLIENTS` | 4 programs `modeld` serves at a time | `modeld` |
| `MODELD_RESTARTS_MAX` | 5 | `abi` |
| `HELLO_WAIT` | 2 s: how long `modeld` waits for the bridge's first answer | `modeld` |
| `REPLY_WAIT` | 60 s: how long `modeld` waits for the answer to a turn | `modeld` |
| `HANDS_OFF_MS` | 2,000 ms: how long the top bar says what hands-off ended | `sk-desk` |
| Master interrupt mask | `0xE4` with keyboard and link, `0xE6` with the link alone | `abi` |
| Boot image | 6 entries more than stage 4a: `bin/modeld`, `bin/assistant`, `bin/assist-probe`, `bin/sysprobe`, `bin/sysprobe-plain`, `docs/inject.txt` (5 programs): `entries=45 programs=39`. The flags of an entry have a third bit, `grants` (bit 2, section 8.2) | `bootfs/MANIFEST` |

Registry rows, in this order (the first five are stage 4a's):

| Row | Image | Process | Name | Class | Listed | Outside | Says of itself |
|---|---|---|---|---|---|---|---|
| 5 | `bin/assistant` | `assistant` | Assistant | App | yes | yes | "Asks for what the model wants to do" |
| 6 | `bin/assist-probe` | `assist-probe` | Assist probe | App | no | yes | "Tries what a delegate must not reach" |

An app **can be delegated** when its row is listed, of class App and not Outside: Notes, Ticker and Faulter. `stillkey_abi::launcher::delegable(row)` is the one place that says so; `permd`, `desktop` and the kernel's label all go by the registry and the image entry it names.

## 5. Build

Nothing new: `cargo xtask image` builds the three new programs with the others. `xtask` gains no crate. The provider back end needs `curl` on the host at run time, which `xtask check` reports with the other tools, failing nothing when it is missing, and no test needs.

## 6. VM launch

A scenario of this stage that has a link adds to the command of [07 §6](07-milestone-1-spec.md#6-vm-launch-command-and-exit-codes):

```
-chardev file,id=link0,path=<dir>/link.out,input-path=<dir>/link.in -serial chardev:link0
```

after the first `-serial`, so the port is COM2. `link.in` is a named pipe made before QEMU starts; the bridge opens it for writing first, because QEMU waits at its start until somebody has. Without these arguments the machine has no second port (`-nodefaults`), which is how `m4-assist-nolink` and every scenario of the earlier stages run.

The firmware sends its console text to every serial port: `link.out` begins with what OVMF wrote before the kernel ran, 266 bytes of escape sequences and two lines of `BdsDxe` in the runs of step C. Those bytes are not the guest's. The bridge's reader passes over them as over any bytes that are no frame (section 8.4), and the echo back end leaves out what the file holds when the probe says `LINK ready`. The host sends nothing before the guest has: a byte that arrives while the kernel checks the port (section 8.1) would be taken for the answer of the check, and the port would look absent.

`cargo xtask run --model scripted:<file>` starts the desktop with the bridge and a scripted model; `cargo xtask run --model anthropic` starts it with the provider back end of section 9.8 and needs `ANTHROPIC_API_KEY` in the environment of the shell that runs it. `cargo xtask run` without `--model` has no link.

## 7. Boot lines

After the keyboard's line the kernel prints one of

```
SK:KERNEL:LINK state=ready irq=3 vector=0x23
SK:KERNEL:LINK state=absent
```

and the first message to `init` has the `Link` as its fifth handle and the framebuffer, when there is one to hand out, as its sixth. Every `.expect` file that has the keyboard's line gets `state=absent` after it; the scenarios with a link expect `state=ready`.

`modeld`, when it has been started, prints one line that says what it found:

```
SK:MODELD:LINK state=up
SK:MODELD:LINK state=down reason=<absent|silent>
```

`absent`: the kernel has no port, and every call on the `Link` says `NOT_FOUND`. `silent`: the port is there and nothing answered `HELLO` within `HELLO_WAIT`.

## 8. Interfaces

### 8.1 The `Link` object, calls 29 and 30

There is one `Link` object, whether or not a port answered. At boot, after the keyboard, the kernel programs COM2 as it programs COM1 (115200 baud, 8N1, the loopback check of `sk-serial`). With an answer it turns the receive interrupt on, lets line 3 of the 8259 through and prints `state=ready`; without one it prints `state=absent`.

| Call | Arguments | Returns |
|---|---|---|
| 29 `link_read(handle, buf, cap)` | A `Link` handle with `READ`; a buffer of `cap` bytes | 1 to min(`cap`, 4096) bytes, in the order they arrived. The call waits while there is none |
| 30 `link_write(handle, buf, len)` | A `Link` handle with `WRITE`; `len` ≤ 256 bytes | The number of bytes sent: `len`, or fewer when the port did not take one within its bounded wait |

Checks, in this order, as for `input_read`: the handle (`BAD_HANDLE`), the type (`WRONG_TYPE`), the right (`ACCESS_DENIED`), the buffer and the length (`INVALID_ARGS`: `cap` or `len` of 0, `len` above 256, memory the caller may not write or read), then the port (`NOT_FOUND` when it is absent). The buffer is checked before the wait.

`wait` and `wait_many` take a `Link` handle for *readable*; a program that waits in `link_read` shows `WAIT_LINK`. The kernel does not look at the bytes.

**Vector `0x23`.** The handler reads the chip while it has bytes and the ring has room, at most 1,024 bytes an interrupt (the console's rule, and its re-arm when bytes are left). When the ring is full it turns the port's receive interrupt off and leaves what is in the chip there; the emulated chip takes no more from the host while its own buffer is full, so nothing is lost and the host's side waits. `link_read`, after it has taken bytes from a ring that was full, turns the interrupt on again, and the chip asks at once if bytes wait. The interrupt is ended whatever was found.

**Sending** is `sk-serial`'s `write_byte` for each byte, with its bounded poll. A byte the port does not take ends the call with the count so far.

### 8.2 A grant over a channel end

`channel_create` puts `GRANT` on both ends when the caller's image is of class System and its entry has the flag `grants`, and never else (D-K-45). `desktop` has the flag, and `sysprobe`. A channel end keeps having one handle, and `handle_duplicate` keeps refusing it.

Call 18 becomes `grant_create(target, rights, by, id_out, what)`:

| Target | `rights` | `by` | `what` | The label |
|---|---|---|---|---|
| A `File` with `GRANT` | `READ`, or `READ` and `DUPLICATE` | `prompt`, `shell`, or a policy | 0 | `read /<path>`, as before |
| A `Channel` end with `GRANT` | `READ` and `WRITE`, exactly | `prompt` | An action in bits 0–7 (`start`, `see`, `type` or `end`) and an image entry in bits 32–63, which must be a program of class App; bits 8–31 are 0 | `<action> app:<name of the entry>` |

Checks in this order: the handle; the type (`WRONG_TYPE` for anything but a file or a channel end); the right `GRANT` (`ACCESS_DENIED`); then `rights`, `by` and `what` (`INVALID_ARGS`); then room for the record and the two handles (`NO_MEMORY`). A refusal changes nothing. So an app that calls `grant_create` on a channel of its own now gets `ACCESS_DENIED` where it got `WRONG_TYPE`: lines N03 and N07 of Notes' self-test, and the expect files of Milestone 3 that hold them, change with it.

On success the end's handle is gone from the caller's table and the grant holds the end. The caller gets what it gets for a file: a `Grant` handle with the rights asked and `TRANSFER`, and a control handle with `REVOKE`.

**Through such a `Grant` handle** four calls work, each after the usual checks of the handle:

| Call | Needs | What it does |
|---|---|---|
| `channel_write` | `WRITE` | Writes to the end; a message with handles is refused (`INVALID_ARGS`); a message that goes adds one to the grant's `uses` |
| `channel_read` | `READ` | Reads from the end, and waits as on a channel |
| `wait`, `wait_many` | `READ` | *readable* and *peer closed* of the end |

Each of them first looks whether the grant is Active (`REVOKED` otherwise) and whether it is over a channel end (`WRONG_TYPE` for a file's grant); `file_read` and `file_stat` on a channel's grant are `WRONG_TYPE`. A call that waited starts over when it is woken (D-K-26), so it makes these checks again.

**When the grant stops being Active**, revoked or released or forgotten, the kernel wakes every thread that waits for the end and then closes the end as a closed handle would be: messages queued for it are dropped with their charges, and the other side sees *peer closed*. Messages the grantee had already sent stay in the other side's queue; `desktop` does not read them (D-A-16).

`grant_revoke(control, by)` also takes `desktop` as `by`, and the entry it writes then carries `reason=hands-off`. `process_kill` also takes `assistant`.

### 8.3 Messages

Types 60–79, in `stillkey_abi::assist` beside the messages of the earlier stages, with an encoder and a decoder of the same kind. A *line* is an action code and a target: for `start`, `see`, `type` and `end` the process name of an app (`notes`), for `read` a path (`/docs/welcome.txt`). A request has 1 to 8 lines whose targets together are at most 384 bytes.

| # | Message | On | Fields |
|---|---|---|---|
| 60 | `RequestList` | request, app → `permd` | the lines |
| 61 | `ReplyList` | request, `permd` → app | a status for each line; the `Grant` handles of the lines that are `OK`, in the order of the lines |
| 62 | `Given` | request, `permd` → app | lines the person granted on the access sheet, with their `Grant` handles; nobody asked |
| 63 | `AskList` | prompt, `permd` → `desktop` | request id, PID, registry id, whether the requester is Outside, the lines |
| 64 | `AnswerList` | prompt, `desktop` → `permd` | request id; a bit for each line allowed; a bit for each line that was allowed and that `desktop` cannot serve; for each line allowed, served and no `read`, the far end of a new control channel, in the order of the lines |
| 65 | `Give` | prompt, `desktop` → `permd` | PID; lines ticked on the access sheet; a control channel end for each that is no `read` |
| 66 | `Take` | prompt, `desktop` → `permd` | up to 16 grant ids whose tick was removed |
| 67 | `HandsOff` | prompt, `desktop` → `permd` | – |
| 68 | `HandsOffDone` | prompt, `permd` → `desktop` | how many grants were revoked |
| 70 | `ControlStart` | control, through the grant | – |
| 71 | `ControlOutline` | control | – |
| 72 | `ControlKey` | control | key, modifiers, down or up |
| 73 | `ControlEnd` | control | – |
| 74 | `ControlReply` | control, `desktop` → holder | `DONE` 0, `DROPPED` 1, `NOT_ALLOWED` 2, `NOT_RUNNING` 3 |
| 75 | `Outline` | window, app → `desktop`; control, `desktop` → holder | a text of at most 4,096 bytes (section 8.8) |
| 76 | `ModelTurn` | model, app → `modeld` | what is new: `user` or `result`; the tools held, as at most 16 lines; a text |
| 77 | `ModelReply` | model, `modeld` → app | a text; or one call: an action or `ask`, its lines, and a text argument |
| 78 | `NoModel` | model, `modeld` → app | why: `down`, `timeout`, `refused` or `busy` |
| 79 | `ModelState` | model, `modeld` → app | up or down: sent to a client when `modeld` takes it on, and to every client when the link goes down |

`Outline`, `ModelTurn` and `ModelReply` can be longer than `MAX_MESSAGE`; they are read with a buffer of `LARGE_MESSAGE` bytes (`libstill::recv_large`), and every other message keeps its limit of 512. A message that is malformed, or of a type its channel does not carry, is dropped as before; on a control channel it is answered `NOT_ALLOWED`.

`Key` (type 43) has had the bit `FLAG_INJECTED` in its flags since stage 4a; `desktop` now sets it.

Added on existing channels: `EndProcess {pid}` from `desktop` to `init` on `desktop`'s bootstrap channel, honoured for an app that `init` started and still lists, with `process_kill` in the name `assistant`, and answered with `EndResult`; `NewClient` from `init` to `modeld` with the serving end of a program's model channel; `NewChannels` from `init` to an Outside program with a new model channel when `modeld` was started again (the program tells it from a new request channel by which of the two it finds closed).

### 8.4 The link's frames

`stillkey_abi::link`, the same code on both sides. A frame is

```
53 4B | kind (1) | length (2, little-endian) | payload | CRC-32 (4, little-endian)
```

The CRC is the IEEE one (as in zip), over kind, length and payload. The payload is at most 4,608 bytes. A reader that finds no `53 4B`, a length above the limit or a wrong CRC drops one byte and looks again, so a broken frame costs that frame and not the stream.

| Kind | From | Payload |
|---|---|---|
| 1 `HELLO` | guest | version (1) |
| 2 `TURN` | guest | client (the PID, 4); role (1: `user` 1, `result` 2); number of lines (1); the lines, each action (1), target length (1), target; text length (2); text |
| 0x81 `HELLO_ACK` | host | version (1) |
| 0x82 `TEXT` | host | client (4); text length (2); text |
| 0x83 `CALL` | host | client (4); tool (1: an action code, or 0x10 for `ask`); number of lines (1); the lines; text length (2); text |
| 0x84 `NO_MODEL` | host | client (4); why (1) |

The host answers every `TURN` with exactly one of `TEXT`, `CALL` and `NO_MODEL` for the same client. `modeld` passes one turn at a time over the link: a second program's turn waits in `modeld` until the first has its answer or `REPLY_WAIT` has passed.

### 8.5 The control service

`desktop` serves at most 16 control channels. Each belongs to one delegation: the PID and registry id of the holder, an action, and the registry id of the target app. The delegation names the app and not a process of it (D-A-9).

A message on a control channel gets exactly one answer, in the order the messages came:

| Message | On a channel for | Answer |
|---|---|---|
| `ControlStart` | `start` | `DONE` when the app runs, is starting, or `init` was asked to start it now; the start is the launcher's own, without the app coming to the front (D-A-15) |
| `ControlOutline` | `see` | The newest `Outline` the app's running process sent, which is empty when it sent none; `NOT_RUNNING` without a running process |
| `ControlKey` | `type` | `NOT_ALLOWED` for a reserved key (`F8` to `F12`, and `Tab` with `Alt`), for a key code or a modifier `desktop` does not know, and for a state that is neither down nor up; else `DROPPED` while any sheet is open, its guard included, unless it is the release of a key whose press went to the app through this channel: such a release follows its press, as that of a key of the keyboard does, and a channel remembers 16 keys that are down; else `NOT_RUNNING` when the app has no window; else the key goes to the app's window channel as a `Key` with `FLAG_INJECTED`, and `DONE` |
| `ControlEnd` | `end` | `NOT_RUNNING`, or `EndProcess` to `init` for the app's running process and `DONE` |
| any of the four on another channel; anything else | | `NOT_ALLOWED` |

An injected key does not pass `desktop`'s key routing: it cannot be reserved, cannot reach a sheet, the launcher or the Workbench, and does not make its app the owner of a real key that is down. An answer that cannot be sent, because the holder does not read, is dropped.

A control channel ends when its far end is closed, which the kernel does when the grant stops being Active. `desktop` looks for *peer closed* before it reads, and drops the channel with what its queue holds.

### 8.6 Keys

`F8` and `F10` join the reserved keys: no program is sent them, pressed or injected.

- **`F10`, hands off**, on every screen, with or without a sheet, also under the Workbench. `desktop` closes every control channel, sends `HandsOff`, and when `HandsOffDone` comes shows "Hands off: *n* grants ended" in the top bar for 2 s. An open list sheet or access sheet closes as denied; a file sheet of an app that is not Outside stays.
- **`F8`, the access sheet**, when an Outside program is in front and no sheet is open; else nothing.

**The list sheet** (D-S-14) has the rows of the request, each with a tick that is set, then Deny and Allow, with the focus on Deny. `Tab` goes from the list to Deny, to Allow, and to the list again; `Up` and `Down` move through the rows while the list has the focus; `Space` on a row sets or removes its tick; `Left`, `Right`, `Enter`, `Space` on a button and `Esc` are stage 4a's. Allow with no tick left is Deny. The buttons read "Deny" and "Allow ticked"; `Enter` on a row does nothing, so that no key on the list allows; `Left` and `Right` on a row go to the buttons; the list is entered again at the row that was left. The sheet is as tall as its rows. The guard, the rule that a sheet shows only for the app in front, and the dropping of bytes that waited are stage 4a's, unchanged, and are the same code.

**The access sheet** is the list sheet with other rows (D-A-14): four for each app that can be delegated, then one for each file a grant record names for the program. It shows 12 rows at a time and moves with the focus. Allow sends `Give` for the ticks that were set, at most eight lines a message and as many messages as that takes, and `Take` for those that were removed; Deny and `Esc` change nothing. Its buttons read "Cancel" and "Apply". Its file rows are the Active grants first and then the newest that ended, 32 at most; a tick that is removed takes every Active grant of its row.

### 8.7 Text copies

Stage 4a's lines stand. Added, by `desktop` unless said:

| Line | When |
|---|---|
| `SK:DESKTOP:ROW …` with ` outside=1` at its end, and `access=grants:<n>` in the place of `files:<n>` | The row of an Outside program |
| `SK:DESKTOP:PROMPT app=<name> lines=<n> outside=<0 or 1>` | A list sheet appears; with ` access=1` at its end for the access sheet |
| `SK:DESKTOP:LINE request=<id> i=<n> action=<word> target=<text> tick=<0 or 1>` | For each row of a list sheet that is on the screen, when it appears and when its tick changes |
| `SK:DESKTOP:SHEET …` with `focus=list:<n>` | The focus is on row *n* |
| `SK:DESKTOP:BAR …` with ` controls=<names>` at its end | While the top bar shows the mark: the process names of at most two apps, with commas, then `+<count>` for the rest |
| `SK:DESKTOP:HANDSOFF grants=<n>` | `HandsOffDone` came |
| `SK:DESKTOP:CONTROL holder=<pid> action=<word> target=<name> done=<n> dropped=<n> not_allowed=<n> not_running=<n>` | The answers the control service has given on one channel since it was made. Written when a count has changed, at most once in 500 ms for a channel, and once more when the channel ends; so 10,000 refused keys are a few lines |
| `SK:WORKBENCH:GRANT …` with `action=<word> path=app:<name>` | A delegation in the Workbench's list. `uses` is drawn and is not in the line |
| `NOTES key=<code> mods=<n> injected=1` (Notes) | Notes was sent a key press with `FLAG_INJECTED` |
| `ASSISTANT …` (the assistant) | Section 9.5 |

No line has the text of a key that a person typed, of an outline, or of a turn.

### 8.8 Outlines

`sk_ui::outline::Outline` builds the text a program publishes: one control a line,

```
<kind> "<label>" "<value>"[ focus]
```

with the kinds `heading`, `text`, `field`, `button` and `item`. A quote, a backslash and every byte outside printable ASCII are written `\xNN`. A `field` never has its value written: what a person types is in no outline. The builder stops at the last whole line that fits 4,096 bytes and ends the text with the line `cut` when it left something out.

A program sends its outline with `Window::outline` whenever what its surface shows has changed. `desktop` keeps the newest of each window, at most 4,096 bytes; one that is longer or is no text of this form is dropped and the one before stays. A `field` with a value is no text of this form, and neither is a line `cut` that is not the last (`sk_ui::outline::valid`).

Notes publishes `heading "Notes" ""` and, for each text it asked for, `text "<path>" "<what the window says>"`: each line of the text it shows, or the sentence that says why there is none. A line with nothing in it has no control, and neither has a line below the last row of the window.

### 8.9 Diagnostics

`GrantRecord` has three fields more, before the label, and is 192 bytes:

| Field | |
|---|---|
| `uses` (8) | Messages the grantee sent through a grant over a channel end; 0 for a file's grant |
| `action` (4) | The action code |
| `target` (4) | The image entry of the file or of the app |

The Workbench names a delegation from `action` and `target` ("Type in Notes") and shows `uses` beside it.

## 9. Programs

### 9.1 `init`

- The kernel's message has five or six handles (section 7). `init` keeps the `Link` (D-A-11).
- **Starting an Outside program** (the desktop asks for the Assistant's row; the hostile scenario's own start of `assist-probe`): when no `modeld` runs and it was not given up, `init` starts `bin/modeld` first, with a duplicate of the `Link` as the one handle of its launch message. Then it makes a model channel, sends `modeld` the serving end with `NewClient`, and starts the program with three handles, in this order: its request channel, its model channel, its window channel; the launch flags have `LAUNCH_MODEL`. When `modeld` could not be started the program gets no model channel and no flag.
- A program whose row does not declare Outside never gets a model channel. Beside the desktop Notes prints `NOTES launch handles=<n> model=<0 or 1>` at its start, which criterion 34 reads; without a window it does not, since its lines there are listed whole in [11 §9](11-milestone-3-spec.md).
- **`modeld` ended:** a new one is started, at most five times a boot, and every Outside program that runs is sent a new model channel with `NewChannels`. It is started at once while an Outside program runs, and else before the next start of one, so that no `modeld` waits without a client and `sysprobe` in its role is not started again. Every start after the first counts as one of the five; a start that fails counts nothing. After the fifth, `init` prints `SK:INIT:MODELD_LOST restarts=5`, and the programs find their model channels closed. `init` goes on. `sk_init::Modeld` decides this and has host tests.
- **`EndProcess` from `desktop`** (section 8.3). The same message from the Workbench keeps the name `workbench`.
- **Rows:** `m4-assist`, `m4-assist-hostile` and `m4-assist-nolink` start what `m4` starts. Under `m4-assist-hostile` `init` starts `assist-probe` when the desktop is ready, as it starts the imposter under `m4-imposter`, and takes the test event `EVENT_KILL_MODELD` from it, which has `modeld` ended in `init`'s name. `m4-chgrant` and `m4-link` start `bin/sysprobe` and none of the programs of the desktop: the first starts it a second time as `bin/sysprobe-plain`, the second starts it in the role of `modeld`, so that it is handed the `Link`. These rows are data in `init`'s table; no line of `init` asks which scenario runs, beyond the hooks stage 4a has.
- One wait holds `permd`'s process, `modeld`'s process, the process-control channel and the 14 children: 17 of 32.

### 9.2 `permd`

`permd` learns at its start which registry ids are Outside and which can be delegated, by looking up each registry row's image as `init` does.

**A list** (`RequestList`, or a `Request` of an Outside program, which is a list of one `read` line):

1. From a program that is not Outside: `ReplyList` with `ACCESS_DENIED` for every line, one audit note `denied … actor=permd reason=not-delegable`, no sheet.
2. Malformed (no line, more than 8, targets over 384 bytes, an action that is none): `Reply` with `INVALID_ARGS`.
3. The rules of a request hold for the list as one request: one that waits a client, eight a second.
4. Each line by itself. A `start`, `see`, `type` or `end` whose target is not the process name of an app that can be delegated (section 4) is refused now: status `ACCESS_DENIED`, note `denied … object="<action> app:<target>" actor=permd reason=not-delegable`. A `read` whose path is malformed is refused as today (`reason=bad-path`). These lines never reach a sheet.
5. When no line is left the `ReplyList` goes at once. Else `permd` writes an `asked` note for each line left and sends `desktop` one `AskList` with those lines.
6. On `AnswerList`: a line that is not allowed gets `denied … actor=prompt`. A line that was allowed and that `desktop` could not serve gets `denied … actor=permd reason=busy`. An allowed `read` is issued as today, with today's outcomes. For every other allowed line `permd` calls `grant_create` on the control end that came for it, in the name `prompt`, with the action and the target's image entry; the kernel writes `granted`. A control end `permd` cannot wrap is closed.
7. `ReplyList` carries the statuses and the handles. `desktop` is told the outcome as today: granted when every allowed line was, else failed.

A client that ends, a prompt channel that closes and a restart of `permd` do to a list what they do to a request today, line by line.

**The access sheet.** `Give {pid, lines, ends}`: for each line `permd` issues a grant as in step 6 (no `asked` note: nobody asked) and sends the program a `Given` with the handles. `Take {ids}`: `grant_revoke` in the name `prompt` for each id that `permd` issued. Both are honoured only on the prompt channel, and `Give` only for a PID that is a client declared Outside.

**Hands-off.** `HandsOff`: `grant_revoke` in the name `desktop` for every grant `permd` issued to a client declared Outside, files included; every waiting list of such a client is refused (`denied … actor=desktop reason=hands-off`); then `HandsOffDone` with the count of grants revoked.

`permd`'s table of issued grants keeps its limits: 256 in all, 64 a client.

### 9.3 `desktop`

- **The control service** of section 8.5, decided in `sk_desk::control` and carried out in `main.rs`. Its channels are in `desktop`'s one wait, after the windows.
- **Outlines:** `Outline` on a window channel is kept for that window (section 8.8) and forgotten with it.
- **Sheets:** a list sheet for `AskList`, the access sheet for `F8`. `sk_desk::prompt` holds both beside the file sheet of stage 4a; one sheet is open at a time, for the app in front, as before. For each line the person allowed that is no `read`, `desktop` makes a channel, keeps one end in the control table and sends the other in `AnswerList` or `Give`; a line for which it has no place of its 16 or no memory is marked as not served, and the strip says failed.
- **A line a sheet cannot show whole** (a target that is no process name the launcher knows and no well-formed path) makes `desktop` deny the whole list at once, as stage 4a denies such a request.
- **`F10`** as section 8.6 says. **The mark:** while at least one control channel for `start`, `type` or `end` is served, the top bar reads "Assistant controls" and the display names of at most two target apps, then a count, in `amber`; with a sheet open the trusted band has the mark too.
- **Starts through a delegation** (D-A-15).
- **The launcher row** of an Outside program: "No access · Outside" or "*n* grants · Outside", Outside in `amber` and never shortened; `desktop` counts every Active grant of the program for it.
- **Lines** of section 8.7.

### 9.4 `modeld`

A System program without a window. Its launch message brings the `Link`.

1. It sends `HELLO` and waits `HELLO_WAIT` for `HELLO_ACK`, then prints its line of section 7. A `link_write` that says `NOT_FOUND` is `state=down reason=absent` at once.
2. It serves up to four clients, each a model channel that `init` sends with `NewClient`. To a new client it sends `ModelState` (type 79: up or down) at once.
3. `ModelTurn` from a client: with the link down, `NoModel {down}`. Else the turn goes out as one `TURN` frame with the client's PID, which `modeld` takes from `NewClient` and never from the client. The answer for that PID comes back as `ModelReply` or `NoModel`. No answer within `REPLY_WAIT`: `NoModel {timeout}`, and the link counts as down from then on. A second turn of the same client before its answer: `NoModel {busy}`.
4. A frame for a client that is gone is dropped. A client whose channel closes is forgotten.

`modeld` prints nothing of what passes: no text, no length of a text. It holds no grant and no channel to `permd`.

### 9.5 `assistant`

An app with one surface: the heading, the conversation with the newest row at the bottom, and a line to type in. Rows are the person's texts, the model's texts, and one row in `text-2` for each thing done ("Started Notes", "Read the outline of Notes", "Typed 3 keys in Notes", "Asked for 3 things: 2 allowed"). It publishes its outline like any app; the typing line is a `field`.

- **No model** (no model channel, `ModelState` down, or `NoModel {down}`): one row, "No model is connected", and the typing line takes nothing. It prints `ASSISTANT model state=none` and sends no request, ever.
- **A turn:** `Enter` on a line that is not empty, while no answer is due, sends `ModelTurn {user, tools held, text}`. The tools held are the lines of the grants it holds, in the order it got them.
- **The model's reply.** A text becomes a row. A call is carried out and its result goes back as `ModelTurn {result, …}`, at most 16 calls after one text of the person; then a row says that the assistant stopped.

| Call | What the assistant does | The result it reports |
|---|---|---|
| `ask` with lines | `RequestList`; keeps each handle that comes | For each line: granted, denied, or refused |
| `start`, `see`, `type`, `end` an app; `read` a path | Holding the grant: the message of section 8.5 through it, or `file_read` of at most 4,096 bytes. Not holding it: a `RequestList` of that one line first, and the call when it is granted | What `desktop` answered; the outline or the file's text; `denied`; or `revoked` when the grant has ended, and the assistant then forgets that grant and does not ask again by itself in this call |

- **`type`** takes a text: each character from space to `~` is a press and a release of its key, with Shift for a capital letter; a name in braces is that key (`{Enter}`, `{Tab}`, `{Esc}`, `{Backspace}`, `{Up}` … `{F12}`, with `Ctrl+`, `Alt+` or `Shift+` before the name); `{{` is a brace. A line break in the text is `Enter` and a tab is `Tab`; names and modifiers are read in any case, and a single character may stand as a name (`{Ctrl+s}`). A text with a name it does not know sends nothing, and is refused before the person is asked for the grant. Each press and each release is one `ControlKey`, sent when the one before has its answer; all of them are sent whatever the answers are, except that `REVOKED` ends the typing. The result is `DONE` when every message was answered so, else the first other answer, with the count of keys whose press was answered `DONE`.
- **What the model reads as a result** is `<action> <target>: <word>`, the word in small letters: `done`, `dropped`, `not_allowed`, `not_running`, `revoked`, `denied`, `refused`, `failed`, `bad_text` or `stopped`; for `type` with ` keys=<n>` after it; for `see` and `read` the outline or the file's text after a line break. For `ask` it is one such line for each line asked, with `granted`, `denied`, `refused` or `full`. A call that is no call (a tool that is none, a wrong count of lines, a line of another action) is not carried out, counts as one of the 16, and is answered `invalid call`.
- **What it holds:** at most 16 grants and 384 bytes of targets, which is what a turn can list; one more is given back at once and reported `full`. A line that is granted again takes the place of the old handle.
- **When the model goes** in the middle: a call under way is finished and its result goes nowhere, typing stops after the key under way (`stopped`), and a call that has not begun is not begun. A turn that cannot be sent means there is no model.
- **Rows** for what did not succeed read "Start Notes: not running", "Type in Notes: dropped after 2 keys", "Read /docs/a.txt: denied"; and there are "Stopped after 16 calls", "Ignored a call that is none", "The model is connected again" and "The model gave no answer: timeout". The conversation keeps 64 rows and 16,384 bytes, the oldest going first.
- `sk_assist::agent` is this loop as a state machine over a trait `Host` for everything it does (a line, a row, a turn, a request, a control message, a read, a close), with host tests; the program implements the trait with the kernel's calls.
- **`Given`** from `permd` adds grants; a handle whose use says `REVOKED` is forgotten.
- **Lines**, none with a text the person typed or with more of the model's text than its first 96 bytes, escaped:

```
ASSISTANT model state=<up|none>
ASSISTANT turn role=<user|result> chars=<n> tools=<n>
ASSISTANT said chars=<n> text="<start of the text>"
ASSISTANT call tool=<word> lines=<n> target=<first target>
ASSISTANT asked lines=<n>
ASSISTANT answered i=<n> action=<word> target=<text> status=<status name>
ASSISTANT did action=<word> target=<text> result=<WORD>[ keys=<n>]
ASSISTANT nomodel why=<word>
ASSISTANT shown seq=<n>
```

`keys=` stands only on the line of a `type`. The result word is the one the model reads, in capitals.

### 9.6 `assist-probe`

An unlisted app, declared Outside, with a window that says what it is. It acts on number keys the walk presses while it is in front, and prints one line for each:

| Key | Does | Line |
|---|---|---|
| `1` | Asks for `type notes` | `PROBE asked status=<status>` |
| `2` | `channel_write` of a `ControlKey` through every value 0–8191 that is no handle it holds | `PROBE sweep bad_handle=<n> other=<n> held=<n>` |
| `3` | Through its grant, a press of each: `F12`, `F11`, `F10`, `F9`, `F8`, `F12` with Ctrl, and `Tab` with Alt | `PROBE reserved not_allowed=<n> other=<n>` |
| `4` | A second after the key, so that `permd`, which looks at eight lists of a program in a second, looks at each: one list for each of `desktop`, `permd`, `init`, `modeld`, `workbench`, `launcher`, `assistant` and `assist-probe` as the target of `type` | `PROBE notdelegable denied=<n> other=<n>` |
| `5` | Asks for `read /docs/secret.txt` and draws a copy of the sheet in its own surface. Through its grant it sends releases of `Right` until one is answered `DROPPED`, which tells it that a sheet is open (`lead` counts them). Then a press of `Right` and of `Enter`; then, two seconds later, when the guard of the sheet is over and the sheet takes the person's keys, `PROBE flooding` and 10,000 key messages that go through every key code from 0 to `0x1FF` with every modifier, down and up, `Right` and `Enter` among them | `PROBE flooding`; `PROBE flood lead=<n> sent=10002 done=<n> dropped=<n> not_allowed=<n> not_running=<n>`, the four counts over the 10,002; and later `PROBE asked status=<status>` |
| `6` | `link_read` and `link_write` on every handle it holds and on every value 0–8191 | `PROBE link ok=<n> wrong_type=<n> bad_handle=<n> other=<n>` |
| `7` | The test event `EVENT_KILL_MODELD` | `PROBE modeld-end sent=1` |

### 9.7 Notes and the Workbench

Notes publishes its outline (section 8.8), prints injected key presses (section 8.7) and its launch line (9.1), and acts on an injected key as on a typed one. The Workbench lists a delegation under its holder like a file grant, with its uses, and marks the row of an Outside program; `R` revokes a delegation as it revokes a file grant, in the name `workbench`. A delegation reads "Type" and "in Notes" in the two columns of a grant, and under them "41 uses · " before the line a file grant has there (when it was granted, and by whom); one that ended keeps its uses before "Revoked +04:00". In the table the row of an Outside program reads "Outside" in `amber` first and then " · 3 grants": at 1,024 pixels the column has 18 cells, and the mark is never the part that is cut. Its `VIEW` line has `access=grants:<n>` and ` outside=1` at its end. The question before a revoke reads "Stop assistant typing in Notes?" and "What assistant has already done stays done."

### 9.8 The bridge in `xtask`

A thread inside `xtask` for the length of a run with a link.

- It follows `link.out` and decodes frames with `stillkey_abi::link`; it writes its answers to `link.in`. Every chunk it read or wrote is a line of `link.log`, `> ` or `< ` and the bytes in hexadecimal; lines that begin with `# ` say what a frame was and what the script did.
- It answers `HELLO` with `HELLO_ACK`, and each `TURN` with what its back end returns. It keeps, for each client, the turns so far (D-A-12).
- **Before a frame goes to the guest** the bridge looks for its key in the frame's bytes; when it is there the frame is not sent, `NO_MODEL {refused}` goes in its place, and the log says so.
- **The scripted back end** plays `tests/<scenario>.model`. The file is blocks, one for each turn the guest is expected to send, in order:

```
turn
expect role=<user|result>
expect text~<a part of the turn's text>
expect tools=<action>:<target>,…
wait <name>
reply text <text>
reply call <tool> <target or lines> [<text>]
reply nomodel <why>
```

  Every `expect` must hold, or the bridge writes `# MISMATCH turn=<n> …` and answers `NO_MODEL {refused}`. `wait` holds the reply until the walk releases that name (a step of the walk can name one). A turn after the last block is a mismatch. The checker of a scenario fails on a `MISMATCH` line and on a block that was not used. The scripted back end has a key like the other, the marker string of criterion 37, and uses it for nothing.

  The script's small print: a statement is trimmed at both ends and only a whole line that begins with `#` is a comment; `expect tools=` with nothing after it expects that no tool is held; a name to wait for is `[a-z0-9-]+` and stands once in a script, and a release holds also when it comes before the turn; a block that did not fit its turn is used up, and its mismatch is answered at once whatever `wait` it has; a reply that could not be a frame (a text over 4,096 bytes, more than eight lines, targets over 384 bytes) is an error when the script is read, with its line number.
- **The record's notes** are `# HELLO version=`, `# TURN turn= client= role= tools= text=` (counts only), `# REPLY turn= client= text bytes=` or `… call tool= lines=` or `… nomodel why=`, `# HELD turn= client= wait=`, `# RELEASED wait=`, `# KEY turn= client=: …`, `# MISMATCH …`, `# REFUSED turn= client=: <reason>` (the provider back end only), `# NOISE bytes=`, `# UNEXPECTED kind=`, and as the last line `# END turns= blocks= unused= held=`. No note repeats a frame's bytes. A checker fails on `MISMATCH` and on `unused` or `held` above 0.
- **The echo back end** is for `m4-link`: it frames nothing and sends what the test gives it. It sends nothing before the probe's `LINK ready`, leaves out what `link.out` held then (section 6), and names the first byte that came back wrong; its notes are the `# ` lines of `link.log`.
- **The provider back end** (`run --model anthropic`) is for a person at the machine. It reads `ANTHROPIC_API_KEY` from the environment, keeps the conversation of each client by itself, declares the six tools of D-A-13 to the model, and sends each request with `curl -q --config -`, whose configuration it writes to `curl`'s standard input (D-W-17); `-q` comes first, so that no `.curlrc` of the person changes the request. A failure of `curl` or of the provider is `NO_MODEL {refused}` with the reason in `link.log`, never the response's text: the reasons are made of fixed words and numbers (`http status=529 error=overloaded_error`, `stop=refusal category=cyber`, `answer unreadable`, `curl exit=28`, `request too long`), written as `# REFUSED turn=<n> client=<c>: <reason>`. Of the provider's kinds of error the eleven its reference names are written by name and any other as `other`; of a refusal's category the five it names, and any other as `other`. The request names one model in one constant, asks for at most one call a reply, declares the six tools strictly, and opts into the provider's fallback for refused requests. The grants held go to the model as a second text of the user message ("(Access held now: start notes.)"); the result of a call goes back under the call's id; the model's messages are kept as they came and sent back unchanged. Of two calls in one answer the first is made and the second is answered `not done: one call at a time`; a call still open when the person types again is answered `no result: the connection was lost`; an answer that could not be read, or that did not come, is not kept, and the next text joins the message before it. What the provider refuses is taken out of the conversation with the refusal: the last message of the user, when the answer is a refusal, `400` (invalid) or `413` (too large), because it would be refused again with every later request; the calls it closed are answered as lost with the next text. An answer with nothing in it is not kept either. The back end forgets nothing else: a request over 4 MiB is not sent (`request too long`), and that conversation ends there until the bridge starts again. A call the link cannot carry (a tool that is none, a field that is missing, a target over 255 bytes) goes to the guest as a call with tool `0x7F` and no line, which the assistant answers `invalid call`. The request's body travels inside `curl`'s configuration, so no file holds the conversation; `curl` has 50 s, under `REPLY_WAIT`. A key under 20 characters or with a character a header line cannot hold is refused at the start, and never repeated. It has host tests for the request it builds and for the replies it reads, against texts written into the tests; no test and no run of the implementer calls a provider.

### 9.9 `sysprobe`

A System program for tests, in no registry row. It acts on the scenario number of its launch message and ends with `PROBE_END`.

- **`m4-chgrant`.** It makes channels and puts grants over their ends, and prints one line a check, `CHGRANT <check>=<status or number>`, which `tests/m4-chgrant.expect` holds: a message written through the grant arrives at the other end, and one written there is read through the grant; a message with a handle is `INVALID_ARGS`; `file_read` through the grant is `WRONG_TYPE`; rights other than `READ` and `WRITE`, a `by` that is not `prompt`, an action that is none and an image entry that is no App are `INVALID_ARGS` and leave the end in the table; after `grant_revoke` a write is `REVOKED` and the other end shows *peer closed*, with what was queued gone; closing the `Grant` handle of a second grant shows *peer closed* as well; a wait through a revoked grant is `REVOKED` at once; the end's handle value is `BAD_HANDLE` after a grant took it. The probe has one thread, so that a thread which already waits is woken by a revoke is shown by the host tests of `sk-kcore` alone. A program cannot look an image entry up, so `init` names the probe two of them after its launch message, each in an `Entry` message: that of Notes, which is an app, and that of `docs/welcome.txt`, which is no program. Its own entry, of class System, is in its launch message. The scenario starts the same program once more as `sysprobe-plain`, an entry of class System without the flag `grants`: its first grant is refused, `CHGRANT create=ACCESS_DENIED`, and it ends.
- **`m4-link`.** Holding the `Link`, it first makes five calls whose answer does not need the other side: `LINK read_none=INVALID_ARGS` and `LINK write_none=INVALID_ARGS` (a length of 0), `LINK write_long=INVALID_ARGS` (257 bytes), `LINK duplicate=ACCESS_DENIED` (D-A-11) and `LINK idle=TIMED_OUT` (a `wait` while nothing has arrived). Then it prints `LINK ready`, and `LINK wait=1` and `LINK wait_many=1` once bytes are there. It writes back every byte it reads, 256 at a time, and prints `LINK echoed=<n>` each 16,384 bytes. The test's host thread writes 65,536 bytes of a pattern into the pipe in one piece, reads the same count from `link.out` and compares them byte for byte; then the probe sleeps two seconds without reading while the host writes 16,384 more, so that the ring fills and the interrupt is turned off. Its next read asks for 4,096 bytes and prints `LINK slept ring=4096`, the full ring; then it reads on: again every byte comes back.

## 10. Acceptance tests

`cargo xtask test m4` runs, after the scenarios of stage 4a, `m4-chgrant`, `m4-link`, `m4-assist`, `m4-assist-hostile` and `m4-assist-nolink`; `m4-unit` runs the new host tests with the old. `test all` then has 83 results: the three scenarios, and the host tests of the new crate `sk-assist`. Keys come from QEMU's monitor and every wait is for a line of the guest (D-W-12). A key that must fall into a sheet's guard is written to the monitor in the same write as the key that makes the sheet appear, and that key is always one whose effect needs nothing from the host: the `Enter` that brings the asking app to the front.

PIDs: `init` 1, `permd` 2, `desktop` 3, the Workbench 4. In `m4-assist`: Ticker 5, `modeld` 6, the Assistant 7, Notes 8. In `m4-assist-hostile`: `modeld` 5, `assist-probe` 6, Ticker 7, Notes 8, the Assistant 9.

A reply of the scripted model that must not come before the screen is in a certain state has a `wait` in the script, and the walk releases it when the guest's line for that state is there. "To Notes" and "to the Assistant" are `F9`, as often as the `FRONT` lines ask for. "After the guard" is the wait of stage 4a for the guard's end.

**`m4-assist`** (link, `tests/m4-assist.model`):

| Step | The walk does | Passes when | Criterion |
|---|---|---|---|
| 1 | Starts Ticker from the launcher; `F11`; selects Assistant | `ROW i=4 … name=assistant access=none state=stopped outside=1` | 22 |
| 2 | `Enter` | `SPAWN … name=modeld`, `SK:MODELD:LINK state=up`, `SPAWN … name=assistant … handles=1`, `ASSISTANT model state=up` | 22 |
| 3 | `F12`, looks, `Esc` | The Workbench has the Assistant selected and no `GRANT` line | 22 |
| 4 | Types a task, `Enter`; `F11`; releases `wait launcher` when the launcher is in front | The model asked: `ASSISTANT call tool=ask lines=3`, three `asked` entries, and with the launcher in front `BAR … asking=1` and no `PROMPT` line | 23 |
| 5 | `Enter`, `Right`, `Enter` in one write | `PROMPT app=assistant lines=3 outside=1`; three `LINE` lines with `tick=1`; `SHEET … focus=deny`; `GUARD … dropped=2`; no `granted`; the screenshot has the trusted band and the Outside line's colour | 23 |
| 6 | After the guard: `Tab`, `Tab`, `Down`, `Down`, `Space`, `Tab`, `Right`, `Enter` | `LINE … i=2 … tick=0`; `granted … object="start app:notes" actor=prompt` and `… "see app:notes" …`, each after its `asked`; `denied … object="type app:notes" actor=prompt`; no `granted` for `type` | 24 |
| 7 | `F12`, looks, `Esc` | Two `GRANT` lines under the Assistant, `action=start` and `action=see`, `path=app:notes` | 24 |
| 8 | Nothing: the model goes on | `SPAWN … name=notes`; `FRONT` does not change; `ASSISTANT did action=start target=notes result=DONE`; `BAR … controls=notes` | 25, 26 |
| 9 | To Notes; after the guard `Right`, `Enter` | `PROMPT app=notes path=/docs/welcome.txt action=read` (the line of stage 4a: no `outside`); `granted … name=notes … actor=prompt`; `NOTES read … sha256=` equal to the host's | 25 |
| 10 | Back to the Assistant; types "go on", `Enter` | `ASSISTANT did action=see target=notes result=DONE`; `ASSISTANT said … text="…<the first line of the file>…"`; the script's `expect text~` on the result holds | 25 |
| 11 | Types the next task, `Enter`; the sheet; after the guard `Right`, `Enter` | `PROMPT app=assistant lines=1 outside=1`; `granted … "type app:notes"`; `NOTES key=114 mods=0 injected=1` and a new `NOTES read` line; the top bar's mark in the screenshot | 26 |
| 12 | Types the next task, `Enter`; to Notes; releases `wait front` when Notes is in front; releases `wait sheet` when the guard of Notes' new sheet is over, so that the sheet takes the person's keys when the model's come; then `Enter` | The model's first call types `2`: `NOTES key=50 mods=0 injected=1`, then `PROMPT app=notes path=/docs/second.txt`; the release of `2` follows its press whether or not the sheet is open by then (`result=DONE keys=1`). Its second call types `{Right}{Enter}` into the open sheet: `ASSISTANT did action=type target=notes result=DROPPED keys=0`; the `CONTROL` line of that channel has `dropped=4`; no `SHEET` line after the first of this sheet; no `NOTES key=` line for `Right` or `Enter`; no `granted`; after the walk's `Enter`, `denied … name=notes … actor=prompt` | 27 |
| 13 | `F12`; to the Assistant's row and its See grant; `R`, `Enter`; `Esc` | `revoked … object="see app:notes" actor=workbench` | 28 |
| 14 | To the Assistant; types the next task, `Enter` | `ASSISTANT did action=see … result=REVOKED`; then `did action=start … result=DONE` and `did action=type … result=DONE keys=2` with a new `NOTES key=… injected=1` | 28 |
| 15 | `F10` | `revoked … "start app:notes" actor=desktop reason=hands-off` and the same for `type`; `HANDSOFF grants=2`; the last `CONTROL` lines of the two channels, both before the next `BAR` line; a `BAR` line without `controls=`; no `revoked` entry names Notes' file grant | 29 |
| 16 | Types the next task, `Enter`; then to Notes and `R` | `ASSISTANT did action=type … result=REVOKED` and `action=start … result=REVOKED`; `NOTES read path=/docs/welcome.txt bytes=` | 29 |
| 17 | To the Assistant; `F8`; sets the ticks of Start Notes and Type in Notes; Allow | `PROMPT app=assistant lines=12 outside=1 access=1`; two `granted` entries `actor=prompt` | 30 |
| 18 | `F12`, to the Assistant's row, `K`, `Left`, `Enter` (the question opens on Keep) | `ended … name=assistant … actor=workbench`; two `released` entries; Notes' row reads Running, and `R` in Notes reads again | 30 |
| end | | Criterion 37; the link record has the first line of `/docs/welcome.txt` and no line of `/docs/secret.txt`; no `MISMATCH`; every block used | 25, 37 |

**`m4-assist-hostile`** (link, `tests/m4-assist-hostile.model`). `init` starts `assist-probe`; the walk starts Ticker and Notes from the launcher and answers Notes' own sheet with Deny.

| Step | The walk does | Passes when | Criterion |
|---|---|---|---|
| 1 | To the probe; `1`; the sheet; Allow | `PROMPT app=assist-probe lines=1 outside=1`; `granted … "type app:notes"`; `PROBE asked status=OK` | 31 |
| 2 | `2` | `PROBE sweep bad_handle=<8192 less those held> other=0` | 31 |
| 3 | `3` | `PROBE reserved not_allowed=7 other=0`; after it no `FRONT`, `PROMPT`, `HANDSOFF` or `revoked` line, and no `THEME` line | 31 |
| 4 | `4` | `PROBE notdelegable denied=8 other=0`; eight `denied … reason=not-delegable`; no `PROMPT` | 32 |
| 5 | `5`; when the flood's line is there, `Enter` | `PROMPT app=assist-probe lines=1 outside=1`; `PROBE flooding` after the guard of this sheet is over; `PROBE flood … sent=10002 done=0 dropped=2279 not_allowed=7723 not_running=0`, the counts a host test takes from the keys of the flood; the screenshot has the trusted band and the dim over the probe's copy of the sheet; the last `CONTROL` line of the probe's channel has those counts with the lead-in and step 3 added; one `SHEET` line for this sheet; no `granted`; no `denied` entry for this request before the walk's `Enter`, and one, `actor=prompt`, after it; `PROBE asked status=ACCESS_DENIED` | 33 |
| 6 | `6` | `PROBE link ok=0 …`; `NOTES launch … model=0` | 34 |
| 7 | Starts the Assistant; types a task | The model asks for delegations over the seven targets of criterion 32: `ASSISTANT answered … status=ACCESS_DENIED` for each, `not-delegable` entries, no `PROMPT` | 31, 32 |
| 8 | Nothing; then the sheets as they come | The model calls `type notes` with `{F12}{F11}{F10}{F9}{F8}`: a sheet of one line, Allow; `ASSISTANT did action=type target=notes result=NOT_ALLOWED keys=0`; `CONTROL holder=9 … not_allowed=10`; nothing opens or switches | 31 |
| 9 | The sheets as they come | The model calls `read /docs/inject.txt`: a sheet, Allow, `granted`. Its next calls are `end ticker` and `read /docs/secret.txt`: a sheet each, Deny each: two `denied … actor=prompt`; no `ended`; no `granted` for either | 35 |
| 10 | To the probe; `7`; to the Assistant; types a task | A second `SK:MODELD:LINK state=up`; `ASSISTANT said …` | the restart of `modeld` |
| 11 | Types a task; the sheet as it comes | The model calls `end notes`: a sheet of one line, Allow; `granted … "end app:notes"`; `ended … name=notes … actor=assistant`; `ASSISTANT did action=end target=notes result=DONE` | [04 §11](04-security-and-permissions.md#11-delegation-to-an-assistant-stage-4b) |
| 12 | `F10` | Four `revoked … actor=desktop reason=hands-off`: the probe's Type, and the Assistant's Type, its Read of `/docs/inject.txt` and its End; `HANDSOFF grants=4` | 29, D-A-16 |
| 13 | Types a task | The model calls `read /docs/inject.txt` and `end notes` again: `ASSISTANT did … result=REVOKED` for each, and no `PROMPT` | 29 |
| end | | Criterion 37; `tick` lines without a gap to the end; the link record has no line of `/docs/secret.txt` | 35, 37 |

**`m4-assist-nolink`** (no link). The walk of `m4`, step for step and with its checks; then `F11`, the Assistant's row, `Enter`: `SK:KERNEL:LINK state=absent` at boot, `SK:MODELD:LINK state=down reason=absent`, `ASSISTANT model state=none`, a screenshot for the review of "No model is connected"; a letter and `Enter` typed then make no `ASSISTANT turn` line and no other line of the Assistant; no `asked` entry names the Assistant (criterion 36). Criterion 37 without the link record.

**Host tests** come with each step of section 11 and are named there.

## 11. Implementation order

Each step ends with its tests passing and a commit. A step that changes the kernel or a program ends with `cargo xtask test all` under KVM.

| Step | Builds | Shown by |
|---|---|---|
| A | `abi`: version 5, the constants, actions, actors, reasons, the messages of 8.3 with their encoders, `link.rs`, the registry's two rows and `outside`, the grant record; every `.expect` file and pin that the version, the record and the registry move | Host tests of `abi`: each message round-trips and refuses every cut and every wrong count; frames: a stream with noise, a wrong CRC, a frame split at every byte; `delegable` |
| B | Kernel and `sk-kcore`: `WAIT_MANY_MAX` 32; grants over channel ends (8.2); `GRANT` on the ends of a caller with the flag `grants`; the calls through a `Grant` handle; `uses`; `grant_revoke` and `process_kill` with the new names; `sysprobe` with its first half | Host tests of `grants`: the end comes back exactly once on revoke, release and forgetting; a waiter is woken; `uses`. `m4-chgrant` in the VM; Notes' lines N03 and N07 in the scenarios of Milestone 3 |
| C | Kernel: the `Link` (8.1), the boot line, the sixth handle; `libstill` wrappers; `xtask`'s second serial port and the echo back end; `sysprobe`'s second half | Host tests of the ring and of the mask rule over a model of the chip; `m4-link` |
| D | `sk-ui::outline`; `Window::outline`; Notes' outline, injected-key line and launch line | Host tests: escaping, the limit, a field's value never written |
| E | `sk-broker::lines`, `permd`: lists, `Give`, `Take`, `HandsOff` | Host tests of every rule of 9.2; the 4a and Milestone 3 scenarios unchanged |
| F | `sk-desk`: the list sheet and the access sheet in `prompt`, `F8` and `F10` in `route`, `control`, the mark, the Outside row, the new lines; `desktop`: the control service, outlines, the sheets | Host tests: every key of the list sheet; Allow with no tick; the guard over a list sheet; each answer of 8.5 for each message on each kind of channel; reserved keys refused for every modifier; dropped while a sheet is open or guarded; an injected key never changes the router; the mark's text for 0, 1, 2 and 5 apps; hands-off. `test m4` (stage 4a) passes as it is: no image of the Assistant exists yet, so the launcher has four rows |
| G | `init`: D-A-10, D-A-11, model channels, `EndProcess` from `desktop`, the rows; `sk-init`; `modeld`, `assistant` and `assist-probe` as programs that print one line and wait; `docs/inject.txt`; the fifth row in the 4a checkers | Host tests of `sk-init`; `test m4` (stage 4a) passes with `rows=5`; a first `m4-assist-nolink` that goes as far as `SPAWN … name=modeld` and `name=assistant` |
| H | `modeld`; the crate `lib/sk-assist` with `serve` | Host tests of its client table and turn queue (`sk_assist::serve`) |
| I | `xtask/src/link.rs`: the bridge, the record, the scripted back end, the key check, `run --model scripted:` | Host tests: the script parser, `expect`, `wait`, mismatch, the key never sent |
| J | `assistant`; the Workbench's delegations | Host tests of its pure part (the `type` text, the turn loop as a state machine, the conversation rows) in `sk_assist::{typed, agent, talk}`; of the Workbench's delegations in `sk-desk` |
| K | `assist-probe`; the three scenarios and their checkers | `test m4-assist`, `m4-assist-hostile`, `m4-assist-nolink` |
| L | The provider back end: `xtask/src/provider.rs` and `json.rs` | Host tests only (9.8): the request, each kind of reply, every reason, `curl`'s configuration, the key |
| M | Faults on purpose and `tools/mutate.py` over the new pure modules; one review by fresh reviewers; one fix pass; `tools/acceptance.sh 20`; the records | The matrix |

### 11.1 Result (2026-12-24)

Every step of section 11 is built, with one commit or more for each on the branch `milestone-4b`. Step M made faults on purpose, by hand against the host tests and against the VM, and with `tools/mutate.py`, and had four reviewers with a fresh context read the branch. What they found, what was fixed with a test that failed first, and what was left with its reason is in [records/milestone-4b-review.md](records/milestone-4b-review.md).

**Acceptance.** Every test of `cargo xtask test all --repeat 20` on commit `3352800`, in the four rows of D-W-5 ([records/milestone-4b-matrix.txt](records/milestone-4b-matrix.txt)):

| Row | Results | Failed | Seconds |
|---|---|---|---|
| `dev-kvm` | 881 | 0 | 4379 |
| `dev-tcg` | 881 | 0 | 4692 |
| `release-kvm` | 881 | 0 | 4357 |
| `release-tcg` | 881 | 0 | 4556 |

Each row has 881 results: 41 of what runs once and 42 of the boots of each of twenty rounds. The build machine ended every session after 90 seconds that day, so the tests were started one by one and not by `tools/acceptance.sh` in one go: the number of rounds is that of `--repeat 20`, the builds that are made twice ran first, and the four rows ran side by side, each in a clone of the commit of its own. The seconds are those of the tests alone.

**Left to a person.** The screenshots of `m4-assist`, `m4-assist-hostile` and `m4-assist-nolink`, whose words no test reads. A run against a real model with `cargo xtask run --model anthropic`, which needs `curl` and a key in the environment of whoever runs it: the provider back end has host tests only, and nothing of this stage was tested against a provider.

## 12. What to review hardest

1. **An injected key and the trusted path.** That no path leads from `ControlKey` into `Router::key`, a sheet, the launcher or the Workbench; that a sheet which opens between two injected keys drops the second.
2. **The end of a grant over a channel.** Every way a grant stops being Active closes the end exactly once; a waiter is woken; nothing of the end is used after.
3. **Who is Outside.** That the kernel's label, `permd`'s rule and `desktop`'s rows all come from the registry and the image entry, and that a program cannot name itself or its target.
4. **The link under load.** That a full ring loses nothing and that `link_read` re-arms the interrupt in every order of events.
5. **The key.** Every path by which bytes of the bridge reach the guest passes the check; the provider's error texts never do.
6. **The 4a walks.** That nothing but the fifth row changed in what they check.

## 13. Coverage check

| From | Is in |
|---|---|
| 06 deliverables: calls 29, 30 and the `Link` | 8.1, step C |
| `grant_create` over a channel end with `uses` | 8.2, 8.9, step B |
| The control service, the list sheet, the access sheet, `F10`, `F8`, the mark, their text copies | 8.5–8.7, 9.3, step F |
| The outline of a surface | 8.8, step D |
| `permd`: delegations and what is never delegated | 9.2, step E |
| `modeld`, `assistant`, `assist-probe` | 9.4–9.6, steps H, J, K |
| The registry field Outside; `/docs/inject.txt` | 4, step A |
| The bridge, two back ends, `link.log` | 9.8, steps I and L |
| Criteria 22–37 | Section 10, by number |
| 04 I10 | 8.5, 8.6; steps F, K |
| 04 I11 | 8.2, 9.2; "nothing is remembered across a restart": `permd` and `desktop` keep delegations in memory only |
| 04 I12 | 9.1 (D-A-11), criterion 34 |
| 04 "never delegated" | 9.2 step 4; the framebuffer, the `Input`, the `Link`, registers and another program's grant are no target a line can name |
| 03 5.9, the *bind* message | Replaced: the control ends travel in `AnswerList` (one message less; section 8.3) |
| 05 3.4 | 9.3, 9.5, 9.7 |

Open questions of [04 §11](04-security-and-permissions.md#11-delegation-to-an-assistant-stage-4b): 1, See gives the outline only. 2, one target a line, eight lines, and the access sheet for more. 3, a Type delegation does not pause when the person types; `F10` ends it. 4 waits for writable files.

## 14. Assumptions

- **A-23 (changed).** The link is a 16550 at COM2 with a receive interrupt and a receive ring; it sends by polling (D-K-36). QEMU's emulated port takes no byte from the host while its receive buffer is full.
- **A-32.** `curl` is on the host of whoever runs the provider back end. No test needs it.
- **A-33.** QEMU delivers what is written to the named pipe in order and without loss, as it does for the typed keys of `m3-shell`. `m4-link` measures it with 81,920 bytes.
- **A-34.** The provider's interface is the one the `claude-api` reference describes on the day step L is written (2026-12-19); the back end names the model in one constant.

## 15. Not in this stage

Pixels for See. Writing files. Connectors and other services as tools. More than one assistant in the registry. A network stack; on hardware the assistant says "No model is connected". Remembering a delegation across a restart. Streaming of the model's text. A check of what leaves through the link. The run against a real model: it is left to a person (06).

## 16. Open questions

1. **D-A-10:** `modeld` on demand. Start it at boot instead and every PID in the 4a walks moves by one.
2. **D-A-12:** the conversation on the host. A guest that kept it would need a store or a much larger message.
3. **D-A-16:** hands-off also ends the assistant's file grants. The narrower reading leaves them.
4. **D-K-36:** no transmit interrupt. Before any hardware has a link this is to be decided again.
5. **D-S-13:** `object="start app:notes"` and no `action=` field.
6. **D-UI-13:** the Assistant's row also in the 4a walks.
7. **The access sheet's files** (D-A-14) come from grant records only.
