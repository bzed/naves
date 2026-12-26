# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of traps.sh (the trap setup of run.sh) on a small script: signals that come fast must never lose the
cleanup or run it twice. Whether a signal hits a gap is chance, so there are many rounds; with a sound setup every
round passes."""
import itertools
import os
import random
import signal
import subprocess
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = r'''set -euo pipefail
. "$1/traps.sh"
LOG=$2
cleanup() {
  trap - EXIT
  set +e
  echo begin >>"$LOG"
  sleep 0.01
  echo "end $1" >>"$LOG"
  exit "$1"
}
set_cleanup_traps
echo ready
if [ "$3" = wait ]; then
  for ((i = 0; i < 2000000; i++)); do :; done
  exit 7
fi
echo ending
'''
SIGNALS = (signal.SIGHUP, signal.SIGINT, signal.SIGTERM)


def children_heed_signals(test):
    """A signal that is ignored when a shell starts cannot be trapped in it, and tests started with `&` from a script
    inherit SIGINT like that (with nohup SIGHUP). A handler that does nothing is the same for this process, and its
    children start with the default."""
    for sig in SIGNALS:
        if signal.getsignal(sig) == signal.SIG_IGN:
            signal.signal(sig, lambda *_: None)
            test.addCleanup(signal.signal, sig, signal.SIG_IGN)


class Traps(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.log = os.path.join(tmp.name, "log")
        self.random = random.Random(7)
        children_heed_signals(self)

    def round(self, mode, sends):
        """Starts the script, sends the signals at their delays once it says it is at the point, returns what the
        cleanup wrote."""
        open(self.log, "w").close()
        with subprocess.Popen(["bash", "-c", SCRIPT, "t", HERE, self.log, mode], stdout=subprocess.PIPE) as p:
            want = b"ready\n" if mode == "wait" else b"ending\n"
            while (line := p.stdout.readline()) not in (want, b""):
                pass
            for delay, sig in sends:
                end = time.perf_counter() + delay
                while time.perf_counter() < end:
                    pass
                os.kill(p.pid, sig)  # not send_signal: it looks at the process first, which takes time
            p.wait(timeout=60)
        with open(self.log) as f:
            return f.read().split("\n")

    def assert_once(self, log, what):
        self.assertEqual([line.split()[0] for line in log if line], ["begin", "end"], what)

    def test_two_signals_close_together_clean_up_once(self):
        pairs = list(itertools.product(SIGNALS, SIGNALS))
        for n in range(450):
            first, second = pairs[n % len(pairs)]
            gap = self.random.uniform(0, 0.0005)
            log = self.round("wait", [(0, first), (gap, second)])
            self.assert_once(log, f"round {n}: {first.name}, {second.name} {gap * 1000:.2f} ms later")

    def test_a_signal_as_a_normal_end_cleans_up_cleans_up_once(self):
        for n in range(900):
            sig = SIGNALS[n % len(SIGNALS)]
            delay = self.random.uniform(0, 0.0001)
            log = self.round("end", [(delay, sig)])
            self.assert_once(log, f"round {n}: {sig.name} {delay * 1000:.3f} ms after the last line")

    def test_one_signal_keeps_its_exit_status(self):
        for sig, status in ((signal.SIGHUP, 129), (signal.SIGINT, 130), (signal.SIGTERM, 143)):
            self.assertIn(f"end {status}", self.round("wait", [(0, sig)]))


if __name__ == "__main__":
    unittest.main()
