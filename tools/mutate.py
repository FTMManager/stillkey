"""A sampled mutation pass: one small change to the code at a time, then the
host tests of its crate. A change no test notices is printed as SURVIVED.
Before any change the host tests of each crate are run as they are: a crate
whose tests do not pass unchanged would make every mutant look KILLED.
Run inside WSL from the workspace root: python3 tools/mutate.py [part of a path]...
With parts of paths, only the files that contain one of them are taken.
With `4a` as the first word, the files are those stage 4a added; with `4b`,
those stage 4b added or changed."""
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__))) + "/"
# file, crate, how many mutants, where the code under test ends, and
# optionally where it starts (the first line that contains the text)
TARGETS = [
    ("lib/abi/src/lib.rs", "stillkey-abi", 4, None),
    ("lib/abi/src/diag.rs", "stillkey-abi", 6, None),
    ("lib/abi/src/msg.rs", "stillkey-abi", 8, None),
    ("lib/abi/src/path.rs", "stillkey-abi", 3, None),
    ("lib/sk-bootfs/src/lib.rs", "sk-bootfs", 7, None),
    ("lib/sk-bootfs/src/build.rs", "sk-bootfs", 3, "cfg(test)"),
    ("lib/sk-kcore/src/paging.rs", "sk-kcore", 8, "cfg(test)"),
    ("lib/sk-kcore/src/sched.rs", "sk-kcore", 6, "cfg(test)"),
    ("lib/sk-kcore/src/heap.rs", "sk-kcore", 6, "cfg(test)"),
    ("lib/sk-kcore/src/handles.rs", "sk-kcore", 4, "cfg(test)"),
    ("lib/sk-kcore/src/crash.rs", "sk-kcore", 3, "cfg(test)"),
    ("lib/sk-kcore/src/account.rs", "sk-kcore", 3, "cfg(test)"),
    ("lib/sk-kcore/src/usercopy.rs", "sk-kcore", 4, "cfg(test)"),
    ("lib/sk-kcore/src/logfmt.rs", "sk-kcore", 2, "cfg(test)"),
    ("lib/sk-kcore/src/console.rs", "sk-kcore", 6, "cfg(test)"),
    ("lib/sk-kcore/src/objects.rs", "sk-kcore", 5, "cfg(test)"),
    ("lib/sk-kcore/src/ipc.rs", "sk-kcore", 10, "cfg(test)"),
    ("lib/sk-kcore/src/grants.rs", "sk-kcore", 8, "cfg(test)"),
    ("lib/sk-kcore/src/audit.rs", "sk-kcore", 6, "cfg(test)"),
    ("lib/sk-kcore/src/waits.rs", "sk-kcore", 4, "cfg(test)"),
    ("lib/sk-kcore/src/rxring.rs", "sk-kcore", 3, "cfg(test)"),
    ("lib/sk-broker/src/clients.rs", "sk-broker", 5, None),
    ("lib/sk-broker/src/policy.rs", "sk-broker", 3, None),
    ("lib/sk-broker/src/admin.rs", "sk-broker", 5, None),
    ("lib/sk-broker/src/operator.rs", "sk-broker", 5, "cfg(test)"),
    ("xtask/src/m2.rs", "xtask", 16, "fn scenario("),
    ("xtask/src/follow.rs", "xtask", 2, "/// Starts the VM"),
    ("xtask/src/tests.rs", "xtask", 6, "/// The value of `key=`", "/// Removes terminal escape"),
    ("xtask/src/tests.rs", "xtask", 5, "/// The mode in the kernel", "/// Whether a page fault in the kernel"),
    ("xtask/src/tests.rs", "xtask", 3, "/// Part 2 of `m3-unit`: no user program", "/// The first line of `source`"),
    ("xtask/src/tests.rs", "xtask", 6, "/// `m3-initexit` (docs/11 section 10)", "/// What `m3-table` asks"),
    ("xtask/src/font.rs", "xtask", 5, "cfg(test)"),
    ("xtask/src/screen.rs", "xtask", 5, "cfg(test)"),
    ("xtask/src/bootfs.rs", "xtask", 4, "cfg(test)"),
    ("xtask/src/m3.rs", "xtask", 16, "cfg(test)"),
    ("xtask/src/script.rs", "xtask", 3, "cfg(test)"),
    ("xtask/src/shell.rs", "xtask", 8, "cfg(test)"),
]
# What stage 4a added: `python3 tools/mutate.py 4a [part of a path]...`
STAGE_4A = [
    ("lib/abi/src/keys.rs", "stillkey-abi", 3, None),
    ("lib/abi/src/launcher.rs", "stillkey-abi", 3, None),
    ("boot/bootinfo/src/mode.rs", "stillkey-bootinfo", 5, None),
    ("lib/sk-kcore/src/memory.rs", "sk-kcore", 8, "cfg(test)"),
    ("lib/sk-kcore/src/ps2.rs", "sk-kcore", 8, "cfg(test)"),
    ("lib/sk-init/src/lib.rs", "sk-init", 5, None),
    ("lib/sk-ui/src/lib.rs", "sk-ui", 8, None),
    ("lib/sk-ui/src/buf.rs", "sk-ui", 3, None),
    ("lib/sk-ui/src/font.rs", "sk-ui", 3, None),
    ("lib/sk-ui/src/tokens.rs", "sk-ui", 3, None),
    ("lib/sk-ui/src/widgets.rs", "sk-ui", 4, None),
    ("lib/sk-desk/src/bench.rs", "sk-desk", 12, None),
    ("lib/sk-desk/src/bench_view.rs", "sk-desk", 8, None),
    ("lib/sk-desk/src/copies.rs", "sk-desk", 4, None),
    ("lib/sk-desk/src/desk.rs", "sk-desk", 8, None),
    ("lib/sk-desk/src/keys.rs", "sk-desk", 4, None),
    ("lib/sk-desk/src/launcher.rs", "sk-desk", 8, None),
    ("lib/sk-desk/src/layout.rs", "sk-desk", 8, None),
    ("lib/sk-desk/src/probe.rs", "sk-desk", 3, None),
    ("lib/sk-desk/src/prompt.rs", "sk-desk", 6, None),
    ("lib/sk-desk/src/route.rs", "sk-desk", 5, None),
    ("lib/sk-desk/src/view.rs", "sk-desk", 8, None),
    ("xtask/src/m4.rs", "xtask", 24, "cfg(test)"),
    ("xtask/src/monitor.rs", "xtask", 6, "cfg(test)"),
    ("xtask/src/png.rs", "xtask", 4, "cfg(test)"),
    ("xtask/src/tests.rs", "xtask", 4, "/// `m4-unit` once, then the boot tests", "/// The crates whose host tests `m4-unit` runs"),
]
# What stage 4b added or changed: `python3 tools/mutate.py 4b [part of a path]...`
STAGE_4B = [
    ("lib/abi/src/assist.rs", "stillkey-abi", 8, None),
    ("lib/abi/src/link.rs", "stillkey-abi", 6, None),
    ("lib/sk-kcore/src/linkrx.rs", "sk-kcore", 5, "cfg(test)"),
    ("lib/sk-kcore/src/grants.rs", "sk-kcore", 10, "cfg(test)"),
    ("lib/sk-kcore/src/ipc.rs", "sk-kcore", 8, "cfg(test)"),
    ("lib/sk-kcore/src/rxring.rs", "sk-kcore", 4, "cfg(test)"),
    ("lib/sk-kcore/src/waits.rs", "sk-kcore", 3, "cfg(test)"),
    ("lib/sk-broker/src/lines.rs", "sk-broker", 8, None),
    ("lib/sk-broker/src/clients.rs", "sk-broker", 5, None),
    ("lib/sk-desk/src/control.rs", "sk-desk", 8, None),
    ("lib/sk-desk/src/prompt.rs", "sk-desk", 10, None),
    ("lib/sk-desk/src/route.rs", "sk-desk", 4, None),
    ("lib/sk-desk/src/desk.rs", "sk-desk", 10, None),
    ("lib/sk-desk/src/view.rs", "sk-desk", 8, None),
    ("lib/sk-desk/src/bench.rs", "sk-desk", 4, None),
    ("lib/sk-desk/src/launcher.rs", "sk-desk", 4, None),
    ("lib/sk-init/src/lib.rs", "sk-init", 8, None),
    ("lib/sk-assist/src/agent.rs", "sk-assist", 16, None),
    ("lib/sk-assist/src/entry.rs", "sk-assist", 3, None),
    ("lib/sk-assist/src/page.rs", "sk-assist", 5, None),
    ("lib/sk-assist/src/probe.rs", "sk-assist", 3, None),
    ("lib/sk-assist/src/serve.rs", "sk-assist", 8, None),
    ("lib/sk-assist/src/talk.rs", "sk-assist", 4, None),
    ("lib/sk-assist/src/typed.rs", "sk-assist", 4, None),
    ("lib/sk-ui/src/outline.rs", "sk-ui", 6, None),
    ("lib/sk-serial/src/lib.rs", "sk-serial", 3, None),
    ("xtask/src/assist.rs", "xtask", 20, "cfg(test)"),
    ("xtask/src/link.rs", "xtask", 14, "mod tests {"),
    ("xtask/src/provider.rs", "xtask", 12, "cfg(test)"),
    ("xtask/src/json.rs", "xtask", 8, "cfg(test)"),
    ("xtask/src/m4.rs", "xtask", 8, "cfg(test)"),
    ("xtask/src/qemu.rs", "xtask", 3, "cfg(test)"),
]
OPS = [
    (" == ", " != "), (" != ", " == "), (" >= ", " > "), (" <= ", " < "),
    (" < ", " <= "), (" > ", " >= "), (" && ", " || "), (" || ", " && "),
    (" + 1", " + 2"), (" - 1", " + 1"),
]
WORDS = [(r"\btrue\b", "false"), (r"\bfalse\b", "true")]


def candidates(lines, end):
    found = []
    for at, line in enumerate(lines[:end]):
        code = line.strip()
        if not code or code.startswith("//") or '"' in line or "'" in line or code.startswith("#["):
            continue
        for old, new in OPS:
            if old in line:
                found.append((at, old.strip(), line.replace(old, new, 1)))
                break
        else:
            for pattern, new in WORDS:
                if re.search(pattern, line):
                    found.append((at, pattern[2:-2], re.sub(pattern, new, line, count=1)))
                    break
    return found


# A mutant can make a test take memory without end. Each test program has 8 GiB
# of address space; one that asks for more fails, and the mutant is killed.
LIMITED = dict(os.environ, CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="prlimit --as=8589934592")


def run(crate):
    try:
        done = subprocess.run(
            ["timeout", "240", "cargo", "test", "--locked", "-q", "-p", crate],
            cwd=ROOT, capture_output=True, text=True, env=LIMITED,
        )
    except Exception as error:  # noqa: BLE001
        return "ERROR " + str(error)
    text = done.stdout + done.stderr
    if done.returncode == 0:
        return "SURVIVED"
    if done.returncode == 124:
        return "KILLED(timeout)"
    if "error[" in text or "error:" in text and "test result" not in text:
        return "BUILD"
    return "KILLED"


args = sys.argv[1:]
if args[:1] == ["4a"]:
    TARGETS, args = STAGE_4A, args[1:]
elif args[:1] == ["4b"]:
    TARGETS, args = STAGE_4B, args[1:]
only = args or [""]
TARGETS = [target for target in TARGETS if any(part in target[0] for part in only)]
for crate in sorted({target[1] for target in TARGETS}):
    verdict = run(crate)
    print(f"BASELINE {crate} {'pass' if verdict == 'SURVIVED' else verdict}", flush=True)
    if verdict != "SURVIVED":
        sys.exit(1)

totals = {}
for path, crate, want, marker, *start in TARGETS:
    original = open(ROOT + path, encoding="utf-8", newline="").read()
    lines = original.split("\n")
    end = len(lines)
    if marker:
        end = next(i for i, line in enumerate(lines) if marker in line)
    first = next(i for i, line in enumerate(lines) if start[0] in line) if start else 0
    found = [candidate for candidate in candidates(lines, end) if candidate[0] >= first]
    if not found:
        print(f"NONE {path}: no line the tool can change", flush=True)
        continue
    step = max(1, len(found) // want)
    picked = found[step // 2::step][:want]
    try:
        for at, op, changed in picked:
            mutated = lines[:at] + [changed] + lines[at + 1:]
            open(ROOT + path, "w", encoding="utf-8", newline="").write("\n".join(mutated))
            verdict = run(crate)
            totals[verdict] = totals.get(verdict, 0) + 1
            print(f"{verdict} {path}:{at + 1} `{op}` | {lines[at].strip()[:110]}", flush=True)
    finally:
        open(ROOT + path, "w", encoding="utf-8", newline="").write(original)
print("TOTAL", " ".join(f"{k}={v}" for k, v in sorted(totals.items())), flush=True)
clean = subprocess.run(["git", "diff", "--quiet"], cwd=ROOT).returncode == 0
print("TREE", "clean" if clean else "CHANGED", flush=True)
sys.exit(0)
