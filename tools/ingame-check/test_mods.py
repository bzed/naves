# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of how run.sh loads the mods of build/mods.json: a whole run against fakes of the game and its tools."""
import fcntl
import json
import os
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))

# Every fake writes what it was given into $REC. The client fails to start, so every run ends in an error.
TOOLS = {
    "dayzmake": '[ "$1" = keygen ] && : >"$3.bikey"; exit 0',
    "sway": "exit 0",
    "grim": "exit 0",
    "montage": "exit 0",
    "pw-dump": "echo '[]'",
}
# No game runs unless a test says so, whatever runs on the machine.
PGREP = 'if [ -f "$REC/game-runs" ]; then echo 1; else exit 1; fi'

SCRIPTS = {
    "free-ports.sh": "echo 24000 24001 24002",
    "find-dayzserver.sh": 'echo "$REC"',
    "make-server-tree.sh": '''mkdir -p "$1/keys" "$1/mpmissions"
ln -sfn "$REC/steam-server.bikey" "$1/keys/dayz.bikey"
cat >"$1/DayZServer" <<'SERVER'
#!/bin/sh
printf '%s\\n' "$@" >"$REC/server.args"
mkdir -p profiles
echo 'Module: Mission; loaded' >profiles/script_fake.log
exec sleep 60
SERVER
chmod +x "$1/DayZServer"''',
    "dayz-client-headless.sh": '''case $1 in
  start)
    [ -n "$(cat "$REC/take-over" 2>/dev/null)" ] && ln -sfn "$REC" "$STEAM_ROOT/steamapps/common/DayZ/$(cat "$REC/take-over")"
    printf '%s\\n' "$@" >"$REC/client.args"
    for l in "$STEAM_ROOT"/steamapps/common/DayZ/@*; do
      [ -L "$l" ] && printf '%s %s\\n' "${l##*/}" "$(readlink "$l")"
    done >"$REC/links"
    exit 1 ;;
esac
exit 0''',
}


def write(path, text="", mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)
    if mode:
        os.chmod(path, mode)


def read(path):
    with open(path) as f:
        return f.read()


class Mods(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir="/var/tmp")
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.realpath(self.tmp.name)
        self.rec = self.path("rec")
        self.steam = self.path("steam")
        self.install = self.path("steam/steamapps/common/DayZ")
        self.build = self.path("build")
        self.out = self.path("out")
        os.makedirs(self.install)
        write(self.path("rec/steam-server.bikey"), "the game's")
        for name, body in TOOLS.items():
            write(self.path("bin", name), f"#!/bin/sh\n{body}\n", 0o755)
        for name, body in SCRIPTS.items():
            write(self.path("scripts", name), f"#!/bin/bash\n{body}\n", 0o755)
        write(self.path("bin/pgrep"), f"#!/bin/sh\n{PGREP}\n", 0o755)
        os.makedirs(self.path("run"))
        docs = "steam/steamapps/compatdata/221100/pfx/drive_c/users/steamuser"
        write(self.path(docs, "Documents/DayZ/steamuser_settings.DayZProfile"), "a=1;\n")
        os.makedirs(self.path(docs, "AppData/Local/DayZ"))
        pci = self.path("sys/bus/pci/devices/0000:03:00.0")
        write(os.path.join(pci, "vendor"), "0x1002\n")
        write(os.path.join(pci, "device"), "0x7550\n")
        write(self.path("dev/dri/by-path/pci-0000:03:00.0-render"))
        write(self.path("build/@naves_test/keys/map.bikey"), "map")
        write(self.path("build/missions/dayzOffline.test/init.c"), "void main()\n{\n}\n")
        write(self.path("sites.json"), "[]")

    def path(self, *parts):
        return os.path.join(self.root, *parts)

    def workshop(self, number, key="tents.bikey", keys="Keys"):
        d = self.path("steam/steamapps/workshop/content/221100", str(number))
        write(os.path.join(d, "addons", "a.pbo"))
        if key:
            write(os.path.join(d, keys, key), f"key of {number}")
        return d

    def mods_json(self, mods, notes=()):
        write(self.path("build/mods.json"), json.dumps({"mods": mods, "notes": list(notes)}))

    def run_sh(self):
        env = {"PATH": self.path("bin") + ":" + os.environ["PATH"], "HOME": self.path("home"), "REC": self.rec,
               "STEAM_ROOT": self.steam, "DAYZ_DEV_SCRIPTS": self.path("scripts"), "MIN_FREE_GB": "0",
               "XDG_RUNTIME_DIR": self.path("run"),
               "NAVES_GAME_GPU": "0000:03:00.0", "NAVES_SYSFS_ROOT": self.path("sys"),
               "NAVES_DEV_ROOT": self.path("dev")}
        return subprocess.run(["bash", os.path.join(HERE, "run.sh"), self.build, self.path("sites.json"), self.out],
                              env=env, capture_output=True, text=True, timeout=120)

    def mod_option(self, who):
        return [a for a in read(os.path.join(self.rec, who)).splitlines() if a.startswith("-mod=")]

    def left_in_the_install(self):
        return sorted(os.listdir(self.install))

    def test_the_mods_are_loaded_before_the_map_and_the_links_are_removed_after_the_error(self):
        first = self.workshop(111)
        second = self.workshop(222, key="more.BIKEY", keys="key")
        self.mods_json([{"workshop_id": 222, "name": "B"}, {"workshop_id": 111, "name": "A"}],
                       ["the mod C is chosen but no model of it is used"])
        r = self.run_sh()
        self.assertNotEqual(r.returncode, 0, "the fake client fails to start")
        self.assertTrue(os.path.exists(os.path.join(self.rec, "client.args")), r.stderr)
        wanted = ["-mod=@naves_dep_222;@naves_dep_111;@naves_test;@NavesCam"]
        self.assertEqual(self.mod_option("server.args"), wanted)
        self.assertEqual(self.mod_option("client.args"), wanted)
        links = dict(line.split(" ", 1) for line in read(os.path.join(self.rec, "links")).splitlines())
        self.assertEqual(links["@naves_dep_111"], first)
        self.assertEqual(links["@naves_dep_222"], second)
        self.assertEqual(self.left_in_the_install(), [])
        tree = os.path.join(self.out, "server")
        self.assertEqual(os.readlink(os.path.join(tree, "@naves_dep_111")), first)
        self.assertEqual(read(os.path.join(tree, "keys", "naves_dep_111-tents.bikey")), "key of 111")
        self.assertEqual(read(os.path.join(tree, "keys", "naves_dep_222-more.BIKEY")), "key of 222")
        self.assertIn("the mod C is chosen but no model of it is used", r.stderr)

    def test_a_key_of_a_mod_never_writes_over_the_games_key(self):
        self.workshop(111, key="dayz.bikey")
        self.mods_json([{"workshop_id": 111, "name": "A"}])
        r = self.run_sh()
        self.assertTrue(os.path.exists(os.path.join(self.rec, "client.args")), r.stderr)
        self.assertEqual(read(os.path.join(self.rec, "steam-server.bikey")), "the game's")

    def test_two_mods_with_a_key_of_the_same_name_keep_both(self):
        self.workshop(111, key="same.bikey")
        self.workshop(222, key="same.bikey")
        self.mods_json([{"workshop_id": 111, "name": "A"}, {"workshop_id": 222, "name": "B"}])
        self.run_sh()
        keys = os.path.join(self.out, "server", "keys")
        self.assertEqual(read(os.path.join(keys, "naves_dep_111-same.bikey")), "key of 111")
        self.assertEqual(read(os.path.join(keys, "naves_dep_222-same.bikey")), "key of 222")

    def test_a_link_somebody_else_made_over_ours_is_not_removed(self):
        self.workshop(111)
        self.mods_json([{"workshop_id": 111, "name": "A"}])
        for name in ("@naves_dep_111", "@naves_test"):
            write(self.path("rec/take-over"), name)
            self.run_sh()
            self.assertEqual(self.left_in_the_install(), [name])
            self.assertEqual(os.readlink(os.path.join(self.install, name)), self.rec)
            os.remove(os.path.join(self.install, name))

    def test_a_link_that_cannot_be_made_is_a_failure_and_is_not_ours(self):
        write(self.path("bin/ln"), "#!/bin/sh\nexit 1\n", 0o755)
        script = f'set -euo pipefail; . "{HERE}/mods.sh"; LINKS=(); LINK_TARGETS=(); DEP_LINKS=(@naves_dep_1); ' \
                 f'DEP_DIRS=("{self.rec}"); link_mods "{self.install}" || echo failed; echo "made ${{#LINKS[@]}}"'
        env = {"PATH": self.path("bin") + ":" + os.environ["PATH"]}
        r = subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual(r.stdout.split(), ["failed", "made", "0"], r.stderr)
        self.assertIn(f"cannot link {self.install}/@naves_dep_1", r.stderr)
        self.assertNotIn("appeared", r.stderr)

    def test_what_is_at_a_link_name_already_stays_and_stops_the_run(self):
        self.workshop(111)
        self.mods_json([{"workshop_id": 111, "name": "A"}])
        target = os.path.join(self.install, "@naves_dep_111")
        for make in (lambda: os.symlink(self.path("elsewhere"), target), lambda: os.mkdir(target)):
            make()
            before = os.lstat(target)
            r = self.run_sh()
            self.assertNotEqual(r.returncode, 0)
            self.assertIn(f"{target} exists", r.stderr)
            self.assertEqual(os.lstat(target).st_ino, before.st_ino)
            self.assertFalse(os.path.exists(os.path.join(self.rec, "server.args")), "nothing was started")
            os.remove(target) if os.path.islink(target) else os.rmdir(target)

    def test_a_link_name_of_a_mod_that_is_not_needed_is_left_alone(self):
        other = os.path.join(self.install, "@naves_dep_999")
        os.symlink(self.path("elsewhere"), other)
        self.run_sh()
        self.assertEqual(self.left_in_the_install(), ["@naves_dep_999"])

    def test_a_folder_mod_is_found_in_the_mods_folder_of_the_settings(self):
        write(self.path("my mods/Tent Pack/Addons/a.pbo"))
        write(self.path("home/.config/naves/settings.toml"), f'[models]\nmods_path = "{self.path("my mods")}"\n')
        self.mods_json([{"folder": "tent pack", "name": "Tents"}])
        r = self.run_sh()
        links = read(os.path.join(self.rec, "links")).splitlines()
        self.assertIn(f"@naves_dep_f1 {self.path('my mods', 'Tent Pack')}", links, r.stderr)
        self.assertEqual(self.mod_option("client.args"), ["-mod=@naves_dep_f1;@naves_test;@NavesCam"])
        self.assertIn("no .bikey", r.stderr)

    def test_a_mod_that_is_not_here_stops_the_run_before_anything_starts(self):
        self.mods_json([{"workshop_id": 333, "name": "Gone"}])
        r = self.run_sh()
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("Gone", r.stderr)
        self.assertIn("steamcommunity.com/sharedfiles/filedetails/?id=333", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.rec, "server.args")))

    def test_a_mods_file_that_cannot_be_used_stops_the_run(self):
        for text in ("not json", '{"mods": [{"folder": "../up", "name": "x"}]}', '{"mods": 3}'):
            write(self.path("build/mods.json"), text)
            r = self.run_sh()
            self.assertNotEqual(r.returncode, 0, text)
            self.assertIn("mods.json", r.stderr, text)
            self.assertNotIn("Traceback", r.stderr, text)
            self.assertFalse(os.path.exists(os.path.join(self.rec, "server.args")))

    def test_a_build_without_mods_runs_as_before(self):
        r = self.run_sh()
        self.assertEqual(self.mod_option("client.args"), ["-mod=@naves_test;@NavesCam"], r.stderr)
        self.assertEqual(self.left_in_the_install(), [])

    def refused(self, why):
        os.symlink(self.rec, os.path.join(self.install, "@naves_other"))
        r = self.run_sh()
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(why, r.stderr)
        self.assertIn("one game at a time", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.rec, "server.args")))
        self.assertEqual(self.left_in_the_install(), ["@naves_other"], "the link of the other game stays")

    def test_nothing_is_started_or_removed_while_a_game_runs(self):
        write(os.path.join(self.rec, "game-runs"))
        self.refused("a DayZ client or DayZDiag is running")

    def test_nothing_is_started_or_removed_while_another_run_goes_on(self):
        with open(self.path("run/naves-ingame-check.lock"), "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.refused("another run of this script is going on")


if __name__ == "__main__":
    unittest.main()
