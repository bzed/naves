<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: faster CI for pull requests

Status: design, 2026-12-23, approved by the maintainer. Plan: `docs/superpowers/plans/2026-12-23-ci-faster-prs.md`.

## 1. Intent

A pull request waits 100 to 320 minutes for CI, because of the coverage job; in mid-December that job took about
45 minutes. Pull requests must be green sooner. No test is dropped and the 85 % floor stays.

## 2. What was found

- Three quarters of the coverage test time are the vegetation, fill and power tests, most of them added since
  2026-12-20. The two `vegetation.rs` files take 52 of 85 min on a fast runner and 182 of 272 min on a slow one.
- rustc makes every coverage counter an atomic update. The test and rayon threads of one process update the same
  counters, so these files take 12 to 35 times as long as without coverage. 12 vegetation tests on 4 CPUs: 64 s as
  CI runs them, 31 s with one process per test and one rayon thread.
- `make test` and `make cover` rebuild our crates twice for the GPU tests: `-p <crate>` selects other dependency
  features than `--workspace`. This costs 7 to 8 min in each job.
- Without coverage, the slowest jobs of a pull request are `check` (34 to 62 min) and `windows` (38 to 62 min).
- A new push to a pull request does not stop the run of the push before it.

## 3. Approaches

- **A: keep one coverage job and run it better** (nextest, one build, cancelled old runs): about 55 min estimated.
- **B: A plus four coverage shards**: 25 to 30 min estimated, more runner time, and a merge job for the floor.
- **C: coverage only on `main`**: pull requests do not wait for it, but a drop shows only after the merge.

Maintainer, 2026-12-23: **A and C together, "for now"**. B is not needed while coverage runs only on `main`.

## 4. Design

1. **Coverage only on pushes to `main`**: the job gets `if: github.event_name == 'push'`. `make cover` still enforces
   the floor and still uploads to Codecov. `codecov.yml` loses its pull request rule, which nothing would trigger.
2. **Coverage with one process per test**: `make cover` and `make coverage-check` run `cargo llvm-cov nextest` with
   `RAYON_NUM_THREADS=1`. Same tests, same exclusion of `naves-ui`, same floor. The GPU tests keep running one at a
   time. A test that relies on a lock inside the process gets a nextest test group with one thread.
3. **One build for the GPU tests**: they are selected with `--workspace --test gpu` and
   `--workspace --bin naves`, in `make test` and in coverage.
4. **`check` becomes two parallel jobs**: `lint` (formatting, clippy, rustdoc, licences, `cargo deny`, manual) and
   `test` (`make test`).
5. **Windows builds once**: only `cargo test --workspace --locked`, which also builds the binary and the examples.
6. **No debug info in CI builds** (`CARGO_PROFILE_DEV_DEBUG=0` in `ci.yml`): less to compile and link. Local builds
   keep theirs. Coverage does not need it.
7. **A new push cancels the older run of the same pull request.** Runs on `main` are never cancelled.
8. **`AGENTS.md`** (coverage, before pushing) and the messages of `tools/fastcheck` say that coverage is measured on
   `main` only, and that a red coverage job there is fixed at once.

## 5. Consequences

- A pull request can lower coverage unnoticed until it is merged. `main` then turns red.
- `make check` and `make cover` need `cargo-nextest` on the developer's machine.
- The other tests in `make test` and on Windows keep `cargo test`.

## 6. Not part of this

- Sharding, dependency caches, smaller test maps, a faster hash in `fill/rng.rs` (55 s instead of 64 s in the test
  above). A cache is the next step if `test` or `windows` are still too slow.

## 7. Done when

- The pull request with this change has no coverage job, and its slowest job is clearly faster than the 51 min of the
  last comparable run (28 to 32 min estimated for `test`; no estimate for `windows`, the run will show it).
- The number of tests that run in `test`, `windows` and coverage is the same as before.
- The first run on `main` passes the floor with the same line coverage as before (within 0.1 %), and its duration is
  noted here.
