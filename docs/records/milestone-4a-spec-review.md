# Milestone 4, stage 4a specification: independent review (step 0)

Date: 2026-11-27. Reviewed: the first draft of [12-milestone-4a-spec.md](../12-milestone-4a-spec.md) against [03](../03-kernel-and-interfaces.md), [04](../04-security-and-permissions.md), [05](../05-ui-design.md) and [06](../06-milestones.md), and against the code of Milestone 3 where the draft leaned on it, by a reviewer that had not seen the document being written. Nothing was built when the review ran. The reviewer built and ran nothing either.

32 findings. They are listed here by what they would have cost: the first six would each have made a scenario fail for a reason that is no defect, or pass over one. Each finding is followed by what was done. Every one changed the text of the specification, which was then written anew as a whole. The reviewer's check of the 21 criteria found five not covered as the draft stood (5, 6, 8, 11 and 21); findings 2, 3, 5, 7, 16 and 18 are those.

## Would have broken a scenario or hidden a defect

1. **The scripts waited for lines in one fixed order, and the lines have different writers.** The kernel, `permd`, `desktop`, the Workbench and an app each print through their own budget, and nothing fixes which runs first. Corrected: a script is a list of steps; the lines of one step are looked for from the moment its keys are sent and may come in any order; where an order matters the script says so with a new step. A check that something is absent names its range and is made when the run has ended (section 6).
2. **Scripts waited for `BAR` lines while the Workbench covered the top bar.** Corrected: a text copy is written only while its element is on the screen. With the Workbench in front `desktop` writes no `ROW`, `LAUNCHER`, `BAR` or `STRIP` line. The scripts read the counts from `HEADER` there and from `BAR` after `Esc` (section 8.7).
3. **Nothing said what the Workbench does while it is not in front.** It would have polled and written lines for a screen nobody sees, and would not have written them again when shown. Corrected: message 47, `Covered`; between it and the next `Front` the Workbench reads nothing and writes nothing, and on `Front` it writes `HEADER`, `VIEW` and every `GRANT` and `WAITING` line anew (8.5, 8.7, 9.5).
4. **`init` started `imposter` before `desktop` was ready**, so its request could arrive before the first frame, and the first lines of `m4-imposter` had no order. Corrected: `init` starts `imposter`, and `faulter` under `m4-wbprobe`, when `Ready` arrives (9.1).
5. **Criterion 21 could not hold in the last screenshot.** The debug marker is the top bar's, and the Workbench covers the top bar. Corrected: the Workbench is told about debug mode and draws the marker in its own header at the same place; `HEADER` says `debug=` (D-S-12).
6. **A key's release or repeat could reach a program that never got its press**, for example the release of the `Enter` that answered a sheet. That is a key event an app can read about a decision it must not see. Corrected: a release or a repeat goes only to the program that got that key's press; when what is in front changes, every key that is down belongs to nobody (D-S-12, 8.6), with host tests in `sk_desk::route`.

## Would have left something undefined or wrong

7. **Reserved keys with modifiers.** `Shift+F12` or `Ctrl+F9` would have gone to the app. Corrected: `F9`, `F11` and `F12` with any modifiers, and `Alt+Tab`, are consumed in every state and act on a first press only.
8. **`desktop` could not learn the size and format of the screen.** Corrected: `diag_read` kind 9 (D-K-35, 8.9).
9. **A restart of `permd` with a sheet open.** Request numbers start again at 1, so an answer could have gone to another request. Corrected: on new prompt channels `desktop` closes the sheet, forgets every waiting request, and only then uses the new channel (9.3).
10. **When a started program comes to the front** was not said for a start that ends while the person has moved on. Corrected: only if the launcher is then in front and no sheet is open.
11. **An app that presents without end could keep `desktop` from the keyboard.** Corrected: each turn handles input first, and reads everything a window channel holds before it composites once (9.3).
12. **The shelf and `F9` did not match 05.** No tile for the Workbench, no rule for a program `init` started by itself, `running=` undefined. Corrected: D-UI-12.
13. **The typed-ahead half of criterion 3 depended on the host's speed.** Corrected: the keys follow, in the same monitor write, the key that makes the sheet appear (`dropped=2`); the times themselves are host tests. Criterion 3 in 06 is to be reworded to this form.
14. **The order of the first frame's lines** was not fixed. Corrected: the order of the tables in 8.7, `READY` first; step 1 waits for the `LAUNCHER` line and then checks the rows before it.
15. **Keys that depend on an earlier effect had no line to wait for** between them. Corrected in the three scripts.
16. **A screenshot could be taken before the app's frame was out.** Corrected: an app prints its `Present`'s sequence number, and the harness waits for `SHOWN` with that number or a higher one.
17. **Checks for "no such line" had no end**, so a later, rightful line would fail them. Corrected: each names its range.
18. **`revoked=1` after a release could not be told from the record.** A released grant loses its state. Corrected: the grant record gains `revoked_ms`, kept through a release (8.9).
19. **The messages had names and no layouts; the handles of a `Launch` had no order.** Corrected: the table of 8.5, the key codes of 8.6, the handle orders.
20. **What the strip shows after Allow when the grant then fails** was not said. Corrected: `allowed`, `no-file`, or `failed` when `permd` cancels.
21. **An app could print a line that a wait would take for `desktop`'s.** Corrected: a program's line is matched only as the text of the kernel's `SK:APP:OUT` line for that program's PID, and only from the first column (section 6).
22. **Only one of the kernel's two ways to stop took the screen back.** Corrected: it is done in `log::banner`, which both call.
23. **Limits the desktop meets were not stated**: 16 objects in one wait, 15 children of `init`, 64 processes in a boot. Corrected: section 4; `init` gives a child's place back and keeps a `Process` handle for each.
24. **The `display` flag was read by no code, and nothing bounded the framebuffer.** Corrected: D-K-35; a framebuffer above 64 MiB is not handed out, and a machine without a usable screen gets the serial shell.
25. **`m4-contrast` and `m4-debug` had no row in `init`, and no scenario forbade a panic.** Corrected: 9.1; every `tests/m4*.expect` but one forbids `PANIC`, a policy line, a dropped app line and a lost text copy.
26. **Other documents would no longer match**: 01, 03, 04, 05, 06. Corrected: listed in section 13; they are changed, in both editions, when Milestone 3 is closed, so that the published Milestone 3 documents describe commands that work at that commit.

## Smaller

| # | Finding | Done |
| --- | --- | --- |
| 27 | What 05 asks for and the stage leaves out was not listed; the loader's `SetMode` path ran in no test | Listed in section 13. New option `mode=` and scenario `m4-mode` (D-W-14) |
| 28 | Files that change were missing from section 3 | Added: `diag.rs`, `objects.rs`, `grants.rs`, `tables.rs`, `log.rs`, `shell.rs` of `xtask`, a write path in `libstill` that does not sleep |
| 29 | `sendkey r` gives `r`, and the Workbench's commands were written `R` | A letter command is that key with or without Shift |
| 30 | `Memory`: where the charge is counted, the wait reason, which flag values `memory_map` takes, the order of teardown | 8.1, 8.4, section 4 |
| 31 | The decoder's tests did not name the made-up shifts and the Pause sequence; `LAUNCHER filter=` would have shown typed text | Named in 8.8; `filter=` is a count |
| 32 | An app that closes its window channel; the screen under `TOO_SMALL`; how the second boot of `m4-desktopkill` ends | 9.3; section 4; `quit` |

## What the reviewer could not settle

| Point | Settled by |
| --- | --- |
| Which side of a race a line falls on under KVM | No longer matters: finding 1 |
| Whether QEMU queues `sendkey` commands, repeats a held key, or adds made-up shifts to the arrows | Assumptions A-26 and A-29, measured in step C before anything rests on them |
| Whether `mem_alloc` gives adjacent memory for a back buffer | No longer matters: the back buffer is a `Memory` object |
| Whether the teardown of an address space frees every mapped page | Mappings are removed first (8.1), with a `check=frames` test in step A |
| The order of a crash's lines | No longer matters: finding 1 |
| Whether a run fits the time limits | Measured in step C; section 4 lets that step raise the two numbers for the `m4` tests |
| How a boot without `qemu_exit=on` ends | `quit` through the monitor, as `m2-screen` does |
