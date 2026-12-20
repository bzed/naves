# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of audio.sh (the game's sound output of run.sh), with stub pw-dump, pw-cli and wpctl on PATH."""
import json
import os
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
AUDIO = os.path.join(HERE, "audio.sh")

PW_DUMP = """#!/bin/sh
cat "$STUB_DIR/graph.json"
"""
LOGGER = """#!/bin/sh
echo "$(basename "$0") $*" >> "$STUB_DIR/calls.log"
"""


def node(i, name):
    return {"id": i, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": name}}}


class Audio(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = self.tmp.name
        for name, body in (("pw-dump", PW_DUMP), ("pw-cli", LOGGER), ("wpctl", LOGGER),
                           ("systemctl", LOGGER), ("pactl", LOGGER)):
            path = os.path.join(self.dir, name)
            with open(path, "w") as f:
                f.write(body)
            os.chmod(path, 0o755)
        self.live = subprocess.Popen(["sleep", "60"])
        self.addCleanup(self.live.wait)
        self.addCleanup(self.live.kill)
        dead = subprocess.Popen(["true"])
        dead.wait()
        self.dead = dead.pid

    def run_audio(self, graph, env=None):
        with open(os.path.join(self.dir, "graph.json"), "w") as f:
            json.dump(graph, f)
        e = {"PATH": self.dir + ":" + os.environ["PATH"], "STUB_DIR": self.dir, "HOME": self.dir}
        e.update(env or {})
        script = f'. "{AUDIO}"; clear_orphan_sinks; use_game_sink; echo "PULSE_SINK=${{PULSE_SINK-unset}}"'
        out = subprocess.run(["bash", "-c", script], env=e, capture_output=True, text=True, check=True)
        try:
            with open(os.path.join(self.dir, "calls.log")) as f:
                calls = f.read().splitlines()
        except FileNotFoundError:
            calls = []
        return out, calls

    def test_only_sinks_of_dead_runs_are_destroyed(self):
        graph = [node(10, f"naves-ingame-check-{self.dead}"),
                 node(11, f"naves-ingame-check-{self.live.pid}"),
                 node(12, "alsa_output.pci-0000_00_1f.3.analog-stereo"),
                 node(13, f"naves-ingame-check-{self.dead}-x"),
                 node(14, "naves-ingame-check-")]
        _, calls = self.run_audio(graph)
        self.assertEqual(calls, ["pw-cli destroy 10"])

    def test_no_sink_is_created_and_nothing_is_restarted(self):
        _, calls = self.run_audio([node(12, "alsa_output.x")])
        self.assertEqual(calls, [])
        with open(AUDIO) as f:
            text = "".join(l for l in f if not l.lstrip().startswith("#"))
        for word in ("create-node", "wireplumber", "pipewire.service", "set-default"):
            self.assertNotIn(word, text)

    def test_the_game_sink_is_used_only_when_asked_for(self):
        out, _ = self.run_audio([])
        self.assertIn("PULSE_SINK=unset", out.stdout)
        out, _ = self.run_audio([], {"NAVES_GAME_SINK": "my-sink"})
        self.assertIn("PULSE_SINK=my-sink", out.stdout)


if __name__ == "__main__":
    unittest.main()
