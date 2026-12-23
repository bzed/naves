<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Faster CI for pull requests: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pull requests are green sooner: no coverage job, no double builds; coverage on `main` runs without counter
contention.

**Architecture:** The `Makefile` keeps all commands; `ci.yml` only decides which job runs which target and when.
Coverage runs under `cargo-nextest` (one process per test). The switch "coverage only on `main`" is the last commit,
so that the pull request itself first proves the new coverage run.

**Tech Stack:** GNU make, GitHub Actions, cargo-llvm-cov 0.9, cargo-nextest, `taiki-e/install-action` (already used).

**Spec:** `docs/superpowers/specs/2026-12-23-ci-faster-prs-design.md`

## Global Constraints

- `COVERAGE_MIN = 85` stays; no new coverage exclusion (`naves-ui` stays the only one); no test is dropped or ignored.
- Actions stay pinned by commit hash; no new third-party action.
- Runs on `main` are never cancelled.
- Work in `.worktrees/ci-faster-prs`, branch `ci-faster-prs`. Local builds: `nice -n 19 ionice -c3`,
  `CARGO_BUILD_JOBS=4`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`, in `systemd-run --user --scope
  -p MemoryMax=16G -p CPUQuota=400%`; check `df -h /home` first. Never run `make check`.
- No `CHANGELOG.md` line: CI-internal changes have none.

## Review Focus

- A test fails under nextest: `make cover` must fail, not only a wrong percentage (Task 1, step 5).
- `gpu` or `gpu_callback` selects no test after the change: it would pass silently (Task 1, step 3; Task 3, step 3).
- The child-process tests do not find `fake_acp_agent`, or their coverage is lost (Task 3, step 3).
- Two pushes to `main` in a row: both runs finish (Task 2, step 3).
- A run on `main` skips coverage because of a wrong `if` (Task 4, step 5).

---

### Task 1: One build for the GPU tests, coverage under nextest

**Files:**
- Modify: `Makefile` (`test`, `cover`, `coverage-check`)
- Modify: `.github/workflows/ci.yml` (`coverage` job, `tool:`)
- Modify: `AGENTS.md` (*Coverage*, first bullet)

**Interfaces:**
- Produces: `make test`, `make cover` and `make coverage-check`, same names and same `NAVES_GPU_TESTS=1` switch.
  `make cover` still writes `lcov.info`.

- [ ] **Step 1: Bring the branch up to date**

```bash
git fetch origin && git merge origin/main
[ -e target ] || btrfs subvolume create target
```

- [ ] **Step 2: Select the GPU tests from the whole workspace** in all three targets. Replace
  `-p naves-render --test gpu` by `--workspace --test gpu`, and `-p naves --bin naves` by `--workspace --bin naves`.
  The rest of the lines (`--ignored`, `gpu_callback`, `--test-threads=1`) stays. Add to the comment above them in
  `test`: `-p` selects other dependency features than `--workspace` and rebuilds our crates (7 to 8 min in CI).

- [ ] **Step 3: Check that the selection still finds the same tests and builds nothing twice**

```bash
cargo build --workspace --examples --locked
cargo test --workspace --all-targets --locked --no-run
cargo test --workspace --test gpu --locked -- --ignored --list | grep -c ': test$'
cargo test --workspace --bin naves --locked -- --ignored gpu_callback --list | grep -c ': test$'
```

Expected: the last two commands print no `Compiling` line. Their counts are above 0 and equal to the counts with `-p`
(run the `-p` form last, because it rebuilds).

- [ ] **Step 4: Run the coverage tests with nextest.** In `cover` and `coverage-check` the last line becomes:

```make
	RAYON_NUM_THREADS=1 $(CARGO) llvm-cov nextest --no-clean --workspace $(LOCKED) --exclude naves-ui --lcov --output-path lcov.info --fail-under-lines $(COVERAGE_MIN)
```

  (`coverage-check` without `--lcov --output-path lcov.info`). Comment above `cover`: rustc's coverage counters are
  atomic and shared by all threads of a process; the vegetation tests took 12 to 35 times as long that way, so every
  test gets its own process and one rayon thread. In `ci.yml` the coverage job installs
  `tool: cargo-llvm-cov,cargo-nextest`.

- [ ] **Step 5: Check it on one small crate** with a cargo-nextest from
  `cargo install cargo-nextest --locked --root "$(mktemp -d /var/tmp/nextest.XXXXXX)"` (its `bin` first in `PATH`;
  delete the folder at the end of Task 4):

```bash
RAYON_NUM_THREADS=1 cargo llvm-cov nextest -p naves-formats --locked --fail-under-lines 1; echo "rc=$?"
RAYON_NUM_THREADS=1 cargo llvm-cov nextest -p naves-formats --locked --fail-under-lines 100; echo "rc=$?"
```

Expected: the first prints a summary and `rc=0`, the second ends with an `rc` other than 0. Then put
`assert!(false);` into one test of `crates/naves-formats/tests/paa.rs`, run the first command again, expect an `rc`
other than 0, and undo it with `git checkout -- crates/naves-formats/tests/paa.rs`.

- [ ] **Step 6: `AGENTS.md`**, first bullet of *Coverage*: measured with `cargo llvm-cov nextest`; `make cover` and
  `make coverage-check` need `cargo-nextest` (`cargo install cargo-nextest --locked`).

- [ ] **Step 7: Commit**

```bash
git add Makefile .github/workflows/ci.yml AGENTS.md
git commit -m "ci: one process per test for the coverage, one build for the GPU tests"
```

### Task 2: Faster jobs for every pull request

**Files:**
- Modify: `.github/workflows/ci.yml`

**Interfaces:**
- Consumes: `make test` from Task 1.
- Produces: job names `lint` and `test` instead of `check`; `ca-bundle`, `coverage`, `fuzz`, `windows`, `deb` keep
  their names. (No branch protection names a job, checked 2026-12-23.)

- [ ] **Step 1: Cancel old runs, and no debug info.** At the top level:

```yaml
concurrency:
  # A new push to a pull request stops its older run. Every other run has a group of its own and is never cancelled.
  group: ci-${{ github.event.pull_request.number || github.run_id }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}

env:
  CARGO_TERM_COLOR: always
  # Nothing in CI reads debug info; without it there is less to compile and link.
  CARGO_PROFILE_DEV_DEBUG: "0"
```

- [ ] **Step 2: Split `check`, build once on Windows**
  - `lint`: checkout, install-action with `cargo-deny,mdbook,lychee`, `pip install --user reuse`, then
    `make fmt-check lint doc reuse deny docs`. No Vulkan driver and no `NAVES_GPU_TESTS`.
  - `test`: checkout, the `mesa-vulkan-drivers` step, `NAVES_GPU_TESTS: "1"` with its comment, then `make test`.
  - `windows`: remove the `cargo build --workspace --locked` step.
  - The comment about the 85 % floor moves to the `coverage` job.

- [ ] **Step 3: Check the file**

```bash
python3 -c 'import yaml; d=yaml.safe_load(open(".github/workflows/ci.yml")); print(sorted(d["jobs"])); print(d["concurrency"])'
make -n fmt-check lint doc reuse deny docs test | grep -cE '^(cargo|RUSTDOCFLAGS|reuse|mdbook|lychee)'
make reuse
```

Expected: jobs `ca-bundle, coverage, deb, fuzz, lint, test, windows`; the group uses `run_id` for every event that is
not a pull request, so two pushes to `main` never share one; `reuse` passes.

- [ ] **Step 4: Commit**

```bash
git add .github/workflows/ci.yml
git commit -m "ci: lint and test in parallel, one build on Windows, a new push cancels the old run"
```

### Task 3: Prove it on the pull request

**Files:**
- Modify: `docs/superpowers/specs/2026-12-23-ci-faster-prs-design.md` (new section 8, *Results*)

**Interfaces:**
- Consumes: the branch with Tasks 1 and 2. Coverage still runs on pull requests here, on purpose.

- [ ] **Step 1:** `make fastcheck`, expected `fastcheck: passed`. The `Makefile` change makes it test the whole
  workspace.

- [ ] **Step 2: Push and open the pull request** "Faster CI for pull requests". Wait for all jobs (watch the pull
  request, no polling loop). Expected: all green, coverage at or above 85 %.

- [ ] **Step 3: Compare with the last run on `main` that contains the merge base.** From the logs:
  - the sum of `N passed` in `test` equals that of the old `check`, and in `windows` that of the old `windows`;
  - nextest's `N tests run: N passed` equals the sum of the last test run in the old coverage log;
  - both GPU lines report more than 0 passed in `test` and in `coverage`;
  - the line coverage differs by at most 0.1 % (`lcov.info` totals, or Codecov);
  - `Finished` lines: the GPU runs in `test` compile none of our crates again.

  A difference is a finding: find its cause before going on. If only one test fails under nextest because it shares
  state with others, give it a test group with `max-threads = 1` in `.config/nextest.toml` (with an SPDX header).

- [ ] **Step 4: Write section 8 of the design:** a table with the minutes of `lint`, `test`, `windows` and `coverage`,
  before and after, with the run numbers. If `test` or `windows` is above 40 min, say so there and name the dependency
  cache as the next step; do not build it here.

- [ ] **Step 5: Commit** as `docs: measured CI times`. Do not push yet: Task 4 goes out in the same push.

### Task 4: Coverage only on `main`

**Files:**
- Modify: `.github/workflows/ci.yml` (`coverage`)
- Modify: `codecov.yml`
- Modify: `AGENTS.md` (*Coverage*, *Before pushing*)
- Modify: `tools/fastcheck/fastcheck.py:8`, `tools/fastcheck/fastcheck.py:180`

**Interfaces:**
- Consumes: a green coverage job from Task 3.

- [ ] **Step 1: The job.** Add `if: github.event_name == 'push'` to `coverage` (the workflow's push trigger is limited
  to `main`; the weekly run needs no coverage). Comment: too slow for a pull request, so a drop shows after the merge.

- [ ] **Step 2: `codecov.yml`.** Remove `coverage.status.project.pull-requests` and its comment. Keep `main` and
  `patch`.

- [ ] **Step 3: The texts**
  - `AGENTS.md`, *Coverage*: CI measures coverage only on pushes to `main` (maintainer decision 2026-12-23, "for
    now"); after a merge, look at that job; when it is red, fixing it comes before other work. Remove the bullet about
    pull requests under `project`.
  - `AGENTS.md`, *Before pushing*: the full `make check` runs in CI on `main`; pull requests run all of it except the
    coverage. When a change may lower coverage, run `make coverage-check` locally first.
  - `fastcheck.py:8`: `There is no fuzzing and no coverage: CI fuzzes every pull request and measures the coverage on
    main.`
  - `fastcheck.py:180`: `fastcheck: passed (not fuzzed, no coverage: CI fuzzes pull requests, coverage runs on main)`

- [ ] **Step 4: Check, commit, push**

```bash
make fastcheck
git add .github/workflows/ci.yml codecov.yml AGENTS.md tools/fastcheck/fastcheck.py
git commit -m "ci: measure the coverage only on main"
git push
```

Expected on the pull request: `coverage` is *skipped*, everything else green.

- [ ] **Step 5: After the merge:** the run on `main` has a `coverage` job that runs, passes the floor and uploads to
  Codecov. Add its minutes to section 8 of the design, and set the design's status to implemented. Tell the maintainer
  that the `railways` branch adds `--no-fail-fast` to the same `Makefile` and `ci.yml` lines; nextest knows that
  option too.
