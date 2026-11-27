# Milestone 3: mutation pass, final review and what was done

Record of step K of [11 §11](../11-milestone-3-spec.md#11-implementation-order), 2026-11-27. The review of the specification before the build is in [milestone-3-spec-review.md](milestone-3-spec-review.md).

## 1. Faults made on purpose

**In the kernel, by hand.** Fourteen faults, each run against the VM test that should notice it. Thirteen were noticed at once, each for its own reason: `channel_read` without the check that the caller may write its buffer (the kernel stopped in `m3-prober`); a queue of 65 messages; a handle table of 65 pages; `grant_revoke` that revokes nothing; `file_read` past its limit; no revocation when the broker ends; nine refusals in a second; no wake-up from the console interrupt; a sample program that names `File`; `handle_duplicate` that widens rights; `process_kill` that ends nothing; `dir_open` with the wrong status; a closed grant handle that is not reported.

The fourteenth passed: `handle_duplicate` that no longer tells the grant about its new handle. The handles of `notes` all close together when it exits, so nothing showed. Under `m3-dup`, `notes` now makes a third handle, closes it, and reads through the first (`spare=OK closed=OK after=OK`); the fault is noticed (`after=REVOKED`).

Not shown by a VM test, and left so: the rights checks of `grant_create` (`GRANT` on the file) and of `file_read` through a `File` without `READ`. No program in a scenario holds such a handle. The pure rules have host tests; the kernel's order of checks there is read, not run.

**In the pure modules and the checkers, by `tools/mutate.py`.** 186 changes: 166 noticed, 2 did not build, 18 not noticed. Eight of the 18 were gaps in the tests and each now has a test:

| Where | What no test saw |
|---|---|
| `sk-broker`, `admin.rs` | A list answer that passes over an entry that does not fit and takes a later, shorter one, so the entry is never listed |
| `abi`, `diag.rs` | An audit label that fills its field exactly |
| `sk-kcore`, `objects.rs` | `Slab::is_empty` |
| `xtask`, `m2.rs` | `ticks_after` counting the line it starts from |
| `xtask`, `shell.rs` | A `ps` row with a field that is no number, with the wrong class, or with a word too many |
| `xtask`, `m3.rs` | A `released` entry that is not the kernel's; an entry of another kind in the flood of requests |

The other ten change nothing a test could see, or only a timing, and stay: one more place reserved for a free list; a guard no call can reach; the bound of an assertion; the same audit slot either way; two counts that never stand on the place they are counted from; a manifest check that every build of the image exercises; a comparison of a line that is longer than its bound either way; two lines that never share a place; a path taken only when the harness ends the run.

## 2. Final review

Three reviewers, each with a fresh context and without the author's notes, read a copy of the branch: one the kernel side, one the user programs and `sk-broker`, one the test tool against the pass criteria. None built or ran anything. Their findings were graded again by what a person at the machine would get. The serious ones went into one fix pass, each with a test that was seen failing first.

| Finding | Seen failing | Change |
|---|---|---|
| A queue that was read empty kept its buffer: up to a page of kernel memory per channel end that nobody paid for | Host test `a_queue_that_was_read_empty_keeps_no_memory` | The buffer is given back when the queue is empty |
| Three places where a kernel short of frames stopped instead of refusing: a heap page that gets no page table, a kernel stack, and `process_spawn`, which had printed its `SPAWN` line and entered the process before it mapped the stack | The new boot test `m3-frames`, failing once at each place | Each refuses with `NO_MEMORY` and leaves nothing behind (`heap=refused stack=refused spawn=refused`) |
| `audit` in `shell` did not end while programs kept adding refusals, and the shell read neither console nor requests meanwhile | Host test `audit_prints_what_its_first_pass_saw` | The second pass stops at the last entry the first pass saw |
| A bare `grant` went to whatever request was the oldest when Enter was pressed; two apps that work together could change which one that was while the line was typed | Host test `anything_else_is_refused_with_a_word_for_the_operator` | `grant <id>` (D-S-10) |
| The checkers did not hold a run to rules the criteria state: one handle for every program, `notes` only after the probes, at least eight entries of a kind in the flood, the exit codes and the one failure of `m3-table`, `shell` silent but for its first line | Six host tests | The checks of `m3-table`, `m3-brokerloop` and `m3-initexit` are pure functions with tests |
| Criterion 10 asks for `READ` and `WRITE` on the duplicate, and `notes` asked for something else | A hand-made kernel fault that lets a duplicate gain `WRITE`: not noticed before, noticed after (`wide=OK`) | `notes` asks for what the criterion says |
| The documents did not say what the tool does | – | 06 names the host tests and the nine boots of `test m3`; 11 §10 names `libstill` among the directories the text check excuses |

## 3. Left as it is, with the reason

1. **The kernel heap keeps a page for the block size it was cut into and gives no frame back.** One app can therefore leave the heap holding several times its 16 MiB limit. A heap that returned whole pages would not give a bound per program either, and it would rewrite the one `unsafe` allocator after its review. What is promised, `NO_MEMORY` and not a stop, holds and is tested. Question 6 of [11 §16](../11-milestone-3-spec.md#16-open-questions).
2. The repeat count and the ring of refusals after the flood stay a check by a person (criterion 16). The fold is tested on the host, the printing in `m3-shell`.
3. A queue that is read down to one message keeps its buffer: about 1 MiB for an app with 256 handles.
4. Every handle that arrives uses up one of a slot's 2^20 generations, so about 2^32 handles sent to a service retire its 4096 slots. `permd` closes what it is sent. To look at in Milestone 4.
5. `wait_many` writes `observed` only when it succeeds; the specification does not say what a timeout leaves.
6. A start by `init` that fails halfway, after the program exists and before it has all it is sent, needs `init` out of handles or memory; no way to cause that was found.
7. A restart of `permd` that fails is not tried again: the system goes on without a broker, so nothing is granted.
8. A `recv` error other than `PEER_CLOSED` would be served in a spin by `permd` and `shell`; no such error was found.
9. `revoke` of a grant whose handle the app has closed succeeds and changes nothing an app can use.
10. Under a test policy one app can turn the main audit ring over in about 16 seconds (D-S-7). With a person deciding it cannot, and the serial log keeps every line.
11. `pace` in `libstill` counts its own second, which need not be the kernel's. A line that falls outside the budget is dropped, the kernel says so, and that fails a test.
12. `permd` does not read the result of `issued.add`; `room_for` has just found room.
13. With more than 13 clients `permd` waits on its sources in parts of 16 with a deadline of one tick.
14. With the table of 256 issued grants full of other programs' entries, a request is refused with `reason=busy`.
15. An `Ask` can reach `shell` for a client that has just ended; the `Cancel` follows.

## 4. Smaller findings, not acted on

- `handle_duplicate` succeeds on a revoked grant; no right is gained.
- A grant reference keeps 32 bits of the 64-bit grant id; only the broker could make 2^32 grants.
- `channel_create` that fails for lack of kernel memory can leave a charged, empty table page.
- A shell line about a request with a long path is cut at 256 bytes and loses its last fields; nothing is forged.
- `permd` gives up an app's oldest grant before it knows the new one can be made.
- Request ids start at 1 in every `permd`, so an id typed across a restart can name another request.
- A `"` or `\` in a path is escaped twice in a shell line that the kernel prints.
- `notes` without the self-test flag never takes the new request channel after a restart of `permd`.
- Four lines the specification does not list, on paths no app reaches.
- Checker rules that no host test shows refusing, beyond those added.
- `m3-brokerloop` reads neither `AUDIT` lines nor ticks; `bad-path`, `requester-exit` and `control-closed` are in no scenario; the tick gap can fail under software emulation on a loaded host; a failure text is lost after a panic; the acceptance script does not fail on a changed tree; the order of `SK:SHELL:AUDIT` lines is not checked.
- That `audit` stops at the last entry its first pass saw is code in `shell`; no test shows it under a flood.
- `check_frames` was written before its host test, and the mutation tool does not cover it.

## 5. What the first acceptance matrix found

The first run of the matrix, on commit `2c5b6bc`, failed in all four rows. Two causes, neither in the kernel or a program:

| What failed | Cause | Change |
|---|---|---|
| `m3-frames`, in three rows, once each (runs 1, 3 and 14 of 20) | Its expectation pinned `hello ticks=3` for two copies of `hello` that share the processor. `hello` prints how far the clock had moved when it first saw three ticks pass; a copy that is switched out at the wrong moment sees four. With one copy, as in `m2-hello`, the figure is always 3 | The expectation reads `hello ticks=` for both copies |
| `m3-shell`, in the row of release builds under software emulation, run 2 of 20: `actor==shell` in one line and `cllass=App` in another | The serial port of this test was a QEMU socket with a log file, and the harness read and dropped what came out of the socket. Measured, in boots by hand of the same image: with a reader that lags, the log has more bytes than the guest wrote (QEMU's own trace of the guest's writes to the port: 4120 bytes; the log: 4132, the extra ones repeats of their neighbours); with a reader that never pauses, and with a plain file in place of the socket, trace and log are the same. Not measured: that the harness's reader lagged in the failing run, and why so short a lag is enough. The likely reason is that each byte of the port is a packet of its own, so that a few hundred unread bytes fill the socket | The guest's output goes to a plain file, which cannot push back, and typed bytes come from a named pipe (D-W-9, assumption A-24). A host test holds the command line to that form; it was seen failing first |

The second cause had been there since step J and passed 60 runs in the other three rows before it showed. It is the emulator's behaviour, not the guest's: the guest sent every byte once. Stage 4b, whose link to the model is a second serial port on a host socket (assumption A-23), must not rest on that socket being lossless or free of repeats.
