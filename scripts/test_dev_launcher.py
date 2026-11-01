"""Exercise the real launcher with disposable services, terminals, and TCP ports.

Run with: python3 scripts/test_dev_launcher.py
No exchange connections or production data are used.
"""

import fcntl
import os
from pathlib import Path
import pty
import shutil
import signal
import socket
import subprocess
import tempfile
import termios
import time
import unittest


SERVICE = r'''#!/usr/bin/env python3
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import time

root = Path(os.environ["FIXTURE_DIR"])
role = sys.argv[1]
mode = os.environ.get("FIXTURE_MODE", "normal")
if role == "cargo":
    if mode == "build_failure":
        sys.exit(1)
    if mode != "building":
        sys.exit(0)
    role = "build"
if role == "npm":
    subprocess.Popen([sys.executable, __file__, "frontend"])
    (root / "npm.pid").write_text(str(os.getpid()))
    while True:
        time.sleep(0.05)

# Match background executables that inherit SIGINT ignored from the shell.
signal.signal(signal.SIGINT, signal.SIG_IGN)
def stop(signum, frame):
    time.sleep(0.3)
    (root / (role + ".stopped")).write_text(str(signum))
    sys.exit(0)
signal.signal(signal.SIGTERM, signal.SIG_IGN if mode == "stubborn" and role == "frontend" else stop)
listeners = []
ports = os.environ["BACKEND_PORTS"].split(",") if role == "backend" else [os.environ["FRONTEND_PORT"]]
if role != "build":
    for port in ports:
        listener = socket.socket()
        listener.bind(("127.0.0.1", int(port)))
        listener.listen()
        listeners.append(listener)
(root / (role + ".pid")).write_text(str(os.getpid()))
while True:
    time.sleep(0.05)
'''


def attach_terminal():
    os.setsid()
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


class LauncherTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="launcher-test-")
        self.root = Path(self.temp.name)
        for directory in ["scripts", "backend", "frontend/node_modules", "target/release", "bin"]:
            (self.root / directory).mkdir(parents=True)
        shutil.copyfile(Path(__file__).with_name("dev.sh"), self.root / "scripts/dev.sh")
        service = self.root / "service.py"
        service.write_text(SERVICE)
        service.chmod(0o755)
        for path, role in [("bin/cargo", "cargo"), ("bin/npm", "npm"), ("target/release/backend", "backend")]:
            executable = self.root / path
            executable.write_text(f'#!/bin/bash\nexec "{service}" {role}\n')
            executable.chmod(0o755)
        # Reserve distinct ephemeral ports before handing them to the fixtures.
        reservations = [socket.socket() for _ in range(4)]
        for listener in reservations:
            listener.bind(("127.0.0.1", 0))
        self.ports = [listener.getsockname()[1] for listener in reservations]
        for listener in reservations:
            listener.close()
        api, ws, metrics, frontend = self.ports
        (self.root / "backend/config.toml").write_text(
            f'[server]\nhost = "127.0.0.1"\nport = {api}\nws_port = {ws}\n'
            f'[monitoring]\nmetrics_enabled = true\nmetrics_port = {metrics}\n'
        )
        self.env = dict(os.environ, PATH=f'{self.root / "bin"}:{os.environ["PATH"]}',
                        CONFIG_PATH=str(self.root / "backend/config.toml"),
                        FIXTURE_DIR=str(self.root), BACKEND_PORTS=f"{api},{ws},{metrics}",
                        FRONTEND_PORT=str(frontend), BACKEND_PROFILE="release")
        self.master = None
        self.process = None
        self.log = (self.root / "launcher.log").open("w+")

    def start(self, mode="normal"):
        self.env["FIXTURE_MODE"] = mode
        self.master, slave = pty.openpty()
        try:
            self.process = subprocess.Popen(
                ["bash", str(self.root / "scripts/dev.sh")], env=self.env,
                stdin=slave, stdout=self.log, stderr=subprocess.STDOUT,
                preexec_fn=attach_terminal,
            )
        finally:
            os.close(slave)

    def await_file(self, name):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            path = self.root / name
            if path.exists() and path.stat().st_size:
                return path.read_text()
            time.sleep(0.02)
        self.fail(f"Missing {name}: {(self.root / 'launcher.log').read_text()}")

    def ready(self):
        self.await_file("backend.pid")
        self.await_file("npm.pid")
        self.await_file("frontend.pid")

    def assert_stopped(self, expected):
        self.assertEqual(self.process.wait(timeout=15), expected)
        for port in self.ports:
            with socket.socket() as listener:
                listener.bind(("127.0.0.1", port))
        for path in self.root.glob("*.pid"):
            stat = Path(f"/proc/{path.read_text()}/stat")
            if stat.exists():
                self.assertEqual(stat.read_text().split(") ", 1)[1][0], "Z", f"Still running: {path.name}")

    def test_ctrl_c_flushes_services_and_releases_ports(self):
        self.start()
        self.ready()
        os.write(self.master, b"\x03")
        self.assert_stopped(130)
        for role in ["backend", "frontend"]:
            self.assertEqual(self.await_file(role + ".stopped"), str(signal.SIGTERM))

    def test_closing_terminal_releases_ports(self):
        self.start()
        self.ready()
        os.close(self.master)
        self.master = None
        self.assert_stopped(129)
        self.await_file("backend.stopped")

    def test_repeated_ctrl_c_does_not_interrupt_cleanup(self):
        self.start()
        self.ready()
        os.write(self.master, b"\x03")
        time.sleep(0.1)
        os.write(self.master, b"\x03")
        self.assert_stopped(130)
        self.await_file("backend.stopped")

    def test_surviving_child_is_killed_after_wrapper_exits(self):
        self.start("stubborn")
        self.ready()
        os.kill(int(self.await_file("npm.pid")), signal.SIGTERM)
        self.assert_stopped(143)
        self.assertIn("Forcing remaining processes", (self.root / "launcher.log").read_text())

    def test_ctrl_c_during_build_stops_build_and_frontend(self):
        self.start("building")
        self.await_file("build.pid")
        self.await_file("frontend.pid")
        os.write(self.master, b"\x03")
        self.assert_stopped(130)
        self.assertFalse((self.root / "backend.pid").exists())

    def test_failed_build_does_not_start_old_backend(self):
        self.start("build_failure")
        self.assert_stopped(1)
        self.assertFalse((self.root / "backend.pid").exists())

    def tearDown(self):
        # Also clean fixtures if testing a broken launcher leaves orphans.
        for path in self.root.glob("*.pid"):
            try:
                os.kill(int(path.read_text()), signal.SIGKILL)
            except ProcessLookupError:
                pass
        if self.process is not None and self.process.poll() is None:
            os.killpg(self.process.pid, signal.SIGKILL)
            self.process.wait()
        if self.master is not None:
            os.close(self.master)
        self.log.close()
        self.temp.cleanup()


if __name__ == "__main__":
    unittest.main(verbosity=2)
