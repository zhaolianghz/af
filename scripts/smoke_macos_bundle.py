"""Cold start the application from a read-only DMG using an empty, offline profile."""

import os
from pathlib import Path
import plistlib
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory


WINDOW_CHECK = """
import Cocoa
let pid = Int32(CommandLine.arguments[1])!
let deadline = Date().addingTimeInterval(40)
repeat {
    let rows = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements],
                                         kCGNullWindowID) as? [[String: Any]] ?? []
    if rows.contains(where: {
        ($0[kCGWindowOwnerPID as String] as? Int32) == pid &&
        ($0[kCGWindowLayer as String] as? Int) == 0 &&
        (($0[kCGWindowBounds as String] as? [String: Any])?["Width"] as? Double ?? 0) >= 800
    }) { exit(0) }
    if kill(pid, 0) != 0 { exit(2) }
    Thread.sleep(forTimeInterval: 0.2)
} while Date() < deadline
exit(1)
"""


def smoke(image, root):
    mount = root / "mounted"
    mount.mkdir()
    subprocess.run(["hdiutil", "attach", "-readonly", "-nobrowse", "-mountpoint",
                    mount, image], check=True)
    app = root / "AF Selector.app"
    try:
        subprocess.run(["ditto", mount / app.name, app], check=True)
    finally:
        subprocess.run(["hdiutil", "detach", mount], check=True)

    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    binary = app / "Contents/MacOS" / info["CFBundleExecutable"]
    profile = root / "profile"
    env = {k: os.environ[k] for k in ("HOME", "PATH", "TMPDIR", "LANG") if k in os.environ}
    env["AF_DESKTOP_HOME"] = str(profile)
    policy = '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))'
    app_process = subprocess.Popen(["/usr/bin/sandbox-exec", "-p", policy, binary], env=env)
    try:
        subprocess.run(["swift", "-", str(app_process.pid)], input=WINDOW_CHECK,
                       text=True, check=True, timeout=120)
        for name in ("workbench", "market"):
            with sqlite3.connect(f"file:{profile}/{name}.sqlite?mode=ro", uri=True) as db:
                if db.execute("PRAGMA quick_check").fetchone() != ("ok",):
                    raise RuntimeError(f"{name} database failed its integrity check")
        if app_process.poll() is not None:
            raise RuntimeError("Desktop client exited during startup")
    finally:
        if app_process.poll() is None:
            app_process.terminate()
        try:
            app_process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            app_process.kill()
            app_process.wait()
    print(f"Verified offline cold start from {image.name}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: python3 scripts/smoke_macos_bundle.py <macOS disk image>")
    with TemporaryDirectory(prefix="af-bundle-smoke-") as scratch:
        smoke(Path(sys.argv[1]).resolve(), Path(scratch))
