# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later

COVERAGE_MIN = 85

# Tests make their temporary folders with random names (tempfile) under TMPDIR. The build stays in the checkout:
# every worktree has its own target/ (cargo's default), so removing the worktree removes its build.
export TMPDIR ?= /tmp
export CARGO_TARGET_DIR ?= $(CURDIR)/target

CARGO = cargo
# The Python of the tests; it needs scipy, numpy and PIL for those of models/.
PYTHON ?= python3
LOCKED = --locked
# cargo-fuzz binaries from prebuilt releases default to a musl target, where sanitizers do not work.
FUZZ_HOST = $(shell rustc +nightly -vV | sed -n "s/^host: //p")

.PHONY: fastcheck llvm-cov-examples fmt fmt-check lint doc reuse deny ca-bundle test fuzz cover coverage-check docs miri deb models check

fmt:
	$(CARGO) fmt --all

fmt-check:
	$(CARGO) fmt --all --check

lint:
	$(CARGO) clippy --workspace --all-targets $(LOCKED) -- -D warnings

doc:
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --workspace --no-deps $(LOCKED)

reuse:
	reuse lint

deny:
	$(CARGO) deny check

test:
	$(CARGO) build --workspace --examples $(LOCKED)
	$(CARGO) test --workspace --all-targets $(LOCKED) --no-fail-fast
	$(CARGO) test --workspace --doc $(LOCKED) --no-fail-fast
	@# The drawing tests need a Vulkan device (lavapipe, from mesa-vulkan-drivers, will do). CI sets NAVES_GPU_TESTS=1.
	@# Without it they stay ignored; with it a missing adapter fails them instead of skipping.
	@# One test at a time: the lavapipe of the Ubuntu runner crashed (SIGSEGV) with several devices at once (2026-12-04); one at a time it passes.
	@# --workspace, not -p: -p selects other dependency features than --workspace and rebuilds our crates (7 to 8 min in CI).
	@if [ "$(NAVES_GPU_TESTS)" = 1 ]; then $(CARGO) test --workspace --test gpu $(LOCKED) -- --ignored --test-threads=1 && $(CARGO) test --workspace --bin naves $(LOCKED) -- --ignored gpu_callback --test-threads=1; fi
	PYTHONDONTWRITEBYTECODE=1 $(PYTHON) -m unittest discover -s tools/ingame-check -p 'test_*.py'
	PYTHONDONTWRITEBYTECODE=1 $(PYTHON) -m unittest discover -s tools/fastcheck -p 'test_*.py'
	PYTHONDONTWRITEBYTECODE=1 $(PYTHON) -m unittest discover -s models -p 'test_*.py'

fuzz:
	@if [ -d fuzz ]; then \
	  cd fuzz && for t in $$($(CARGO) +nightly fuzz list 2>/dev/null); do \
	    mkdir -p target/corpus-new/$$t; \
	    $(CARGO) +nightly fuzz run --target $(FUZZ_HOST) $$t target/corpus-new/$$t corpus/$$t -- -max_total_time=10 || exit 1; \
	  done; \
	fi

# The child-process tests need the example agent, built with the coverage flags, in the coverage target folder.
llvm-cov-examples:
	@$(CARGO) nextest --version >/dev/null 2>&1 || { echo "cargo-nextest is missing: cargo install cargo-nextest --locked"; exit 1; }
	$(CARGO) llvm-cov clean --workspace
	eval "$$($(CARGO) llvm-cov show-env --export-prefix)" && CARGO_TARGET_DIR=$(CARGO_TARGET_DIR)/llvm-cov-target $(CARGO) build --workspace --examples $(LOCKED)

# The report for Codecov; it fails below the floor like coverage-check, so CI measures the coverage only once.
# rustc's coverage counters are atomic and shared by all threads of a process; the vegetation tests took 12 to 35 times
# as long that way, so every test gets its own process and one thread. A build has a thread pool of its own, which only
# NAVES_THREADS sets.
cover: llvm-cov-examples
	@if [ "$(NAVES_GPU_TESTS)" = 1 ]; then $(CARGO) llvm-cov --no-report --workspace --test gpu $(LOCKED) -- --ignored --test-threads=1 && $(CARGO) llvm-cov --no-report --workspace --bin naves $(LOCKED) -- --ignored gpu_callback --test-threads=1; fi
	RAYON_NUM_THREADS=1 NAVES_THREADS=1 $(CARGO) llvm-cov nextest --no-clean --workspace $(LOCKED) --no-fail-fast --exclude naves-ui --lcov --output-path lcov.info --fail-under-lines $(COVERAGE_MIN)

coverage-check: llvm-cov-examples
	@if [ "$(NAVES_GPU_TESTS)" = 1 ]; then $(CARGO) llvm-cov --no-report --workspace --test gpu $(LOCKED) -- --ignored --test-threads=1 && $(CARGO) llvm-cov --no-report --workspace --bin naves $(LOCKED) -- --ignored gpu_callback --test-threads=1; fi
	RAYON_NUM_THREADS=1 NAVES_THREADS=1 $(CARGO) llvm-cov nextest --no-clean --workspace $(LOCKED) --no-fail-fast --exclude naves-ui --fail-under-lines $(COVERAGE_MIN)

docs:
	mdbook build docs/manual
	lychee --offline --no-progress --root-dir $(CURDIR)/docs/manual/book docs/manual/book

# The CA list that the HTTP client trusts (webpki-roots, from Mozilla) must be the newest release: a CA can be
# revoked, and a build that ships an old list keeps trusting it. Needs network access.
ca-bundle:
	@locked=$$(awk '/^name = "webpki-roots"$$/ {getline; gsub(/"/, "", $$3); print $$3}' Cargo.lock | sort -V | tail -1); \
	latest=$$(curl -fsS -A "naves-ci (https://github.com/bzed/naves)" https://crates.io/api/v1/crates/webpki-roots \
	  | python3 -c 'import json, sys; print(json.load(sys.stdin)["crate"]["max_stable_version"])'); \
	[ -n "$$locked" ] && [ -n "$$latest" ] || { echo "cannot find the webpki-roots version"; exit 1; }; \
	if [ "$$locked" = "$$latest" ]; then echo "webpki-roots $$locked is the newest release"; \
	else echo "webpki-roots $$locked in Cargo.lock, the newest is $$latest: run 'cargo update -p webpki-roots'"; exit 1; fi

miri:
	$(CARGO) +nightly miri test --workspace $(LOCKED)

deb:
	cargo vendor vendor >/dev/null
	dpkg-buildpackage -us -uc -b
	lintian --fail-on error,warning ../naves_*.changes

# The plant models of models/, by hand only: needs Blender, dayzmake, DayZ Tools and Proton (models/README.md).
# With limits where systemd-run works.
models:
	caps="systemd-run --user --scope -q -p MemoryMax=16G -p CPUQuota=400%"; $$caps true 2>/dev/null || caps=; \
	$$caps nice -n 19 ionice -c3 models/build.sh pinus_mugo

# While working: only the steps and crates that the changes since main can affect, no fuzzing, no coverage.
# BASE=<ref> compares with another commit. The default check before a push; CI runs the steps of `make check`,
# the coverage only on main.
fastcheck:
	PYTHONDONTWRITEBYTECODE=1 python3 tools/fastcheck/fastcheck.py $(if $(BASE),--base $(BASE))

check: fmt-check lint doc reuse deny test fuzz coverage-check docs
