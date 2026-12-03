#!/usr/bin/env python3
"""mkstudent.py - make the student version of Niko OS (instructors only).

    python3 tools/mkstudent.py --out ../niko-os-student          generate
    python3 tools/mkstudent.py --out /tmp/s --force --check      ...and verify it

In every Rust source file, reference solutions are marked like this:

    fn acquire(&self) {
        // BEGIN SOLUTION
        ...the reference implementation...
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 1: SpinLock::acquire")
    }

The generator deletes everything from `// BEGIN SOLUTION` to
`// END SOLUTION` (inclusive) and turns every `// STUDENT: code` line into
`code` (same indentation). Student stubs must keep the base OS working:
either they are harmless (return an error, do nothing) or they are only
reached when the student enables the feature (a boot option, a policy).

Not copied: .git, target/, docs/INSTRUCTOR.md, tools/mkstudent.py.

With --check, the generated tree is built and the base tests are run in it
(tools/grade.py --base), and the lab tests are compiled, so you know that
students start from a working system.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SKIP_DIRS = {".git", "target", "__pycache__"}
SKIP_FILES = {os.path.join("docs", "INSTRUCTOR.md"), os.path.join("tools", "mkstudent.py")}
BEGIN = re.compile(r"^\s*// BEGIN SOLUTION\s*$")
END = re.compile(r"^\s*// END SOLUTION\s*$")
STUDENT = re.compile(r"^(\s*)// STUDENT:(?: (.*))?$")


class MarkerError(Exception):
    pass


def strip(text, path):
    """Return (student text, number of solution blocks)."""
    out = []
    inside = None
    blocks = 0
    for n, line in enumerate(text.splitlines(keepends=True), 1):
        body = line.rstrip("\n")
        if BEGIN.match(body):
            if inside is not None:
                raise MarkerError(f"{path}:{n}: BEGIN SOLUTION inside the block started on line {inside}")
            inside = n
            blocks += 1
            continue
        if END.match(body):
            if inside is None:
                raise MarkerError(f"{path}:{n}: END SOLUTION without BEGIN SOLUTION")
            inside = None
            continue
        if inside is not None:
            continue
        m = STUDENT.match(body)
        if m:
            code = m.group(2) or ""
            out.append((m.group(1) + code).rstrip() + "\n")
            continue
        out.append(line)
    if inside is not None:
        raise MarkerError(f"{path}:{inside}: BEGIN SOLUTION is never closed")
    return "".join(out), blocks


def generate(out_dir, force):
    if os.path.exists(out_dir):
        if not force:
            sys.exit(f"mkstudent: {out_dir} exists (use --force to replace it)")
        shutil.rmtree(out_dir)
    total_blocks = 0
    files = 0
    for dirpath, dirnames, filenames in os.walk(ROOT):
        rel_dir = os.path.relpath(dirpath, ROOT)
        dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS and not (rel_dir == "." and d == "target")]
        if os.path.abspath(dirpath).startswith(os.path.abspath(out_dir)):
            continue
        for name in filenames:
            rel = os.path.normpath(os.path.join(rel_dir, name))
            if rel in SKIP_FILES:
                continue
            src = os.path.join(ROOT, rel)
            dst = os.path.join(out_dir, rel)
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            if name.endswith(".rs"):
                with open(src, encoding="utf-8") as f:
                    text = f.read()
                new, blocks = strip(text, rel)
                total_blocks += blocks
                with open(dst, "w", encoding="utf-8") as f:
                    f.write(new)
            else:
                shutil.copy2(src, dst)
            files += 1
    print(f"mkstudent: wrote {files} files to {out_dir} ({total_blocks} solution blocks removed)")


def check(out_dir):
    def run(cmd, what, timeout=3600):
        print(f"mkstudent --check: {what}: {' '.join(cmd)}", flush=True)
        p = subprocess.run(cmd, cwd=out_dir, timeout=timeout)
        if p.returncode != 0:
            sys.exit(f"mkstudent --check: FAILED: {what}")

    run(["make", "-s", "kernel", "fs"], "build the kernel, programs and disk image")
    host = subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout
    host = next(l.split(": ", 1)[1] for l in host.splitlines() if l.startswith("host: "))
    run(["cargo", "test", "--no-run", "--target", host, "-p", "sched", "-p", "vm", "-p", "sync", "-p", "vsfs", "-p", "mkfs"],
        "compile the lab tests")
    run([sys.executable, "tools/grade.py", "--base", "--no-build"], "the base tests must pass")
    leftovers = subprocess.run(["grep", "-rn", "--include=*.rs", "-e", "BEGIN SOLUTION", "-e", "END SOLUTION", "."],
                               cwd=out_dir, capture_output=True, text=True).stdout
    if leftovers.strip():
        sys.exit("mkstudent --check: solution markers left:\n" + leftovers)
    print("mkstudent --check: the student version builds and passes the base tests")


def main():
    ap = argparse.ArgumentParser(description="Generate the student version (solutions removed).")
    ap.add_argument("--out", required=True, help="output directory")
    ap.add_argument("--force", action="store_true", help="replace the output directory")
    ap.add_argument("--check", action="store_true", help="build it and run the base tests")
    args = ap.parse_args()
    out_dir = os.path.abspath(args.out)
    try:
        generate(out_dir, args.force)
    except MarkerError as e:
        sys.exit(f"mkstudent: {e}")
    if args.check:
        check(out_dir)


if __name__ == "__main__":
    main()
