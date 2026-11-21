const $ = (id) => document.getElementById(id);
const sources = {
  hithink: "同花顺",
  http: "自定义 HTTP",
  cli: "本机 CLI",
  demo: "演示数据",
};
const adjustments = { none: "不复权", forward: "前复权", backward: "后复权" };
const fmt = (v, digits = 2) =>
  Number.isFinite(v)
    ? v.toLocaleString("zh-CN", { maximumFractionDigits: digits })
    : "—";
let runAfterSave = false;
const post = (action, extra = {}) =>
  window.ipc.postMessage(JSON.stringify({ action, ...extra }));
let view,
  enabled = false,
  initialized = false,
  sample = false,
  activeId = null,
  symbol = "",
  span = 21,
  pending = "",
  snapshot = null,
  requested = null,
  page = "desk";
const sampleReport = {
  id: -1,
  source: "demo",
  day: "2026-11-20",
  adjust: "none",
  symbols: ["样本 A", "样本 B", "样本 C"],
  suspended: [],
  picks: [],
};
const sampleSnapshot = { days: [], prices: {}, metrics: [] };
for (
  let d = new Date("2026-11-20T12:00:00Z");
  sampleSnapshot.days.length < 21;
  d.setUTCDate(d.getUTCDate() - 1)
) {
  if (d.getUTCDay() % 6 !== 0)
    sampleSnapshot.days.unshift(d.toISOString().slice(0, 10));
}
for (const [k, s] of sampleReport.symbols.entries()) {
  const data = Array.from({ length: 21 }, (_, i) => [
    +(
      20 +
      5 * k +
      i * 0.16 +
      Math.sin(i * 1.5 + k) * 0.8 +
      (i === 20 && k === 0 ? 1.8 : 0)
    ).toFixed(2),
    Math.round(
      (1.4 + Math.abs(Math.cos(i + k))) *
        (i === 20 && k === 0 ? 3 : 1) *
        100000,
    ),
  ]);
  const [close, volume] = data[20];
  const previous_high = Math.max(...data.slice(0, 20).map((p) => p[0] + 0.25));
  const average_volume = data.slice(15, 20).reduce((a, p) => a + p[1], 0) / 5;
  const m = { symbol: s, close, volume, previous_high, average_volume };
  sampleSnapshot.metrics.push(m);
  sampleSnapshot.prices[s] = data;
  if (close > previous_high && volume >= 2 * average_volume)
    sampleReport.picks.push(m);
}
function node(parent, tag, text, cls = "") {
  const n = document.createElement(tag);
  n.textContent = text;
  n.className = cls;
  parent.append(n);
  return n;
}
function report() {
  return sample ? sampleReport : view?.runs.find((r) => r.id === activeId);
}
function resetSelection() {
  symbol = "";
  snapshot = null;
  requested = null;
  $("search").value = "";
  $("filter").value = "all";
}
function tab(name) {
  page = name;
  for (const id of ["desk", "archive", "settings"]) {
    $(id).hidden = id !== name;
    $(id + "Tab").setAttribute("aria-current", id === name ? "page" : "false");
  }
  $("location").textContent = $(name + "Tab")
    .textContent.slice(1)
    .trim();
  $("feedback").textContent = "";
  if (name === "desk") render();
  if (name === "archive") archive();
}
for (const name of ["desk", "archive", "settings"])
  $(name + "Tab").onclick = () => tab(name);
function notice(text, error = false) {
  $("feedback").className = error ? "error" : "";
  $("feedback").textContent = text;
}
function request(action, extra = {}) {
  if (pending) return;
  pending = action;
  for (const id of ["run", "test", "save", "saveRun", "agent"])
    $(id).disabled = true;
  notice(
    action === "tick" ? "正在读取交易日历与日线，计算筛选结果…" : "正在处理…",
  );
  post(action, extra);
}
function fields() {
  const k = $("kind").value;
  $("addrRow").hidden = k === "hithink";
  $("keyRow").hidden = k === "cli";
  $("addrLabel").textContent =
    k === "cli" ? "适配器可执行文件的绝对路径" : "兼容行情协议的 HTTP 地址";
}
$("kind").onchange = () => {
  $("address").value = "";
  $("key").value = "";
  fields();
};
$("form").onsubmit = (e) => {
  e.preventDefault();
  runAfterSave = e.submitter?.id === "saveRun";
  request("save", {
    config: {
      kind: $("kind").value,
      address: $("address").value,
      symbols: $("symbols")
        .value.split(/[\s,，、]+/)
        .filter(Boolean),
      adjust: $("adjust").value,
      time: $("time").value + ":00",
    },
    key: $("key").value,
  });
};
$("test").onclick = () => request("test");
$("agent").onclick = () => request(enabled ? "disable" : "enable");
$("run").onclick = () => {
  if (!view?.configured) {
    tab("settings");
    return;
  }
  sample = false;
  activeId = view.runs[0]?.id ?? null;
  resetSelection();
  render();
  request("tick");
};
$("mode").onclick = () => {
  sample = !sample;
  activeId = view?.runs[0]?.id ?? null;
  resetSelection();
  render();
};
$("search").oninput = renderTable;
$("filter").onchange = renderTable;
document.querySelectorAll("[data-range]").forEach(
  (b) =>
    (b.onclick = () => {
      span = Number(b.dataset.range);
      document
        .querySelectorAll("[data-range]")
        .forEach((x) =>
          x.setAttribute("aria-pressed", Number(x.dataset.range) === span),
        );
      plot();
    }),
);
function archive() {
  const dest = $("archives");
  dest.replaceChildren();
  if (!view?.runs.length) {
    node(
      dest,
      "p",
      "暂无真实筛选记录。运行一次筛选后，可在这里重看当日结果。",
      "empty",
    );
    return;
  }
  for (const r of view.runs) {
    const b = node(dest, "button", "", "archiveRow");
    node(b, "b", r.day);
    node(
      b,
      "small",
      sources[r.source] +
        " · " +
        adjustments[r.adjust] +
        " · " +
        r.symbols.length +
        " 只股票",
    );
    node(b, "span", r.picks.length + " 只入选  ›");
    b.onclick = () => {
      sample = false;
      activeId = r.id;
      resetSelection();
      tab("desk");
    };
  }
}
function render() {
  if (!view || page !== "desk") return;
  const r = report(),
    cfg = view.config,
    symbols = r?.symbols ?? cfg.symbols;
  if (!symbols.includes(symbol))
    symbol = r?.picks[0]?.symbol ?? symbols[0] ?? "";
  if (sample) snapshot = sampleSnapshot;
  else if (r && requested !== r.id) {
    requested = r.id;
    snapshot = null;
    post("review", { id: r.id });
  }
  $("context").textContent = sample
    ? "示例复盘  /  放量突破"
    : r
      ? sources[r.source] + "  /  " + adjustments[r.adjust] + "  /  放量突破"
      : sources[cfg.kind] + "  /  " + adjustments[cfg.adjust] + "  /  放量突破";
  $("status").textContent = sample
    ? "示例复盘使用合成日线。连接行情源后可查看真实筛选结果。"
    : (view.status?.[0] ?? "连接行情源后，即可运行自己的第一次筛选。");
  $("run").textContent = view.configured ? "运行筛选" : "配置行情源";
  $("mode").textContent = sample ? "返回我的工作台" : "浏览示例";
  $("count").textContent = symbols.length;
  $("winners").textContent = r ? r.picks.length : "—";
  $("day").textContent = r?.day ?? "待运行";
  $("schedule").textContent = cfg.time.slice(0, 5);
  $("poolScope").textContent = sample
    ? "演示股票池"
    : r
      ? "该次运行保存的股票池"
      : "当前配置 · 尚无本次筛选数据";
  renderTable();
  detail();
}
function outcome(r, s) {
  if (!r) return "pending";
  if (r.suspended.includes(s)) return "halt";
  return r.picks.some((p) => p.symbol === s) ? "yes" : "no";
}
const statuses = { yes: "入选", no: "未入选", halt: "停牌", pending: "待筛选" };
function metric(s) {
  return (
    snapshot?.metrics.find((p) => p.symbol === s) ??
    report()?.picks.find((p) => p.symbol === s)
  );
}
function renderTable() {
  if (!view) return;
  const r = report(),
    dest = $("stocks");
  dest.replaceChildren();
  const query = $("search").value.trim().toUpperCase(),
    filter = $("filter").value;
  for (const s of r?.symbols ?? view.config.symbols) {
    const o = outcome(r, s);
    if (!s.toUpperCase().includes(query) || (filter !== "all" && o !== filter))
      continue;
    const m = metric(s),
      tr = node(dest, "tr", "", s === symbol ? "active" : "");
    const btn = node(node(tr, "td", ""), "button", s, "stockBtn");
    btn.setAttribute("aria-pressed", s === symbol);
    tr.onclick = () => {
      symbol = s;
      renderTable();
      detail();
    };
    for (const v of [
      m?.close,
      m?.previous_high,
      m?.average_volume > 0 ? m.volume / m.average_volume : null,
    ])
      node(tr, "td", fmt(v), "num");
    node(
      node(tr, "td", ""),
      "span",
      statuses[o],
      "tag " + (o === "yes" ? "hit" : ""),
    );
  }
  if (!dest.children.length) {
    const td = node(node(dest, "tr", ""), "td", "没有符合此条件的股票。");
    td.colSpan = 5;
  }
}
function detail() {
  const r = report(),
    m = metric(symbol),
    o = outcome(r, symbol);
  $("chartName").textContent = symbol || "请选择股票";
  $("price").textContent = fmt(m?.close);
  $("chartDate").textContent = r?.day ?? "";
  $("verdict").textContent = statuses[o];
  $("verdict").className = "tag " + (o === "yes" ? "hit" : "");
  const dest = $("conditions");
  dest.replaceChildren();
  const add = (label, passed, text) => {
    const box = node(dest, "div", "", "condition");
    node(
      box,
      "b",
      label + (passed == null ? "" : passed ? " · 命中" : " · 未命中"),
    );
    node(box, "p", text);
  };
  add(
    "价格突破",
    m ? m.close > m.previous_high : null,
    m
      ? "收盘 " +
          fmt(m.close) +
          " 元 / 前 20 日最高 " +
          fmt(m.previous_high) +
          " 元"
      : "收盘价须超过前 20 个交易日最高价。",
  );
  add(
    "成交量确认",
    m ? m.average_volume > 0 && m.volume >= 2 * m.average_volume : null,
    m
      ? "当日 " +
          fmt(m.volume, 0) +
          " 股 / 前 5 日均量 " +
          fmt(m.average_volume, 0) +
          " 股（" +
          (m.average_volume > 0
            ? fmt(m.volume / m.average_volume) + " 倍"
            : "均量为零") +
          "）"
      : "当日成交量须达到前 5 日均量的 2 倍。",
  );
  plot();
}
let hover = null;
function plot() {
  const c = $("chart");
  if (!c.clientWidth) return;
  const points = (snapshot?.prices[symbol] ?? []).slice(-span),
    dates = (snapshot?.days ?? []).slice(-span),
    m = metric(symbol);
  const w = c.clientWidth,
    h = c.clientHeight,
    dpr = window.devicePixelRatio || 1;
  c.width = Math.round(w * dpr);
  c.height = Math.round(h * dpr);
  const ctx = c.getContext("2d");
  ctx.scale(dpr, dpr);
  const left = 5,
    right = w - 42,
    top = 9,
    bottom = h - 48,
    volBase = h - 17;
  const stroke = (x, y, x2, y2, color) => {
    ctx.beginPath();
    ctx.strokeStyle = color;
    ctx.moveTo(x, y);
    ctx.lineTo(x2, y2);
    ctx.stroke();
  };
  for (let i = 0; i < 4; i++) {
    let y = top + ((bottom - top) * i) / 3;
    stroke(left, y, right, y, "#dfe6dd");
  }
  $("crosshair").hidden = true;
  $("plotEmpty").textContent = points.length
    ? ""
    : snapshot?.legacy
      ? "此历史记录未保存日线快照"
      : report()?.suspended.includes(symbol)
        ? "目标交易日停牌"
        : report()
          ? "正在读取日线快照"
          : "运行筛选后显示收盘价与成交量";
  if (points.length < 2) return;
  const vals = points.map((p) => p[0]);
  if (m) vals.push(m.previous_high);
  const min = Math.min(...vals),
    max = Math.max(...vals),
    pad = (max - min) * 0.15 || Math.max(0.01, max * 0.01),
    lo = min - pad,
    hi = max + pad;
  const x = (i) => left + (i * (right - left)) / (points.length - 1),
    y = (v) => top + ((hi - v) / (hi - lo)) * (bottom - top);
  ctx.font = "10px Menlo,monospace";
  ctx.fillStyle = "#6a7c70";
  for (let i = 0; i < 4; i++) {
    const val = hi - ((hi - lo) * i) / 3;
    ctx.fillText(fmt(val), right + 4, y(val) + 3);
  }
  ctx.beginPath();
  points.forEach(([v], i) =>
    i ? ctx.lineTo(x(i), y(v)) : ctx.moveTo(x(i), y(v)),
  );
  ctx.strokeStyle = "#0a7656";
  ctx.lineWidth = 2;
  ctx.stroke();
  ctx.lineTo(right, bottom);
  ctx.lineTo(left, bottom);
  ctx.closePath();
  const grad = ctx.createLinearGradient(0, top, 0, bottom);
  grad.addColorStop(0, "#24815c38");
  grad.addColorStop(1, "#24815c03");
  ctx.fillStyle = grad;
  ctx.fill();
  ctx.lineWidth = 1;
  if (m) {
    ctx.setLineDash([4, 4]);
    stroke(left, y(m.previous_high), right, y(m.previous_high), "#b5823d");
    ctx.setLineDash([]);
  }
  const maxVol = Math.max(1, ...points.map((p) => p[1]));
  const bw = Math.min(12, ((right - left) / points.length) * 0.56);
  points.forEach(([v, vol], i) => {
    ctx.fillStyle = i && v < points[i - 1][0] ? "#a4afa7" : "#71a68e";
    const bh = (vol / maxVol) * 19;
    ctx.fillRect(Math.max(0, x(i) - bw / 2), volBase - bh, bw, bh);
  });
  ctx.fillStyle = "#69796c";
  ctx.fillText(dates[0].slice(5), left, h - 2);
  ctx.fillText(dates.at(-1).slice(5), right - 30, h - 2);
  if (hover !== null) {
    const i = Math.max(
      0,
      Math.min(
        points.length - 1,
        Math.round(((hover - left) / (right - left)) * (points.length - 1)),
      ),
    );
    stroke(x(i), top, x(i), volBase, "#789487");
    $("crosshair").hidden = false;
    $("crosshair").textContent =
      dates[i] +
      " · " +
      fmt(points[i][0]) +
      " 元 · " +
      fmt(points[i][1], 0) +
      " 股";
  }
}
$("chart").onmousemove = (e) => {
  hover = e.offsetX;
  plot();
};
$("chart").onmouseleave = () => {
  hover = null;
  plot();
};
new ResizeObserver(plot).observe($("chart"));
function clock() {
  $("clock").textContent =
    new Intl.DateTimeFormat("zh-CN", {
      timeZone: "Asia/Shanghai",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    }).format(new Date()) + " 上海";
}
clock();
setInterval(clock, 30000);
window.receive = (msg) => {
  if (msg.action === "review") {
    if (msg.error) {
      notice(msg.error, true);
      return;
    }
    if (!sample && msg.id === requested && msg.id === activeId) {
      snapshot = msg.snapshot;
      renderTable();
      detail();
    }
    return;
  }
  if (msg.action !== "state") {
    pending = "";
    for (const id of ["run", "test", "save", "saveRun", "agent"])
      $(id).disabled = false;
  }
  if (msg.view) {
    const previous = view?.runs[0]?.id;
    const firstView = !view;
    view = msg.view;
    enabled = msg.enabled;
    if (firstView && !view.configured && !view.runs.length) sample = true;
    if (previous == null && view.runs.length) sample = false;
    if (activeId == null || activeId === previous) {
      const next = view.runs[0]?.id ?? null;
      if (next !== activeId) {
        activeId = next;
        resetSelection();
      }
    }
    $("railSource").textContent =
      (view.configured ? sources[view.config.kind] + " · " : "") +
      (enabled
        ? "后台已启用"
        : view.configured
          ? "窗口内调度"
          : "待配置行情源");
    $("agentState").textContent = enabled
      ? "已启用，关闭窗口后仍会检查任务。"
      : "当前仅在窗口打开时自动检查。";
    $("agent").textContent = enabled ? "停用后台任务" : "启用后台任务";
    if (!initialized || (msg.action === "save" && !msg.error)) {
      const cfg = view.config;
      $("kind").value = cfg.kind;
      $("address").value = cfg.address;
      $("symbols").value = cfg.symbols.join(", ");
      $("adjust").value = cfg.adjust;
      $("time").value = cfg.time.slice(0, 5);
      $("key").value = "";
      fields();
      initialized = true;
    }
    render();
    if (page === "archive") archive();
  }
  if (msg.action === "save" && runAfterSave) {
    runAfterSave = false;
    if (!msg.error) {
      sample = false;
      resetSelection();
      tab("desk");
      request("tick");
      return;
    }
  }
  if (msg.error || msg.notice)
    notice(msg.error || msg.notice, Boolean(msg.error));
};
fields();
post("state");
