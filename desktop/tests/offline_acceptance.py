"""Exercise the packaged research dispatcher from an empty, network-denied macOS workspace."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from copy import deepcopy
import csv
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

DESKTOP = Path(__file__).resolve().parents[1]
DENY_NETWORK = ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)"]


def verify(binary, store):
    env = {"PATH": os.defpath, "AF_DESKTOP_HOME": str(store), "LC_CTYPE": "UTF-8"}
    probe = (
        "import socket,errno\ns=socket.socket()\ntry:s.bind(('127.0.0.1',0))\n"
        "except OSError as e:assert e.errno in (errno.EPERM,errno.EACCES)\n"
        "else:raise RuntimeError('network denial was not applied')"
    )
    subprocess.run([*DENY_NETWORK, sys.executable, "-c", probe], check=True, env=env)

    def invoke(op, *, expect_error=False, **params):
        process = subprocess.run([*DENY_NETWORK, str(binary), "--lab"], env=env,
                                 input=json.dumps(dict(op=op, **params)), capture_output=True,
                                 text=True, timeout=60)
        if expect_error:
            assert process.returncode, op
            return process.stderr
        if process.returncode:
            raise AssertionError(f"{op}: {process.stderr}")
        return json.loads(process.stdout)

    active = invoke("data.state")
    project = active["active"]["id"]
    dataset = active["datasets"][0]
    days = dataset["days"]
    assert dataset["source"] == "sample" and len(days) >= 60 and len(dataset["symbols"]) == 3
    ctx = {k: active["active"][k] for k in ("dataset", "pool", "strategy")}
    ctx.update(start=days[-20], end=days[-1], coverage="partial")
    session = invoke("chat.create", project=project, name="盘后研究")["id"]

    def ask(text, **kwargs):
        return invoke("chat.ask", id=session, context=ctx, text=text, **kwargs)

    def run_chat(proposal):
        rid = invoke("chat.execute", id=session, message=proposal["id"])["id"]
        run = invoke("engine.get", id=rid)
        assert run["status"] == "success", run.get("error")
        assert run["session"] == session and run["origin"] == "chat"
        for step in run["steps"]:
            assert step["status"] == "success" and step["finished_at"] and step["artifact"]
        return rid

    def artifact(rid, node):
        return invoke("engine.artifact", id=rid, node=node)

    def latest_message():
        return invoke("chat.get", id=session)["messages"][-1]

    first = ask("用这个股票池回放最近 20 个交易日，解释最后一天的入选结果")
    assert [n["tool"] for n in first["plan"]["nodes"]] == ["load", "check", "replay", "explain"]
    rid = run_chat(first)
    timeline = artifact(rid, "replay")
    assert len(timeline["days"]) == 20
    last = timeline["days"][-1]
    assert (last["date"], last["valid"], last["hits"]) == (days[-1], 3, 1)
    hit = next(r for r in last["rows"] if r["status"] == "hit")
    assert hit["symbol"] == "600001.SH" and hit["close"] > hit["previous_high"]
    assert hit["volume"] >= 2 * hit["average_volume"] and hit["previous_date"] == days[-2]
    explained = artifact(rid, "explain")
    assert [r["symbol"] for r in explained["rows"]] == [hit["symbol"]]
    evidence = latest_message()["evidence"]
    assert evidence["run"] == rid and evidence["symbol"] == hit["symbol"]
    ask_prev = ask("上一个交易日它为什么没入选")
    prev = run_chat(ask_prev)
    prev_out = artifact(prev, "explain")
    assert prev_out["date"] == days[-2] and prev_out["rows"][0]["status"] == "miss"
    assert any(not c["passed"] for c in prev_out["rows"][0]["conditions"])
    assert latest_message()["evidence"]["date"] == days[-2]

    compare = ask("把量比门槛从 2 改成 1.5，和上一版比一下", reference_run=rid)
    crid = run_chat(compare)
    difference = artifact(crid, "compare")
    assert difference["totals"]["added"] > 0 and difference["totals"]["removed"] == 0
    assert difference["days"][-1]["added"] == ["000001.SZ"]
    assert artifact(crid, "replay")["days"] == timeline["days"]
    latest_message()
    answer = ask("哪些股票新增？")
    assert "000001.SZ" in answer["text"] and "实测量比" in answer["text"]
    assert answer["evidence"]["run"] == crid and "plan" not in answer
    outside = ask("2026-11-21 哪些股票新增？", reference_run=crid)
    assert outside.get("needs") == "date" and "plan" not in outside
    repeated = ask(days[-1], reference_run=crid)
    assert "000001.SZ" in repeated["text"] and repeated["evidence"]["run"] == crid

    # Visual node order can change while the typed ports keep identifying sides A and B.
    reordered = deepcopy(compare["plan"])
    reordered["nodes"].reverse()
    reordered_run = invoke("engine.run", project=project, plan=reordered)["id"]
    explain_change = ask("000001.SZ 为什么新增？", reference_run=reordered_run,
                         reference_node="compare", date=days[-1], symbol="000001.SZ")
    change_id = run_chat(explain_change)
    change_row = artifact(change_id, "explain")["rows"][0]
    assert (change_row["a"]["status"], change_row["b"]["status"]) == ("miss", "hit")
    assert (change_row["a"]["rules"]["k"], change_row["b"]["rules"]["k"]) == (2, 1.5)
    explicit_b = run_chat(ask("解释这只股票", reference_run=crid,
                              reference_node="replay_b", date=days[-1], symbol="000001.SZ"))
    assert latest_message()["evidence"]["context"]["strategy"] == artifact(crid, "replay_b")["context"]["strategy"]
    assert artifact(explicit_b, "explain")["rows"][0]["status"] == "hit"

    ambiguous = ask("解释 600001.SH 和 000001.SZ 的判定", reference_run=rid)
    assert ambiguous["needs"] == "symbol"
    clarified = ask("000001.SZ", reference_run=rid)
    assert clarified["plan"]["nodes"][-1]["params"]["symbol"] == "000001.SZ"

    plan = deepcopy(compare["plan"])
    draft = invoke("flow.draft.save", project=project, name="量比复盘", plan=plan)
    broken = deepcopy(plan)
    next(n for n in broken["nodes"] if n["id"] == "check")["inputs"]["data"] = "replay"
    invalid = invoke("engine.validate", plan=broken)
    assert not invalid["valid"] and any(e.get("node") for e in invalid["errors"])
    invoke("flow.draft.save", id=draft["id"], project=project, name="量比复盘", plan=broken)
    invoke("flow.publish", id=draft["id"], trial=crid, expect_error=True)
    plan["nodes"].append({"id": "summary", "tool": "report", "version": 1,
                          "inputs": {"result": "compare"}, "params": {}})
    invoke("flow.draft.save", project=project, id=draft["id"], name="量比复盘", plan=plan)
    attached = invoke("chat.attach", id=session, plan=plan, baseline_plan=compare["plan"])
    assert "新增 summary" in attached["text"]
    trid = invoke("engine.run", project=project, origin="workflow", plan=plan)["id"]
    assert invoke("engine.get", id=trid)["status"] == "success"
    version = invoke("flow.publish", id=draft["id"], trial=trid)
    named = ask("运行量比复盘")
    assert named["workflow_version"] == version["id"]
    aid = run_chat(named)
    wid = invoke("flow.run", project=project, version=version["id"])["id"]
    for node in ["load", "check", "replay", "check_b", "replay_b", "compare"]:
        # Strategy trial/publish flags are mutable metadata. Deterministic artifacts of the
        # published workflow are compared between the two actual entry points.
        assert artifact(aid, node) == artifact(wid, node), node
    assert invoke("engine.get", id=wid)["workflow_version"] == version["id"]
    assert invoke("engine.get", id=aid)["workflow_version"] == version["id"]
    for output in ("md", "csv"):
        path = Path(invoke("engine.export", id=wid, node="compare", format=output)["path"])
        assert path.is_relative_to(store) and path.is_file()
        raw = path.read_text(encoding="utf-8-sig")
        assert days[-1] in raw and ("示例" in raw or "sample" in raw)
        if output == "csv":
            with path.open(encoding="utf-8-sig") as stream:
                rows = list(csv.DictReader(stream))
                assert len(rows) == 2 * 20 * 3 and {r["side"].lower() for r in rows} == {"a", "b"}

    schedule = invoke("schedule.save", project=project, name="样本盘后",
                      workflow_version=version["id"], pool=ctx["pool"], time="16:30")
    assert invoke("schedule.preview", id=schedule["id"], at="2026-11-20T16:29")["due"] == days[-2]
    def tick(origin):
        return invoke("schedule.tick", id=schedule["id"], at="2026-11-21T09:00", origin=origin)
    with ThreadPoolExecutor(max_workers=2) as pool:
        ticks = list(pool.map(tick, ("manual", "schedule")))
    assert ticks[0]["id"] == ticks[1]["id"] and {v["deduplicated"] for v in ticks} == {True, False}
    assert ticks[0]["due"] == days[-1] and invoke("engine.get", id=ticks[0]["id"])["status"] == "success"

    # New versions must leave completed results, conversation and published workflow intact.
    changed_pool = invoke("data.pool.save", base=ctx["pool"], name="缩小范围", symbols=["000001.SZ"])
    invoke("data.project.update", id=project, pool=changed_pool["id"])
    assert artifact(rid, "replay") == timeline
    assert invoke("flow.version", id=version["id"])["plan"] == version["plan"]
    assert invoke("chat.list", project=project)["active"] == session
    invoke("chat.rename", id=session, name="已复核的研究")
    assert invoke("chat.get", id=session)["name"] == "已复核的研究"
    gap_pool = invoke("data.pool.save", name="缺口检查", symbols=["000999.SZ"])
    no_coverage = dict(ctx, start=days[-1], pool=gap_pool["id"])
    gap_plan = invoke("engine.template", kind="screen", context=no_coverage)
    gap = invoke("chat.attach", id=session, plan=gap_plan)
    gap_run = invoke("chat.execute", id=session, message=gap["id"])["id"]
    assert invoke("engine.get", id=gap_run)["status"] == "partial"
    assert "没有可计算标的" in latest_message()["text"]
    gap_compare = invoke("engine.template", kind="compare", context=no_coverage)
    gap_run = invoke("engine.run", project=project, plan=gap_compare)["id"]
    assert "无法判定" in ask("哪些股票新增？", reference_run=gap_run)["text"]
    other = invoke("data.project.create", name="另一个项目")["id"]
    foreign = invoke("chat.ask", id=session, text="回放当前股票池", context=dict(ctx, project=other))
    assert "plan" not in foreign and "另一个项目" in foreign["text"]
    digest = hashlib.sha256(json.dumps(difference["days"], sort_keys=True).encode()).hexdigest()
    return {"sample_version": dataset["version"], "sample_days": len(days), "target_day": days[-1],
            "last_day": last, "screen": rid, "explanation": prev, "compare": crid,
            "changes": difference["totals"], "draft_trial": trid, "published_version": version["id"],
            "published_chat": aid, "published_workflow": wid, "formal_run": ticks[0]["id"],
            "comparison_sha256": digest}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=DESKTOP / "target/release/af-desktop")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="af-accept-") as scratch:
        result = verify(args.binary.resolve(), Path(scratch))
    print(json.dumps(result, indent=2, ensure_ascii=False))
