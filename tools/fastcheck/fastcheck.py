# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""A quick check while working: the steps of `make check` that the changes since main can affect.

The changed files are those that differ from the merge base with main (committed, staged, unstaged and untracked).
A crate that changed is tested together with every workspace crate that uses it, directly or not. Files outside the
crates that the build reads (manifests, the lock file, fixtures, fuzz seeds, toolchain and lint settings) test the
whole workspace. Under models/, scripts and notes run only the Python tests; every other file there (materials,
config, models) is read by the build or the tests and tests the whole workspace. There is no fuzzing and no coverage:
CI fuzzes every pull request and measures the coverage on main.

    python3 tools/fastcheck/fastcheck.py [--base REF] [--dry-run]
"""
import argparse
import dataclasses
import json
import os
import shlex
import subprocess
import sys

# Paths that no step of the check reads; a change to them alone needs nothing but the formatting and licence checks.
NOTHING = (
    "docs/superpowers/",
    "docs/research/",
    "docs/formats/",
    "debian/",
    ".github/",
    "LICENSES/",
)
NOTHING_FILES = {".gitignore", "AGENTS.md", "CLAUDE.md", "CHANGELOG.md", "README.md", "REUSE.toml"}
DENY_FILES = {"Cargo.lock", "deny.toml"}
# Below models/, files with these endings are read by the Python tests alone.
MODEL_SCRIPTS = (".py", ".sh", ".md")


@dataclasses.dataclass
class Plan:
    crates: list  # affected workspace crates, sorted; empty when `workspace` is set
    workspace: bool = False  # test the whole workspace
    deny: bool = False  # dependencies or their policy changed
    docs: bool = False  # the user manual changed
    python: bool = False  # a tool or model script with Python tests changed
    why: list = dataclasses.field(default_factory=list)  # the files that make it test the whole workspace


def plan(files, crates):
    """Plan the check for the changed `files` (paths relative to the repository root).

    `crates` maps each workspace crate to (its directory relative to the root, the set of workspace crates it uses).
    """
    changed = set()
    p = Plan(crates=[])
    for f in files:
        name = f.rsplit("/", 1)[-1]
        if name == "Cargo.toml" or f in DENY_FILES:
            p.deny = True
            p.workspace = True
            p.why.append(f)
        elif f.startswith("docs/manual/"):
            p.docs = True
        elif f.startswith("tools/") or (f.startswith("models/") and f.endswith(MODEL_SCRIPTS)):
            p.python = True
        elif f in NOTHING_FILES or f.startswith(NOTHING):
            pass
        elif f.startswith("crates/"):
            owner = next((c for c, (d, _) in crates.items() if f.startswith(d + "/")), None)
            if owner is None:
                p.workspace = True  # a crate that the workspace does not know yet
                p.why.append(f)
            else:
                changed.add(owner)
        else:
            p.workspace = True  # read by the build or the tests: fixtures, fuzz seeds, toolchain, lints, Makefile
            p.why.append(f)
    if p.workspace:
        return p
    # Add every crate that uses an affected crate until nothing more is added.
    affected = set(changed)
    grown = True
    while grown:
        users = {c for c, (_, uses) in crates.items() if uses & affected} - affected
        affected |= users
        grown = bool(users)
    p.crates = sorted(affected)
    return p


def commands(p, libs=None, root="."):
    """The commands for plan `p`, in the order of `make check`. `libs` are the crates with a library target (for the
    doctests); None means all of them."""
    out = [["cargo", "fmt", "--all", "--check"]]
    if p.workspace:
        sel = ["--workspace"]
        doc_sel = sel
    else:
        sel = [a for c in p.crates for a in ("-p", c)]
        doc_sel = [a for c in p.crates if libs is None or c in libs for a in ("-p", c)]
    rust = p.workspace or bool(p.crates)
    if rust:
        out.append(["cargo", "clippy", *sel, "--all-targets", "--locked", "--", "-D", "warnings"])
        out.append(["env", "RUSTDOCFLAGS=-D warnings", "cargo", "doc", *sel, "--no-deps", "--locked"])
    out.append(["reuse", "lint"])
    if p.deny:
        out.append(["cargo", "deny", "check"])
    if rust:
        out.append(["cargo", "build", *sel, "--examples", "--locked"])
        out.append(["cargo", "test", *sel, "--all-targets", "--locked"])
        if doc_sel:
            out.append(["cargo", "test", *doc_sel, "--doc", "--locked"])
    if p.python:
        python = shlex.split(os.environ.get("PYTHON") or "python3")  # as `PYTHON` in the Makefile
        for where in ("tools/ingame-check", "tools/fastcheck", "models"):
            out.append(["env", "PYTHONDONTWRITEBYTECODE=1", *python, "-m", "unittest", "discover", "-s", where,
                        "-p", "test_*.py"])
    if p.docs:
        out.append(["mdbook", "build", "docs/manual"])
        out.append(["lychee", "--offline", "--no-progress", "--root-dir", f"{root}/docs/manual/book", "docs/manual/book"])
    return out


def git(*args):
    r = subprocess.run(["git", *args], capture_output=True, text=True, check=False)
    if r.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {r.stderr.strip()}")
    return r.stdout


def changed_files(base):
    root = git("rev-parse", "--show-toplevel").strip()
    if base is None:
        for ref in ("origin/main", "main"):
            try:
                base = git("merge-base", "HEAD", ref).strip()
                break
            except RuntimeError:
                continue
        else:
            raise RuntimeError("neither origin/main nor main exists; pass --base")
    files = git("-C", root, "diff", "--name-only", base, "--").splitlines()
    files += git("-C", root, "ls-files", "--others", "--exclude-standard").splitlines()
    return root, base, sorted(set(files))


def workspace(root):
    r = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"], cwd=root,
                       capture_output=True, text=True, check=False)
    if r.returncode != 0:
        raise RuntimeError(f"cargo metadata failed: {r.stderr.strip()}")
    meta = json.loads(r.stdout)
    names = {pkg["name"] for pkg in meta["packages"]}
    crates, libs = {}, set()
    for pkg in meta["packages"]:
        d = pkg["manifest_path"][len(root) + 1:].rsplit("/", 1)[0]
        uses = {dep["name"] for dep in pkg["dependencies"] if dep["name"] in names} - {pkg["name"]}
        crates[pkg["name"]] = (d, uses)
        if any("lib" in t["kind"] for t in pkg["targets"]):
            libs.add(pkg["name"])
    return crates, libs


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--base", help="compare with this commit instead of the merge base with main")
    ap.add_argument("--dry-run", action="store_true", help="print the commands without running them")
    args = ap.parse_args()
    try:
        root, base, files = changed_files(args.base)
        crates, libs = workspace(root)
    except RuntimeError as e:
        print(f"fastcheck: {e}", file=sys.stderr)
        return 2
    p = plan(files, crates)
    if p.workspace:
        more = f" and {len(p.why) - 3} more" if len(p.why) > 3 else ""
        scope = f"the whole workspace (because of {', '.join(p.why[:3])}{more})"
    else:
        scope = ", ".join(p.crates) or "no crate"
    print(f"fastcheck: {len(files)} files changed since {base[:12]}; testing {scope}", flush=True)
    for cmd in commands(p, libs, root):
        print("+ " + " ".join(cmd), flush=True)
        if args.dry_run:
            continue
        if subprocess.run(cmd, cwd=root, check=False).returncode != 0:
            print(f"fastcheck: failed: {' '.join(cmd)}", file=sys.stderr)
            return 1
    print("fastcheck: passed (not fuzzed, no coverage: CI fuzzes pull requests, coverage runs on main)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
