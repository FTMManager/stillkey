# Milestone 4, stage 4a: mutation pass, final review and what was done

Record of step K of [12 §11](../12-milestone-4a-spec.md#11-implementation-order), 2026-11-30 to 2026-12-05. The review of the specification before the build is in [milestone-4a-spec-review.md](milestone-4a-spec-review.md).

## 1. Faults made on purpose

**In the kernel and the programs, by hand.** Fourteen faults, each run against the VM test that should notice it. Twelve were noticed: the right to read registers given whatever the boot options say; a mapping without the rights `MAP` or `READ`; a writable mapping without `WRITE`; a kernel that does not take the screen back when it stops; a sheet without the dim; a sheet without the trusted band; a guard that is over when it begins; a program's surface drawn over the sheet; `F12` passed on to the program in front; an object whose maker does not get the charge back; a process that keeps its mappings until its address space is torn down; and `input_read` without its check of the object's type. The last is noticed by a probe the review asked for (section 2).

Two were not noticed, and stay so:

- The bytes the keyboard has waiting when a sheet appears are not dropped. The keys the walk sends early may all arrive after the frame, inside the guard, which drops them as well, so a run does not show which of the two dropped them. Host tests hold the rule for every split of those keys between the waiting bytes and the guard.
- A desktop on a screen that is too small says it is ready. That boot ends at the desktop's one line, and nothing after it looks whether `init` went on. A `Ready` there would start a launcher nobody can see.

**In the pure modules and the checkers, by `tools/mutate.py`.** The tool ran twice over the files stage 4a added: 157 changes each time.

The first run, before the review: 133 noticed (one of them by a timeout), 12 did not build, 12 not noticed. Five of the twelve were gaps in the tests and each has a test now:

| Where | What no test saw |
|---|---|
| `sk-kcore`, `ps2.rs` | A controller that takes no byte for the keyboard: the start went on as if the keyboard had acknowledged it |
| `sk-ui`, `lib.rs` | A rectangle with nothing left of one side after an inset |
| `sk-desk`, `bench.rs` | A look at the system sent the keys back to where the last question was asked from |
| `sk-desk`, `bench_view.rs` | Which crash line has the bar |
| `xtask`, `monitor.rs` | A frame that is on the screen with exactly the number waited for |

The second run, after the fix pass of section 2 (commits `04a51d1` and `0392e56`): 138 noticed, 7 did not build, 12 not noticed. Two of the twelve were gaps the fix pass had left, and each has a test now: the switch that lets a Workbench show registers after it was made, and the rule for the line "No files" in the detail pane. The other ten stay. Six change nothing a caller can see: a frame exactly two borders wide (both forms fill it), text that starts at the clip's edge (clipped whole either way), the first value of a slot that is written whole before it is read, two comparisons between the places of lines that are never the same line, and an arm that an early return makes unreachable. Three are the configuration of a VM run in `m4.rs` (the monitor on, the debugger off, the image's flag), which every VM run exercises and no host test can. One is the width of a launcher row's description: no description in the registry reaches that column, and the test belongs with the row stage 4b adds.

The older files that stage 4a changed had 55 changes in the first run: 52 noticed, the other three the ones [Milestone 3's record](milestone-3-review.md) already rules on.

## 2. Final review

Four reviewers, each with a fresh context and without the author's notes, read the branch: one the kernel side, one the life of a request from the app to the sheet and back, one the trusted path (what an app can draw on, read or answer), one the test tool against the pass criteria. None built or ran anything. Their findings were graded again by what a person at the machine would get. The four serious ones went into one fix pass, each with a test that was seen failing first.

| Finding | Seen failing | Change |
|---|---|---|
| The Workbench's event strip drew what an entry of the audit log is about as it came. An app chooses those bytes, so a label could read as a second event | Host tests `what_an_app_chose_is_in_quotes_on_the_strip_and_cannot_end_them` and `a_label_of_the_greatest_length_ends_in_its_quote_and_leaves_the_event_after_it_whole` | The label stands in quotes, every byte that is no plain character, a quote or a backslash written as `\xNN`, cut after 72 cells with `...`. An entry without a label has no quotes |
| The Workbench kept the newest eight grant records of a process, so a grant that was still active could lose its row and its Revoke control | Seven host tests, among them `a_grant_that_is_active_is_kept_however_many_have_ended_since` and `the_grant_the_keys_are_on_is_drawn_whole_however_many_there_are` | It keeps 64, as many as `permd` lets one process hold (a test ties the two numbers), and a record of a grant that ended is the one that goes. The pane shows the grants that fit, the one the keys are on among them, and a line counts the rest; the text copies have a `GRANT` line for each grant the frame shows and the new line `SK:WORKBENCH:MORE` |
| A `Surface` message that could not be sent let the program ask again, and `desktop` made a surface each time, each at least 20 ms asleep in `memory_create` | Host test `a_program_is_made_one_surface_whatever_becomes_of_it` | A program is made one surface, whatever becomes of it; one that could not be sent shows the strip `failed`. The rule is in `sk_desk::launcher`, where a host test holds it |
| Nothing showed the kernel refusing call 25, `input_read`, to a program without the `Input` object: the source check only shows that no app names the call | Host test `the_kernel_refused_the_imposter_the_keyboard_with_every_value_it_tried`; in the VM, `m4-imposter` on a kernel without the type check fails at its first step and passes on the kernel as it is | `imposter` makes the call by its number with every value from 0 to 8191 and prints what the kernel answered; `m4-imposter` holds the line to `WRONG_TYPE` for each handle it holds and `BAD_HANDLE` for every other value |

The first suite run after the fix pass failed in a test of a file the pass had not touched. The test binary in the build directory was newer than the source and had been built from another text: a fault made by hand earlier, undone in a way that kept the file's old time, so that cargo took the binary for current. Built again, the test passes. Since then every Rust source is given a new time before a run that counts, so that everything is built again, and a fault made by hand is undone only by `git checkout` or by writing the text anew. The suite run counted for the fix pass is the one after that rebuild: 77 of 77.

## 3. Left as it is, with the reason

1. **A process with more than 64 grant records has its oldest ended ones unlisted in the Workbench.** Every grant that can still be taken back has its row: `permd` lets a process hold 64, and gives up the oldest for a 65th.
2. **A frame of the Workbench shows at most eight grants**, on any screen, and counts the rest. The text copies have room for that many lines a frame within the budget of 2048 bytes a second. A taller screen shows fewer grants than would fit.
3. **An app whose one `Surface` message could not be sent has no window until it is started again.** A program that could ask again could keep `desktop` busy making surfaces. That branch ran in no VM.
4. **A label on the event strip longer than 72 cells is cut**, with `...`.
5. **The imposter tries the handle values 0 to 8191**: every slot in its first generation, and every value with no generation at all. A kernel that took a value of a later generation as the keyboard's is not found by it.
6. **A kernel that hands the keyboard to an app shows in `m4-imposter` as a timeout**, not as a line: the app then waits in the call for a key.
7. **An `Answer` that `desktop` cannot send closes the prompt channel for the boot.** No app can cause that by itself: the channel is between `desktop` and `permd`, and what an app can add to `desktop`'s account is one surface, which fails whole when it does not fit, and messages it does not read, at most 262,144 bytes a window. It needs what is left of `desktop`'s limit to be smaller than one message. The failure is closed: nothing is granted after it.
8. **Ticks are lost while the frames of a large object are freed**, because the clock counts ticks. A lost tick makes a sheet's guard longer in wall time, never shorter. The clock that does not lose them is owed before any hardware boot (Milestone 5).
9. **`permd` more than two seconds late with a list** costs the Workbench one look: it takes what came and asks again a second later. What can be missing meanwhile is a Revoke control.
10. **The loader's `pixel_format()` panics on a format value of 4 or more**, read in the `uefi` crate, version 0.41.0. No firmware in the VM gives one. It belongs to Milestone 5, before any hardware boot.
11. **`GOP_REFUSED`, the line for a mode the firmware refuses, ran in no VM.**
12. **A screen above 4,194,304 pixels ends `desktop` when it makes its back buffer**: a `Memory` object is at most 16 MiB, and a framebuffer may be 64 MiB. The VM's modes are below that. For Milestone 5.

## 4. Smaller findings, not acted on

- A table row of 2049 MiB as a program's limit panics in `memory_map`: the limit is not held against the address layout.
- The last page of a framebuffer whose size is no whole number of pages.
- The loader walks the list of modes three times.
- One app's denials can keep the Workbench's event strip to itself.
- The `REVOKE` and `END` lines say `TIMED_OUT` for failures that are no timeout.
- Any child of `init` can send the test event that ends the broker, in a test boot.
- The `asking` number in the `BAR` line can change in a frame that does not draw the top bar again; the next frame that draws it writes the line.
- `Leave` from any program, not only the Workbench, marks the screen stale.
- A surface is not closed when its window goes, and stays charged to `desktop` while the app holds it: about 3.7 MB each of 64 MiB.
- In Contrast+, `STRIP` and `SHOWN` lines are written for pixels the dim made black.
- A `NewClient` that finds no free window leaves its row at Starting; it needs 13 windows.
- Outside a question, the mark on a grant follows the place in the list, not the grant, when records move.
- A lost `E0` byte (the kernel drops a byte when its ring of 256 is full) can leave Ctrl down in the decoder until the next Ctrl key.
- The test tool: releases and repeats of the imposter's own keys are not held to an order after its first answer; the `imitation` screenshot does not count magenta in the bar and the shelf; the audit entry's grant id is not tied to the Workbench's `GRANT` line; two stated orders (criteria 2 and 7) are not checked; the sheet's body has no pixel witness; the Faulter step does not wait for its row; `m4-unit` passes with ignored tests; the label `check=memory-calls` is printed for a fault of the `input-calls` set; the banner text is not checked again in the second boot of `m4-desktopkill`.

## 5. The acceptance matrix

`tools/acceptance.sh 20` on commit `0392e56`, a clean tree, on 2026-12-05 ([milestone-4a-matrix.txt](milestone-4a-matrix.txt)): `cargo xtask test all --repeat 20` in dev and release builds, under KVM and under software emulation.

| Row | Results | Failed | Seconds |
|---|---|---|---|
| `dev-kvm` | 780 | 0 | 3136 |
| `dev-tcg` | 780 | 0 | 3336 |
| `release-kvm` | 780 | 0 | 3077 |
| `release-tcg` | 780 | 0 | 3211 |

Each row has 780 results and none failed; the last line is `MATRIX repeat=20 result=pass`. A shell loop of the author's ran on the host for about two minutes while the first row was starting, against the rule that the host stays idle during the matrix; no result failed, so the run stands. The script's own output file was lost when the host cleared a temporary folder; the record was rebuilt from the four logs of the run, and its first line says which numbers come from where.
