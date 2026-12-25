# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of presets.sh (the player's key presets of run.sh), with fake folders, a fake /proc and a fake pgrep."""
import glob
import os
import shutil
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
PRESETS_SH = os.path.join(HERE, "presets.sh")
PRESET = "steamuser.dayz_preset_User.xml"
PLAYER = b"<keys>\r\n mods \xff\r\n</keys>\r\n"
GAME = b"<keys/>\r\n"
MTIME_NS = 1_600_000_000_123_456_789
OURS = "wayland-7"


class Presets(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name
        self.docs, self.out, self.state, self.proc, stub = (
            os.path.join(self.root, n) for n in ("Documents DayZ", "out", "state", "proc", "bin"))
        for d in (self.docs, self.out, self.state, self.proc, stub):
            os.mkdir(d)
        with open(os.path.join(self.state, "wayland-display"), "w") as f:
            f.write(OURS + "\n")
        self.pids = os.path.join(self.root, "pids")
        open(self.pids, "w").close()
        with open(os.path.join(stub, "pgrep"), "w") as f:
            f.write(f'#!/bin/sh\ncat "{self.pids}"\n')
        os.chmod(os.path.join(stub, "pgrep"), 0o755)
        self.env = {"PATH": stub + ":" + os.environ["PATH"], "HOME": self.root, "NAVES_PROC_ROOT": self.proc,
                    "NAVES_PRESET_RECHECK": "0", "NAVES_PRESET_INTERVAL": "0.1"}
        self.put(PRESET, PLAYER)

    # --- helpers ---
    def put(self, name, data, mtime_ns=MTIME_NS):
        path = os.path.join(self.docs, name)
        with open(path, "wb") as f:
            f.write(data)
        os.utime(path, ns=(mtime_ns, mtime_ns))

    def read(self, path):
        with open(path, "rb") as f:
            return f.read()

    def doc(self, name=PRESET):
        return self.read(os.path.join(self.docs, name))

    def client(self, pid, display, state="S"):
        d = os.path.join(self.proc, str(pid))
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "environ"), "wb") as f:
            f.write(b"A=1\0WAYLAND_DISPLAY=" + display.encode() + b"\0")
        with open(os.path.join(d, "stat"), "w") as f:
            f.write(f"{pid} (DayZ_x64.exe) {state} 1 1\n")
        with open(self.pids, "a") as f:
            f.write(f"{pid}\n")

    def client_gone(self, pid):
        shutil.rmtree(os.path.join(self.proc, str(pid)))
        with open(self.pids) as f:
            rest = [line for line in f if line.strip() != str(pid)]
        with open(self.pids, "w") as f:
            f.writelines(rest)

    def sh(self, script):
        args = f'"{self.docs}" "{self.out}" "{self.state}"'
        return subprocess.run(["bash", "-c", f'set -euo pipefail; . "{PRESETS_SH}"; A=({args}); {script}'],
                              env=self.env, capture_output=True, text=True, timeout=60)

    def ok(self, script):
        r = self.sh(script)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r

    def copy(self):
        self.ok('copy_documents "${A[0]}" "${A[1]}"')

    def tick(self):
        self.ok('preset_tick "${A[@]}"')

    def restore(self):
        return self.sh('PRESET_WATCH_OK=1; restore_presets "${A[@]}"')

    def our_client_writes(self, changes):
        """Copy, our client runs, writes the files (None: removes), and ends."""
        self.copy()
        self.client(100, OURS)
        self.tick()
        for name, data in changes.items():
            if data is None:
                os.remove(os.path.join(self.docs, name))
            else:
                self.put(name, data, MTIME_NS + 10**10)
        self.client_gone(100)
        self.tick()

    def assert_restored(self, r, name=PRESET, data=PLAYER):
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.doc(name), data)
        self.assertEqual(os.stat(os.path.join(self.docs, name)).st_mtime_ns, MTIME_NS)
        self.assertIn(f"put back {name}", r.stdout)

    def assert_kept(self, r, why, now=GAME):
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.doc(), now)
        self.assertIn(why, r.stderr)
        kept = glob.glob(os.path.join(self.out, "documents-kept.*"))
        self.assertEqual(len(kept), 1)
        self.assertIn(os.path.join(kept[0], PRESET), r.stderr)
        self.assertEqual(self.read(os.path.join(kept[0], PRESET)), PLAYER)
        return kept[0]

    # --- put back ---
    def test_a_preset_our_client_changed_is_put_back_with_bytes_and_mtime(self):
        self.our_client_writes({PRESET: GAME})
        r = self.restore()
        self.assert_restored(r)
        self.assertEqual(len(r.stdout.splitlines()), 1)
        self.assertEqual(os.listdir(self.docs), [PRESET])  # no temporary file left

    def test_an_unchanged_preset_is_not_touched(self):
        self.our_client_writes({})
        before = os.stat(os.path.join(self.docs, PRESET))
        r = self.restore()
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        after = os.stat(os.path.join(self.docs, PRESET))
        self.assertEqual((before.st_ino, before.st_mtime_ns), (after.st_ino, after.st_mtime_ns))

    def test_a_preset_our_client_removed_comes_back(self):
        self.our_client_writes({PRESET: None})
        self.assert_restored(self.restore())

    def test_two_presets_one_with_a_space_in_the_name(self):
        other = "steamuser.dayz_preset_My keys.xml"
        self.put(other, b"mine")
        self.our_client_writes({PRESET: GAME, other: GAME})
        r = self.restore()
        self.assert_restored(r)
        self.assert_restored(r, other, b"mine")

    def test_new_files_stay_and_other_files_are_not_put_back(self):
        self.put("steamuser.core.xml", b"old")
        self.our_client_writes({"steamuser.core.xml": b"new", "x.dayz_preset_New.xml": b"new"})
        self.assertEqual(self.restore().returncode, 0)
        self.assertEqual(self.doc("steamuser.core.xml"), b"new")
        self.assertEqual(self.doc("x.dayz_preset_New.xml"), b"new")

    def test_the_clients_end_may_write_once_more(self):
        self.copy()
        self.client(100, OURS)
        self.tick()
        self.put(PRESET, b"at start")
        self.tick()
        self.put(PRESET, GAME)
        self.client_gone(100)
        self.assert_restored(self.restore())  # no tick between the end and the restore

    def test_an_exiting_client_without_environment_is_not_taken_for_a_foreign_one(self):
        self.copy()
        self.client(100, OURS)
        self.tick()
        self.put(PRESET, GAME)
        open(os.path.join(self.proc, "100", "environ"), "w").close()
        self.tick()
        self.client_gone(100)
        self.client(101, OURS, state="Z")
        open(os.path.join(self.proc, "101", "environ"), "w").close()
        self.assert_restored(self.restore())

    # --- not put back ---
    def test_a_foreign_client_running_keeps_the_file(self):
        self.our_client_writes({PRESET: GAME})
        self.client(200, "wayland-0")
        self.assert_kept(self.restore(), "a DayZ client that is not this run's")

    def test_a_foreign_client_seen_earlier_keeps_the_file(self):
        self.copy()
        self.client(200, "wayland-0")
        self.tick()
        self.client_gone(200)
        self.client(100, OURS)
        self.tick()
        self.put(PRESET, GAME)
        self.client_gone(100)
        self.assert_kept(self.restore(), "a DayZ client that is not this run's")

    def test_without_our_display_every_client_is_foreign(self):
        os.remove(os.path.join(self.state, "wayland-display"))
        self.copy()
        self.client(200, OURS)
        self.tick()
        self.put(PRESET, GAME)
        self.client_gone(200)
        self.assert_kept(self.restore(), "a DayZ client that is not this run's")

    def test_a_change_after_our_client_ended_keeps_the_file(self):
        self.our_client_writes({PRESET: GAME})
        self.put(PRESET, b"later")
        self.assert_kept(self.restore(), "changed after this run's client ended", now=b"later")

    def test_a_change_without_our_client_keeps_the_file(self):
        self.copy()
        self.tick()
        self.put(PRESET, GAME)
        self.assert_kept(self.restore(), "this run's client was never seen")

    def test_our_client_still_running_keeps_the_file(self):
        self.copy()
        self.client(100, OURS)
        self.tick()
        self.put(PRESET, GAME)
        self.assert_kept(self.restore(), "still running")

    def test_a_watch_that_stopped_early_keeps_the_file(self):
        self.our_client_writes({PRESET: GAME})
        self.assert_kept(self.sh('restore_presets "${A[@]}"'), "watch of the clients")

    # --- the watch itself ---
    def test_the_watch_runs_until_it_is_stopped_and_ignores_signals(self):
        self.client(200, "wayland-0")
        self.copy()
        # the signals are sent once the watch has looked, so it has set its traps; it must look again after them
        self.ok('start_preset_watch "${A[@]}"; F="${A[1]}/presets-watch/foreign"\n'
                'look() { for _ in $(seq 1 300); do [ -e "$F" ] && return 0; sleep 0.1; done; return 1; }\n'
                'look; kill -TERM "$PRESET_WATCH_PID"; kill -INT "$PRESET_WATCH_PID"; rm "$F"; look\n'
                'stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 1 ]')

    def test_a_watch_that_was_killed_is_reported_as_not_run_to_the_end(self):
        self.copy()
        self.ok('start_preset_watch "${A[@]}"; kill -KILL "$PRESET_WATCH_PID"; sleep 0.2\n'
                'stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 0 ]')

    # --- copies ---
    def test_a_kept_copy_survives_the_next_run(self):
        self.our_client_writes({PRESET: GAME})
        self.put(PRESET, b"later")
        kept = self.assert_kept(self.restore(), "changed after", now=b"later")
        self.copy()
        self.assertEqual(self.read(os.path.join(kept, PRESET)), PLAYER)
        self.assertEqual(self.read(os.path.join(self.out, "documents-before", PRESET)), b"later")

    def test_the_copy_of_a_run_that_was_killed_survives_the_next_run(self):
        self.copy()
        self.put(PRESET, GAME)
        r = self.ok('copy_documents "${A[0]}" "${A[1]}"')
        kept = glob.glob(os.path.join(self.out, "documents-kept.*"))
        self.assertEqual(len(kept), 1)
        self.assertEqual(self.read(os.path.join(kept[0], PRESET)), PLAYER)
        self.assertIn(kept[0], r.stdout)

    def test_a_copy_that_is_still_true_is_replaced(self):
        self.put("steamuser.core.xml", b"old")
        os.mkdir(os.path.join(self.docs, "zz folder"))
        self.copy()
        self.put("steamuser.core.xml", b"new")
        self.copy()
        self.assertEqual(glob.glob(os.path.join(self.out, "documents-kept.*")), [])
        self.assertEqual(self.read(os.path.join(self.out, "documents-before", "steamuser.core.xml")), b"new")


if __name__ == "__main__":
    unittest.main()
