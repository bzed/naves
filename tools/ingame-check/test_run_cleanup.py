# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Runs run.sh itself against a fake Steam tree and stubs, to test its cleanup: no game, no server, no Wine."""
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

from test_traps import children_heed_signals

HERE = os.path.dirname(os.path.abspath(__file__))
RUN_SH = os.path.join(HERE, "run.sh")
PRESETS = ("steamuser.dayz_preset_User.xml", "steamuser.dayz_preset_Two.xml")
PLAYER = b"player keys\n"
GAME = b"stripped\n"
# for the stubs: the test still runs and has not taken its folder away
ALIVE = '[ -d "$FAKE" ] && kill -0 "$TEST_PID" 2>/dev/null'
TIMEOUT = 300  # seconds; only a broken run comes near it


def wait_for(what, done, timeout=TIMEOUT):
    deadline = time.monotonic() + timeout
    while not done():
        if time.monotonic() > deadline:
            raise AssertionError(f"timed out waiting for {what}")
        time.sleep(0.05)


class RunCleanup(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(dir="/var/tmp")
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name
        self.addCleanup(self.kill_ours)
        children_heed_signals(self)
        r = self.root
        steam = self.path("steam")
        pfx = f"{steam}/steamapps/compatdata/221100/pfx/drive_c/users/steamuser"
        self.docs = f"{pfx}/Documents/DayZ"
        self.install = f"{steam}/steamapps/common/DayZ"
        for d in (self.docs, f"{pfx}/AppData/Local/DayZ", self.install, self.path("bin"), self.path("scripts"),
                  self.path("proc"), self.path("sys/class/drm/card0"), self.path("sys/pci/0000:03:00.0"),
                  self.path("sys/bus/pci/devices"), self.path("dev/dri/by-path"), self.path("build/@naves_w"),
                  self.path("build/@naves_w/keys"), self.path("build/missions/dayzOffline.w"), self.path("flags")):
            os.makedirs(d, exist_ok=True)
        self.write("build/@naves_w/keys/w.bikey", "k")
        self.write("build/missions/dayzOffline.w/init.c", "void main()\n{\n}\n")
        self.write("sites.json", "[]")
        for name in PRESETS:
            self.write(os.path.join(self.docs, name), PLAYER)
        self.write(os.path.join(self.docs, "steamuser_settings.DayZProfile"), "a=1\n")
        self.write(os.path.join(self.docs, "steamuser.core.xml"), "old\n")
        self.write("sys/pci/0000:03:00.0/vendor", "0x1002\n")
        self.write("sys/pci/0000:03:00.0/device", "0x7550\n")
        os.symlink(self.path("sys/pci/0000:03:00.0"), self.path("sys/class/drm/card0/device"))
        os.symlink(self.path("sys/pci/0000:03:00.0"), self.path("sys/bus/pci/devices/0000:03:00.0"))
        self.write("dev/dri/by-path/pci-0000:03:00.0-render", "")
        self.write("pids", "")
        self.stubs()
        self.env = {
            "PATH": self.path("bin") + ":" + os.environ["PATH"], "HOME": self.path("home"), "STEAM_ROOT": steam,
            "DAYZ_DEV_SCRIPTS": self.path("scripts"), "NAVES_PROC_ROOT": self.path("proc"), "FAKE": r,
            "TEST_PID": str(os.getpid()),
            "NAVES_SYSFS_ROOT": self.path("sys"), "NAVES_DEV_ROOT": self.path("dev"),
            "NAVES_PRESET_INTERVAL": "0.1", "NAVES_PRESET_RECHECK": "0", "DOCS": self.docs,
        }

    def path(self, *parts):
        return os.path.join(self.root, *parts)

    def write(self, name, data, mode=None):
        with open(self.path(name), "wb") as f:
            f.write(data if isinstance(data, bytes) else data.encode())
        if mode:
            os.chmod(self.path(name), mode)

    def script(self, name, body):
        self.write(name, "#!/bin/bash\n" + body + "\n", 0o755)

    def stubs(self):
        for tool in ("sway", "grim", "montage", "pw-cli"):
            self.script(f"bin/{tool}", "exit 0")
        self.script("bin/pw-dump", "echo '[]'")
        self.script("bin/free", "echo 'Mem: 90 1 1 1 1 80'")
        self.script("bin/dayzmake", 'if [ "$1" = keygen ]; then echo k >NavesCam.bikey; echo k >NavesCam.biprivatekey; fi')
        self.script("bin/pgrep", 'while read -r p; do tr "\\0" " " <"$FAKE/proc/$p/cmdline" 2>/dev/null |\n'
                                 '  grep -Eq -- "$2" && echo "$p"; done <"$FAKE/pids"; exit 0')
        # the stubs that stay (drive.py, server, client) live until they are ended or the test is gone
        # drive.py waits for the test, everything else is the real python3
        self.script("bin/python3", f'case "$*" in *drive.py*) : >"$FAKE/flags/driving"\n'
                                   f'  until [ -e "$FAKE/flags/go" ]; do {ALIVE} || exit 1; sleep 0.1; done\n'
                                   f'  exit 0 ;; esac\nexec "{sys.executable}" "$@"')
        self.script("scripts/free-ports.sh", "echo 23000 23001 23002")
        self.script("scripts/find-dayzserver.sh", 'echo "$FAKE"')
        self.script("scripts/make-server-tree.sh",
                    'mkdir -p "$1/keys" "$1/mpmissions" "$1/profiles"; cp "$FAKE/server.sh" "$1/DayZServer"')
        # the server notes, when it is stopped, whether the preset was back by then
        self.script("server.sh", f'[ -e /proc/$$/fd/8 ] || [ -e /proc/$$/fd/9 ] && : >"$FAKE/flags/server-has-lock"\n'
                                 f'trap \'cp "$DOCS/{PRESETS[0]}" "$FAKE/flags/at-server-stop"; exit 0\' TERM\n'
                                 'echo "Module: Mission; loaded" >profiles/script_1.log\n'
                                 'echo "Player has connected" >profiles/DayZServer_1.RPT\n'
                                 'echo $$ >"$FAKE/flags/server.pid"\n'
                                 f'while {ALIVE}; do sleep 0.1; done')
        rewrite = "".join(f'printf "stripped\\n" >"$DOCS/{n}"; ' for n in PRESETS)
        self.script("scripts/dayz-client-headless.sh", f'''case $1 in
start)
  mkdir -p "$2"; echo wayland-9 >"$2/wayland-display"
  [ -e /proc/$$/fd/8 ] || [ -e /proc/$$/fd/9 ] && : >"$FAKE/flags/client-has-lock"
  WAYLAND_DISPLAY=wayland-9 nohup bash -c 'while {ALIVE}; do sleep 0.1; done' >/dev/null 2>&1 &
  p=$!; echo $p >"$2/sway.pid"; mkdir "$FAKE/proc/$p"
  WAYLAND_DISPLAY=wayland-9 env -0 >"$FAKE/proc/$p/environ"
  printf 'DayZ_x64.exe\\0' >"$FAKE/proc/$p/cmdline"
  echo "$p (enfMain) S 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 5000 1" >"$FAKE/proc/$p/stat"
  echo $p >"$FAKE/pids"
  {rewrite}echo new >"$DOCS/steamuser.core.xml" ;;
stop)
  : >"$FAKE/flags/stopping"
  while [ -e "$FAKE/flags/hold-stop" ] && {ALIVE}; do sleep 0.1; done
  p=$(cat "$2/sway.pid" 2>/dev/null) || exit 1
  kill "$p" 2>/dev/null; : >"$FAKE/pids"; rm -rf "$FAKE/proc/$p" "$2/sway.pid"; : >"$FAKE/flags/stopped" ;;
esac''')

    def kill_ours(self):
        """Only processes this test started: the run, and the server and client stubs it noted."""
        run = getattr(self, "run_proc", None)
        if run and run.poll() is None:
            os.killpg(run.pid, signal.SIGKILL)
            run.wait()
        for note in ("flags/server.pid", "out/client-state/sway.pid"):
            try:
                with open(self.path(note)) as f:
                    pid = int(f.read())
                with open(f"/proc/{pid}/cwd/.", "rb"):
                    pass
            except IsADirectoryError:
                if os.readlink(f"/proc/{pid}/cwd").startswith(self.root):
                    os.kill(pid, signal.SIGKILL)
            except (OSError, ValueError):
                pass

    def start(self):
        self.run_proc = subprocess.Popen(["bash", RUN_SH, self.path("build"), self.path("sites.json"),
                                          self.path("out")], env=self.env, stdout=subprocess.PIPE,
                                         stderr=subprocess.STDOUT, start_new_session=True, cwd=self.root)
        return self.run_proc

    def driving(self):
        p = self.start()
        wait_for("the shots", lambda: os.path.exists(self.path("flags/driving")) or p.poll() is not None)
        if p.poll() is not None:
            self.fail(p.stdout.read().decode())
        # without a look at the running client the run may not put anything back
        wait_for("the watch's look at the client", lambda: os.path.exists(self.path("out/presets-watch/seen")))
        return p

    def output(self, p):
        return p.communicate(timeout=TIMEOUT)[0].decode()

    def assert_clean_end(self, out="", preset=PLAYER):
        for name in PRESETS:
            with open(os.path.join(self.docs, name), "rb") as f:
                self.assertEqual(f.read(), preset, name + "\n" + out)
        with open(self.path("flags/at-server-stop"), "rb") as f:
            self.assertEqual(f.read(), preset, "restored only after the server was stopped\n" + out)
        self.assertTrue(os.path.exists(self.path("flags/stopped")), out)
        with open(self.path("flags/server.pid")) as f:
            pid = f.read().strip()
        wait_for("the server's end", lambda: not os.path.exists(f"/proc/{pid}"))
        self.assertEqual(os.listdir(self.install), [], out)
        self.assertFalse(os.path.exists(self.path("flags/server-has-lock")), out)
        self.assertFalse(os.path.exists(self.path("flags/client-has-lock")), out)

    def test_a_normal_end_puts_the_presets_back(self):
        p = self.driving()
        self.write("flags/go", "")
        out = self.output(p)
        self.assertEqual(p.returncode, 0, out)
        self.assert_clean_end(out)
        self.assertIn("counted as this run's", out)

    def test_a_second_run_is_refused_while_one_runs(self):
        p = self.driving()
        second = subprocess.run(["bash", RUN_SH, self.path("build"), self.path("sites.json"), self.path("out2")],
                                env=self.env, capture_output=True, text=True, timeout=TIMEOUT)
        self.assertNotEqual(second.returncode, 0)
        self.assertIn("another in-game check", second.stderr)
        self.assertFalse(os.path.exists(self.path("out2", "documents-before")))
        self.write("flags/go", "")
        self.output(p)

    def test_a_system_that_cannot_exchange_files_stops_the_run_before_the_game(self):
        self.script("bin/mv", 'case "$*" in *--exchange*) echo "mv: unrecognized option" >&2; exit 1 ;; esac\n'
                              f'exec "{shutil.which("mv")}" "$@"')
        before = sorted(os.listdir(self.docs))
        p = self.start()
        out = self.output(p)
        self.assertNotEqual(p.returncode, 0, out)
        self.assertIn("coreutils 9.5", out)
        self.assertEqual(sorted(os.listdir(self.docs)), before)
        self.assertFalse(os.path.exists(self.path("out/documents-before")), out)
        self.assertFalse(os.path.exists(self.path("flags/server.pid")), out)
        self.assertFalse(os.path.exists(self.path("out/client-state")), out)

    def test_a_run_killed_in_the_trial_of_the_exchange_leaves_nothing_after_the_next(self):
        # the exchange never comes back, and the run is killed
        self.script("bin/mv", f'case "$*" in *--exchange*) : >"$FAKE/flags/trying"\n'
                              f'  while {ALIVE}; do sleep 0.1; done ;; esac\nexec "{shutil.which("mv")}" "$@"')
        before = sorted(os.listdir(self.docs))
        p = self.start()
        wait_for("the trial", lambda: os.path.exists(self.path("flags/trying")) or p.poll() is not None)
        os.killpg(p.pid, signal.SIGKILL)
        self.output(p)
        [left] = set(os.listdir(self.docs)) - set(before)
        self.assertTrue(left.startswith(".naves-try."), left)
        os.remove(self.path("bin/mv"))
        self.script("bin/dayzmake", "exit 1")  # the next run ends before it starts anything
        out = self.output(self.start())
        self.assertIn(left, out)
        self.assertEqual(sorted(os.listdir(self.docs)), before, out)

    def test_a_second_run_into_the_same_out_folder_is_refused_with_another_profile(self):
        p = self.driving()
        other = self.path("steam2")
        shutil.copytree(self.path("steam"), other, symlinks=True)
        with open(self.path("out/documents-before", PRESETS[0]), "rb") as f:
            before = f.read()
        self.write(os.path.join(other, os.path.relpath(self.docs, self.path("steam")), PRESETS[0]), b"another player\n")
        second = subprocess.run(["bash", RUN_SH, self.path("build"), self.path("sites.json"), self.path("out")],
                                env={**self.env, "STEAM_ROOT": other}, capture_output=True, text=True, timeout=TIMEOUT)
        self.assertNotEqual(second.returncode, 0)
        self.assertIn(f"another in-game check is running with {self.path('out')};", second.stderr)
        with open(self.path("out/documents-before", PRESETS[0]), "rb") as f:
            self.assertEqual(f.read(), before)
        self.write("flags/go", "")
        self.assert_clean_end(self.output(p))

    def test_a_watch_that_cannot_be_told_to_stop_does_not_hold_up_the_cleanup(self):
        p = self.driving()
        # nothing can be written at the marker's name
        os.symlink("missing/stop", self.path("out/presets-watch/stop"))
        self.write("flags/go", "")
        out = self.output(p)
        self.assertNotEqual(p.returncode, 0, out)
        self.assert_clean_end(out, preset=GAME)
        self.assertIn("watch of the clients did not run to the end", out)

    def test_the_sway_pid_of_a_killed_run_is_not_signalled(self):
        # a process of the test's own now has the number that the killed run's sway had
        other = subprocess.Popen(["sleep", "300"])
        self.addCleanup(other.wait)
        self.addCleanup(other.kill)
        os.makedirs(self.path("out/client-state"))
        self.write("out/client-state/sway.pid", f"{other.pid}\n")
        self.script("bin/dayzmake", "exit 1")  # the run ends before it starts a client of its own
        p = self.start()
        out = self.output(p)
        self.assertNotEqual(p.returncode, 0, out)
        self.assertTrue(os.path.exists(self.path("flags/stopping")), out)  # the cleanup did call stop
        self.assertIsNone(other.poll(), "the process was signalled\n" + out)

    def interrupted(self, first, again):
        self.write("flags/hold-stop", "")
        p = self.driving()
        os.killpg(p.pid, first)
        wait_for("the cleanup", lambda: os.path.exists(self.path("flags/stopping")))
        for sig in again:
            os.kill(p.pid, sig)
        # the cleanup is in its first step until now, so all of the signals came during it
        self.assertFalse(os.path.exists(self.path("flags/stopped")))
        os.remove(self.path("flags/hold-stop"))
        out = self.output(p)
        self.assert_clean_end(out)

    def test_a_second_term_during_the_cleanup_changes_nothing(self):
        self.interrupted(signal.SIGTERM, [signal.SIGTERM, signal.SIGINT, signal.SIGHUP])

    def test_a_hangup_cleans_up(self):
        self.interrupted(signal.SIGHUP, [signal.SIGHUP])

    def test_the_stubs_end_when_the_test_process_is_gone(self):
        # a process that stands for the test, and is killed as a test may be: nothing is cleaned up
        test = subprocess.Popen(["sleep", "3600"])
        self.addCleanup(test.wait)
        self.addCleanup(test.kill)
        self.env["TEST_PID"] = str(test.pid)
        self.driving()
        pids = []
        for note in ("flags/server.pid", "out/client-state/sway.pid"):
            with open(self.path(note)) as f:
                pids.append(int(f.read()))
        test.kill()
        test.wait()
        wait_for("the stubs' end", lambda: not any(os.path.exists(f"/proc/{pid}") for pid in pids))
        self.output(self.run_proc)  # drive.py's stub has ended as well, so the run ends

    def test_a_closed_pipe_does_not_stop_the_cleanup(self):
        p = self.driving()
        p.stdout.close()  # as with `run.sh 2>&1 | tee log` whose tee is gone
        self.write("flags/go", "")
        p.wait(timeout=TIMEOUT)
        self.assert_clean_end()


if __name__ == "__main__":
    unittest.main()
