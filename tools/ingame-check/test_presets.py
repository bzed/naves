# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of presets.sh (the player's key presets of run.sh), with fake folders, a fake /proc and a fake pgrep."""
import fcntl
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
REMOVED = object()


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
        self.stub_dir = stub
        # pgrep -f <pattern> over the fake /proc
        self.stub("pgrep", f'while read -r pid; do tr "\\0" " " <"{self.proc}/$pid/cmdline" 2>/dev/null | '
                           f'grep -Eq -- "$2" && echo "$pid"; done <"{self.pids}"\nexit 0')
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

    def stub(self, name, body):
        path = os.path.join(self.stub_dir, name)
        with open(path, "w") as f:
            f.write("#!/bin/sh\n" + body + "\n")
        os.chmod(path, 0o755)

    def client(self, pid, display, state="S", comm="enfMain", argv=("Z:\\DayZ\\DayZ_x64.exe", "-window"),
               ppid=1, env=(), start=5000):
        d = os.path.join(self.proc, str(pid))
        os.makedirs(d, exist_ok=True)
        entries = ["A=1", *env] + ([f"WAYLAND_DISPLAY={display}"] if display is not None else [])
        for name, items in (("environ", entries), ("cmdline", argv)):
            with open(os.path.join(d, name), "wb") as f:
                f.write(b"".join(i.encode() + b"\0" for i in items))
        with open(os.path.join(d, "stat"), "w") as f:
            # the fields 5 to 21 are nothing here, field 22 is the start time
            f.write(f"{pid} ({comm}) {state} {ppid} {'1 ' * 17}{start} 1 1\n")
        with open(self.pids, "a") as f:
            f.write(f"{pid}\n")

    def client_gone(self, pid):
        shutil.rmtree(os.path.join(self.proc, str(pid)))
        with open(self.pids) as f:
            rest = [line for line in f if line.strip() != str(pid)]
        with open(self.pids, "w") as f:
            f.writelines(rest)

    def endless_pause(self):
        """The watch's pause between two looks lasts until the test ends. <root>/pausing appears when it begins: the
        watch has looked and does not notice the marker any more."""
        self.env["NAVES_PRESET_INTERVAL"] = "pause"
        pause = os.path.join(self.root, "pause")
        open(pause, "w").close()
        self.addCleanup(lambda: os.path.exists(pause) and os.remove(pause))
        real = shutil.which("sleep")
        self.stub("sleep", f'[ "$1" = pause ] || exec {real} "$@"\n'
                           # nobody waits for the output of a pause whose watch was killed
                           f'exec >/dev/null 2>&1; : >"{self.root}/pausing"\n'
                           f'while [ -e "{pause}" ] && kill -0 {os.getpid()} 2>/dev/null; do {real} 0.1; done')

    def sh(self, script):
        # until_ok <command>: polls for a state, two minutes at least
        until = ('until_ok() { local i; for ((i = 0; i < 1200; i++)); do ! "$@" || return 0; sleep 0.1; done\n'
                 'return 1; }')
        gone = 'gone() { ! kill -0 "$1" 2>/dev/null; }'
        # a script that fails leaves no watch behind, which would hold its output open
        end = 'trap \'[ -z "${PRESET_WATCH_PID:-}" ] || kill -KILL "$PRESET_WATCH_PID" 2>/dev/null || true\' EXIT'
        args = f'"{self.docs}" "{self.out}" "{self.state}"'
        return subprocess.run(["bash", "-c", f'set -euo pipefail; . "{PRESETS_SH}"; RUN_TOKEN=tok-1; '
                                             f'A=({args}); W="${{A[1]}}/presets-watch"; R="{self.root}"\n'
                                             f'{until}\n{gone}\n{end}\n{script}'],
                              env=self.env, capture_output=True, text=True, timeout=300)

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
        # what the game had written is kept, and the line says where; the next run does not remove it
        self.copy()
        replaced = glob.glob(os.path.join(self.out, "documents-replaced.*", PRESET))
        self.assertEqual(len(replaced), 1)
        self.assertIn(replaced[0], r.stdout)
        self.assertEqual(self.read(replaced[0]), GAME)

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
        self.assertEqual(glob.glob(os.path.join(self.out, "documents-replaced.*")), [])  # there is nothing to keep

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
        self.ok('start_preset_watch "${A[@]}"; until_ok [ -e "$W/foreign" ]\n'
                'kill -TERM "$PRESET_WATCH_PID"; kill -INT "$PRESET_WATCH_PID"\n'
                'rm "$W/foreign"; until_ok [ -e "$W/foreign" ]\n'
                'stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 1 ]')

    def test_a_watch_that_was_killed_is_reported_as_not_run_to_the_end(self):
        self.copy()
        self.ok('start_preset_watch "${A[@]}"; kill -KILL "$PRESET_WATCH_PID"\n'
                'until_ok gone "$PRESET_WATCH_PID"\n'
                'stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 0 ]')

    def test_a_watch_that_cannot_be_told_to_stop_is_ended(self):
        self.copy()
        # the marker cannot be written: its name is a link into a folder that does not exist
        self.ok('start_preset_watch "${A[@]}"; P=$PRESET_WATCH_PID; ln -s missing/stop "$W/stop"\n'
                'stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 0 ]; until_ok gone "$P"')

    def test_a_watch_that_does_not_stop_in_time_is_ended(self):
        self.copy()
        self.endless_pause()
        self.env["NAVES_PRESET_STOP_WAIT"] = "1"
        self.ok('start_preset_watch "${A[@]}"; P=$PRESET_WATCH_PID; until_ok [ -e "$R/pausing" ]\n'
                'stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 0 ]; until_ok gone "$P"')

    def test_a_watch_that_is_killed_while_it_is_told_to_stop_has_not_run_to_the_end(self):
        self.copy()
        self.endless_pause()
        self.env["NAVES_PRESET_STOP_WAIT"] = "240"
        # the marker is written after the look whether the watch still runs; nothing but the kill can end the watch then
        self.ok('start_preset_watch "${A[@]}"; P=$PRESET_WATCH_PID; until_ok [ -e "$R/pausing" ]\n'
                '(until_ok [ -e "$W/stop" ]; kill -KILL "$P") &\n'
                'stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 0 ]')

    # --- the finder ---
    def counted(self):
        r = self.ok('mkdir -p "${A[1]}/presets-watch"; dayz_clients "${A[2]}" "${A[1]}/presets-watch"')
        return sorted(r.stdout.splitlines())

    def test_a_shell_that_only_names_the_client_is_not_one(self):
        for pid, comm, argv in ((1, "zsh", ("/bin/zsh", "-c", "grep DayZ_x64.exe log")),
                                (2, "bash", ("bash", "-lc", "ls DayZDiag_x64.exe")),
                                (3, "sh", ("sh", "-e", "-c", "echo DayZ_x64.exe")),
                                (4, "bash", ("bash", "-o", "pipefail", "-c", "grep DayZ_x64.exe log")),
                                (5, "bash", ("bash", "+O", "extglob", "-eo", "pipefail", "-c", "ls DayZ_x64.exe"))):
            self.client(pid, "wayland-0", comm=comm, argv=argv)
        self.assertEqual(self.counted(), [])

    def test_every_client_and_every_wrapper_is_counted(self):
        self.client(1, "wayland-0")
        self.client(2, "wayland-0", comm="DayZDiag_x64.ex", argv=("C:\\DayZDiag_x64.exe",))
        self.client(3, "wayland-0", comm="sh", argv=("/bin/sh", "/steam/_v2-entry-point", "-c", "DayZ_x64.exe"))
        self.client(4, "wayland-0", comm="python3", argv=("python3", "proton", "run", "/x/DayZ_x64.exe"))
        self.client(5, "wayland-0", comm="bash", argv=("bash", "DayZ_x64.exe"))
        self.client(6, "wayland-0", comm="bash", argv=("bash", "-o", "posix", "wrapper", "-c", "DayZ_x64.exe"))
        self.assertEqual(self.counted(), [f"foreign {n}" for n in range(1, 7)])
        self.assertEqual(self.ok("running_clients").stdout.split(), ["1", "2", "3", "4", "5", "6"])

    def test_wrappers_of_our_start_are_ours_whatever_their_display(self):
        self.client(10, None, env=("NAVES_INGAME_RUN=tok-1",))
        self.client(11, "wayland-0", env=("NAVES_INGAME_RUN=tok-1",))
        self.client(12, None, ppid=10)  # its environment does not say
        os.remove(os.path.join(self.proc, "12", "environ"))
        self.client(13, None, ppid=12)
        self.client(14, "wayland-0", env=("NAVES_INGAME_RUN=tok-10",))
        self.client(15, None, ppid=14)
        self.assertEqual(self.counted(),
                         ["foreign 14", "foreign 15", "own 10", "own 11", "own 12", "own 13"])

    def test_a_pid_of_ours_that_somebody_elses_client_has_now_is_not_ours(self):
        self.client(10, None, env=("NAVES_INGAME_RUN=tok-1",), start=100)
        self.assertEqual(self.counted(), ["own 10"])
        # our process without its environment is still ours, by its number and its start
        self.client_gone(10)
        self.client(10, None, start=100)
        self.client(11, None, ppid=10, start=150)
        self.assertEqual(self.counted(), ["own 10", "own 11"])
        # another process with the number, and a child of it
        for pid in (10, 11):
            self.client_gone(pid)
        self.client(10, "wayland-0", start=200)
        self.client(12, None, ppid=10, start=210)
        self.assertEqual(self.counted(), ["foreign 10", "foreign 12"])

    def test_a_program_name_with_spaces_and_brackets_does_not_hide_the_start_time(self):
        self.client(10, None, env=("NAVES_INGAME_RUN=tok-1",), comm="a) S 1 (b", start=100)
        self.assertEqual(self.counted(), ["own 10"])
        self.client_gone(10)
        self.client(10, "wayland-0", comm="a) S 1 (b", start=200)
        self.assertEqual(self.counted(), ["foreign 10"])

    def test_one_line_says_what_was_counted(self):
        self.copy()
        self.client(100, OURS)
        self.client(200, "wayland-0", comm="sh", argv=("sh", "DayZ_x64.exe"))
        self.tick()
        self.tick()
        r = self.ok('report_clients "${A[1]}"')
        self.assertEqual(r.stdout, "DayZ client processes counted as this run's: 100 (enfMain); as not this run's: "
                                   "200 (sh)\n")

    def test_a_client_that_appears_before_the_rename_keeps_the_file(self):
        self.our_client_writes({PRESET: GAME})
        self.client(200, "wayland-0")
        os.rename(self.pids, self.pids + ".later")
        open(self.pids, "w").close()
        # the player's game starts while the copy is being written next to the preset
        self.stub("cp", f'case "$*" in *.naves-restore.*) cat "{self.pids}.later" >>"{self.pids}" ;; esac\n'
                        f'exec {shutil.which("cp")} "$@"')
        self.assert_kept(self.restore(), "appeared just now")
        self.assertEqual(os.listdir(self.docs), [PRESET])

    def test_a_change_right_before_the_rename_keeps_the_file(self):
        self.our_client_writes({PRESET: GAME})
        self.stub("cp", f'case "$*" in *.naves-restore.*) echo later >"{self.docs}/{PRESET}" ;; esac\n'
                        f'exec {shutil.which("cp")} "$@"')
        self.assert_kept(self.restore(), "changed just now", now=b"later\n")
        self.assertEqual(os.listdir(self.docs), [PRESET])
        self.assertEqual(glob.glob(os.path.join(self.out, "documents-replaced.*")), [])

    def test_a_file_whose_replaced_version_cannot_be_kept_stays(self):
        self.our_client_writes({PRESET: GAME})
        self.stub("cp", 'case "$*" in *documents-replaced.*) exit 1 ;; esac\n'
                        f'exec {shutil.which("cp")} "$@"')
        self.assert_kept(self.restore(), "could not be kept")
        self.assertEqual(os.listdir(self.docs), [PRESET])

    # --- a save of the player's in the last moment ---
    def gap(self, tool, *steps):
        """Replaces <tool> (mv or ln): its n-th call on the preset does the n-th step before (or instead of) its work:
        a version is saved first, REMOVED removes the preset first, None is a call that fails, "" one that
        only works."""
        count = os.path.join(self.root, "calls")
        cases = ""
        for n, step in enumerate(steps, 1):
            work = {REMOVED: 'rm "$P"', None: "exit 1", "": ":"}.get(step, f"printf %s '{step}' >\"$P\"")
            cases += f"{n}) {work} ;; "
        self.stub(tool, f'P="{self.docs}/{PRESET}"\n'
                        f'case "$*" in *.naves-restore.*" $P") echo x >>"{count}"\n'
                        f'case $(wc -l <"{count}") in {cases}esac ;; esac\n'
                        f'exec {shutil.which(tool)} "$@"')

    def rescued(self):
        return [self.read(f) for f in glob.glob(os.path.join(self.out, "documents-replaced.*", PRESET))]

    def test_a_save_in_the_moment_of_the_swap_stays_in_place(self):
        self.our_client_writes({PRESET: GAME})
        self.gap("mv", "later")
        self.assert_kept(self.restore(), "changed just now", now=b"later")
        self.assertEqual(os.listdir(self.docs), [PRESET])
        self.assertEqual(self.rescued(), [])

    def test_a_save_where_the_game_had_removed_the_preset_stays_in_place(self):
        self.our_client_writes({PRESET: None})
        self.gap("ln", "later")
        self.assert_kept(self.restore(), "changed just now", now=b"later")
        self.assertEqual(os.listdir(self.docs), [PRESET])

    def test_two_saves_around_the_swap_are_both_kept(self):
        self.our_client_writes({PRESET: GAME})
        self.gap("mv", "later", "latest")
        r = self.restore()
        self.assert_kept(r, "changed just now", now=b"later")
        self.assertEqual(self.rescued(), [b"latest"])
        self.assertIn(glob.glob(os.path.join(self.out, "documents-replaced.*", PRESET))[0], r.stderr)
        self.assertEqual(os.listdir(self.docs), [PRESET])

    def test_a_save_whose_place_is_empty_by_then_is_put_in_place(self):
        self.our_client_writes({PRESET: GAME})
        self.gap("mv", "later", REMOVED)
        self.assert_kept(self.restore(), "changed just now", now=b"later")
        self.assertEqual(os.listdir(self.docs), [PRESET])
        self.assertEqual(self.rescued(), [])

    def test_a_swap_that_fails_leaves_the_preset(self):
        for left, tool in ((GAME, "mv"), (None, "ln")):
            with self.subTest(tool=tool):
                self.put(PRESET, PLAYER)
                self.our_client_writes({PRESET: left})
                self.gap(tool, None)
                r = self.restore()
                os.remove(os.path.join(self.stub_dir, tool))
                self.assertNotEqual(r.returncode, 0)
                self.assertIn("could not be written back", r.stderr)
                self.assertEqual(os.listdir(self.docs), [PRESET] if left else [])
                if left:
                    self.assertEqual(self.doc(), left)
                [kept] = glob.glob(os.path.join(self.out, "documents-kept.*"))
                self.assertIn(os.path.join(kept, PRESET), r.stderr)
                self.assertEqual(self.read(os.path.join(kept, PRESET)), PLAYER)
                for f in glob.glob(os.path.join(self.out, "*")) + [os.path.join(self.root, "calls")]:
                    shutil.rmtree(f) if os.path.isdir(f) else os.remove(f)

    def test_a_save_that_cannot_be_swapped_back_is_kept_and_named(self):
        self.our_client_writes({PRESET: GAME})
        self.gap("mv", "later", None)
        r = self.restore()
        self.assert_kept(r, "changed just now", now=PLAYER)
        self.assertEqual(self.rescued(), [b"later"])
        self.assertIn(glob.glob(os.path.join(self.out, "documents-replaced.*", PRESET))[0], r.stderr)
        self.assertEqual(os.listdir(self.docs), [PRESET])

    def test_a_save_that_can_be_kept_nowhere_else_is_named_where_it_is(self):
        self.our_client_writes({PRESET: GAME})
        self.gap("mv", "later", None)
        # the first copy into the out folder is that of the game's version
        self.stub("cp", f'case "$*" in *documents-replaced.*) echo x >>"{self.root}/copies"\n'
                        f'[ "$(wc -l <"{self.root}/copies")" = 1 ] || exit 1 ;; esac\n'
                        f'exec {shutil.which("cp")} "$@"')
        r = self.restore()
        self.assert_kept(r, "changed just now", now=PLAYER)
        [hidden] = glob.glob(os.path.join(self.docs, ".naves-restore.*"))
        self.assertEqual(self.read(hidden), b"later")
        self.assertIn(hidden, r.stderr)
        # the next run says what it may be
        os.remove(os.path.join(self.stub_dir, "cp"))
        r = self.ok('copy_documents "${A[0]}" "${A[1]}"')
        self.assert_leftover_named(r, hidden)
        self.assertIn(f"compare it with {os.path.join(self.docs, PRESET)} before", r.stdout)
        self.assertEqual(self.read(hidden), b"later")

    # --- the system ---
    def test_the_exchange_is_tried_and_leaves_nothing(self):
        self.ok('exchange_works "${A[0]}"')
        self.assertEqual(os.listdir(self.docs), [PRESET])

    def test_an_exchange_that_does_not_work_is_noticed(self):
        real = shutil.which("mv")
        # an option that is not known, and one that is taken for a plain rename
        for body in ("exit 1", f'shift; exec {real} "$@"'):
            with self.subTest(body=body):
                self.stub("mv", f'case "$1" in --exchange) {body} ;; esac\nexec {real} "$@"')
                self.assertNotEqual(self.sh('exchange_works "${A[0]}"').returncode, 0)
                self.assertEqual(os.listdir(self.docs), [PRESET])
                self.assertEqual(self.doc(), PLAYER)

    # --- what cannot be noted ---
    def unwritable(self, name):
        """Nothing can be written at <watch>/<name>: a link into a folder that does not exist."""
        os.symlink("missing/file", os.path.join(self.out, "presets-watch", name))

    def test_a_look_that_cannot_be_noted_fails(self):
        for name, display in (("own-pids", OURS), ("seen", OURS), ("foreign", "wayland-0")):
            with self.subTest(name=name):
                self.copy()
                shutil.rmtree(os.path.join(self.out, "presets-watch"), ignore_errors=True)
                os.makedirs(os.path.join(self.out, "presets-watch"))
                self.unwritable(name)
                self.client(100, display)
                # as in the watch, where no command that fails ends the shell
                self.ok('set +e; preset_tick "${A[@]}"; [ $? -ne 0 ]')
                self.client_gone(100)

    def test_presets_that_cannot_be_recorded_fail_the_look(self):
        self.copy()
        self.client(100, OURS)
        self.tick()
        self.client_gone(100)
        self.stub("cp", "exit 1")
        self.ok('set +e; preset_tick "${A[@]}"; [ $? -ne 0 ] && [ ! -e "$W/left" ]')

    def test_the_watch_ends_and_does_not_count_when_a_foreign_client_cannot_be_noted(self):
        self.copy()
        self.client(200, "wayland-0")
        os.rename(self.pids, self.pids + ".later")
        open(self.pids, "w").close()
        self.ok('start_preset_watch "${A[@]}"; ln -s missing/file "$W/foreign"\n'
                'cat "$R/pids.later" >>"$R/pids"; until_ok gone "$PRESET_WATCH_PID"\n'
                'stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 0 ]')

    def test_a_foreign_client_that_runs_now_keeps_the_file_whatever_was_noted(self):
        self.our_client_writes({PRESET: GAME})
        self.unwritable("foreign")
        self.client(200, "wayland-0")
        self.assert_kept(self.sh('set +e; PRESET_WATCH_OK=1; restore_presets "${A[@]}"'),
                         "a DayZ client that is not this run's")

    # --- the lock ---
    def test_a_second_run_is_refused_while_the_first_holds_a_folder(self):
        self.ok('lock_run "${A[0]}" "${A[1]}"')
        for held in (self.docs, self.out):
            with self.subTest(held=held):
                fd = os.open(held, os.O_RDONLY)
                try:
                    fcntl.flock(fd, fcntl.LOCK_EX)
                    r = self.sh('lock_run "${A[0]}" "${A[1]}"')
                finally:
                    os.close(fd)
                self.assertNotEqual(r.returncode, 0)
                self.assertIn(f"another in-game check is running with {held};", r.stderr)

    def test_the_watch_does_not_inherit_the_locks(self):
        self.client(200, "wayland-0")  # seen by the first look
        # the watch is alive before and after: a dead one has no descriptors at all
        self.ok('lock_run "${A[0]}" "${A[1]}"; start_preset_watch "${A[@]}"; until_ok [ -e "$W/foreign" ]\n'
                'F=/proc/$PRESET_WATCH_PID/fd; [ -e "$F/1" ]\n'
                'for fd in 8 9; do [ -e /proc/$$/fd/$fd ]; [ ! -e "$F/$fd" ]; done\n'
                '[ -e "$F/1" ]; stop_preset_watch "${A[1]}"; [ "$PRESET_WATCH_OK" = 1 ]')

    # --- copies ---
    def test_a_copy_that_cannot_be_kept_is_not_deleted(self):
        for tool in ("mktemp", "mv"):
            with self.subTest(tool=tool):
                self.put(PRESET, PLAYER)
                self.copy()
                self.put(PRESET, GAME)
                self.stub(tool, "exit 1")
                r = self.sh('copy_documents "${A[0]}" "${A[1]}"')
                os.remove(os.path.join(self.stub_dir, tool))
                self.assertNotEqual(r.returncode, 0, r.stdout)
                self.assertIn("cannot keep", r.stderr)
                self.assertEqual(self.read(os.path.join(self.out, "documents-before", PRESET)), PLAYER)
                self.assertEqual(glob.glob(os.path.join(self.out, "documents-kept.*")), [])

    def assert_leftover_named(self, r, path):
        self.assertIn(path, r.stdout)
        self.assertIn("may be a version of the player's", r.stdout)
        self.assertIn("compare it", r.stdout)

    def test_a_leftover_of_a_killed_restore_is_mentioned_and_stays(self):
        self.put(".naves-restore.Ab12", b"left")
        r = self.ok('copy_documents "${A[0]}" "${A[1]}"')
        self.assert_leftover_named(r, os.path.join(self.docs, ".naves-restore.Ab12"))
        self.assertEqual(self.doc(".naves-restore.Ab12"), b"left")

    # --- a trial of the exchange that was killed ---
    def trial(self, name, **files):
        path = os.path.join(self.docs, name)
        os.mkdir(path)
        for f, data in files.items():
            with open(os.path.join(path, f), "w") as out:
                out.write(data)
        return path

    def test_the_folder_of_a_killed_trial_is_removed_by_the_next_run(self):
        # killed at any step: before the first file, between the two, after them, with a file not yet written
        for name, files in ((".naves-try.Ab12Cd", {}), (".naves-try.Ab12Ce", {"a": "a\n"}),
                            (".naves-try.Ab12Cf", {"a": "b\n", "b": "a\n"}), (".naves-try.Ab12Cg", {"a": "a\n", "b": ""})):
            self.trial(name, **files)
        r = self.ok('remove_trials "${A[0]}"')
        self.assertEqual(os.listdir(self.docs), [PRESET])
        self.assertEqual(r.stdout.count("killed"), 4, r.stdout)

    def test_a_folder_that_may_not_be_the_trials_is_named_and_stays(self):
        self.trial(".naves-try.Ab12Cd", a="a\n", c="mine")
        self.trial(".naves-try.Ab12Ce", a="something else\n")
        self.trial(".naves-try.my folder", a="a\n")
        outside = os.path.join(self.root, "outside")
        os.mkdir(outside)
        os.symlink(outside, os.path.join(self.docs, ".naves-try.Ab12Cf"))
        linked = self.trial(".naves-try.Ab12Cg")
        os.symlink(outside, os.path.join(linked, "a"))
        with open(os.path.join(self.trial(".naves-try.Ab12Ch"), ".hidden"), "w") as f:
            f.write("mine")
        self.put(".naves-try.Ab12Ci", b"a file")
        before = sorted(os.listdir(self.docs))
        r = self.ok('remove_trials "${A[0]}"')
        self.assertEqual(sorted(os.listdir(self.docs)), before)
        for name in before:
            if name != PRESET:
                self.assertIn(os.path.join(self.docs, name), r.stdout)
        with open(os.path.join(self.docs, ".naves-try.Ab12Cd", "a")) as f:
            self.assertEqual(f.read(), "a\n")
        self.assertTrue(os.path.isdir(outside))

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
