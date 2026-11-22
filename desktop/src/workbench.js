const $ = (id) => document.getElementById(id);
const sources = {
  eastmoney: "东方财富",
  tencent: "腾讯财经",
  tdx_mcp: "通达信 MCP",
  hithink: "同花顺 API（原有连接）",
  hithink_mcp: "同花顺 MCP",
  mcp: "自定义行情 MCP",
  http: "自定义 HTTP",
  cli: "本机 CLI",
  sample: "合成示例",
  import: "本地导入",
};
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
const workspacePages = ["desk", "aiPick", "library", "strategy", "assistant", "flows", "archive", "settings"];
function tab(name) {
  page = name;
  for (const id of workspacePages) {
    $(id).hidden = id !== name;
    $(id + "Tab").setAttribute("aria-current", id === name ? "page" : "false");
  }
  $("location").textContent = $(name + "Tab")
    .textContent.slice(1)
    .trim();
  $("feedback").textContent = "";
  $("projectChoice").hidden = name === "aiPick";
  $("railSource").hidden = name === "aiPick";
  $("railPickScope").hidden = name !== "aiPick";
  if (name === "desk") render();
  if (name === "aiPick") {
    aiPick.open();
    $("pickPrompt").focus();
  }
  if (name === "archive") {
    archive();
    showJobs().catch(showError);
  }
  if (name === "library" || name === "strategy") showResearchPage(name);
  if (name === "assistant" || name === "flows")
    Promise.resolve(studioPage(name)).catch(showError);
}
for (const name of workspacePages)
  $(name + "Tab").onclick = () => tab(name);
$("openAiPick").onclick = () => tab("aiPick");
function notice(text, error = false) {
  $("feedback").className = error ? "error" : "";
  $("feedback").textContent = text;
}
function marketSourceLabel(kind, address, profile) {
  const name = sources[kind] ?? kind;
  const connection = profile || (kind === "mcp" ? address : "");
  return connection ? name + " · " + connection : name;
}
function isMcpSource(kind) {
  return ["hithink_mcp", "tdx_mcp", "mcp"].includes(kind);
}
function legacyCustom(kind) {
  const saved = view?.config;
  return kind === "mcp" && saved?.kind === kind && !saved.mcp_profile && saved.address;
}
function formConfig() {
  const kind = $("kind").value;
  const profile = isMcpSource(kind) ? $("marketProfile").value : "";
  const legacy = !profile && legacyCustom(kind);
  return {
    kind,
    ...(profile ? { mcp_profile: profile } : {}),
    ...(legacy ? { mcp_auth: view.config.mcp_auth ?? "x_api_key" } : {}),
    address: legacy || (kind === "http" || kind === "cli" ? $("address").value.trim() : ""),
    symbols: $("symbols").value.split(/[\s,，、]+/).filter(Boolean),
    adjust: $("adjust").value,
    time: $("time").value + ":00",
  };
}
function mcpScope(cfg) {
  if (!cfg || !isMcpSource(cfg.kind)) return "";
  const symbols = [...new Set(cfg.symbols.map((s) => s.toUpperCase()))].sort();
  return JSON.stringify([
    cfg.kind, cfg.mcp_profile || "", marketProfiles.revision(cfg.mcp_profile), cfg.kind === "mcp" && !cfg.mcp_profile ? cfg.address : "",
    cfg.kind === "mcp" && !cfg.mcp_profile ? (cfg.mcp_auth ?? "x_api_key") : "",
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
  return kind === "hithink_mcp" && !$("marketProfile").value ? publicMcpScope : "";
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
    ? "已保存 · " + marketSourceLabel(view.config.kind, view.config.address, view.config.mcp_profile) +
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
      if (view.config.mcp_profile) {
        extra.body = {...extra.body, revision:marketProfiles.revision(view.config.mcp_profile)};
      }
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
  const adapter = k === "http" || k === "cli";
  $("addrRow").hidden = !adapter;
  $("address").disabled = !adapter;
  $("keyRow").hidden = k !== "http" && k !== "hithink";
  $("key").disabled = $("keyRow").hidden;
  $("keyLabel").textContent = "API Key";
  $("keyHint").textContent = "留空沿用已保存的凭据。";
  $("addrLabel").textContent = k === "cli" ? "适配器可执行文件的绝对路径" : "兼容行情协议的 HTTP 地址";
  $("mcpAddressHint").hidden = k !== "http";
  $("marketProfileRow").hidden = !isMcpSource(k);
  $("marketProfile").required = k === "mcp" && !legacyCustom(k);
  $("test").textContent = isMcpSource(k) ? "测试盘后筛选数据" : "测试已保存的行情源";
  updateMcpPanel();
}
function fillMarketProfile(cfg) {
  marketProfiles.fill($("marketProfile"), cfg?.mcp_profile || "", $("kind").value);
  if (legacyCustom($("kind").value)) $("marketProfile").options[0].text = "使用已保存的 MCP 连接";
}
$("kind").onchange = () => {
  const kind = $("kind").value;
  const saved = kind === view?.config.kind ? view.config : null;
  $("address").value = addressDrafts.get(kind) ?? saved?.address ?? "";
  $("key").value = "";
  settingsEdited = true;
  fillMarketProfile(saved);
  fields();
};
$("marketProfileEdit").onclick = () => marketProfiles.open($("kind").value, $("marketProfile"));
$("marketProfile").onchange = () => {
  settingsEdited = true;
  if (pending !== "mcpStudy") requestedMcpScope = null;
  fields();
};
$("form").addEventListener("input", (e) => {
  settingsEdited = true;
  if (mcpProgress[pending] && pending !== "mcpStudy" && ["kind", "address", "marketProfile"].includes(e.target.id))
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
  request("save", { config: formConfig(), key: $("key").disabled ? "" : $("key").value });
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
      marketSourceLabel(r.source, r.address, r.mcp_profile) +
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
    : marketSourceLabel(r?.source ?? cfg.kind, r ? r.address : cfg.address, r ? r.mcp_profile : cfg.mcp_profile);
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
  $("chartSource").textContent = r ? marketSourceLabel(r.source, r.address, r.mcp_profile) : "";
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
  if (["lab", "aiPick", "mcpProfiles"].includes(msg.action)) {
    resolveNativeRequest(msg);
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
    if (view.mcpProfiles) marketProfiles.setList(view.mcpProfiles);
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
      if (cfg.kind === "hithink" && !$("kind").querySelector('[value="hithink"]'))
        $("kind").add(new Option(sources.hithink, "hithink"));
      $("kind").value = cfg.kind;
      $("address").value = cfg.address;
      addressDrafts.set(cfg.kind, cfg.address);
      fillMarketProfile(cfg);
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
if (window.ipc?.postMessage) post("state");
else $("railSource").textContent = "网页预览";
