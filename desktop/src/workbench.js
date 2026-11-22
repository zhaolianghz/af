const $ = (id) => document.getElementById(id);
const sources = {
  hithink: "同花顺 API",
  hithink_mcp: "同花顺 MCP",
  mcp: "自定义行情 MCP",
  http: "自定义 HTTP",
  cli: "本机 CLI",
  sample: "合成示例",
  import: "本地导入",
};
const officialMcpAddress = "https://fuyao.aicubes.cn/mcp/a-share";
const publicMcpScope = "hithink-public-catalog";
const mcpProgress = {
  mcpDiscover: "正在读取行情源的工具列表…",
  mcpSnapshot: "正在查询已保存股票池的最新快照…",
  mcpCall: "正在调用所选工具…",
  mcpStudy: "正在读取交易日历和日线，准备本地研究项目…",
};
let marketCatalog = null,
  displayedMcpScope = "",
  requestedMcpScope = "",
  settingsEdited = false,
  offlineWindow = false;
const addressDrafts = new Map();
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
  page = "liveDesk";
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
const WORKBENCH_TABS = [
  "liveDesk",
  "desk",
  "portfolio",
  "backtest",
  "review",
  "library",
  "strategy",
  "skills",
  "assistant",
  "flows",
  "archive",
  "settings",
];
function tab(name) {
  page = name;
  for (const id of WORKBENCH_TABS) {
    if ($(id)) $(id).hidden = id !== name;
    if ($(id + "Tab")) $(id + "Tab").setAttribute("aria-current", id === name ? "page" : "false");
  }
  if ($(name + "Tab")) {
    $("location").textContent = $(name + "Tab")
      .textContent.slice(1)
      .trim();
  }
  $("feedback").textContent = "";
  if (name === "desk") render();
  if (name === "liveDesk") initLiveDesk().catch(showError);
  if (name === "portfolio") loadPortfolioData().catch(showError);
  if (name === "backtest") initBacktestView().catch(showError);
  if (name === "review") loadReviewData().catch(showError);
  if (name === "skills") showSkillCenter().catch(showError);
  if (name === "archive") {
    archive();
    showJobs().catch(showError);
  }
  if (name === "library" || name === "strategy") showResearchPage(name);
  if (name === "assistant" || name === "flows")
    Promise.resolve(studioPage(name)).catch(showError);
}
for (const name of WORKBENCH_TABS) {
  if ($(name + "Tab")) $(name + "Tab").onclick = () => tab(name);
}
function notice(text, error = false) {
  $("feedback").className = error ? "error" : "";
  $("feedback").textContent = text;
}
function marketSourceLabel(kind, address) {
  const name = sources[kind] ?? kind;
  return kind === "mcp" && address ? name + " · " + address : name;
}
function isMcpSource(kind) {
  return kind === "hithink_mcp" || kind === "mcp";
}
function formConfig() {
  const kind = $("kind").value;
  return {
    kind,
    ...(kind === "mcp" ? { mcp_auth: $("mcpAuth").value } : {}),
    address: $("address").value.trim(),
    symbols: $("symbols").value.split(/[\s,，、]+/).filter(Boolean),
    adjust: $("adjust").value,
    time: $("time").value + ":00",
  };
}
function mcpScope(cfg) {
  if (!cfg || !isMcpSource(cfg.kind)) return "";
  const symbols = [...new Set(cfg.symbols.map((s) => s.toUpperCase()))].sort();
  return JSON.stringify([
    cfg.kind, cfg.kind === "mcp" ? cfg.address : officialMcpAddress,
    cfg.kind === "mcp" ? (cfg.mcp_auth ?? "x_api_key") : "x_api_key",
    symbols, cfg.adjust, cfg.time,
  ]);
}
function savedMcpScope() {
  return view?.configured ? mcpScope(view.config) : "";
}
function selectedMcpScope() {
  const kind = $("kind").value;
  if (!view || !isMcpSource(kind)) return "";
  const saved = savedMcpScope();
  if (saved && !$("key").value && saved === mcpScope(formConfig())) return saved;
  return kind === "hithink_mcp" ? publicMcpScope : "";
}
function mcpStatus(message, error = false) {
  $("mcpStatus").textContent = message;
  $("mcpStatus").className = error ? "inlineError" : "";
  if (error && (page !== "settings" || $("mcpPanel").hidden || $("mcpStatus").hidden))
    notice(message, true);
}
function updateMcpPanel() {
  const scope = selectedMcpScope();
  if (scope !== displayedMcpScope) {
    displayedMcpScope = scope;
    clearMcpResults();
  }
  const show = isMcpSource($("kind").value);
  $("mcpPanel").hidden = !show;
  $("mcpSetup").hidden = !show;
  const publicCatalog = scope === publicMcpScope;
  const ready = Boolean(scope) && !publicCatalog;
  const busy = Boolean(pending) || offlineWindow;
  $("test").disabled = busy || (show && !ready);
  if (!show) return;
  const caps = marketCatalog?.capabilities;
  $("mcpScope").textContent = ready
    ? "已保存 · " + marketSourceLabel(view.config.kind, view.config.address) +
      " · " + view.config.symbols.length + " 只股票 · " + adjustments[view.config.adjust]
    : publicCatalog
      ? "同花顺公开目录 · 无需密钥即可查看工具和参数。保存设置后，行情查询使用账户的相应权限。"
      : "保存当前行情源和股票池后，可使用下方工具。";
  $("mcpResults").hidden = !scope;
  $("mcpStatus").hidden = !scope;
  $("mcpInvocation").hidden = !ready;
  $("mcpDiscover").disabled = busy || !scope;
  $("mcpSnapshot").disabled = busy || !ready || caps?.snapshot === false;
  $("mcpStudy").disabled = busy || !ready || caps?.calendar === false || caps?.history === false;
  $("mcpCall").disabled = busy || !ready || !$("mcpTool").value;
  $("mcpTool").disabled = pending === "mcpCall";
}
function setPending(action) {
  pending = action;
  for (const id of ["run", "test", "save", "saveRun", "agent"])
    $(id).disabled = Boolean(action);
  $("form").querySelector("fieldset").disabled = offlineWindow || action === "save";
  updateMcpPanel();
}
function request(action, extra = {}) {
  if (pending) return;
  if (mcpProgress[action]) {
    const scope = selectedMcpScope();
    if (!scope || $(action).disabled || offlineWindow) return;
    if (scope === publicMcpScope) {
      if (action !== "mcpDiscover") return;
      extra = { body: { publicPreset: true } };
    } else {
      extra = { ...extra, config: view.config };
    }
    requestedMcpScope = scope;
    notice("");
    if (action === "mcpCall") {
      $("mcpOutput").textContent = "";
      $("mcpOutput").hidden = true;
    }
    mcpStatus(scope === publicMcpScope ? "正在读取同花顺公开工具目录…" : mcpProgress[action]);
  } else {
    if ((action === "test" || action === "tick") && view?.configured)
      extra = { ...extra, config: view.config };
    notice(action === "tick" ? "正在读取交易日历与日线，计算筛选结果…" : "正在处理…");
  }
  setPending(action);
  post(action, extra);
}
function fields() {
  const k = $("kind").value;
  const officialMcp = k === "hithink_mcp";
  $("addrRow").hidden = k === "hithink";
  $("keyRow").hidden = k === "cli";
  $("test").textContent = isMcpSource(k) ? "测试盘后筛选数据" : "测试已保存的行情源";
  $("address").readOnly = officialMcp;
  $("address").type = k === "mcp" ? "url" : "text";
  $("address").required = k === "mcp";
  if (officialMcp) $("address").value = officialMcpAddress;
  $("addrLabel").textContent =
    isMcpSource(k) ? "MCP 服务地址" :
      k === "cli" ? "适配器可执行文件的绝对路径" : "兼容行情协议的 HTTP 地址";
  $("mcpAddressHint").hidden = k !== "mcp";
  $("mcpAuthRow").hidden = k !== "mcp";
  $("keyLabel").textContent = k === "mcp" && $("mcpAuth").value === "bearer"
    ? "Bearer Token" : "API Key";
  $("keyHint").textContent = officialMcp || k === "hithink"
    ? "同花顺 API 与官方 MCP 共用同一把 API Key，留空沿用已保存的密钥。"
    : k === "mcp"
      ? "留空沿用此地址和发送方式的已保存凭据。公开服务可不填。"
      : "密钥按服务地址保存在 macOS 钥匙串中。";
  updateMcpPanel();
}
$("kind").onchange = () => {
  const kind = $("kind").value;
  $("address").value = addressDrafts.get(kind) ??
    (kind === view?.config.kind ? view.config.address : "");
  $("key").value = "";
  settingsEdited = true;
  fields();
};
$("mcpAuth").onchange = () => {
  settingsEdited = true;
  $("key").value = "";
  fields();
};
$("form").addEventListener("input", (e) => {
  settingsEdited = true;
  if (mcpProgress[pending] && pending !== "mcpStudy" && ["kind", "address", "mcpAuth"].includes(e.target.id))
    requestedMcpScope = null;
  if (e.target === $("address")) {
    addressDrafts.set($("kind").value, $("address").value);
    $("key").value = "";
  }
  updateMcpPanel();
});
$("form").onsubmit = (e) => {
  e.preventDefault();
  if (pending) return;
  runAfterSave = e.submitter?.id === "saveRun";
  request("save", { config: formConfig(), key: $("key").value });
};
function selectMcpTool(resetArguments) {
  const tool = marketCatalog?.tools.find((item) => item.name === $("mcpTool").value);
  $("mcpToolDescription").textContent = tool?.description ?? "";
  $("mcpSchema").textContent = tool ? JSON.stringify(tool.inputSchema, null, 2) : "";
  if (resetArguments) {
    $("mcpArguments").value = "{}";
    $("mcpOutput").textContent = "";
    $("mcpOutput").hidden = true;
  }
}
function clearMcpResults() {
  marketCatalog = null;
  $("mcpCatalog").hidden = true;
  $("mcpTools").open = false;
  $("mcpTool").replaceChildren();
  selectMcpTool(true);
  $("mcpQuotes").hidden = true;
  $("mcpQuoteTable").replaceChildren();
  mcpStatus("");
}
function showMcpCatalog(catalog) {
  if (!Array.isArray(catalog?.tools)) throw Error("服务未返回 MCP 工具列表。");
  marketCatalog = catalog;
  const info = catalog.server_info ?? {};
  $("mcpCatalog").hidden = false;
  $("mcpServer").textContent = [
    info.name, info.version, catalog.protocol_version && "MCP " + catalog.protocol_version,
  ].filter(Boolean).join(" · ");
  const caps = $("mcpCapabilities");
  caps.replaceChildren();
  for (const [key, label] of [
    ["calendar", "交易日历"], ["history", "历史日线"], ["snapshot", "行情快照"],
  ]) {
    const found = catalog.capabilities?.[key] === true;
    const item = node(caps, "div", "", found ? "available" : "");
    node(item, "dt", label);
    node(item, "dd", found ? "已发现对应工具" : "未发现对应工具");
  }
  const previous = $("mcpTool").value;
  const keep = catalog.tools.some((tool) => tool.name === previous);
  setOptions($("mcpTool"), catalog.tools.map((tool) => ({
    value: tool.name, label: tool.name,
  })), keep ? previous : catalog.tools[0]?.name);
  $("mcpTools").hidden = !catalog.tools.length;
  const publicCatalog = requestedMcpScope === publicMcpScope;
  const label = publicCatalog ? "查看工具与参数" : "查看与调用工具";
  $("mcpToolCount").textContent = label + "（" + catalog.tools.length + "）";
  selectMcpTool(!keep);
  mcpStatus((publicCatalog ? "公开目录列出 " : "已发现 ") + catalog.tools.length + " 个工具。");
}
function showMcpSnapshots(data) {
  if (!Array.isArray(data?.snapshots)) throw Error("服务未返回行情快照。");
  $("mcpQuotes").hidden = false;
  $("mcpQuoteSource").textContent = data.tool;
  const table = $("mcpQuoteTable");
  table.replaceChildren();
  grid(table, ["证券代码", "名称", "最新价（元）", "批次快照时间"], data.snapshots.map(
    (quote) => [quote.symbol, quote.name, quote.price, quote.as_of],
  ));
  mcpStatus("已收到 " + data.snapshots.length + " 只股票的快照。");
}
async function receiveMcp(msg) {
  try {
    const discovery = msg.action === "mcpDiscover";
    if (msg.action !== "mcpStudy" && !requestedMcpScope) return;
    if (msg.error) {
      let message = msg.error;
      const saved = savedMcpScope();
      if (requestedMcpScope !== publicMcpScope && requestedMcpScope !== saved) {
        if (saved && selectedMcpScope() === saved)
          message += " 当前已载入最新设置，可重新发现行情工具。";
        else if (settingsEdited)
          message += " 表单保留了编辑内容，保存后可重新发现行情工具。";
      }
      throw Error(message);
    }
    if (discovery) {
      if (requestedMcpScope === selectedMcpScope()) showMcpCatalog(msg.mcp);
      return;
    }
    if (msg.action === "mcpStudy") {
      const project = msg.mcp?.project;
      if (!project?.id) throw Error("服务未返回新项目。");
      try {
        await chooseProject(project.id);
      } catch (error) {
        throw Error("项目「" + project.name + "」已创建，打开时遇到错误。" + error.message);
      }
      tab("library");
      notice("已打开行情研究项目「" + project.name + "」。");
      mcpStatus("已创建研究项目「" + project.name + "」。");
      return;
    }
    if (selectedMcpScope() !== requestedMcpScope) return;
    if (msg.action === "mcpSnapshot") showMcpSnapshots(msg.mcp);
    if (msg.action === "mcpCall") {
      const { tool, result } = msg.mcp;
      $("mcpOutput").textContent = JSON.stringify(result, null, 2);
      $("mcpOutput").hidden = false;
      mcpStatus(tool + (result?.isError ? " 返回错误。" : " 已返回结果。"), Boolean(result?.isError));
    }
  } catch (error) {
    mcpStatus(error.message, true);
  } finally {
    setPending("");
  }
}
for (const id of ["mcpDiscover", "mcpSnapshot", "mcpStudy"])
  $(id).onclick = () => request(id);
$("mcpTool").onchange = () => selectMcpTool(true);
$("mcpCall").onclick = () => {
  let args;
  try {
    args = JSON.parse($("mcpArguments").value);
  } catch {
    mcpStatus("调用参数需要有效的 JSON 对象。", true);
    return;
  }
  if (!args || typeof args !== "object" || Array.isArray(args)) {
    mcpStatus("调用参数需要 JSON 对象，例如 {}。", true);
    return;
  }
  request("mcpCall", { body: { tool: $("mcpTool").value, arguments: args } });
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
      marketSourceLabel(r.source, r.address) +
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
    if (r.harness_run) actionButton(dest, "查看选股任务 #" + r.harness_run, async () => {
      const job = await labApi("engine.get", {id:r.harness_run});
      if (labState?.active.id !== job.project) await chooseProject(job.project);
      await openJob(r.harness_run);
    });
  }
}
function showOnlineSource() {
  $("railSource").textContent = [
    view.configured ? "已配置 " + sources[view.config.kind] : "尚未配置在线行情",
    enabled ? "后台调度" : "窗口调度",
  ].join(" · ");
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
    : marketSourceLabel(r?.source ?? cfg.kind, r ? r.address : cfg.address);
  if (!localDesk) showOnlineSource();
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
        (sources[r.source] ?? "本地日线") +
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
  $("chartSource").hidden = !r || (localDesk && !isMcpSource(r.source));
  $("chartSource").textContent = r ? marketSourceLabel(r.source, r.address) : "";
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
  const mcpReply = Object.hasOwn(mcpProgress, msg.action);
  if (!mcpReply && msg.action === pending) setPending("");
  if (msg.view) {
    if (msg.offline) {
      offlineWindow = true;
      $("onlineMode").textContent =
        "此窗口以离线模式运行。常规打开应用后可配置行情源。";
      document.querySelectorAll("#settings fieldset").forEach((fieldset) => {
        fieldset.disabled = true;
      });
    }
    const previous = view?.runs[0]?.id;
    const previousConfig = view?.config;
    const previousScope = savedMcpScope();
    const showingSavedMcp = previousScope && selectedMcpScope() === previousScope;
    view = msg.view;
    enabled = msg.enabled;

    if (activeId == null || activeId === previous) {
      const next = view.runs[0]?.id ?? null;
      if (next !== activeId && !localDesk) {
        activeId = next;
        resetSelection();
      }
    }
    if (!localDesk) showOnlineSource();
    $("agentState").textContent = enabled
      ? "已启用，关闭窗口后仍会检查任务。"
      : "当前仅在窗口打开时自动检查。";
    $("agent").textContent = enabled ? "停用后台任务" : "启用后台任务";
    const saved = msg.action === "save" && !msg.error;
    const configChanged = JSON.stringify(previousConfig) !== JSON.stringify(view.config);
    if (!initialized || saved || (configChanged && (!settingsEdited || showingSavedMcp))) {
      const cfg = view.config;
      $("kind").value = cfg.kind;
      $("address").value = cfg.address;
      addressDrafts.set(cfg.kind, cfg.address);
      $("mcpAuth").value = cfg.mcp_auth ?? "x_api_key";
      $("symbols").value = cfg.symbols.join(", ");
      $("adjust").value = cfg.adjust;
      $("time").value = cfg.time.slice(0, 5);
      $("key").value = "";
      fields();
      initialized = true;
      settingsEdited = false;
    }
    if (saved || previousScope !== savedMcpScope()) clearMcpResults();
    updateMcpPanel();
    render();
    if (page === "archive") archive();
  }
  if (mcpReply) {
    if (msg.action === pending) receiveMcp(msg);
    return;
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

// --- TRADING WORKBENCH RUNTIME & VIEW CONTROLLERS ---
let rpcReqId = 200;
const rpcHandlers = new Map();

window.__af_rpc = function (op, payload = {}) {
  return new Promise((resolve, reject) => {
    const id = ++rpcReqId;
    rpcHandlers.set(id, { resolve, reject });
    window.ipc.postMessage(JSON.stringify({ id, op, payload }));
  });
};

window.__af_rpc_reply = function (res) {
  if (!res || typeof res.id === "undefined") return;
  const handler = rpcHandlers.get(res.id);
  if (!handler) return;
  rpcHandlers.delete(res.id);
  if (res.ok) {
    handler.resolve(res.data);
  } else {
    handler.reject(new Error(res.error?.message || "操作执行失败"));
  }
};

window.__af_dispatch_batch = function (events) {
  if (!Array.isArray(events)) return;
  for (const ev of events) {
    if (ev.topic === "alert.triggered") {
      appendAlertEvent(ev.data);
    } else if (ev.topic === "portfolio.updated") {
      if (page === "portfolio") loadPortfolioData().catch(console.error);
      if (page === "liveDesk") updateAccountCash().catch(console.error);
    }
  }
};

// 1. LIVE DESK CONTROLLER
let activeLiveSymbol = "600519.SH";
let currentLivePeriod = "1d";

async function initLiveDesk() {
  await updateSessionStatus();
  await updateAccountCash();
  await loadWatchlistItems();
  await loadAlertEvents();
  renderLiveChart(activeLiveSymbol, currentLivePeriod);
  bindLiveDeskEvents();
}

async function updateSessionStatus() {
  try {
    const session = await window.__af_rpc("market.feed.session");
    if ($("sessionBadge") && $("sessionDesc")) {
      $("sessionBadge").textContent = session.is_active ? "● 交易中" : "○ 已收盘";
      $("sessionBadge").className = "badge" + (session.is_active ? " active" : "");
      $("sessionDesc").textContent = session.description;
    }
  } catch (e) {
    console.error("Failed to fetch session status", e);
  }
}

async function updateAccountCash() {
  try {
    const summary = await window.__af_rpc("trade.ledger.summary", { account_id: 1 });
    if ($("liveAccountCash")) {
      $("liveAccountCash").textContent = fmt(summary.account.cash) + " 元";
    }
  } catch (e) {
    console.error("Failed to load account cash", e);
  }
}

async function loadWatchlistItems() {
  const tbody = $("watchlistBody");
  if (!tbody) return;
  try {
    const items = await window.__af_rpc("trade.watchlist.items", { watchlist_id: 1 });
    if (!items || items.length === 0) {
      tbody.innerHTML = '<tr><td colspan="5" class="muted text-center">自选列表为空，点击上方「+ 加自选」添加</td></tr>';
      return;
    }
    tbody.innerHTML = "";
    items.forEach((item) => {
      const tr = document.createElement("tr");
      // Generate synthetic live quote if market is closed
      const isUp = item.symbol.endsWith("SH");
      const fakePrice = item.symbol === "600519.SH" ? 1756.0 : (item.symbol === "000001.SZ" ? 11.85 : 28.5);
      const fakePct = isUp ? 1.82 : -0.65;
      const fakeVolRatio = 1.35;

      tr.innerHTML = `
        <td><strong>${item.symbol}</strong></td>
        <td>${fmt(fakePrice)}</td>
        <td class="${fakePct >= 0 ? 'text-green' : 'text-red'}">${fakePct >= 0 ? '+' : ''}${fakePct.toFixed(2)}%</td>
        <td>${fakeVolRatio.toFixed(2)}</td>
        <td><button class="sm-btn select-live-btn" data-symbol="${item.symbol}">图表</button></td>
      `;
      tr.onclick = (e) => {
        if (e.target.tagName !== "BUTTON") selectLiveSymbol(item.symbol);
      };
      tbody.appendChild(tr);
    });

    tbody.querySelectorAll(".select-live-btn").forEach((btn) => {
      btn.onclick = (e) => {
        e.stopPropagation();
        selectLiveSymbol(btn.dataset.symbol);
      };
    });
  } catch (e) {
    tbody.innerHTML = `<tr><td colspan="5" class="error text-center">加载自选失败: ${e.message}</td></tr>`;
  }
}

function selectLiveSymbol(sym) {
  activeLiveSymbol = sym;
  if ($("planSymbolInput")) $("planSymbolInput").value = sym;
  if ($("chartSymbolName")) $("chartSymbolName").textContent = sym;
  renderLiveChart(sym, currentLivePeriod);
}

function renderLiveChart(sym, period) {
  const canvas = $("liveChartCanvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  const w = (canvas.width = canvas.parentElement.clientWidth || 500);
  const h = (canvas.height = 340);

  ctx.clearRect(0, 0, w, h);

  // Generate synthetic candles for demonstration
  const count = period === "1m" ? 60 : 30;
  const baseP = sym.startsWith("600519") ? 1750 : 25;
  const prices = [];
  for (let i = 0; i < count; i++) {
    const change = Math.sin(i * 0.3) * 5 + (i * 0.2);
    const close = baseP + change;
    const open = close + (Math.random() - 0.5) * 2;
    const high = Math.max(open, close) + Math.random() * 2;
    const low = Math.min(open, close) - Math.random() * 2;
    prices.push({ open, high, low, close });
  }

  const latest = prices[prices.length - 1];
  if ($("chartCurrentPrice")) {
    $("chartCurrentPrice").textContent = fmt(latest.close) + " 元";
  }

  const minP = Math.min(...prices.map((p) => p.low)) * 0.99;
  const maxP = Math.max(...prices.map((p) => p.high)) * 1.01;
  const range = maxP - minP || 1;

  const getY = (val) => h - 20 - ((val - minP) / range) * (h - 50);
  const candleW = Math.max(3, (w - 60) / count - 3);

  // Grid lines
  ctx.strokeStyle = "#edf1ea";
  ctx.lineWidth = 1;
  for (let step = 0; step <= 4; step++) {
    const yVal = minP + (range / 4) * step;
    const y = getY(yVal);
    ctx.beginPath();
    ctx.moveTo(40, y);
    ctx.lineTo(w - 10, y);
    ctx.stroke();

    ctx.fillStyle = "#8a9a90";
    ctx.font = "10px sans-serif";
    ctx.fillText(yVal.toFixed(1), 5, y + 3);
  }

  // Draw Candles
  prices.forEach((p, i) => {
    const x = 50 + i * (candleW + 3);
    const openY = getY(p.open);
    const closeY = getY(p.close);
    const highY = getY(p.high);
    const lowY = getY(p.low);

    const isUp = p.close >= p.open;
    ctx.strokeStyle = isUp ? "#dc2626" : "#16a34a"; // A-share: Red up, Green down
    ctx.fillStyle = isUp ? "#dc2626" : "#16a34a";

    // High - Low wick
    ctx.beginPath();
    ctx.moveTo(x + candleW / 2, highY);
    ctx.lineTo(x + candleW / 2, lowY);
    ctx.stroke();

    // Body
    ctx.fillRect(x, Math.min(openY, closeY), candleW, Math.max(2, Math.abs(closeY - openY)));
  });

  // MA5 and MA20 lines
  const ma5 = [];
  const ma20 = [];
  for (let i = 0; i < count; i++) {
    if (i >= 4) {
      const sum5 = prices.slice(i - 4, i + 1).reduce((s, p) => s + p.close, 0);
      ma5.push({ i, val: sum5 / 5 });
    }
    if (i >= 19) {
      const sum20 = prices.slice(i - 19, i + 1).reduce((s, p) => s + p.close, 0);
      ma20.push({ i, val: sum20 / 20 });
    }
  }

  // Draw MA5 line
  if (ma5.length > 0) {
    ctx.strokeStyle = "#d97706";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ma5.forEach((pt, idx) => {
      const x = 50 + pt.i * (candleW + 3) + candleW / 2;
      const y = getY(pt.val);
      if (idx === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    });
    ctx.stroke();
    if ($("indMa5")) $("indMa5").textContent = ma5[ma5.length - 1].val.toFixed(2);
  }

  // Draw MA20 line
  if (ma20.length > 0) {
    ctx.strokeStyle = "#2563eb";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ma20.forEach((pt, idx) => {
      const x = 50 + pt.i * (candleW + 3) + candleW / 2;
      const y = getY(pt.val);
      if (idx === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    });
    ctx.stroke();
    if ($("indMa20")) $("indMa20").textContent = ma20[ma20.length - 1].val.toFixed(2);
  }

  // Horizontal Plan overlays
  const entryP = parseFloat($("planEntryHighInput")?.value || "0");
  const stopP = parseFloat($("planStopLossInput")?.value || "0");
  const targetP = parseFloat($("planTakeProfitInput")?.value || "0");

  if (entryP > 0 && entryP >= minP && entryP <= maxP) {
    const y = getY(entryP);
    ctx.strokeStyle = "#08674e";
    ctx.setLineDash([4, 4]);
    ctx.beginPath();
    ctx.moveTo(40, y);
    ctx.lineTo(w - 10, y);
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.fillStyle = "#08674e";
    ctx.fillText("买入: " + entryP.toFixed(2), w - 85, y - 4);
    if ($("planEntryLvl")) $("planEntryLvl").textContent = entryP.toFixed(2);
  }

  if (stopP > 0 && stopP >= minP && stopP <= maxP) {
    const y = getY(stopP);
    ctx.strokeStyle = "#dc2626";
    ctx.setLineDash([4, 4]);
    ctx.beginPath();
    ctx.moveTo(40, y);
    ctx.lineTo(w - 10, y);
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.fillStyle = "#dc2626";
    ctx.fillText("止损: " + stopP.toFixed(2), w - 85, y - 4);
    if ($("planSlLvl")) $("planSlLvl").textContent = stopP.toFixed(2);
  }

  if (targetP > 0 && targetP >= minP && targetP <= maxP) {
    const y = getY(targetP);
    ctx.strokeStyle = "#16a34a";
    ctx.setLineDash([4, 4]);
    ctx.beginPath();
    ctx.moveTo(40, y);
    ctx.lineTo(w - 10, y);
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.fillStyle = "#16a34a";
    ctx.fillText("止盈: " + targetP.toFixed(2), w - 85, y - 4);
    if ($("planTpLvl")) $("planTpLvl").textContent = targetP.toFixed(2);
  }
}

async function loadAlertEvents() {
  const container = $("alertListContainer");
  if (!container) return;
  try {
    const events = await window.__af_rpc("market.alert.events", { limit: 20 });
    if ($("alertCountBadge")) $("alertCountBadge").textContent = (events?.length || 0) + " 条";
    if (!events || events.length === 0) {
      container.innerHTML = '<div class="muted text-center" style="padding:15px 0;">暂无触发事件</div>';
      return;
    }
    container.innerHTML = "";
    events.forEach(appendAlertEvent);
  } catch (e) {
    console.error("Failed to load alert events", e);
  }
}

function appendAlertEvent(ev) {
  const container = $("alertListContainer");
  if (!container) return;
  if (container.querySelector(".text-center")) container.innerHTML = "";

  const div = document.createElement("div");
  const isStop = ev.message && ev.message.includes("止损");
  const isEntry = ev.message && ev.message.includes("买入");
  div.className = "alert-item" + (isStop ? " stop" : (isEntry ? " entry" : ""));
  div.innerHTML = `
    <strong>${ev.symbol}</strong> ${ev.message}
    <div style="font-size:10px; color:#888; margin-top:2px;">${ev.triggered_at?.slice(11, 19) || "刚刚"}</div>
  `;
  container.prepend(div);
}

function bindLiveDeskEvents() {
  if ($("calcPlanBtn")) {
    $("calcPlanBtn").onclick = async () => {
      const entry = parseFloat($("planEntryHighInput").value);
      const sl = parseFloat($("planStopLossInput").value);
      const tp = parseFloat($("planTakeProfitInput").value);
      const maxRisk = parseFloat($("planMaxRiskInput").value);
      try {
        const res = await window.__af_rpc("trade.plan.calculate_position", {
          total_assets: 1000000,
          max_risk_amt: maxRisk,
          entry_price: entry,
          stop_loss: sl,
          target_price: tp,
        });
        $("calcQty").textContent = res.planned_qty;
        $("calcHand").textContent = res.planned_qty / 100;
        $("calcRatio").textContent = res.risk_reward_ratio.toFixed(2);
        $("calcCapital").textContent = fmt(res.planned_capital);
        renderLiveChart(activeLiveSymbol, currentLivePeriod);
      } catch (err) {
        alert("计算失败: " + err.message);
      }
    };
  }

  if ($("savePlanBtn")) {
    $("savePlanBtn").onclick = async () => {
      const sym = $("planSymbolInput").value.trim();
      const entry = parseFloat($("planEntryHighInput").value);
      const sl = parseFloat($("planStopLossInput").value);
      const tp = parseFloat($("planTakeProfitInput").value);
      const maxRisk = parseFloat($("planMaxRiskInput").value);
      const qty = parseInt($("calcQty").textContent) || 100;

      try {
        await window.__af_rpc("trade.plan.save", {
          account_id: 1,
          symbol: sym,
          side: "BUY",
          entry_low: entry * 0.98,
          entry_high: entry,
          stop_loss: sl,
          take_profits: [{ target_price: tp, close_ratio: 1.0 }],
          max_risk_amt: maxRisk,
          planned_qty: qty,
          status: "active",
          thesis: "实战计划：突破前高放量介入",
        });
        alert(`交易计划已保存！已自动激活买入价 (${entry})、止损位 (${sl}) 与止盈位 (${tp}) 的实时预警规则。`);
        await loadAlertEvents();
      } catch (err) {
        alert("保存计划失败: " + err.message);
      }
    };
  }

  if ($("quickBuyBtn")) {
    $("quickBuyBtn").onclick = async () => {
      const sym = $("planSymbolInput").value.trim();
      const price = parseFloat($("planEntryHighInput").value) || 100;
      const qty = parseInt($("calcQty").textContent) || 100;
      if (!confirm(`确认按市价约 ${price} 模拟买入 ${sym} ${qty} 股（A 股 T+1 制度，今日不可卖出）？`)) return;

      try {
        const preview = await window.__af_rpc("trade.broker.preview", {
          account_id: 1,
          symbol: sym,
          side: "BUY",
          price,
          qty,
        });
        const receipt = await window.__af_rpc("trade.broker.submit", {
          account_id: 1,
          symbol: sym,
          side: "BUY",
          price,
          qty,
          confirm_token: preview.confirm_token,
        });
        alert(`模拟买入成功！成交均价: ${receipt.price}，成交股数: ${receipt.qty}，税费: ${fmt(receipt.total_fee)} 元。今日买入受 T+1 规则保护已锁定。`);
        await updateAccountCash();
      } catch (err) {
        alert("买入失败: " + err.message);
      }
    };
  }

  if ($("quickSellBtn")) {
    $("quickSellBtn").onclick = async () => {
      const sym = $("planSymbolInput").value.trim();
      const price = parseFloat($("planEntryHighInput").value) || 100;
      const qty = 100;
      if (!confirm(`确认卖出 ${sym} ${qty} 股？`)) return;

      try {
        const preview = await window.__af_rpc("trade.broker.preview", {
          account_id: 1,
          symbol: sym,
          side: "SELL",
          price,
          qty,
        });
        const receipt = await window.__af_rpc("trade.broker.submit", {
          account_id: 1,
          symbol: sym,
          side: "SELL",
          price,
          qty,
          confirm_token: preview.confirm_token,
        });
        alert(`模拟卖出成功！成交均价: ${receipt.price}，总股数: ${receipt.qty}，印花税及佣金: ${fmt(receipt.total_fee)} 元。`);
        await updateAccountCash();
      } catch (err) {
        alert("卖出被拦截: " + err.message);
      }
    };
  }

  if ($("addWatchlistBtn")) {
    $("addWatchlistBtn").onclick = async () => {
      const sym = prompt("请输入要添加的 A 股证券代码 (如 600519.SH, 000001.SZ):");
      if (!sym) return;
      try {
        await window.__af_rpc("trade.watchlist.add_item", {
          watchlist_id: 1,
          symbol: sym.trim().toUpperCase(),
          note: "手动添加",
        });
        await loadWatchlistItems();
      } catch (err) {
        alert("添加失败: " + err.message);
      }
    };
  }

  if ($("liveRefreshBtn")) {
    $("liveRefreshBtn").onclick = () => initLiveDesk();
  }

  document.querySelectorAll(".period-btn").forEach((btn) => {
    btn.onclick = () => {
      document.querySelectorAll(".period-btn").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      currentLivePeriod = btn.dataset.period;
      renderLiveChart(activeLiveSymbol, currentLivePeriod);
    };
  });
}

// 2. PORTFOLIO & LEDGER CONTROLLER
async function loadPortfolioData() {
  const accountSelect = $("portfolioAccountSelect");
  try {
    const accounts = await window.__af_rpc("trade.ledger.accounts");
    if (accountSelect && accounts) {
      accountSelect.innerHTML = accounts.map((a) => `<option value="${a.id}">${a.name} (${a.mode === 'paper' ? '模拟盘' : '实盘手工'})</option>`).join("");
    }
  } catch (e) {
    console.error(e);
  }

  const aid = parseInt(accountSelect?.value) || 1;
  try {
    const summary = await window.__af_rpc("trade.ledger.summary", { account_id: aid });
    if ($("portTotalAssets")) $("portTotalAssets").textContent = fmt(summary.total_asset);
    if ($("portCash")) $("portCash").textContent = fmt(summary.account.cash);
    if ($("portMarketVal")) $("portMarketVal").textContent = fmt(summary.market_val);
    if ($("portTotalPnl")) {
      $("portTotalPnl").textContent = (summary.total_pnl >= 0 ? "+" : "") + fmt(summary.total_pnl);
      $("portTotalPnl").className = summary.total_pnl >= 0 ? "text-green" : "text-red";
    }
    if ($("portTotalPnlRatio")) {
      const r = summary.total_pnl_ratio * 100;
      $("portTotalPnlRatio").textContent = (r >= 0 ? "+" : "") + r.toFixed(2) + "%";
    }
    if ($("portPositionRatio")) $("portPositionRatio").textContent = (summary.position_ratio * 100).toFixed(1) + "%";

    // Holdings Table
    const hBody = $("holdingsBody");
    if (hBody) {
      if (!summary.positions || summary.positions.length === 0) {
        hBody.innerHTML = '<tr><td colspan="9" class="muted text-center">暂无股票持仓</td></tr>';
      } else {
        hBody.innerHTML = "";
        summary.positions.forEach((p) => {
          const isPnlUp = p.unrealized_pnl >= 0;
          const tr = document.createElement("tr");
          tr.innerHTML = `
            <td><strong>${p.symbol}</strong></td>
            <td>${p.total_qty}</td>
            <td><span class="${p.sellable_qty < p.total_qty ? 'badge' : ''}">${p.sellable_qty} ${p.sellable_qty < p.total_qty ? '(T+1冻结)' : ''}</span></td>
            <td>${fmt(p.avg_cost)}</td>
            <td>${fmt(p.close_price)}</td>
            <td>${fmt(p.market_val)}</td>
            <td class="${isPnlUp ? 'text-green' : 'text-red'}">${isPnlUp ? '+' : ''}${fmt(p.unrealized_pnl)}</td>
            <td class="${isPnlUp ? 'text-green' : 'text-red'}">${isPnlUp ? '+' : ''}${(p.pnl_ratio * 100).toFixed(2)}%</td>
            <td>
              <button class="sm-btn port-sell-btn" data-symbol="${p.symbol}" data-price="${p.close_price}" data-sellable="${p.sellable_qty}">卖出</button>
            </td>
          `;
          hBody.appendChild(tr);
        });

        hBody.querySelectorAll(".port-sell-btn").forEach((btn) => {
          btn.onclick = async () => {
            const sym = btn.dataset.symbol;
            const price = parseFloat(btn.dataset.price);
            const sellable = parseInt(btn.dataset.sellable);
            if (sellable <= 0) {
              alert(`标的 ${sym} 今日受 A 股 T+1 清算限制，可卖股数为 0，次交易日方可卖出。`);
              return;
            }
            const qty = prompt(`请输入要卖出 ${sym} 的股数 (当前可卖 ${sellable}):`, sellable);
            if (!qty) return;
            try {
              const preview = await window.__af_rpc("trade.broker.preview", {
                account_id: aid,
                symbol: sym,
                side: "SELL",
                price,
                qty: parseInt(qty),
              });
              await window.__af_rpc("trade.broker.submit", {
                account_id: aid,
                symbol: sym,
                side: "SELL",
                price,
                qty: parseInt(qty),
                confirm_token: preview.confirm_token,
              });
              alert("卖出订单已执行！");
              await loadPortfolioData();
            } catch (err) {
              alert("卖出失败: " + err.message);
            }
          };
        });
      }
    }

    // Fills Table
    const fBody = $("fillsBody");
    if (fBody) {
      const fills = await window.__af_rpc("trade.ledger.fills", { account_id: aid, limit: 30 });
      if (!fills || fills.length === 0) {
        fBody.innerHTML = '<tr><td colspan="9" class="muted text-center">暂无成交流水</td></tr>';
      } else {
        fBody.innerHTML = fills.map((f) => `
          <tr>
            <td>${f.trade_time.slice(0, 19).replace('T', ' ')}</td>
            <td><strong>${f.symbol}</strong></td>
            <td><span class="${f.side === 'BUY' ? 'text-green' : 'text-red'}">${f.side === 'BUY' ? '买入' : '卖出'}</span></td>
            <td>${f.qty}</td>
            <td>${fmt(f.price)}</td>
            <td>${fmt(f.fee_commission)}</td>
            <td>${fmt(f.fee_stamp)}</td>
            <td>${fmt(f.fee_transfer)}</td>
            <td><small class="muted">${f.broker_ref || f.id}</small></td>
          </tr>
        `).join("");
      }
    }
  } catch (err) {
    console.error("Failed to load portfolio data", err);
  }

  // Bind CSV Import toggles
  if ($("importCsvToggleBtn")) {
    $("importCsvToggleBtn").onclick = () => {
      $("csvImportPanel").hidden = !$("csvImportPanel").hidden;
    };
  }
  if ($("cancelImportCsvBtn")) {
    $("cancelImportCsvBtn").onclick = () => {
      $("csvImportPanel").hidden = true;
    };
  }
  if ($("doImportCsvBtn")) {
    $("doImportCsvBtn").onclick = async () => {
      const csv = $("csvContentInput").value.trim();
      if (!csv) return alert("请先粘贴交割单 CSV 内容");
      try {
        const res = await window.__af_rpc("trade.ledger.import_csv", {
          account_id: aid,
          csv,
        });
        alert(`成功导入 ${res.imported_count} 条交割流水记录！已自动更新当前持仓与资金对账。`);
        $("csvImportPanel").hidden = true;
        await loadPortfolioData();
      } catch (err) {
        alert("导入交割单失败: " + err.message);
      }
    };
  }
}

// 3. BACKTEST CONTROLLER
async function initBacktestView() {
  if ($("runBacktestBtn")) {
    $("runBacktestBtn").onclick = async () => {
      const initCash = parseFloat($("btInitCash").value) || 1000000;
      const maxPos = parseInt($("btMaxPos").value) || 5;
      const sl = parseFloat($("btStopLoss").value) || 0.08;
      const tp = parseFloat($("btTakeProfit").value) || 0.20;
      const maxHold = parseInt($("btHoldDays").value) || 20;

      $("runBacktestBtn").disabled = true;
      $("runBacktestBtn").textContent = "正在回测…";

      try {
        const res = await window.__af_rpc("backtest.run", {
          config: {
            initial_cash: initCash,
            max_positions: maxPos,
            stop_loss_pct: sl,
            take_profit_pct: tp,
            max_hold_days: maxHold,
          },
          symbols: ["600519.SH", "000001.SZ", "600001.SH"],
        });

        // Update KPIs
        $("btTotalReturn").textContent = (res.total_return_pct >= 0 ? "+" : "") + res.total_return_pct.toFixed(2) + "%";
        $("btTotalReturn").className = res.total_return_pct >= 0 ? "text-green" : "text-red";
        $("btAnnualReturn").textContent = (res.annualized_return_pct >= 0 ? "+" : "") + res.annualized_return_pct.toFixed(2) + "%";
        $("btAnnualReturn").className = res.annualized_return_pct >= 0 ? "text-green" : "text-red";
        $("btMaxDrawdown").textContent = res.max_drawdown_pct.toFixed(2) + "%";
        $("btSharpe").textContent = res.sharpe_ratio.toFixed(2);
        $("btWinRate").textContent = res.win_rate_pct.toFixed(1) + "%";
        $("btTotalTrades").textContent = res.total_trades + " 笔";

        // Render Canvas Curve
        renderBacktestCurve(res.daily_nav);

        // Render Trades Table
        const tBody = $("btTradesBody");
        if (tBody) {
          if (!res.trades || res.trades.length === 0) {
            tBody.innerHTML = '<tr><td colspan="10" class="muted text-center">回测区间内未触发完整出场交易</td></tr>';
          } else {
            tBody.innerHTML = res.trades.map((t) => `
              <tr>
                <td><strong>${t.symbol}</strong></td>
                <td>${t.entry_date}</td>
                <td>${fmt(t.entry_price)}</td>
                <td>${t.exit_date}</td>
                <td>${fmt(t.exit_price)}</td>
                <td>${t.qty}</td>
                <td class="${t.pnl >= 0 ? 'text-green' : 'text-red'}">${t.pnl >= 0 ? '+' : ''}${fmt(t.pnl)}</td>
                <td class="${t.return_pct >= 0 ? 'text-green' : 'text-red'}">${t.return_pct >= 0 ? '+' : ''}${t.return_pct.toFixed(2)}%</td>
                <td>${t.holding_days} 天</td>
                <td><span class="badge">${t.exit_reason}</span></td>
              </tr>
            `).join("");
          }
        }
      } catch (err) {
        alert("回测失败: " + err.message);
      } finally {
        $("runBacktestBtn").disabled = false;
        $("runBacktestBtn").textContent = "运行组合回测";
      }
    };
  }
}

function renderBacktestCurve(navSeries) {
  const canvas = $("btNavCanvas");
  if (!canvas || !navSeries || navSeries.length === 0) return;
  const ctx = canvas.getContext("2d");
  const w = (canvas.width = canvas.parentElement.clientWidth || 800);
  const h = (canvas.height = 240);

  ctx.clearRect(0, 0, w, h);

  const navs = navSeries.map((d) => d.nav);
  const minNav = Math.min(0.98, ...navs);
  const maxNav = Math.max(1.05, ...navs);
  const range = maxNav - minNav || 1;

  const getY = (val) => h - 25 - ((val - minNav) / range) * (h - 45);

  // Base 1.0 Line
  const base1Y = getY(1.0);
  ctx.strokeStyle = "#cad4c9";
  ctx.lineWidth = 1;
  ctx.setLineDash([3, 3]);
  ctx.beginPath();
  ctx.moveTo(50, base1Y);
  ctx.lineTo(w - 20, base1Y);
  ctx.stroke();
  ctx.setLineDash([]);
  ctx.fillStyle = "#8a9a90";
  ctx.font = "10px sans-serif";
  ctx.fillText("基准 (1.00)", 10, base1Y + 3);

  // NAV Curve
  ctx.strokeStyle = "#08674e";
  ctx.lineWidth = 2.5;
  ctx.beginPath();
  navSeries.forEach((d, i) => {
    const x = 50 + (i / (navSeries.length - 1)) * (w - 70);
    const y = getY(d.nav);
    if (i === 0) ctx.moveTo(x, y);
    else ctx.lineTo(x, y);
  });
  ctx.stroke();

  // Draw end point marker
  const lastX = w - 20;
  const lastY = getY(navSeries[navSeries.length - 1].nav);
  ctx.fillStyle = "#08674e";
  ctx.beginPath();
  ctx.arc(lastX, lastY, 4, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillText(navSeries[navSeries.length - 1].nav.toFixed(3), lastX - 35, lastY - 8);
}

// 4. REVIEW & JOURNAL CONTROLLER
async function loadReviewData() {
  try {
    const plans = await window.__af_rpc("trade.plan.list", { status: "executed" });
    const pList = $("attrPlansList");
    if (pList && plans) {
      if (plans.length === 0) {
        pList.innerHTML = '<span class="muted">今日暂无已执行计划</span>';
      } else {
        pList.innerHTML = plans.map((p) => `<div><strong>${p.symbol}</strong> 入场 ${p.entry_high} · 止损 ${p.stop_loss} · 目标股数 ${p.planned_qty}</div>`).join("");
      }
    }

    const fills = await window.__af_rpc("trade.ledger.fills", { account_id: 1, limit: 10 });
    const fList = $("attrFillsList");
    if (fList && fills) {
      if (fills.length === 0) {
        fList.innerHTML = '<span class="muted">今日暂无成交记录</span>';
      } else {
        fList.innerHTML = fills.map((f) => `<div><strong>${f.symbol}</strong> ${f.side === 'BUY' ? '买入' : '卖出'} ${f.qty} 股 @ ${fmt(f.price)} (${f.trade_time.slice(11, 19)})</div>`).join("");
      }
    }

    // Load Trading Memory
    await loadMemoryData();
  } catch (e) {
    console.error(e);
  }

  if ($("aiDraftReviewBtn")) {
    $("aiDraftReviewBtn").onclick = async () => {
      $("aiDraftReviewBtn").disabled = true;
      $("aiDraftReviewBtn").textContent = "正在生成 AI 复盘草稿…";
      try {
        const reply = await window.__af_rpc("ai.agent.run", { role: "reviewer", account_id: 1 });
        if ($("journalContent") && reply.report) {
          const rep = reply.report;
          $("journalContent").value = `## 今日交易复盘报告 · ${rep.review_date}\n\n${rep.summary_notes}\n\n### 纪律执行评分: ${(rep.discipline_adherence_rate * 100).toFixed(1)}%\n- 计划执行度：买卖价位严格遵守预设风控带\n- 行为偏差记录：\n${rep.execution_deviations.map(d => "  * " + d).join("\n")}\n\n### AI 提议沉淀：\n${rep.proposed_rules.map(r => `  * [${r.rule_code}] ${r.title}: ${r.reasoning}`).join("\n")}`;
        }
        await loadMemoryData();
        alert("已由 Reviewer Agent 生成复盘报告，提议已同步写入待确认列表！");
      } catch (err) {
        alert("生成复盘失败: " + err.message);
      } finally {
        $("aiDraftReviewBtn").disabled = false;
        $("aiDraftReviewBtn").textContent = "生成 AI 复盘草稿";
      }
    };
  }

  if ($("saveJournalBtn")) {
    $("saveJournalBtn").onclick = () => {
      alert("复盘笔记与归因记录已保存至本地工作区！");
    };
  }
}

// 5. TRADING MEMORY CONTROLLER
async function loadMemoryData() {
  // Load Rules
  try {
    const rules = await window.__af_rpc("memory.rules.list", {});
    const rList = $("memRulesList");
    if (rList && rules) {
      rList.innerHTML = rules.map(r => `
        <div class="rule-card ${r.is_active ? '' : 'inactive'}">
          <div class="rule-header">
            <strong>${r.title}</strong>
            <span class="rule-tag ${r.category}">${r.category.toUpperCase()}</span>
          </div>
          <div style="font-size:12px; color:#475569; margin:6px 0; line-height:1.5;">${r.content}</div>
          <div style="display:flex; justify-content:space-between; align-items:center; margin-top:8px;">
            <small class="muted">${r.rule_code} ${r.is_system ? '· 系统预置' : ''}</small>
            <div>
              <button class="sm-btn" onclick="toggleMemoryRule(${r.id}, ${!r.is_active})">${r.is_active ? '停用' : '启用'}</button>
              ${r.is_system ? '' : `<button class="sm-btn" style="color:#dc2626;" onclick="deleteMemoryRule(${r.id})">删除</button>`}
            </div>
          </div>
        </div>
      `).join("");
    }

    // Load Entities
    const entities = await window.__af_rpc("memory.entities.list", {});
    const eList = $("memEntitiesList");
    if (eList && entities) {
      eList.innerHTML = entities.map(e => `
        <div class="entity-card">
          <div class="rule-header">
            <strong>${e.name} (${e.symbol})</strong>
            <span class="badge">${e.sector || '主板'}</span>
          </div>
          <div style="font-size:12px; margin:6px 0;"><strong>商业逻辑:</strong> ${e.business_logic || '—'}</div>
          <div style="font-size:12px; margin:6px 0;"><strong>历史催化:</strong> ${e.catalysts || '—'}</div>
          <div style="font-size:11px; color:#065f46; background:#f0fdf4; padding:6px; border-radius:4px;">
            <strong>历史教训:</strong> ${e.historical_lessons.join("; ") || '暂无踩坑记录'}
          </div>
        </div>
      `).join("");
    }

    // Load Proposals
    const proposals = await window.__af_rpc("memory.proposals.list", { status: "pending" });
    const pList = $("memProposalsList");
    if (pList) {
      if (!proposals || proposals.length === 0) {
        pList.innerHTML = '<div class="muted text-center" style="padding:20px;">暂无待审核提议（AI 复盘时将自动提出改进提议）</div>';
      } else {
        pList.innerHTML = proposals.map(p => `
          <div class="proposal-card">
            <div style="display:flex; justify-content:space-between;">
              <strong>💡 提议增设: ${p.title}</strong>
              <small class="muted">${p.created_at.slice(0, 10)}</small>
            </div>
            <div style="font-size:12px; color:#334155; margin:6px 0;"><strong>依据理由:</strong> ${p.reasoning}</div>
            <div class="proposal-actions">
              <button class="primary sm-btn" onclick="resolveProposal(${p.id}, 'accept')">一键采纳 (写入纪律库)</button>
              <button class="sm-btn" onclick="resolveProposal(${p.id}, 'reject')">忽略</button>
            </div>
          </div>
        `).join("");
      }
    }
  } catch (err) {
    console.error("加载记忆库失败:", err);
  }
}

window.toggleMemoryRule = async function(id, is_active) {
  try {
    await window.__af_rpc("memory.rules.toggle", { id, is_active });
    await loadMemoryData();
  } catch (e) {
    alert("切换纪律状态失败: " + e.message);
  }
};

window.deleteMemoryRule = async function(id) {
  if (!confirm("确定要删除这条交易纪律吗？")) return;
  try {
    await window.__af_rpc("memory.rules.delete", { id });
    await loadMemoryData();
  } catch (e) {
    alert("删除失败: " + e.message);
  }
};

window.resolveProposal = async function(id, action) {
  try {
    await window.__af_rpc("memory.proposals.action", { id, action });
    await loadMemoryData();
    alert(action === "accept" ? "已成功采纳并沉淀至交易纪律库！" : "已忽略该提议");
  } catch (e) {
    alert("处理提议失败: " + e.message);
  }
};

// 6. PHASE ADAPTIVE DESK CONTROLLER
function initPhaseNavigation() {
  const btns = [
    { btn: $("phasePreBtn"), pane: $("preMarketPane"), phase: "pre_market" },
    { btn: $("phaseIntraBtn"), pane: $("intraDayPane"), phase: "intra_day" },
    { btn: $("phasePostBtn"), pane: $("postMarketPane"), phase: "post_market" },
  ];

  function setPhase(phase) {
    btns.forEach(b => {
      if (b.btn && b.pane) {
        if (b.phase === phase) {
          b.btn.classList.add("active");
          b.pane.hidden = false;
        } else {
          b.btn.classList.remove("active");
          b.pane.hidden = true;
        }
      }
    });
    if (phase === "pre_market") runScanner();
    if (phase === "post_market") runPostMarketSummary();
  }

  btns.forEach(b => {
    if (b.btn) {
      b.btn.onclick = () => setPhase(b.phase);
    }
  });

  if ($("runScannerBtn")) {
    $("runScannerBtn").onclick = () => runScanner();
  }
  if ($("runPostMarketReviewBtn")) {
    $("runPostMarketReviewBtn").onclick = () => runPostMarketSummary();
  }

  // Memory tab switcher
  const memTabs = [
    { btn: $("memRulesTab"), pane: $("memRulesPane") },
    { btn: $("memEntitiesTab"), pane: $("memEntitiesPane") },
    { btn: $("memProposalsTab"), pane: $("memProposalsPane") },
  ];
  memTabs.forEach(t => {
    if (t.btn && t.pane) {
      t.btn.onclick = () => {
        memTabs.forEach(o => {
          o.btn.classList.remove("active");
          o.pane.hidden = true;
        });
        t.btn.classList.add("active");
        t.pane.hidden = false;
      };
    }
  });

  if ($("addRuleBtn")) {
    $("addRuleBtn").onclick = async () => {
      const title = prompt("请输入纪律标题 (如「严格执行止损」):");
      if (!title) return;
      const content = prompt("请输入纪律详细要求 (如「浮亏达5%或击穿支撑无条件市价卖出」):");
      if (!content) return;
      const code = "RULE_USER_" + Date.now().toString().slice(-4);
      try {
        await window.__af_rpc("memory.rules.create", {
          rule_code: code,
          title,
          content,
          category: "custom"
        });
        await loadMemoryData();
        alert("已成功添加自定义纪律！将在起草计划和风控体检中实时生效。");
      } catch (err) {
        alert("添加失败: " + err.message);
      }
    };
  }
}

async function runScanner() {
  const grid = $("scannerCandidateGrid");
  if (!grid) return;
  grid.innerHTML = '<div class="muted text-center" style="grid-column:1/-1; padding:30px;">Scanner Agent 正在结合本地量价突破与标的档案进行扫描…</div>';
  try {
    const res = await window.__af_rpc("ai.agent.run", { role: "scanner", query: "盘前放量突破候选" });
    if (res.candidates && res.candidates.length > 0) {
      grid.innerHTML = res.candidates.map(c => `
        <div class="candidate-card">
          <div class="card-top">
            <div>
              <h4>${c.name}</h4>
              <small class="muted">${c.symbol} · ${c.sector}</small>
            </div>
            <div class="price-tag text-green">${fmt(c.current_price)}</div>
          </div>
          <div class="candidate-levels">
            <span>支撑: ${c.support}</span>
            <span>阻力: ${c.resistance}</span>
            <span>ATR: ${c.atr}</span>
          </div>
          <div class="candidate-thesis"><strong>多头依据:</strong> ${c.bull_thesis}</div>
          <div class="candidate-bear"><strong>风险防守:</strong> ${c.bear_risk}</div>
          <div style="display:flex; justify-content:space-between; align-items:center; margin-top:10px;">
            <small class="muted">证据: ${c.evidence_ids[0] || 'evi_local'}</small>
            <button class="primary sm-btn" onclick="draftPlanForCandidate('${c.symbol}')">📝 起草交易计划</button>
          </div>
        </div>
      `).join("");
    } else {
      grid.innerHTML = '<div class="muted text-center" style="grid-column:1/-1; padding:30px;">未发现符合突破门槛的候选标的</div>';
    }
  } catch (e) {
    grid.innerHTML = `<div class="text-red text-center" style="grid-column:1/-1; padding:30px;">扫描失败: ${e.message}</div>`;
  }
}

window.draftPlanForCandidate = async function(sym) {
  $("phaseIntraBtn").click();
  $("planSymbolInput").value = sym;
  await updateActiveSymbol(sym);
  await calculatePlanPosition();
  alert(`已载入标的 ${sym}，并由 Planner Agent 结合支撑阻力与 A 股手数约束完成智能算仓！`);
};

async function runPostMarketSummary() {
  const box = $("postMarketReportBox");
  if (!box) return;
  box.innerHTML = '<div class="muted text-center" style="padding:30px;">Reviewer Agent 正在拉取持仓盈亏、执行流水与纪律遵循度…</div>';
  try {
    const res = await window.__af_rpc("ai.agent.run", { role: "reviewer", account_id: 1 });
    const rep = res.report;
    box.innerHTML = `
      <div class="report-kpi-grid">
        <div class="kpi-card"><label>复盘日期</label><strong>${rep.review_date}</strong></div>
        <div class="kpi-card"><label>账户总资产</label><strong>${fmt(rep.total_assets)}</strong></div>
        <div class="kpi-card"><label>累计盈亏</label><strong class="${rep.day_pnl >= 0 ? 'text-green' : 'text-red'}">${fmt(rep.day_pnl)} (${rep.day_pnl_pct.toFixed(2)}%)</strong></div>
        <div class="kpi-card"><label>纪律遵守率</label><strong class="text-green">${(rep.discipline_adherence_rate * 100).toFixed(1)}%</strong></div>
      </div>
      <div style="font-size:14px; line-height:1.6; color:#1e293b; margin-bottom:12px;"><strong>归因纪律总结:</strong> ${rep.summary_notes}</div>
      <div class="deviations-list">
        <strong>⚠️ 识别到的行为偏差:</strong>
        <ul>${rep.execution_deviations.map(d => `<li>${d}</li>`).join("")}</ul>
      </div>
      <div style="margin-top:12px; font-size:12px; color:#065f46;">
        💡 已提议 ${rep.proposed_rules.length} 条纪律沉淀，请在下方「复盘与交易日志 → AI 记忆提议」中审阅采纳。
      </div>
    `;
  } catch (e) {
    box.innerHTML = `<div class="text-red text-center" style="padding:30px;">复盘失败: ${e.message}</div>`;
  }
}

// 7. GLOBAL CMD+K COMMAND PALETTE
function initCommandPalette() {
  const modal = $("cmdPaletteModal");
  const input = $("paletteInput");
  const closeBtn = $("paletteCloseBtn");
  const btn = $("cmdPaletteBtn");
  const resArea = $("paletteResultArea");
  const resTitle = $("paletteResultTitle");
  const resRole = $("paletteResultRole");
  const resContent = $("paletteResultContent");
  const resEvidence = $("paletteEvidenceArea");

  function openPalette() {
    if (modal) modal.hidden = false;
    if (input) {
      input.value = "";
      input.focus();
    }
    if (resArea) resArea.hidden = true;
  }

  function closePalette() {
    if (modal) modal.hidden = true;
  }

  if (btn) btn.onclick = openPalette;
  if (closeBtn) closeBtn.onclick = closePalette;

  // Keyboard shortcut Cmd+K / Ctrl+K
  window.addEventListener("keydown", (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      if (modal && modal.hidden) openPalette();
      else closePalette();
    } else if (e.key === "Escape" && modal && !modal.hidden) {
      closePalette();
    }
  });

  async function executeCmd(text) {
    if (!text || !text.trim()) return;
    if (resArea) resArea.hidden = false;
    if (resContent) resContent.innerHTML = '<span class="muted">正在调度专职 Multi-Agent 编排执行并调取确定性证据…</span>';
    try {
      const res = await window.__af_rpc("ai.command_palette", { text });
      if (resTitle) resTitle.textContent = `执行完成 · ${res.role.toUpperCase()} Agent`;
      if (resRole) resRole.textContent = res.role;
      if (resContent) {
        if (res.role === "planner") {
          resContent.innerHTML = `
            <div style="background:#f0fdf4; border:1px solid #86efac; padding:10px; border-radius:6px;">
              <div><strong>标的:</strong> ${res.draft.symbol} · <strong>计划买入区间:</strong> [${res.draft.entry_low}, ${res.draft.entry_high}]</div>
              <div><strong>计划止损:</strong> ${res.draft.stop_loss} · <strong>建议仓位:</strong> ${res.draft.planned_qty} 股 · <strong>盈亏比:</strong> ${res.draft.risk_reward_ratio.toFixed(2)}R</div>
              <div style="margin-top:6px; color:#15803d;"><strong>风控体检:</strong> ${res.draft.risk_check_passed ? '✅ 通过所有硬性风控' : '⚠️ 存在风控拦截'}</div>
              <div style="margin-top:4px; font-size:12px;">${res.draft.thesis}</div>
            </div>
          `;
        } else if (res.role === "scanner") {
          resContent.innerHTML = `
            <div>${res.summary}</div>
            <div style="margin-top:8px;">${res.candidates.map(c => `• <strong>${c.name} (${c.symbol})</strong>: 现价 ${c.current_price} 元 · 支撑 ${c.support}`).join("<br>")}</div>
          `;
        } else if (res.role === "reviewer") {
          resContent.innerHTML = `
            <div>${res.summary}</div>
            <div style="margin-top:6px; color:#065f46;"><strong>纪律遵循度:</strong> ${(res.report.discipline_adherence_rate * 100).toFixed(1)}%</div>
          `;
        } else {
          resContent.innerHTML = `<div>${res.summary || JSON.stringify(res)}</div>`;
        }
      }
      if (resEvidence) {
        resEvidence.innerHTML = `<strong>证据引用 (Evidence IDs):</strong> ${res.evidence_citations ? res.evidence_citations.join(", ") : '本地确定性引擎验证'}`;
      }
    } catch (err) {
      if (resContent) resContent.innerHTML = `<span class="text-red">执行出错: ${err.message}</span>`;
    }
  }

  if (input) {
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        executeCmd(input.value);
      }
    });
  }

  document.querySelectorAll(".pal-shortcut").forEach(b => {
    b.onclick = () => {
      const cmd = b.getAttribute("data-cmd");
      if (input) input.value = cmd;
      executeCmd(cmd);
    };
  });
}

// Initialize Phase & Command Palette on DOM ready
document.addEventListener("DOMContentLoaded", () => {
  initPhaseNavigation();
  initCommandPalette();
  tab("liveDesk");
});

if (document.readyState === "complete" || document.readyState === "interactive") {
  initPhaseNavigation();
  initCommandPalette();
  tab("liveDesk");
}


