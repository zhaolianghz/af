"""Loopback-only model and full-universe MCP contract with synthetic market values."""
import json
from http.server import ThreadingHTTPServer
from pathlib import Path
import sys

from hithink_mcp_fixture import Market, SNAPSHOT

STAMP = 1795158000000
ROWS = [
    ("000001.SZ", "深市样本甲", 16.8, 3.6),
    ("000002.SZ", "深市样本乙", 12.5, 1.5),
    ("600001.SH", "沪市样本甲", 28, 5.0),
    ("920001.BJ", "北市样本甲", 12.4, 4.8),
]


class AIPickFixture(Market):
    def do_POST(self):
        if self.path != "/v1/chat/completions":
            return super().do_POST()
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert body["model"] == "fixture" and body["messages"][-1]["role"] == "user"
        plan = {"status": "ok", "filter": {"all": [
            {"field": "last_price", "op": "lt", "value": 20},
            {"field": "price_change_ratio_pct", "op": "gt", "value": 3}]},
            "sort": [], "limit": None}
        msg = {"message": {"role": "assistant", "content": json.dumps(plan)}, "finish_reason": "stop"}
        return self.reply(200, json.dumps({"choices": [msg]}).encode())

    def tool_result(self, name, args):
        if name != SNAPSHOT:
            return super().tool_result(name, args)
        assert args["offset"] == 0 and args["limit"] > 4 and "thscodes" not in args
        items = [{"thscode": code, "name": name, "last_price": price, "price_change_ratio_pct": change,
                  "volume": 1200000, "turnover": 130000000}
                 for code, name, price, change in ROWS]
        # Directory slot 5 has no current quote, which must count towards missing.
        data = {"timestamp": STAMP, "total": 5, "item": items}
        return {"structuredContent": data, "content": [{"type": "text", "text": json.dumps(data)}]}


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", 0), AIPickFixture)
    server.state = Path(sys.argv[1])
    server.sessions = {}
    print(f"http://127.0.0.1:{server.server_port}", flush=True)
    server.serve_forever()
