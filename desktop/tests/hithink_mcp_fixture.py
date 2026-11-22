"""Loopback A-share MCP contract fixture for desktop acceptance. Data are synthetic."""
from datetime import datetime, time, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import sys
from uuid import uuid4

CALENDAR = "get_a_share_calendar_trading_days"
SNAPSHOT = "get_a_share_prices_snapshot"
HISTORY = "get_a_share_prices_historical_batch"
LOOKUP = "lookup_fixture_symbol"
SHANGHAI = timezone(timedelta(hours=8))


def catalog(name, fields, required=()):
    return {"name": name, "inputSchema": {"type": "object",
            "properties": {key: {"type": kind} for key, kind in fields.items()},
            "required": list(required)}}


TOOLS = [
    catalog(CALENDAR, {}),
    catalog(SNAPSHOT, {"thscodes": "string", "limit": "integer", "offset": "integer"}),
    catalog(HISTORY, {"thscodes": "string", "interval": "string", "adjust": "string",
                      "start": "integer", "end": "integer"},
            ("thscodes", "interval", "start", "end")),
    catalog(LOOKUP, {"symbol": "string"}, ("symbol",)),
]


def millis(day):
    return int(datetime.combine(day, time(), SHANGHAI).timestamp() * 1000)


def past_sessions():
    day = datetime.now(SHANGHAI).date()
    sessions = []
    while len(sessions) < 75:
        day -= timedelta(days=1)
        if day.weekday() < 5:
            sessions.append(day)
    return sessions[::-1]


class Market(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, body=b"", mime="application/json", session=None):
        self.send_response(status)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        if session:
            self.send_header("Mcp-Session-Id", session)
        self.end_headers()
        self.wfile.write(body)

    def do_DELETE(self):
        self.server.sessions.pop(self.headers.get("Mcp-Session-Id"), None)
        self.reply(204)

    def do_POST(self):
        if self.path != "/mcp/a-share":
            return self.reply(404)
        msg = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        method, params = msg["method"], msg.get("params", {})
        with (self.server.state / "calls.jsonl").open("a") as f:
            f.write(json.dumps([method, params.get("name")]) + "\n")
        sid = self.headers.get("Mcp-Session-Id")
        if method == "initialize":
            sid = uuid4().hex
            version = "2025-03-26"
            self.server.sessions[sid] = (version, False)
            result = {"protocolVersion": version, "capabilities": {"tools": {}},
                      "serverInfo": {"name": "A-share fixture", "version": "1"}}
            return self.reply(200, json.dumps({"jsonrpc": "2.0", "id": msg["id"],
                                               "result": result}).encode(), session=sid)
        if sid not in self.server.sessions:
            return self.reply(404)
        version, ready = self.server.sessions[sid]
        if self.headers.get("MCP-Protocol-Version") != version:
            return self.reply(400)
        if method == "notifications/initialized":
            self.server.sessions[sid] = (version, True)
            return self.reply(202)
        if not ready:
            return self.reply(400)
        if method == "tools/list":
            result = {"tools": TOOLS[2:]} if params.get("cursor") == "page2" else {
                "tools": TOOLS[:2], "nextCursor": "page2"}
        elif method == "tools/call":
            tool, args = params["name"], params["arguments"]
            result = self.tool_result(tool, args)
        else:
            return self.reply(400)
        body = json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}).encode()
        if method == "tools/call" and params["name"] == HISTORY:
            return self.reply(200, b"event: message\ndata: " + body + b"\n\n", "text/event-stream")
        self.reply(200, body)

    def tool_result(self, name, args):
        days = self.server.days
        if name == CALENDAR:
            assert args == {}
            data = {"item": [{"date": d.strftime("%Y%m%d"), "date_ms": millis(d)} for d in days]}
        elif name == SNAPSHOT:
            data = {"timestamp": millis(days[-1]), "item": [
                {"thscode": s, "last_price": 13.25, "volume": 200, "prev_price": 9}
                for s in args["thscodes"].split(",")]}
        elif name == HISTORY:
            symbols = args["thscodes"].split(",")
            assert 1 <= len(symbols) <= 10 and args["interval"] == "1d"
            if (self.server.state / "reject-history").exists():
                return {"isError": True, "content": [{"type": "text", "text": "历史行情权限不足"}]}
            groups = []
            for symbol in symbols:
                bars = []
                for d in days:
                    if not args["start"] <= millis(d) <= args["end"]:
                        continue
                    hit = symbol == "600519.SH" and d == days[-1]
                    bars.append({"date_ms": millis(d), "open_price": 9.0, "low_price": 8.5,
                                 "high_price": 14.0 if hit else 10.0,
                                 "close_price": 13.0 if hit else 9.0,
                                 "volume": 200 if hit else 100})
                groups.append({"thscode": symbol, "timestamp": millis(days[-1]), "item": bars})
            data = {"item": groups, "interval": "1d", "adjust": args["adjust"]}
        elif name == LOOKUP:
            return {"content": [{"type": "text", "text": "fixture/" + args["symbol"]}]}
        else:
            return {"isError": True, "content": [{"type": "text", "text": "unknown fixture tool"}]}
        envelope = {"code": 0, "data": data}
        if name == HISTORY:
            return {"structuredContent": envelope, "content": [{"type": "text", "text": json.dumps(envelope)}]}
        return {"content": [{"type": "text", "text": json.dumps(envelope)}]}


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", 0), Market)
    server.state = Path(sys.argv[1])
    server.sessions = {}
    server.days = past_sessions()
    print("http://127.0.0.1:%d/mcp/a-share" % server.server_port, flush=True)
    server.serve_forever()
