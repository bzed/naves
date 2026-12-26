# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of the plan that fastcheck.py makes from the changed files."""
import os
import unittest
from unittest import mock

import fastcheck

# The workspace as `cargo metadata` describes it: crate directory and the workspace crates it uses.
CRATES = {
    "naves-formats": ("crates/naves-formats", set()),
    "naves-core": ("crates/naves-core", {"naves-formats"}),
    "naves-export": ("crates/naves-export", {"naves-core", "naves-formats"}),
    "naves-render": ("crates/naves-render", {"naves-core"}),
    "naves-ui": ("crates/naves-ui", set()),
    "naves": ("crates/naves", {"naves-core", "naves-export", "naves-formats", "naves-render", "naves-ui"}),
}


def plan(*files):
    return fastcheck.plan(list(files), CRATES)


class AffectedCrates(unittest.TestCase):
    def test_a_change_in_the_binary_tests_only_the_binary(self):
        self.assertEqual(plan("crates/naves/src/gui/mod.rs").crates, ["naves"])

    def test_a_change_in_core_tests_core_and_everything_that_uses_it(self):
        self.assertEqual(
            plan("crates/naves-core/src/lot.rs").crates,
            ["naves", "naves-core", "naves-export", "naves-render"],
        )

    def test_a_change_in_formats_tests_every_crate_that_uses_it_directly_or_not(self):
        self.assertEqual(
            plan("crates/naves-formats/tests/paa.rs").crates,
            ["naves", "naves-core", "naves-export", "naves-formats", "naves-render"],
        )

    def test_the_manual_alone_needs_no_rust_tests_but_the_book(self):
        p = plan("docs/manual/src/cli.md")
        self.assertEqual(p.crates, [])
        self.assertTrue(p.docs)
        self.assertFalse(p.workspace)

    def test_plans_and_research_notes_need_nothing(self):
        p = plan("docs/superpowers/plans/x.md", "docs/research/y.md")
        self.assertEqual(p.crates, [])
        self.assertFalse(p.docs)
        self.assertFalse(p.python)

    def test_a_manifest_or_lock_change_tests_the_workspace_and_checks_dependencies(self):
        for f in ("Cargo.lock", "Cargo.toml", "crates/naves-core/Cargo.toml", "deny.toml"):
            with self.subTest(f=f):
                p = plan(f)
                self.assertTrue(p.workspace)
                self.assertTrue(p.deny)

    def test_files_outside_the_crates_test_the_workspace(self):
        for f in ("fuzz/corpus/paa/seed", "tests/fixtures/a.osm", "clippy.toml", "rust-toolchain.toml"):
            with self.subTest(f=f):
                p = plan(f)
                self.assertTrue(p.workspace)
                self.assertFalse(p.deny)

    def test_the_plan_names_the_files_that_test_the_workspace(self):
        p = plan("crates/naves/src/main.rs", "fuzz/corpus/a/b", "Cargo.lock")
        self.assertEqual(p.why, ["fuzz/corpus/a/b", "Cargo.lock"])
        self.assertEqual(plan("crates/naves/src/main.rs").why, [])

    def test_a_tool_change_runs_the_python_tests_only(self):
        p = plan("tools/ingame-check/drive.py")
        self.assertTrue(p.python)
        self.assertEqual(p.crates, [])
        self.assertFalse(p.workspace)

    def test_a_change_under_models_runs_the_model_tests(self):
        for f in ("models/plantkit/grow.py", "models/build.sh", "models/README.md"):
            with self.subTest(f=f):
                p = plan(f)
                self.assertTrue(p.python)
                self.assertFalse(p.workspace)
        cmds = [" ".join(c) for c in fastcheck.commands(plan("models/plantkit/grow.py"))]
        self.assertTrue(any("unittest discover -s models " in c for c in cmds), cmds)

    def test_a_change_of_a_shipped_model_tests_the_workspace(self):
        for f in ("models/pinus_mugo/built/b_pinusmugo_flat.p3d", "models/pinus_mugo/leaves.rvmat",
                  "models/config.cpp"):
            with self.subTest(f=f):
                p = plan(f)
                self.assertTrue(p.workspace)
                self.assertFalse(p.deny)

    def test_nothing_changed_plans_nothing(self):
        p = plan()
        self.assertEqual(p.crates, [])
        self.assertFalse(p.workspace or p.docs or p.deny or p.python)


class Commands(unittest.TestCase):
    def test_the_commands_name_only_the_affected_crates(self):
        cmds = fastcheck.commands(plan("crates/naves-render/src/lib.rs"))
        test = [c for c in cmds if c[:2] == ["cargo", "test"]]
        self.assertTrue(test)
        for c in test:
            self.assertIn("-p", c)
            self.assertIn("naves-render", c)
            self.assertIn("naves", c)
            self.assertNotIn("naves-core", c)
            self.assertNotIn("--workspace", c)

    def test_the_workspace_plan_tests_the_workspace(self):
        cmds = fastcheck.commands(plan("Cargo.lock"))
        self.assertIn(["cargo", "test", "--workspace", "--all-targets", "--locked"], cmds)
        self.assertIn(["cargo", "deny", "check"], cmds)

    def test_formatting_and_licences_are_always_checked(self):
        cmds = fastcheck.commands(plan())
        self.assertEqual(cmds, [["cargo", "fmt", "--all", "--check"], ["reuse", "lint"]])

    def test_the_python_tests_use_the_interpreter_of_the_variable_python(self):
        def interpreters():
            return [c[2:c.index("-m")] for c in fastcheck.commands(plan("tools/x.py")) if "unittest" in c]

        with mock.patch.dict(os.environ, {"PYTHON": "/opt/venv/bin/python"}):
            self.assertEqual(interpreters(), [["/opt/venv/bin/python"]] * 3)
        with mock.patch.dict(os.environ, {"PYTHON": "uv run python"}):
            self.assertEqual(interpreters(), [["uv", "run", "python"]] * 3)
        with mock.patch.dict(os.environ, {"PYTHON": ""}):
            self.assertEqual(interpreters(), [["python3"]] * 3)

    def test_no_command_fuzzes_or_measures_coverage(self):
        cmds = fastcheck.commands(plan("Cargo.lock", "docs/manual/src/cli.md", "tools/x.py"))
        for c in cmds:
            self.assertNotIn("fuzz", c)
            self.assertNotIn("llvm-cov", c)


if __name__ == "__main__":
    unittest.main()
