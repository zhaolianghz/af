const $ = (id) => document.getElementById(id);
const sources = {
  hithink: "同花顺",
  http: "自定义 HTTP",
  cli: "本机 CLI",
  sample: "合成示例",
  import: "本地导入",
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
  localDesk = true,
  activeId = null,
  symbol = "",
  span = 21,
  pending = "",
  snapshot = null,
  requested = null,
  page = "desk";
function node(parent, tag, text, cls = "") {
  const n = document.createElement(tag);
  n.textContent = text;
  n.className = cls;
  parent.append(n);
  return n;
}
function report() {
  return localDesk ? offlineReport : view?.runs.find((r) => r.id === activeId);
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
  for (const id of [
    "desk",
    "library",
    "strategy",
    "assistant",
    "flows",
    "archive",
    "settings",
  ]) {
    $(id).hidden = id !== name;
    $(id + "Tab").setAttribute("aria-current", id === name ? "page" : "false");
  }
  $("location").textContent = $(name + "Tab")
    .textContent.slice(1)
    .trim();
  $("feedback").textContent = "";
  if (name === "desk") render();
  if (name === "archive") {
    archive();
    showJobs().catch(showError);
  }
  if (name === "library" || name === "strategy") showResearchPage(name);
  if (name === "assistant" || name === "flows")
    Promise.resolve(studioPage(name)).catch(showError);
}
for (const name of [
  "desk",
  "library",
  "strategy",
  "assistant",
  "flows",
  "archive",
  "settings",
])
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
  if (localDesk) return researchRun("screen").catch(showError);
  request("tick");
};
$("mode").onclick = () => {
  if (!localDesk) backToResearch();
  else {
    tab("library");
    $("csvText").focus();
  }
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
      localDesk = false;
      activeId = r.id;
      resetSelection();
      tab("desk");
    };
  }
}
function render() {
  if (!view || page !== "desk") return;
  const r = report(),
    cfg = view.config;
  const symbols =
    r?.symbols ?? (localDesk ? (activePool()?.symbols ?? []) : cfg.symbols);
  if (!symbols.includes(symbol))
    symbol = r?.picks[0]?.symbol ?? symbols[0] ?? "";
  if (!localDesk && r && requested !== r.id) {
    requested = r.id;
    snapshot = null;
    post("review", { id: r.id });
  }
  const title = localDesk
    ? r
      ? labelDataset(r.ctx.dataset)
      : labelDataset(labState?.active.dataset)
    : sources[r?.source ?? cfg.kind];
  $("context").textContent = [
    title,
    adjustments[
      r?.adjust ?? (localDesk ? activeDataset()?.adjust : cfg.adjust)
    ],
    r?.strategy_name ?? "放量突破",
  ]
    .filter(Boolean)
    .join("  /  ");
  $("status").textContent = localDesk
    ? r
      ? "任务 #" +
        r.run +
        " · " +
        (r.source === "sample" ? "合成示例" : "本地日线") +
        " · " +
        r.scope_label +
        " · " +
        r.state +
        " · " +
        r.completed +
        " 上海"
      : "选择股票池和研究区间，或打开内置的离线研究项目。"
    : (view.status?.[0] ?? "尚无在线任务");
  $("run").textContent = localDesk ? "运行离线筛选" : "运行在线筛选";
  $("mode").textContent = localDesk ? "导入我的日线" : "返回离线项目";
  $("count").textContent = symbols.length;
  $("winners").textContent =
    r && (!localDesk || r.valid > 0) ? r.picks.length : "—";
  $("day").textContent = r?.day ?? "待运行";
  $("lastMetricLabel").textContent = localDesk ? "有效覆盖" : "盘后时间 · 上海";
  $("schedule").textContent = localDesk
    ? r
      ? r.valid + " / " + symbols.length
      : "—"
    : cfg.time.slice(0, 5);
  $("offlineToolbar").hidden = !localDesk;
  $("askFocus").disabled = !r || !symbol;
  $("viewRaw").disabled = !r || !symbol;
  $("poolScope").textContent = localDesk
    ? r
      ? r.coverage_label
      : "当前项目的股票池"
    : r
      ? "该次运行保存的股票池"
      : "待在线筛选";
  const rules = r?.rules ?? { n: 20, m: 5, k: 2 };
  $("legendHigh").textContent = "前 " + rules.n + " 日最高价";
  $("tableHigh").textContent = "前 " + rules.n + " 日高点";
  $("volumeNote").textContent =
    "¹ 当日成交量 ÷ 前 " + rules.m + " 个交易日平均成交量。";
  renderTable();
  detail();
}
function outcome(r, s) {
  if (!r) return "pending";
  if (localDesk)
    return (
      { hit: "yes", miss: "no", suspended: "halt", short: "short", gap: "gap" }[
        r.bySymbol.get(s)?.status
      ] ?? "pending"
    );
  if (r.suspended.includes(s)) return "halt";
  return r.picks.some((p) => p.symbol === s) ? "yes" : "no";
}
const statuses = {
  yes: "入选",
  no: "未入选",
  halt: "停牌",
  pending: "待筛选",
  short: "历史不足",
  gap: "数据缺口",
};
function metric(s) {
  if (localDesk) {
    const row = offlineReport?.bySymbol.get(s);
    return row?.close != null && row.previous_high != null ? row : null;
  }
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
  const members = [
    ...(r?.symbols ??
      (localDesk ? (activePool()?.symbols ?? []) : view.config.symbols)),
  ];
  if (tableSort) {
    const amount = (s) =>
      tableSort.field === "close"
        ? metric(s)?.close
        : metric(s)?.volume / metric(s)?.average_volume;
    members.sort(
      (a, b) =>
        tableSort.dir *
        (tableSort.field === "symbol"
          ? a.localeCompare(b)
          : (amount(a) || 0) - (amount(b) || 0)),
    );
  }
  for (const s of members) {
    const o = outcome(r, s);
    if (
      ![s, r?.names?.[s] ?? ""].some((value) =>
        value.toUpperCase().includes(query),
      ) ||
      (filter !== "all" &&
        !(filter === "missing" && ["short", "gap"].includes(o)) &&
        o !== filter)
    )
      continue;
    const m = metric(s),
      tr = node(dest, "tr", "", s === symbol ? "active" : "");
    const btn = node(node(tr, "td", ""), "button", s, "stockBtn");
    btn.setAttribute("aria-pressed", s === symbol);
    tr.onclick = () => {
      symbol = s;
      if (localDesk) selectLocalSymbol(s).catch(showError);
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
    node(tr, "td", localDesk ? (r?.changes.get(s) ?? "—") : "—");
  }
  if (!dest.children.length) {
    const td = node(node(dest, "tr", ""), "td", "没有符合此条件的股票。");
    td.colSpan = 6;
  }
}
function detail() {
  const r = report(),
    m = metric(symbol),
    o = outcome(r, symbol);
  const rules = r?.rules ?? { n: 20, m: 5, k: 2 };
  $("chartName").textContent =
    [r?.names?.[symbol], symbol].filter(Boolean).join("  ") || "请选择股票";
  $("price").textContent = fmt(m?.close);
  $("chartDate").textContent = r?.day ?? "";
  $("verdict").textContent = statuses[o];
  $("verdict").className = "tag " + (o === "yes" ? "hit" : "");
  const dest = $("conditions");
  dest.replaceChildren();
  if (r?.bySymbol?.get(symbol)?.reason)
    node(dest, "p", r.bySymbol.get(symbol).reason, "muted");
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
    m ? (m.price_pass ?? m.close > m.previous_high) : null,
    m
      ? "收盘 " +
          fmt(m.close) +
          " 元 / 前 " +
          rules.n +
          " 日最高 " +
          fmt(m.previous_high) +
          " 元"
      : "收盘价须超过前 " + rules.n + " 个交易日最高价。",
  );
  add(
    "成交量确认 ≥ " + fmt(rules.k) + " 倍",
    m
      ? (m.volume_pass ??
          (m.average_volume > 0 && m.volume >= rules.k * m.average_volume))
      : null,
    m
      ? "当日 " +
          fmt(m.volume, 0) +
          " 股 / 前 " +
          rules.m +
          " 日均量 " +
          fmt(m.average_volume, 0) +
          " 股（" +
          (m.average_volume > 0
            ? fmt(m.volume / m.average_volume) + " 倍"
            : "均量为零") +
          "）"
      : "当日成交量须达到前 " + rules.m + " 日均量的 " + fmt(rules.k) + " 倍。",
  );
  plot();
}
let tableSort = null;
for (const [id, field] of [
  ["sortSymbol", "symbol"],
  ["sortClose", "close"],
  ["sortRatio", "ratio"],
])
  $(id).onclick = () => {
    tableSort = {
      field,
      dir:
        tableSort?.field === field
          ? -tableSort.dir
          : field === "symbol"
            ? 1
            : -1,
    };
    renderTable();
  };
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
  if (!points.length) return;
  const hasPrice = points.some((p) => Number.isFinite(p[0]));
  if (!hasPrice) {
    $("plotEmpty").textContent = "此区间没有可展示的日线";
    return;
  }
  const candles =
    localDesk &&
    $("candleToggle").checked &&
    points.some((p) => [p[2], p[3], p[4]].every(Number.isFinite));
  const vals = points
    .flatMap((p) =>
      candles && p.length === 5 ? [p[2], p[3], p[4], p[0]] : [p[0]],
    )
    .filter(Number.isFinite);
  if (m) vals.push(m.previous_high);
  const min = Math.min(...vals),
    max = Math.max(...vals),
    pad = (max - min) * 0.15 || Math.max(0.01, max * 0.01),
    lo = min - pad,
    hi = max + pad;
  const x = (i) =>
      points.length === 1
        ? (left + right) / 2
        : left + (i * (right - left)) / (points.length - 1),
    y = (v) => top + ((hi - v) / (hi - lo)) * (bottom - top);
  ctx.font = "10px Menlo,monospace";
  ctx.fillStyle = "#6a7c70";
  for (let i = 0; i < 4; i++) {
    const val = hi - ((hi - lo) * i) / 3;
    ctx.fillText(fmt(val), right + 4, y(val) + 3);
  }
  let segment = false;
  ctx.beginPath();
  points.forEach(([v], i) => {
    if (!Number.isFinite(v)) {
      segment = false;
      return;
    }
    if (segment) ctx.lineTo(x(i), y(v));
    else {
      ctx.moveTo(x(i) - 1, y(v));
      ctx.lineTo(x(i), y(v));
    }
    segment = true;
  });
  ctx.strokeStyle = "#0a7656";
  ctx.lineWidth = 2;
  if (!candles) ctx.stroke();
  if (candles)
    points.forEach(([close, vol, open, high, low], i) => {
      if (![close, open, high, low].every(Number.isFinite)) return;
      const color = close >= open ? "#08785c" : "#b67447";
      stroke(x(i), y(high), x(i), y(low), color);
      ctx.fillStyle = color;
      const width = Math.max(
        2,
        Math.min(12, ((right - left) / points.length) * 0.5),
      );
      ctx.fillRect(
        x(i) - width / 2,
        Math.min(y(close), y(open)),
        width,
        Math.max(1, Math.abs(y(close) - y(open))),
      );
    });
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
  if (msg.action === "lab") {
    resolveLab(msg);
    return;
  }
  if (msg.action === "review") {
    if (msg.error) {
      notice(msg.error, true);
      return;
    }
    if (!localDesk && msg.id === requested && msg.id === activeId) {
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
    if (msg.offline) {
      $("onlineMode").textContent =
        "此窗口以离线模式运行。常规打开应用后可配置行情源。";
      document.querySelectorAll("#settings fieldset").forEach((fieldset) => {
        fieldset.disabled = true;
      });
    }
    const previous = view?.runs[0]?.id;

    view = msg.view;
    enabled = msg.enabled;

    if (activeId == null || activeId === previous) {
      const next = view.runs[0]?.id ?? null;
      if (next !== activeId && !localDesk) {
        activeId = next;
        resetSelection();
      }
    }
    if (!localDesk)
      $("railSource").textContent =
        (view.configured ? sources[view.config.kind] : "在线行情") +
        " · " +
        (enabled ? "后台调度" : "窗口调度");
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
      localDesk = false;
      activeId = view.runs[0]?.id ?? null;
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
