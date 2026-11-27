# Milestone 3 specification: independent review (step 0)

Date: 2026-11-27. Reviewed: [11-milestone-3-spec.md](../11-milestone-3-spec.md) against [03](../03-kernel-and-interfaces.md), [04](../04-security-and-permissions.md) and [06](../06-milestones.md), by a reviewer that had not seen the document being written. Steps A to D were built while the review ran; none of the findings touched them except finding 8, which the code had already settled.

Each finding is followed by what was done. "Corrected" means the text of the specification changed.

## Critical

1. **Two manifest names do not fit.** `prober-chan-flood` and `prober-ask-flood` are 17 and 16 bytes; a name holds 15. The rows for the three files had no name or class, which the manifest format requires. Corrected: the names are `prober-chflood` and `prober-askflood` (paths and binaries keep the long names); the files are named `welcome`, `secret` and `large`. Section 5 now states both limits (path 63 bytes, name 15).

## Important

2. **Steps G to I need `shell`, which step J builds; `Console` is needed from step E.** Corrected: step E adds the `Console` object, which nothing can read from yet; step G adds a first `shell` that reads its launch message, prints `SK:SHELL:READY` and waits; step J adds input and the commands.
3. **The list of what changes in the Milestone 2 tests (D-K-20) was incomplete.** Missing: the `handles` probe's line, the entry count in the `BOOTFS` line, `abi=3`, the place of `SK:INIT:RUNNING` and the point where the stray-line check starts. Corrected: the row lists all of them. The probe's line becomes `handles calls=24576 bad_handle=24574 wrong_type=1 ok=1`; the `BOOTFS` line is matched without its count and `m3-unit` pins 34; the stray-line check starts at `SK:KERNEL:INIT pid=1`.
4. **`permd` could not learn the id of a grant it made.** Corrected: `grant_create` takes a fourth argument, the address of a `u64` that receives the id, checked before anything is made.
5. **The order of `init`'s two sends could put a message in a channel end before that end is sent (D-K-23).** Corrected: `init` starts the app, sends *new client* to `permd`, then *launch* to the app. After a restart of `permd`, `shell` gets its new ends first.
6. **N20 had no rule for when `notes` reads.** It printed a result that depended on how fast `permd` ended. Corrected: `notes` waits on its request end for `PEER_CLOSED` (at most 5 s) before it reads; the variant ends with `NOTES_DONE checks=8` and code 0.
7. **Phase 3 of `chan-flood` gave `big=4`, not the figure in the expectation, and left no room for its last message.** Corrected: four messages to each end in turn until one is refused; the probe then closes one empty channel to get 512 bytes back for *flood-in-place*. The exact figures are settled when the probe is built (step I).
8. **The lists 31 and 33 had no rule for their end.** Corrected: each message carries `count` and `remaining`, as built in step B.

## Minor

| # | Finding | Done |
| --- | --- | --- |
| 9 | N01 and N06 did not say whether a value probed twice counts twice | Corrected: each distinct value counts once |
| 10 | `process_spawn` did not order its checks on `image` and `bootstrap` | Corrected: `image` first |
| 11 | The rate limit in `ask-flood`'s check did not say how a second is cut | Corrected: at most 8 × (*s* + 1) lines over *s* whole seconds |
| 12 | The audit check for `m3-prober` did not name the policy | Corrected |
| 13 | The 240 s limit under TCG is new and nothing built it | Corrected in the text; built in step E |
| 14 | A-23 was already taken by 01 | Corrected: the assumptions are A-24 to A-27 |
| 15 | A path is at most 63 bytes, not 64 | Corrected |
| 16 | The cap of 5 restarts of `permd` had no decision | Corrected: D-S-9 |
| 17 | `SK:KERNEL:CONSOLE` was missing from the list of new lines | Corrected |
| 18 | Type 33's fields, and what `requests` prints | Corrected: the fields of 31 with the request id; `SK:SHELL:REQUESTS` and `SK:SHELL:REQUEST` lines |
| 19 | How a path is escaped when printed | Corrected: stored as given, cut to 128, escaped when printed |
| 20 | Where request ids start | Corrected: from 1 in each `permd`, never reused |
| 21 | Dropping a grant that never had a grantee had no decision | Corrected: D-K-29 |
| 22 | The handles host test swept 0–4095; the kernel test sweeps 0–8191 | Corrected: 0–8191 |
| 23 | Step F's check named a scenario that kills nothing | Corrected: `kind=crashed` for `faulter` under `test=m2`; `kind=ended` first in step H |
| 24 | The entry count of 34 is reached in step J, not G | Corrected: A-27 is checked in step J |

## Checked and found correct

The N lines against the criteria of 06; the figures of `chan-flood` phases 1 and 2; the PIDs of every scenario; the order of audit entries in the grant flow; the rate limits; the record sizes of section 8.9; assumption A-26 (`sha2` for the user target).
