#!/usr/bin/env python3
"""Time five fresh screen workflows on the release CLI. Run from any directory.

    cargo build --release --locked --manifest-path desktop/Cargo.toml
    python3 desktop/tests/replay_benchmark.py

The fixture covers 250 synthetic weekday sessions. The second case prepends 20
history days to the same 250 targets. Both use a temporary, keyless workspace.
The process timer includes launch, plan validation, SQLite writes and terminal
completion. Reading and checking each artifact happens outside the timed region.
"""
import argparse
import csv
import hashlib
import io
import json
import os
import platform
import plistlib
import statistics
import subprocess
import tempfile
import time
from datetime import date, timedelta
from pathlib import Path


SECURITIES = 100
TARGET_DAYS = 250
LOOKBACK = 20
RUNS = 5
RULES = {"n": LOOKBACK, "m": 5, "k": 2.0}


def command(*argv):
    return subprocess.check_output(argv, text=True).strip()


def machine(directory):
    device = command("df", "-P", str(directory)).splitlines()[-1].split()[0]
    disk = plistlib.loads(subprocess.check_output(["/usr/sbin/diskutil", "info", "-plist", device]))
    return {
        "model": command("sysctl", "-n", "hw.model"),
        "cpu": command("sysctl", "-n", "machdep.cpu.brand_string"),
        "ram_gib": int(command("sysctl", "-n", "hw.memsize")) // 2**30,
        "macos": platform.mac_ver()[0],
        "build": command("sw_vers", "-buildVersion"),
        "storage": {key: disk.get(key) for key in ("SolidState", "Internal", "FilesystemType", "BusProtocol")},
    }


def fixture(prehistory):
    days = []
    day = date(2026, 11, 20)
    while len(days) < TARGET_DAYS + prehistory:
        if day.weekday() < 5:
            days.append(day.isoformat())
        day -= timedelta(days=1)
    days.reverse()
    symbols = [f"{600000 + i:06}.SH" for i in range(SECURITIES)]
    text = io.StringIO(newline="")
    writer = csv.writer(text, lineterminator="\n")
    writer.writerow(["symbol", "date", "high", "close", "volume"])
    for i, symbol in enumerate(symbols):
        for offset, day in enumerate(days, start=-prehistory):
            pulse = (offset + i) % 23 == 0
            cents = 2000 + 25 * i + 3 * offset + (35 if pulse else offset % 7)
            volume = 280000 if pulse else 100000 + (offset + i) % 9 * 100
            writer.writerow([symbol, day, f"{(cents + 4) / 100:.2f}", f"{cents / 100:.2f}", volume])
    return days, symbols, text.getvalue()


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


class Lab:
    def __init__(self, binary, workspace):
        self.argv = ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)", str(binary), "--lab"]
        self.env = {"PATH": os.defpath, "AF_DESKTOP_HOME": str(workspace)}

    def raw(self, op, **fields):
        process = subprocess.run(
            self.argv, env=self.env, input=json.dumps({"op": op, **fields}).encode(),
            capture_output=True, timeout=120,
        )
        if process.returncode:
            raise RuntimeError(f"{op}: {process.stderr.decode(errors='replace')}")
        return process.stdout

    def call(self, op, **fields):
        return json.loads(self.raw(op, **fields))


def verify_artifact(content, days, symbols, prehistory):
    artifact = json.loads(content)
    first_valid = LOOKBACK - prehistory
    expected_valid = (TARGET_DAYS - first_valid) * SECURITIES
    require(artifact["coverage"] == {
        "total": TARGET_DAYS * SECURITIES, "valid": expected_valid,
        "short": first_valid * SECURITIES, "suspended": 0, "gap": 0,
    }, "Coverage differs from the generated calendar")
    require(artifact["rules"] == RULES and artifact["symbols"] == symbols, "Frozen rules or ordered pool changed")
    require([row["date"] for row in artifact["days"]] == days[prehistory:], "Target calendar differs")
    total_hits = 0
    for t, daily in enumerate(artifact["days"]):
        require([row["symbol"] for row in daily["rows"]] == symbols, "Incomplete daily evidence")
        expected = ["short" if t < first_valid else "hit" if (t + i) % 23 == 0 else "miss" for i in range(SECURITIES)]
        require([row["status"] for row in daily["rows"]] == expected, f"Incorrect signal on {daily['date']}")
        require(daily["hits"] == expected.count("hit"), "Signal count differs from daily members")
        total_hits += daily["hits"]
    return expected_valid, total_hits


def benchmark(lab, prehistory):
    days, symbols, text = fixture(prehistory)
    args = {
        "name": f"年度基准 +{prehistory} 日前史", "filename": f"benchmark-100x{len(days)}.csv", "csv": text,
        "calendar": "explicit", "calendar_days": days, "price_unit": "yuan", "volume_unit": "shares", "adjust": "none",
    }
    imported = lab.call("data.import.confirm", **args)
    require(imported["coverage"]["records"] == SECURITIES * len(days), "Import size changed")
    require(imported["digest"] == hashlib.sha256(text.encode()).hexdigest(), "Import digest differs")
    active = lab.call("data.state")["active"]
    context = {key: active[key] for key in ("dataset", "pool", "strategy")}
    context.update(start=days[prehistory], end=days[-1], coverage="partial")
    plan = lab.call("engine.template", kind="screen", context=context)
    runs = []
    checksum = None
    for i in range(RUNS):
        start = time.perf_counter_ns()
        submitted = lab.call("engine.run", plan=plan, project=active["id"], origin="manual")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        run_id = submitted["id"]
        run = lab.call("engine.get", id=run_id)
        require(not submitted.get("deduplicated") and run["parent"] is None and run["attempt"] == 1, "Run reused")
        require(run_id not in [r["id"] for r in runs], "Duplicate run ID")
        require(run["status"] == ("success" if prehistory else "partial"), f"Unexpected terminal status {run['status']}")
        require([s["tool"] for s in run["steps"]] == ["load", "check", "replay"], "Incorrect graph")
        for step in run["steps"]:
            require(step["status"] == "success" and step["artifact"] and step["reused_from"] is None,
                    f"Missing execution evidence for {step['tool']}")
        content = lab.raw("engine.artifact", id=run_id, node="replay")
        valid, hits = verify_artifact(content, days, symbols, prehistory)
        current = hashlib.sha256(content).hexdigest()
        require(checksum is None or checksum == current, "Immutable replay changed between runs")
        checksum = current
        runs.append({
            "id": run_id, "wall_ms": round(elapsed, 2), "status": run["status"],
            "node_ms": {s["tool"]: s["elapsed_ms"] for s in run["steps"]},
            "reused_steps": 0, "process_cache": "fresh",
            "filesystem_cache": "post-import, uncontrolled" if not i else "repeat, uncontrolled",
        })
    median = statistics.median(r["wall_ms"] for r in runs)
    require(median < 5000, f"Median screen time exceeded 5 seconds: {median} ms")
    return {
        "input_rows": len(days) * SECURITIES, "prehistory_days": prehistory, "target_days": TARGET_DAYS,
        "target_range": [context["start"], context["end"]], "rules": RULES, "context": context,
        "csv_sha256": imported["digest"], "valid_security_days": valid, "signal_count": hits,
        "artifact_sha256": checksum, "runs": runs, "median_wall_ms": median,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path(__file__).resolve().parents[1] / "target/release/af-desktop")
    args = parser.parse_args()
    binary = args.binary.resolve()
    require(binary.is_file(), f"Build the release executable first: {binary}")
    require(platform.system() == "Darwin", "This benchmark targets the macOS desktop executable")
    with tempfile.TemporaryDirectory(prefix="af-replay-benchmark-") as tmp:
        root = Path(tmp)
        results = {
            "machine": machine(root), "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
            "network": "denied by macOS sandbox", "clock": "CLI wall time through terminal status",
            "cache_policy": "Fresh process/SQLite handles per invocation, no engine artifact reuse. OS disk caches are not purged.",
            "cases": [benchmark(Lab(binary, root / f"history-{n}"), n) for n in (0, LOOKBACK)],
        }
        print(json.dumps(results, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
