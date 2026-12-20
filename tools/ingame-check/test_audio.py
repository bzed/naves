# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of audio.sh (the game's sound output of run.sh), with stub pw-dump, pw-cli, systemctl and pactl on PATH."""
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
        for name, body in (("pw-dump", PW_DUMP), ("pw-cli", LOGGER), ("systemctl", LOGGER),
                           ("pactl", LOGGER)):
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

    def run_audio(self, graph, env=None, path=None):
        with open(os.path.join(self.dir, "graph.json"), "w") as f:
            f.write(graph if isinstance(graph, str) else json.dumps(graph))
        e = {"PATH": path or (self.dir + ":" + os.environ["PATH"]), "STUB_DIR": self.dir, "HOME": self.dir}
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

    def test_a_clean_graph_makes_no_call_and_says_nothing(self):
        out, calls = self.run_audio([node(12, "alsa_output.x")])
        self.assertEqual(calls, [])
        self.assertEqual(out.stderr, "")

    def test_each_destroyed_sink_is_reported(self):
        out, _ = self.run_audio([node(10, f"naves-ingame-check-{self.dead}")])
        self.assertIn(f"destroyed the orphaned sink naves-ingame-check-{self.dead} (node 10)", out.stderr)

    def test_a_failed_destroy_is_reported_and_the_rest_goes_on(self):
        with open(os.path.join(self.dir, "pw-cli"), "w") as f:
            f.write('#!/bin/sh\necho "pw-cli $*" >> "$STUB_DIR/calls.log"\n[ "$2" != 10 ]\n')
        out, calls = self.run_audio([node(10, f"naves-ingame-check-{self.dead}"),
                                     node(11, f"naves-ingame-check-{self.dead}")])
        self.assertEqual(calls, ["pw-cli destroy 10", "pw-cli destroy 11"])
        self.assertIn("could not destroy the orphaned sink", out.stderr)
        self.assertIn("(node 11)", out.stderr)

    def test_missing_tools_are_reported_and_nothing_is_called(self):
        bin_dir = os.path.join(self.dir, "bin")
        os.mkdir(bin_dir)
        for tool in ("python3", "bash"):
            os.symlink(subprocess.run(["which", tool], capture_output=True, text=True).stdout.strip(),
                       os.path.join(bin_dir, tool))
        out, calls = self.run_audio([node(10, f"naves-ingame-check-{self.dead}")], path=bin_dir)
        self.assertEqual(calls, [])
        self.assertIn("pw-dump or pw-cli not found", out.stderr)

    def test_empty_or_malformed_output_is_reported_and_nothing_is_destroyed(self):
        for text in ("", "not json", "{}"):
            with self.subTest(text=text):
                out, calls = self.run_audio(text)
                self.assertEqual(calls, [])
                self.assertIn("gave no usable output", out.stderr)

    def test_a_bad_object_does_not_hide_the_good_ones(self):
        graph = [{"id": 1, "type": "PipeWire:Interface:Node", "info": {"props": None}},
                 {"id": 2, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": 5}}},
                 {"id": 3, "type": "PipeWire:Interface:Node", "info": None},
                 "text", None,
                 {"id": 4, "type": "PipeWire:Interface:Port",
                  "info": {"props": {"node.name": f"naves-ingame-check-{self.dead}"}}},
                 node(10, f"naves-ingame-check-{self.dead}")]
        _, calls = self.run_audio(graph)
        self.assertEqual(calls, ["pw-cli destroy 10"])

    def test_the_game_sink_is_used_only_when_asked_for(self):
        out, _ = self.run_audio([])
        self.assertIn("PULSE_SINK=unset", out.stdout)
        out, _ = self.run_audio([node(7, "my-sink")], {"NAVES_GAME_SINK": "my-sink"})
        self.assertIn("PULSE_SINK=my-sink", out.stdout)
        self.assertEqual(out.stderr, "")

    def test_a_game_sink_that_does_not_exist_is_warned_about(self):
        out, _ = self.run_audio([node(7, "other")], {"NAVES_GAME_SINK": "my-sink"})
        self.assertIn("no sink named my-sink exists", out.stderr)


if __name__ == "__main__":
    unittest.main()
