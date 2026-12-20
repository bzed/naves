# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of client_env.sh (sound, GPU and starts.tsv of run.sh), with a fake sysfs and /dev tree."""
import os
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ENV_SH = os.path.join(HERE, "client_env.sh")


class ClientEnv(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = self.tmp.name
        self.sys = os.path.join(self.root, "sys")
        self.dev = os.path.join(self.root, "dev")
        os.makedirs(os.path.join(self.dev, "dri", "by-path"))
        os.makedirs(os.path.join(self.sys, "class", "drm"))
        os.makedirs(os.path.join(self.sys, "bus", "pci", "devices"))
        self.out = os.path.join(self.root, "out")
        os.mkdir(self.out)

    def add_gpu(self, card, addr, vendor, device, vram=None, boot=None, render=True):
        pci = os.path.join(self.sys, "devices", "pci0000:00", addr)
        os.makedirs(os.path.join(pci, "drm"))
        for name, value in (("vendor", vendor), ("device", device), ("mem_info_vram_total", vram),
                            ("boot_vga", boot)):
            if value is not None:
                with open(os.path.join(pci, name), "w") as f:
                    f.write(f"{value}\n")
        os.symlink(pci, os.path.join(self.sys, "bus", "pci", "devices", addr))
        cdir = os.path.join(self.sys, "class", "drm", card)
        os.makedirs(cdir)
        os.symlink(pci, os.path.join(cdir, "device"))
        if render:
            open(os.path.join(self.dev, "dri", "by-path", f"pci-{addr}-render"), "w").close()

    def add_machine(self):
        self.add_gpu("card0", "0000:03:00.0", "0x1002", "0x7550", vram=17095983104, boot=1)
        self.add_gpu("card1", "0000:0e:00.0", "0x1002", "0x13c0", vram=2147483648, boot=0)

    def sh(self, script, env=None):
        e = {"PATH": os.environ["PATH"], "HOME": self.root, "NAVES_SYSFS_ROOT": self.sys,
             "NAVES_DEV_ROOT": self.dev}
        e.update(env or {})
        return subprocess.run(["bash", "-c", f'. "{ENV_SH}"; {script}'], env=e, capture_output=True, text=True)

    def env_of(self, script, env=None):
        """Runs the script, then prints the environment the client would inherit."""
        r = self.sh(f"{script} >/dev/null; env", env)
        return r, dict(line.split("=", 1) for line in r.stdout.splitlines() if "=" in line)

    # --- GPU ---
    def test_the_discrete_gpu_is_picked_by_default(self):
        self.add_machine()
        r, e = self.env_of("use_game_gpu")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(e["WLR_RENDER_DRM_DEVICE"], f"{self.dev}/dri/by-path/pci-0000:03:00.0-render")
        self.assertEqual(e["MESA_VK_DEVICE_SELECT"], "1002:7550")

    def test_the_pick_does_not_depend_on_the_card_numbers(self):
        self.add_gpu("card0", "0000:0e:00.0", "0x1002", "0x13c0", vram=2147483648, boot=0)
        self.add_gpu("card1", "0000:03:00.0", "0x1002", "0x7550", vram=17095983104, boot=0)
        _, e = self.env_of("use_game_gpu")
        self.assertEqual(e["MESA_VK_DEVICE_SELECT"], "1002:7550")

    def test_without_video_memory_figures_boot_vga_decides_then_the_first_card(self):
        self.add_gpu("card0", "0000:00:02.0", "0x8086", "0x46a6", boot=0)
        self.add_gpu("card1", "0000:01:00.0", "0x10de", "0x2684", boot=1)
        _, e = self.env_of("use_game_gpu")
        self.assertEqual(e["MESA_VK_DEVICE_SELECT"], "10de:2684")
        os.remove(os.path.join(self.sys, "devices", "pci0000:00", "0000:01:00.0", "boot_vga"))
        _, e = self.env_of("use_game_gpu")
        self.assertEqual(e["MESA_VK_DEVICE_SELECT"], "8086:46a6")

    def test_a_card_without_a_render_node_is_not_picked(self):
        self.add_gpu("card0", "0000:03:00.0", "0x1002", "0x7550", vram=17095983104, render=False)
        self.add_gpu("card1", "0000:0e:00.0", "0x1002", "0x13c0", vram=2147483648)
        _, e = self.env_of("use_game_gpu")
        self.assertEqual(e["MESA_VK_DEVICE_SELECT"], "1002:13c0")

    def test_the_variable_names_the_gpu(self):
        self.add_machine()
        _, e = self.env_of("use_game_gpu", {"NAVES_GAME_GPU": "0000:0e:00.0"})
        self.assertEqual(e["WLR_RENDER_DRM_DEVICE"], f"{self.dev}/dri/by-path/pci-0000:0e:00.0-render")
        self.assertEqual(e["MESA_VK_DEVICE_SELECT"], "1002:13c0")

    def test_an_address_without_a_render_node_fails_clearly(self):
        self.add_machine()
        r = self.sh("use_game_gpu", {"NAVES_GAME_GPU": "0000:99:00.0"})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no render node for the GPU 0000:99:00.0", r.stderr)

    def test_no_gpu_at_all_fails_clearly(self):
        r = self.sh("use_game_gpu")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("NAVES_GAME_GPU", r.stderr)

    # --- audio ---
    def test_audio_is_off_by_default(self):
        r, e = self.env_of("use_game_audio", {"NAVES_GAME_SINK": "my-sink"})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(e["WINEDLLOVERRIDES"], "winepulse.drv,winealsa.drv=d")
        self.assertNotIn("PULSE_SINK", e)

    def test_an_existing_override_is_extended_not_replaced(self):
        _, e = self.env_of("use_game_audio", {"WINEDLLOVERRIDES": "mscoree=d"})
        self.assertEqual(e["WINEDLLOVERRIDES"], "mscoree=d;winepulse.drv,winealsa.drv=d")

    def test_audio_on_keeps_the_sink_way_and_touches_no_override(self):
        stub = os.path.join(self.root, "bin")
        os.mkdir(stub)
        with open(os.path.join(stub, "pw-dump"), "w") as f:
            f.write("#!/bin/sh\necho '[]'\n")
        os.chmod(os.path.join(stub, "pw-dump"), 0o755)
        path = stub + ":" + os.environ["PATH"]
        r, e = self.env_of("use_game_audio", {"PATH": path, "NAVES_GAME_AUDIO": "on", "NAVES_GAME_SINK": "my-sink",
                                              "WINEDLLOVERRIDES": "mscoree=d"})
        self.assertEqual(e["WINEDLLOVERRIDES"], "mscoree=d")
        self.assertEqual(e["PULSE_SINK"], "my-sink")
        r, e = self.env_of("use_game_audio", {"PATH": path, "NAVES_GAME_AUDIO": "on"})
        self.assertNotIn("WINEDLLOVERRIDES", e)
        self.assertNotIn("PULSE_SINK", e)

    def test_a_bad_audio_mode_is_refused(self):
        r = self.sh("use_game_audio", {"NAVES_GAME_AUDIO": "loud"})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("must be off or on", r.stderr)

    # --- starts.tsv ---
    def lines(self):
        with open(os.path.join(self.out, "starts.tsv")) as f:
            return [line.rstrip("\n").split("\t") for line in f]

    def test_every_start_appends_one_line(self):
        self.add_machine()
        self.sh(f'use_game_gpu >/dev/null; use_game_audio >/dev/null; record_start "{self.out}" connected; '
                f'record_start "{self.out}" timeout')
        rows = self.lines()
        self.assertEqual(len(rows), 2)
        self.assertRegex(rows[0][0], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")
        self.assertEqual(rows[0][1:], ["off", "0000:03:00.0", "connected", ""])
        self.assertEqual(rows[1][3], "timeout")

    def test_a_crash_names_the_last_lines_of_the_log(self):
        log = os.path.join(self.root, "game.log")
        with open(log, "w") as f:
            f.write("a\nb\tc\nmalloc(): corrupted top size\n")
        self.sh(f'GAME_AUDIO=on GAME_GPU=0000:0e:00.0; record_start "{self.out}" crashed "{log}"')
        row = self.lines()[0]
        self.assertEqual(row[1:4], ["on", "0000:0e:00.0", "crashed"])
        self.assertIn("malloc(): corrupted top size", row[4])
        self.assertIn(log, row[4])

    def test_the_start_time_and_the_newest_crash_log_are_recorded(self):
        prof = os.path.join(self.root, "prof")
        os.mkdir(prof)
        old = os.path.join(prof, "crash_old.log")
        new = os.path.join(prof, "crash_new.log")
        for p, mtime in ((old, 1000), (new, 5000)):
            open(p, "w").close()
            os.utime(p, (mtime, mtime))
        self.sh(f'record_start "{self.out}" crashed "" 3000 "{prof}"; record_start "{self.out}" connected "" 3000 "{prof}"')
        rows = self.lines()
        self.assertEqual(rows[0][0], "1970-01-01T00:50:00Z")
        self.assertIn(f"[newest: {new}]", rows[0][4])
        self.assertNotIn(old, rows[0][4])
        self.assertEqual(rows[1][4], "")

    def wait(self, *flags):
        return self.sh("classify_wait " + " ".join(map(str, flags))).stdout.strip()

    def test_the_wait_decides_the_outcome(self):
        # connected kicked seen alive sway
        self.assertEqual(self.wait(1, 0, 1, 1, 1), "connected")
        self.assertEqual(self.wait(0, 1, 1, 1, 1), "kicked")
        self.assertEqual(self.wait(0, 0, 1, 0, 1), "crashed")
        self.assertEqual(self.wait(0, 0, 0, 0, 0), "failed_to_start")
        self.assertEqual(self.wait(0, 0, 0, 0, 1), "")  # client not up yet: keep waiting
        self.assertEqual(self.wait(0, 0, 1, 1, 1), "")  # up, not connected: keep waiting (timeout at the end)

    def test_a_connected_start_whose_run_failed_and_client_is_gone_crashed(self):
        def final(*a):
            return self.sh("final_outcome " + " ".join(map(str, a))).stdout.strip()
        self.assertEqual(final("connected", 0, 0), "connected")
        self.assertEqual(final("connected", 1, 1), "connected")
        self.assertEqual(final("connected", 1, 0), "crashed")
        for o in ("kicked", "timeout", "failed_to_start", "crashed"):
            self.assertEqual(final(o, 1, 0), o)


if __name__ == "__main__":
    unittest.main()
