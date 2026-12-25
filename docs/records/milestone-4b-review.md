# Milestone 4, stage 4b: mutation pass, final review and what was done

Record of step M of [13 §11](../13-milestone-4b-spec.md#11-implementation-order), 2026-12-24.

## 1. Faults made on purpose

**By hand, for the host tests.** 101 changes to the code of this stage, one at a time, on the code after the fixes of section 2: a wrong bit, a check left out, a limit off by one, each fix of section 2 undone. 100 were noticed. One was not and changes nothing: the name of a key that is a modifier alone (`ctrl+`) is let through by one step and refused by the next. Four gaps in the tests came to light on the way, and each has a test now: the version of the guest in the bridge's greeting, a text cut inside a character, a status of the provider with four digits, and whether the request behind the access sheet appears as soon as the sheet's rows are read.

**By hand, for the VM.** 27 changes to the kernel and to the programs, each followed by the one test that should notice it. A first round of 25, on the code after the fix pass, had 16 noticed and 8 not; one no longer matched the code. Four of the eight were gaps in the tests, and commit `3352800` closes them:

| What no test saw | What sees it now |
|---|---|
| That `F10` takes back a file grant of the assistant as well (D-A-16): in no walk did an Outside program hold one when the key was pressed | `m4-assist-hostile`, steps 12 and 13 |
| That an app the assistant ends is logged as ended by the assistant: in no walk was the model allowed to end anything | `m4-assist-hostile`, step 11 |
| That `desktop` closes the control channels itself at `F10`, before `permd` revokes anything | `m4-assist`, step 15: the order of `desktop`'s own lines |
| That `desktop` keeps no text that is no outline | Host tests of `sk_ui::outline::Kept`, which holds what was `desktop`'s own code |

After a second round with these and two more, 21 of the 27 are noticed. One does not build: the call that takes a message asks for the whole of its buffer. Five are not noticed: items 3 and 10 to 13 of section 3.

**By `tools/mutate.py`,** over the pure modules and the checkers of this stage, before the fix pass of section 2: 220 changes. 172 were noticed (8 of them by a timeout), 10 did not build, 38 were not noticed. Thirteen of the 38 were gaps in the tests, and each has a test now:

| Where | What no test saw |
|---|---|
| `abi`, `assist.rs` | Whether a list with nothing in it says so; the action code 255, the greatest a line can carry |
| `sk-desk`, `control.rs` | Whether the table of control channels says that it is empty |
| `sk-desk`, `view.rs` | A tick on a row that has given way to another |
| `sk-assist`, `agent.rs` | That a model which was started again is not told the result of a call the one before it asked for; a text of exactly the length that fits |
| `sk-ui`, `outline.rs` | An outline that leaves room for `cut` and no byte more |
| `xtask`, `assist.rs` | A flood whose line says that no sheet was waited for |
| `xtask`, `link.rs` | A second name that is released before its turn has come |
| `xtask`, `provider.rs` | A text of exactly one frame; eight things asked for at once; a target of 255 bytes; a key of exactly 20 characters |

The other 25 stay. Four are in lines older than this stage. Seven are port accesses of the serial driver and the options a VM is started with, which every VM run exercises and no host test can. Fourteen change nothing a caller can see: a limit that gives the same value on both sides; a message of exactly the greatest length, which nothing can make; the search for the next frame going on one byte later, where no frame can begin; a first value that is written before it is read; an answer nobody uses; a move of no bytes; a modifier with no key after it, which the next step refuses; comparisons between the places of two lines that are never the same line; a line of exactly eight bytes, which no checker's list has; and a request of exactly 4 MiB.

One change made a test take memory without end, until the kernel of the virtual machine that builds Stillkey killed it. The tool now runs each test program with 8 GiB of address space at most.

## 2. Final review

Four reviewers, each with a fresh context and without the author's notes, read the branch at `7de6aa6`: one the kernel side and the messages, one the bridge, `modeld` and the assistant, one the trusted path (the list sheet, the access sheet, the control service, hands-off), one the test tool against the pass criteria. None built or ran anything. Their findings were graded again by what a person at the machine would get. The five serious ones went into one fix pass, commit `fb8c1f3`, each with a test that was seen failing first.

| Finding | Seen failing | Change |
|---|---|---|
| What the person applied on the access sheet was lost when a request of the same program waited behind the sheet: the waiting list took the sheet's rows before `desktop` had read them, so no grant was made and none was taken back | Host test `what_was_applied_is_there_to_read_when_a_list_waits_behind_the_sheet` | `desktop` reads the rows first and then says so (`Desk::given_read`); only then does the waiting request appear |
| Every program of class System could put a grant over the end of a channel it made. A `modeld` or a Workbench that was taken over could have made grants in the person's name | Host tests `a_channel_end_can_be_granted_only_by_a_system_program_whose_entry_says_so` and `two_programs_of_the_image_may_put_grants_over_channel_ends`; in the VM, `m4-chgrant` starts the same program under an entry without the flag | The kernel gives `GRANT` only to a caller whose entry in the image has the flag `grants`: `desktop`, and the test program (D-K-45) |
| The provider back end kept a text the provider had refused, so every later request of that conversation carried it and was refused with it | Host tests `what_the_provider_refuses_is_taken_back_and_what_it_took_before_stays` and `a_result_the_provider_refuses_leaves_its_calls_closed_as_lost` | A refusal, a `400` and a `413` take the last message of the user back. Calls it had closed are answered as lost with the next text |
| The checker of `m4-assist` asked that lines of two programs come in an order that nothing makes: a good run could fail | A case of `what_one_program_did_stands_where_it_must_among_the_lines_of_the_others` | The check goes by the desktop's own lines, whose order is fixed |
| The keys a program sends at an open sheet came while the sheet's guard was on, and the guard drops every key. So criteria 27 and 33 were not shown for a sheet that takes the person's keys | The checkers refuse the logs recorded before the change | Both walks send those keys when the guard is over, and the checkers ask for that order |

## 3. Left as it is, with the reason

1. **The provider back end has not been run against a real provider.** No test and no run of the author's calls one. Its requests and the answers it reads are held by host tests against texts written into the tests, and what `curl` makes of the configuration was looked at once with a server on the same machine.
2. **That a revoke wakes a program which already waits through the grant** is held by a host test of the kernel's tables alone; the probe of `m4-chgrant` has one thread.
3. **The answer of `write_byte` when the port takes no byte** is seen by no test: the VM's port always takes it.
4. **The access sheet has room for 32 rows**, twelve of them for the three apps that can be delegated. A program with more than 20 files on record does not see its oldest there; the Workbench lists them.
5. **`F10` does not end a request that is already on its way from `permd` to `desktop`.** A sheet can then appear for a request that was refused; what is ticked on it grants nothing.
6. **While `curl` waits for the provider, at most 50 seconds, the bridge reads nothing from the guest.** A second program's turn waits for the first's answer, and a `modeld` that is started again in that time may be told that no model is there.
7. **The key is looked for in every frame the bridge sends, not in parts of one**, and the programs the bridge starts inherit its environment. Only `curl` is started.
8. **The conversation is kept until the bridge ends.** Past 4 MiB it is refused with `request too long`.
9. **The first frame's head has no time limit in `modeld`.** Bytes on the link that look like the first bytes of a head and go no further are kept until more come.
10. **A `desktop` that closed only its first control channel at `F10`** would not be noticed: `permd` revokes the grants right after, and that closes the rest.
11. **`desktop` looks whether a control channel is closed before it reads from it.** The other order makes no difference that a walk can see, because the kernel empties the queue when the grant is revoked.
12. **`permd` closes a control end the answer has no line for.** `desktop` never sends one, so no walk shows it.
13. **`modeld` does not listen on a link with nobody behind it.** Without a port nothing ever comes, so the walk without a link sees no difference; a port with a silent far end has no walk.

## 4. Smaller findings, not acted on

- `F8` does nothing while a sheet is open, and nothing says so.
- The mark in the top bar reads "Assistant controls" whoever holds the channel; the only other holder today is the test program.
- The result strip of the request before lies over the Assistant's line to type in until its time is over.
- The Assistant's window is drawn whole for every key.
- An app that can be delegated and is not in the image fails as `busy`.
- An answer of the model with neither text nor call reaches the person as an empty line.
- `NewChannels` with both channels closed is not looked at by a test.
- No host test reads a frame's text of 4,097 bytes or a call of nine lines through `scan` alone, nor holds `-q` among the arguments of `curl`.
- The test tool: `ticker` is asked for one tick after the hostile walk, not for a count; the echo of `m4-link` ends at 81,920 bytes, so a last byte sent twice would pass; two lines of `m4-assist.expect` that can never appear; `check_key` looks at two kinds of line; `tools/mutate.py` skips lines with quotes and some files of the stage, and its exit status is always 0; `tools/acceptance.sh` takes the number of results it wants from its first row, so that the number is to be read by a person.

## 5. The acceptance matrix

Every test of `cargo xtask test all --repeat 20` on commit `3352800`, a clean tree, on 2026-12-24 ([milestone-4b-matrix.txt](milestone-4b-matrix.txt)), in dev and release builds, under KVM and under software emulation.

| Row | Results | Failed | Seconds |
|---|---|---|---|
| `dev-kvm` | 881 | 0 | 4379 |
| `dev-tcg` | 881 | 0 | 4692 |
| `release-kvm` | 881 | 0 | 4357 |
| `release-tcg` | 881 | 0 | 4556 |

Each row has 881 results, 41 of what runs once and 42 of the boots of each of twenty rounds, and none failed.

It was not run by `tools/acceptance.sh`. The Linux system on the build machine ended every session 90 seconds after its start that day (the memory a changed line had taken, section 1, was the cause), so a script started the tests one by one, 728 for each row, in sessions of 82 seconds. The number of rounds is that of `--repeat 20`, the builds that are made twice ran first, and the four rows ran side by side, each in a clone, a target folder and a home folder of its own. No test was stopped by the end of a session. The seconds are those of the tests alone, not of the waiting between sessions.

A first try of the same day was stopped after 33 runs and none of it counts: its four rows shared the folder in which the disk images are made and spoiled each other's, and `m1-screen` failed twice for that.
