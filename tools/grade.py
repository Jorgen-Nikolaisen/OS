#!/usr/bin/env python3
"""grade.py - run the Niko OS tests and award points per lab and tier.

    python3 tools/grade.py                  all four labs
    python3 tools/grade.py --lab sched      one lab (sched | vm | sync | fs, or 1-4)
    python3 tools/grade.py --lab fs --tier 4
    python3 tools/grade.py --base           the base OS tests (must always pass)
    python3 tools/grade.py --list           show what would be run
    python3 tools/grade.py -v               show every test and failure message
    python3 tools/grade.py --json out.json  machine-readable results

Every lab is worth 100 points, split into items (see LABS below). An item
is a list of checks: host test files (`cargo test` of a lab crate) and test
programs booted in QEMU. Its points are awarded in proportion to the tests
that pass (each check weighted as given). Every QEMU boot gets fresh copies
of the disk images, so runs cannot influence each other.

Timing-sensitive checks (scheduler shares, wake-up latency) always run one at
a time; use --jobs N to run the other QEMU boots in parallel.
"""

import argparse
import concurrent.futures
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from typing import List, Optional

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TARGET = "riscv64gc-unknown-none-elf"
KERNEL = os.path.join(ROOT, "target", TARGET, "debug", "niko-os")
FSIMG = os.path.join(ROOT, "target", "fs.img")
QEMU = os.environ.get("QEMU", "qemu-system-riscv64")

# --------------------------------------------------------------------------
# What is tested


@dataclass
class Host:
    """`cargo test -p CRATE --test FILE [-- ARGS]` on the host."""
    crate: str
    test: str
    args: List[str] = field(default_factory=list)
    weight: float = 1.0
    timeout: int = 600
    gate: bool = False  # see Item

    def key(self):
        return ("host", self.crate, self.test, tuple(self.args))

    def describe(self):
        a = (" -- " + " ".join(self.args)) if self.args else ""
        return f"cargo test -p {self.crate} --test {self.test}{a}"


@dataclass
class Qemu:
    """Boot Niko OS and run CMD (a test program) instead of the shell."""
    cmd: str
    kargs: str = ""
    sched: str = "fifo"
    cpus: int = 2
    weight: float = 1.0
    timeout: int = 240
    timing: bool = False  # measures time: never run in parallel
    gate: bool = False  # see Item

    def key(self):
        return ("qemu", self.cmd, self.kargs, self.sched, self.cpus)

    def describe(self):
        opts = f"SCHED={self.sched} CPUS={self.cpus}" + (f' KARGS="{self.kargs}"' if self.kargs else "")
        return f'make run {opts} CMD="{self.cmd}"'


@dataclass
class Ktest:
    """The in-kernel test suite (`make ktest`)."""
    cpus: int = 2
    kargs: str = ""
    weight: float = 1.0
    timeout: int = 240
    timing: bool = False
    gate: bool = False

    def key(self):
        return ("ktest", self.cpus, self.kargs)

    def describe(self):
        return f"make ktest CPUS={self.cpus}" + (f' KARGS="{self.kargs}"' if self.kargs else "")


@dataclass
class Crash:
    """Lab 4 tier 4: crash the machine in the middle of a workload (at
    `len(fractions)` points spread over its disk writes), reboot, and check
    that journaling recovered a consistent state. All or nothing: some crash
    points are harmless even without a journal, and a journal that is only
    sometimes crash safe is not crash safe."""
    fractions: List[float] = field(default_factory=lambda: [0.02, 0.13, 0.31, 0.5, 0.69, 0.88, 0.97])
    weight: float = 1.0
    timing: bool = False
    gate: bool = False
    all_or_nothing: bool = True

    def key(self):
        return ("crash", tuple(self.fractions))

    def describe(self):
        return f"crash test at {len(self.fractions)} points (fstest crash_workload / crash_check, fs.journal)"


@dataclass
class Item:
    """`points` are earned by the checks in proportion to their passing
    tests. A check marked `gate=True` earns nothing itself: it guards
    against regressions (e.g. the whole user test suite with the feature
    switched on, or "no false alarms on a clean disk" - things a stub that
    does nothing passes too). The item's score is multiplied by the
    fraction of gate tests that pass."""
    tier: int
    title: str
    points: int
    checks: list


BASE = [
    Item(0, "Kernel test suite (1 hart)", 0, [Ktest(cpus=1)]),
    Item(0, "Kernel test suite (3 harts)", 0, [Ktest(cpus=3)]),
    Item(0, "User-space system tests (1 hart)", 0, [Qemu("usertests", cpus=1)]),
    Item(0, "User-space system tests (3 harts)", 0, [Qemu("usertests", cpus=3)]),
    Item(0, "FIFO scheduler (given)", 0, [Host("sched", "fifo")]),
    Item(0, "FIFO page replacement (given)", 0, [Host("vm", "replace", ["fifo_"])]),
    Item(0, "VSFS base functionality", 0, [Host("vsfs", "base")]),
]

LABS = {
    "sched": ("Lab 1: CPU scheduling", [
        Item(1, "Round robin + kernel preemption", 15, [
            Host("sched", "rr"),
            Qemu("schedtest preempt rr", sched="rr", cpus=1, timing=True)]),
        Item(2, "Priority scheduling with aging", 10, [
            Host("sched", "priority"),
            Qemu("schedtest prio", sched="prio", cpus=1, timing=True)]),
        Item(2, "Multi-level feedback queue", 15, [
            Host("sched", "mlfq"),
            Qemu("schedtest mlfq", sched="mlfq", cpus=1, timing=True)]),
        Item(2, "sched_stats system call", 5, [
            Qemu("schedtest stats", cpus=1, timing=True)]),
        Item(3, "Lottery scheduling", 10, [
            Host("sched", "lottery"),
            Qemu("schedtest lottery", sched="lottery", cpus=1, timing=True)]),
        Item(3, "Stride scheduling", 10, [
            Host("sched", "stride"),
            Qemu("schedtest stride", sched="stride", cpus=1, timing=True)]),
        Item(4, "Completely Fair Scheduler", 20, [
            Host("sched", "cfs"),
            Qemu("schedtest cfs", sched="cfs", cpus=1, timing=True)]),
        Item(4, "Per-CPU run queues + load balancing", 15, [
            Host("sched", "percpu"),
            Qemu("schedtest percpu", sched="percpu", cpus=4, timing=True)]),
    ]),
    "vm": ("Lab 2: Memory management", [
        Item(1, "vmprint and va2pa", 10, [
            Qemu("vmtest vmprint va2pa")]),
        Item(1, "Free-list allocator", 15, [
            Host("vm", "malloc"),
            Qemu("vmtest malloc", kargs="malloc=freelist")]),
        Item(2, "Lazy heap allocation", 15, [
            Qemu("vmtest lazy", kargs="vm.lazy", cpus=3),
            Qemu("usertests", kargs="vm.lazy", cpus=3, gate=True)]),
        Item(3, "Copy-on-write fork", 25, [
            Qemu("vmtest cow va2pa_after", kargs="vm.cow", cpus=3),
            Qemu("usertests", kargs="vm.cow", cpus=3, gate=True)]),
        Item(4, "Page replacement policies (clock, LRU, OPT)", 15, [
            Host("vm", "replace", ["--skip", "fifo_"])]),
        Item(4, "Swapping", 20, [
            Qemu("vmtest swap", kargs="vm.swap", cpus=2),
            Qemu("vmtest clock", kargs="vm.swap vm.policy=clock", cpus=2, weight=0.5)]),
    ]),
    "sync": ("Lab 3: Concurrency", [
        Item(1, "Spinlock", 8, [Host("sync", "spin"), Qemu("synctest spin_", cpus=4)]),
        Item(1, "Ticket lock", 7, [Host("sync", "ticket"), Qemu("synctest ticket", cpus=4)]),
        Item(2, "Futex-based mutex", 15, [Host("sync", "mutex"), Qemu("synctest mutex", cpus=4, timing=True)]),
        Item(2, "Condition variables", 15, [Host("sync", "condvar"), Qemu("synctest condvar", cpus=4)]),
        Item(3, "Semaphores", 5, [Host("sync", "semaphore"), Qemu("synctest semaphore", cpus=4)]),
        Item(3, "Readers-writer lock", 10, [Host("sync", "rwlock"), Qemu("synctest rwlock", cpus=4)]),
        Item(3, "Barrier", 5, [Host("sync", "barrier"), Qemu("synctest barrier", cpus=4)]),
        Item(3, "Bounded channel", 10, [Host("sync", "channel"), Qemu("synctest channel", cpus=4)]),
        Item(4, "Lock-order checker (lockdep)", 25, [Host("sync", "lockdep"), Qemu("synctest lockdep", cpus=4)]),
    ]),
    "fs": ("Lab 4: File systems", [
        Item(1, "lseek system call", 5, [Qemu("fstest lseek")]),
        Item(1, "fsck: blocks and bitmap", 10, [
            Host("vsfs", "fsck_blocks", ["--skip", "clean_fs"]),
            Host("vsfs", "fsck_blocks", ["clean_fs"], gate=True)]),
        Item(2, "fsck: inodes and directories", 10, [
            Host("vsfs", "fsck_inodes", ["--skip", "clean_fs"]),
            Host("vsfs", "fsck_inodes", ["clean_fs"], gate=True)]),
        Item(2, "Large files (double-indirect blocks)", 10, [
            Host("vsfs", "bigfile"),
            Qemu("fstest bigfile")]),
        Item(2, "LRU block cache", 15, [
            Host("vsfs", "cache", ["--skip", "cache_stays_coherent_with_writes", "--skip", "small_cache_still_correct"]),
            Qemu("fstest cache_hits", kargs="fs.cache"),
            Host("vsfs", "cache", ["cache_stays_coherent_with_writes", "small_cache_still_correct"], gate=True),
            Qemu("fstest cache_stays", kargs="fs.cache", gate=True),
            Qemu("usertests", kargs="fs.cache", cpus=3, gate=True)]),
        Item(3, "Symbolic links", 20, [
            Host("vsfs", "symlink"),
            Qemu("fstest symlink")]),
        Item(4, "Journaling and crash recovery", 30, [
            Host("vsfs", "journal", ["--skip", "every_operation", "--skip", "journal_with_cache", "--skip", "without_journal"]),
            Qemu("fstest journal", kargs="fs.journal", weight=0.5),
            Crash(),
            Host("vsfs", "journal", ["every_operation", "journal_with_cache"], gate=True)]),
    ]),
}
LAB_ALIASES = {"1": "sched", "2": "vm", "3": "sync", "4": "fs", "lab1": "sched", "lab2": "vm", "lab3": "sync", "lab4": "fs"}

# --------------------------------------------------------------------------
# Running checks


@dataclass
class Result:
    passed: int = 0
    total: int = 0
    tests: list = field(default_factory=list)  # (name, ok, message)
    error: Optional[str] = None
    seconds: float = 0.0

    def fraction(self):
        return self.passed / self.total if self.total else 0.0


TEST_LINE = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)(?::? ?(.*))?$")
RUNNING = re.compile(r"^running (\d+) tests?$")
PANIC = re.compile(r"(panicked at|kernel panic|PANIC)")


def panic_message(lines):
    """The panic line plus the message that follows it."""
    for i, l in enumerate(lines):
        if PANIC.search(l):
            msg = l.strip()
            for nxt in lines[i + 1:i + 4]:
                if "panicked at" in nxt or "not yet implemented" in nxt or nxt.strip().startswith(("Lab ", "TODO")):
                    msg += " " + nxt.strip()
            return msg
    return None


def parse_tests(out, res):
    """Collect `test NAME ... ok|FAILED` lines; the first `running N tests`
    line gives the total."""
    lines = out.replace("\r", "").splitlines()
    total = None
    for line in lines:
        m = RUNNING.match(line.strip())
        if m and total is None:
            total = int(m.group(1))
        m = TEST_LINE.match(line.strip())
        if m and m.group(2) != "ignored":
            ok = m.group(2) == "ok"
            res.tests.append((m.group(1), ok, (m.group(3) or "").strip()))
            res.passed += ok
    res.total = max(total or 0, len(res.tests))
    if res.total == 0:
        res.total = 1
        res.error = panic_message(lines) or "no test output (did it build? see -v)"
    elif len(res.tests) < res.total and res.error is None:
        res.error = (panic_message(lines) or "the run stopped early") + f" ({len(res.tests)} of {res.total} tests ran)"
    return res


def host_tuple():
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout
    return next(l.split(": ", 1)[1] for l in out.splitlines() if l.startswith("host: "))


def run_host(check, host):
    t0 = time.time()
    cmd = ["cargo", "test", "--target", host, "-p", check.crate, "--test", check.test, "--"] + check.args
    res = Result()
    try:
        p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=check.timeout)
        out = p.stdout + p.stderr
        parse_tests(out, res)
        if "error[E" in out or "error: could not compile" in out:
            first = next((l for l in out.splitlines() if l.startswith("error")), "compile error")
            res.error = "does not compile: " + first
            res.passed, res.total = 0, max(res.total, 1)
        res.output = out
    except subprocess.TimeoutExpired as e:
        out = (e.stdout or b"").decode(errors="replace") if isinstance(e.stdout, bytes) else (e.stdout or "")
        parse_tests(out, res)
        res.error = f"timed out after {check.timeout} s"
        res.output = out
    res.seconds = time.time() - t0
    return res


class Images:
    """Fresh copies of the disk images for one boot."""

    def __init__(self, fs_from=FSIMG):
        self.dir = tempfile.mkdtemp(prefix="niko-grade-")
        self.fs = os.path.join(self.dir, "fs.img")
        self.swap = os.path.join(self.dir, "swap.img")
        shutil.copyfile(fs_from, self.fs)
        with open(self.swap, "wb") as f:
            f.truncate(16 << 20)

    def cleanup(self):
        shutil.rmtree(self.dir, ignore_errors=True)


def qemu(images, cpus, append, timeout):
    """Boot once; returns (exit status or None on timeout, output)."""
    cmd = [QEMU, "-machine", "virt", "-bios", "none", "-kernel", KERNEL, "-m", "128M", "-smp", str(cpus),
           "-nographic", "-global", "virtio-mmio.force-legacy=false",
           "-drive", f"file={images.fs},if=none,format=raw,id=x0",
           "-device", "virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0",
           "-drive", f"file={images.swap},if=none,format=raw,id=x1",
           "-device", "virtio-blk-device,drive=x1,bus=virtio-mmio-bus.1",
           "-append", append]
    try:
        p = subprocess.run(cmd, stdin=subprocess.DEVNULL, capture_output=True, timeout=timeout)
        return p.returncode, p.stdout.decode(errors="replace") + p.stderr.decode(errors="replace")
    except subprocess.TimeoutExpired as e:
        out = (e.stdout or b"").decode(errors="replace")
        return None, out


def run_qemu(check):
    t0 = time.time()
    img = Images()
    try:
        if isinstance(check, Ktest):
            append = f"{check.kargs} ktest"
        else:
            append = f"sched={check.sched} {check.kargs} -- {check.cmd}"
        status, out = qemu(img, check.cpus, append, check.timeout)
        res = parse_tests(out, Result())
        if status is None:
            res.error = f"timed out after {check.timeout} s" + (f" ({len(res.tests)} of {res.total} tests ran)" if res.tests else "")
        res.output = out
    finally:
        img.cleanup()
    res.seconds = time.time() - t0
    return res


def run_crash(check):
    """Boot 0: free counts of the pristine disk; boot W: the workload without
    a crash, to count its disk writes; then for each crash point N: boot 1
    with fs.crash_after=N, boot 2 on the same disk checks the result."""
    t0 = time.time()
    res = Result()
    log = []
    img = Images()
    try:
        _, out = qemu(img, 2, "-- fstest crash_baseline", 120)
        log.append(out)
        m = re.search(r"crash_baseline: (\d+) (\d+)", out)
        if not m:
            res.total, res.error = 1, "fstest crash_baseline printed nothing"
            res.output = "\n".join(log)
            return res
        baseline = f"{m.group(1)} {m.group(2)}"
    finally:
        img.cleanup()
    img = Images()
    try:
        _, out = qemu(img, 2, "fs.journal -- fstest crash_workload", 180)
        log.append(out)
        m = re.search(r"finished with (\d+) disk writes", out)
        if not m:
            panic = next((l for l in out.splitlines() if PANIC.search(l)), "")
            res.total, res.error = 1, "the crash workload did not finish with fs.journal " + panic.strip()
            res.output = "\n".join(log)
            return res
        writes = int(m.group(1))
    finally:
        img.cleanup()
    for f in check.fractions:
        n = max(1, int(writes * f))
        name = f"crash after {n} of {writes} writes"
        img = Images()
        try:
            st1, out1 = qemu(img, 2, f"fs.journal fs.crash_after={n} -- fstest crash_workload", 180)
            st2, out2 = qemu(img, 2, f"fs.journal -- fstest crash_check {baseline}", 180)
            log += [out1, out2]
            m = re.search(r"^test fstest::crash_check \.\.\. (ok|FAILED:? ?(.*))$", out2.replace("\r", ""), re.M)
            if st1 not in (0, 99):
                ok, msg = False, f"the crashing boot ended with status {st1}"
            elif m is None:
                panic = next((l for l in out2.splitlines() if PANIC.search(l)), "no result")
                ok, msg = False, "the check after the reboot did not run: " + panic.strip()
            else:
                ok, msg = m.group(1) == "ok", (m.group(2) or "")
            res.tests.append((name, ok, msg))
            res.passed += ok
        finally:
            img.cleanup()
    res.total = len(check.fractions)
    res.output = "\n".join(log)
    res.seconds = time.time() - t0
    return res


def build():
    """Build the kernel, the user programs, the tools and the disk image."""
    p = subprocess.run(["make", "-s", "kernel", "fs"], cwd=ROOT, capture_output=True, text=True)
    if p.returncode != 0:
        print(p.stdout + p.stderr)
        print("grade: the build failed (see above); every QEMU test would fail")
        return False
    return True


# --------------------------------------------------------------------------
# Reporting


def check_fraction(c, r):
    if getattr(c, "all_or_nothing", False):
        return 1.0 if r.total and r.passed == r.total else 0.0
    return r.fraction()


def item_score(item, results):
    core = [c for c in item.checks if not c.gate]
    gates = [c for c in item.checks if c.gate]
    ws = sum(c.weight for c in core)
    frac = sum(c.weight * check_fraction(c, results[c.key()]) for c in core) / ws if ws else 1.0
    for g in gates:
        frac *= check_fraction(g, results[g.key()])
    return item.points * frac, frac


def color(s, code):
    return f"\033[{code}m{s}\033[0m" if sys.stdout.isatty() else s


def report(selected, results, verbose):
    summary = {}
    grand = 0.0
    grand_max = 0
    for lab, (title, items) in selected:
        print()
        print(color(title, "1"))
        total = 0.0
        total_max = 0
        lab_json = []
        for it in items:
            pts, frac = item_score(it, results)
            total += pts
            total_max += it.points
            parts = []
            for c in it.checks:
                r = results[c.key()]
                parts.append(f"{'gate ' if c.gate else ''}{r.passed}/{r.total}")
            tier = f"tier {it.tier}" if it.tier else "base"
            if it.points:
                score = f"{pts:5.1f}/{it.points:<3}"
            else:
                score = "  pass   " if frac == 1.0 else "  FAIL   "
            mark = color("ok", "32") if frac == 1.0 else (color("--", "31") if frac == 0 else color("~~", "33"))
            print(f"  {mark} {tier:7} {it.title:44} {score}  [{', '.join(parts)} tests]")
            for c in it.checks:
                r = results[c.key()]
                show = verbose or (r.fraction() < 1.0 and r.fraction() > 0) or (verbose is None)
                if r.error and (verbose or frac < 1.0):
                    print(f"             {c.describe()}: {r.error}")
                if verbose or (r.fraction() < 1.0 and verbose is not False):
                    for name, ok, msg in r.tests:
                        if verbose or not ok:
                            print(f"             {'ok    ' if ok else 'FAILED'} {name}{(': ' + msg[:160]) if msg and not ok else ''}")
            lab_json.append({"tier": it.tier, "title": it.title, "points": round(pts, 2), "max": it.points,
                             "checks": [{"check": c.describe(), "passed": results[c.key()].passed,
                                         "total": results[c.key()].total, "error": results[c.key()].error,
                                         "tests": [{"name": n, "ok": o, "message": m} for n, o, m in results[c.key()].tests]}
                                        for c in it.checks]})
        if total_max:
            print(f"  {'':10} {'total':44} {total:5.1f}/{total_max}")
        grand += total
        grand_max += total_max
        summary[lab] = {"title": title, "points": round(total, 2), "max": total_max, "items": lab_json}
    return summary, grand, grand_max


def main():
    ap = argparse.ArgumentParser(description="Run the Niko OS tests and award points.")
    ap.add_argument("--lab", action="append", help="sched, vm, sync or fs (or 1-4); repeatable")
    ap.add_argument("--tier", action="append", type=int, help="only this tier (repeatable)")
    ap.add_argument("--base", action="store_true", help="run the base OS tests instead of the labs")
    ap.add_argument("--list", action="store_true", help="list the checks and exit")
    ap.add_argument("-v", "--verbose", action="store_true", help="show every test")
    ap.add_argument("-q", "--quiet", action="store_true", help="only the summary lines")
    ap.add_argument("--jobs", type=int, default=1, help="parallel QEMU boots for checks that do not measure time")
    ap.add_argument("--json", help="write the results to this file")
    ap.add_argument("--no-build", action="store_true", help="use the existing build")
    args = ap.parse_args()

    if args.base:
        selected = [("base", ("Base OS (must pass before and after every lab)", BASE))]
    else:
        labs = [LAB_ALIASES.get(l, l) for l in (args.lab or list(LABS))]
        for l in labs:
            if l not in LABS:
                ap.error(f"unknown lab '{l}' (use sched, vm, sync or fs)")
        selected = []
        for l in labs:
            title, items = LABS[l]
            if args.tier:
                items = [i for i in items if i.tier in args.tier]
            selected.append((l, (title, items)))

    checks = {}
    for _, (_, items) in selected:
        for it in items:
            for c in it.checks:
                checks.setdefault(c.key(), c)

    if args.list:
        for lab, (title, items) in selected:
            print(title)
            for it in items:
                print(f"  tier {it.tier}  {it.title} ({it.points} points)")
                for c in it.checks:
                    extra = (f"   (weight {c.weight})" if c.weight != 1 else "") + ("   (gate)" if c.gate else "")
                print(f"      {c.describe()}{extra}")
        return 0

    if not args.no_build and not build():
        return 2
    host = host_tuple()
    results = {}
    t0 = time.time()
    host_checks = [c for c in checks.values() if isinstance(c, Host)]
    qemu_checks = [c for c in checks.values() if not isinstance(c, Host)]
    for c in host_checks:
        if not args.quiet:
            print(f"grade: {c.describe()}", flush=True)
        results[c.key()] = run_host(c, host)

    def run(c):
        if isinstance(c, Crash):
            return run_crash(c)
        return run_qemu(c)

    parallel = [c for c in qemu_checks if not c.timing]
    serial = [c for c in qemu_checks if c.timing]
    if args.jobs > 1 and parallel:
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as ex:
            futs = {ex.submit(run, c): c for c in parallel}
            for f in concurrent.futures.as_completed(futs):
                c = futs[f]
                results[c.key()] = f.result()
                if not args.quiet:
                    print(f"grade: {c.describe()} ({results[c.key()].seconds:.0f} s)", flush=True)
    else:
        serial = parallel + serial
    for c in serial:
        if not args.quiet:
            print(f"grade: {c.describe()}", flush=True)
        results[c.key()] = run(c)

    summary, grand, grand_max = report(selected, results, True if args.verbose else (False if args.quiet else None))
    print()
    if args.base:
        ok = all(r.fraction() == 1.0 for r in results.values())
        print(color("base tests: all passed", "32") if ok else color("base tests: FAILED", "31"))
    else:
        print(f"total: {grand:.1f}/{grand_max} points   ({time.time() - t0:.0f} s)")
        ok = grand >= grand_max - 1e-9
    if args.json:
        with open(args.json, "w") as f:
            json.dump({"labs": summary, "points": round(grand, 2), "max": grand_max}, f, indent=2)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
