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

const nativeReplies = new Map();
let nativeSequence = Date.now() * 1000;
function nativeRequest(action, op, fields = {}) {
  const id = ++nativeSequence;
  return new Promise((resolve, reject) => {
    nativeReplies.set(id, { action, resolve, reject });
    try {
      post(action, { id, body: { ...fields, op } });
    } catch (e) {
      nativeReplies.delete(id);
      reject(e);
    }
  });
}
function resolveNativeRequest(msg) {
  const p = nativeReplies.get(msg.id);
  if (!p || msg.action !== p.action) return;
  nativeReplies.delete(msg.id);
  if (msg.error) p.reject(new Error(msg.error));
  else p.resolve(msg.payload);
}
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
const pageLabels = {
  liveDesk: "盯盘与计划", desk: "盘后选股", aiPick: "AI 选股", assistant: "研究助手", skills: "策略中心",
  strategy: "策略研究", flows: "工作流", backtest: "组合回测", portfolio: "持仓与成交",
  review: "交易复盘", archive: "任务与档案", library: "数据与股票池", settings: "行情与调度",
};
const harnessWorkspace = {
  name: "研究 Harness", pages: ["assistant", "flows", "skills", "strategy", "desk", "library", "archive"],
};
const workspaces = [
  { name: "今日工作台", pages: ["liveDesk", "desk", "aiPick", "assistant"] },
  harnessWorkspace,
  { name: "策略与回测", pages: ["skills", "strategy", "flows", "backtest"] },
  { name: "账户账本", pages: ["portfolio"] },
  { name: "复盘与档案", pages: ["review", "archive"] },
  { name: "数据与设置", pages: ["library", "settings"] },
];
let activeWorkspace;
const routes = new Map();
for (const workspace of workspaces) {
  const [home] = workspace.pages;
  const button = node($("workspaceNav"), "button", workspace.name);
  button.dataset.home = home;
  button.onclick = () => tab(home, workspace);
  workspace.button = button;
}
for (const [id, label] of Object.entries(pageLabels)) {
  const workspace = workspaces.find(w => w !== harnessWorkspace && w.pages.includes(id));
  const button = node($("workspacePages"), "button", label);
  button.id = id + "Tab";
  button.dataset.home = workspace.pages[0];
  button.setAttribute("aria-controls", id);
  button.onclick = () => tab(id);
  routes.set(id, { button, workspace });
}
if ($("openAiPick")) $("openAiPick").onclick = () => tab("aiPick");
function tab(name, workspace) {
  const selected = routes.get(name);
  if (!selected) return;
  page = name;
  workspace ??= activeWorkspace?.pages.includes(name) ? activeWorkspace : selected.workspace;
  if (activeWorkspace !== workspace) {
    activeWorkspace = workspace;
    for (const w of workspaces) w.button.setAttribute("aria-current", String(w === workspace));
    for (const [id, { button }] of routes) button.hidden = !workspace.pages.includes(id);
    // Reuse the actual page tabs, including their focus and accessibility targets.
    $("workspacePages").append(...workspace.pages.map(id => routes.get(id).button));
    $("workspacePages").hidden = workspace.pages.length === 1;
    $("workspaceName").textContent = workspace.name;
  }
  for (const [id, { button }] of routes) {
    $(id).hidden = id !== name;
    button.setAttribute("aria-current", id === name ? "page" : "false");
  }
  $("location").textContent = selected.button.textContent;
  $("projectChoice").hidden = ["liveDesk", "portfolio", "review", "settings", "backtest", "aiPick"].includes(name);
  $("railSource").hidden = $("projectChoice").hidden;
  if ($("railPickScope")) $("railPickScope").hidden = name !== "aiPick";
  $("feedback").textContent = "";
  if (name === "desk") render();
  if (name === "aiPick" && window.aiPick) {
    aiPick.open();
    $("pickPrompt")?.focus();
  }
  if (name === "liveDesk") initLiveDesk().catch(showError);
  if (name === "portfolio") loadPortfolioData().catch(showError);
  if (name === "review") loadReviewData().catch(showError);
  if (name === "skills") showSkillCenter().catch(showError);
  if (name === "archive") {
    archive();
    showJobs().catch(showError);
  }
  if (name === "library" || name === "strategy") showResearchPage(name);
  if (name === "assistant" || name === "flows")
    return Promise.resolve(studioPage(name)).catch(showError);
}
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
  const profile = isMcpSource(kind) && $("marketProfile") ? $("marketProfile").value : "";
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
    cfg.kind, cfg.mcp_profile || "", window.marketProfiles?.revision(cfg.mcp_profile) || "", cfg.kind === "mcp" && !cfg.mcp_profile ? cfg.address : "",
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
  return kind === "hithink_mcp" && !$("marketProfile")?.value ? publicMcpScope : "";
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
        extra.body = { ...extra.body, revision: (window.marketProfiles || marketProfiles).revision(view.config.mcp_profile) };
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
  const legacy = legacyCustom(k);
  const mcpProfile = isMcpSource(k) && !legacy;
  if ($("marketProfileRow")) $("marketProfileRow").hidden = !mcpProfile;
  $("addrRow").hidden = ["eastmoney", "tencent", "hithink", "tdx_mcp"].includes(k) || mcpProfile;
  $("keyRow").hidden = ["eastmoney", "tencent", "cli"].includes(k) || mcpProfile;
  $("key").disabled = $("keyRow").hidden;
  $("test").textContent = isMcpSource(k) ? "测试盘后筛选数据" : "测试已保存的行情源";
  $("address").readOnly = k === "hithink_mcp";
  $("address").type = k === "mcp" ? "url" : "text";
  $("address").required = k === "mcp" && !mcpProfile;
  if (k === "hithink_mcp") $("address").value = officialMcpAddress;
  $("addrLabel").textContent =
    isMcpSource(k) ? "MCP 服务地址" :
      k === "cli" ? "适配器可执行文件的绝对路径" : "兼容行情协议的 HTTP 地址";
  $("mcpAddressHint").hidden = k !== "mcp" || mcpProfile;
  $("mcpAuthRow").hidden = k !== "mcp" || mcpProfile;
  $("keyLabel").textContent = k === "mcp" && $("mcpAuth").value === "bearer"
    ? "Bearer Token" : "API Key";
  $("keyHint").textContent = k === "hithink_mcp" || k === "hithink"
    ? "同花顺 API 与官方 MCP 共用同一把 API Key，留空沿用已保存的密钥。"
    : k === "mcp"
      ? "留空沿用此地址和发送方式的已保存凭据。公开服务可不填。"
      : "密钥按服务地址保存在 macOS 钥匙串中。";
  updateMcpPanel();
}
function fillMarketProfile(cfg) {
  if (window.marketProfiles && $("marketProfile")) {
    marketProfiles.fill($("marketProfile"), cfg?.mcp_profile || "", $("kind").value);
    if (legacyCustom($("kind").value) && $("marketProfile").options[0])
      $("marketProfile").options[0].text = "使用已保存的 MCP 连接";
  }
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
if ($("marketProfileEdit")) $("marketProfileEdit").onclick = () => marketProfiles.open($("kind").value, $("marketProfile"));
if ($("marketProfile")) $("marketProfile").onchange = () => {
  settingsEdited = true;
  if (pending !== "mcpStudy") requestedMcpScope = null;
  fields();
};
$("mcpAuth").onchange = () => {
  settingsEdited = true;
  $("key").value = "";
  fields();
};
$("form").addEventListener("input", (e) => {
  settingsEdited = true;
  if (mcpProgress[pending] && pending !== "mcpStudy" && ["kind", "address", "marketProfile", "mcpAuth"].includes(e.target.id))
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
  if (["aiPick", "mcpProfiles"].includes(msg.action)) {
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
    if (view.mcpProfiles && window.marketProfiles) marketProfiles.setList(view.mcpProfiles);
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
post("state");

// --- TRADING WORKBENCH RUNTIME & VIEW CONTROLLERS ---
let rpcReqId = 0;
const rpcHandlers = new Map();

window.__af_rpc = function (op, payload = {}) {
  return new Promise((resolve, reject) => {
    const id = ++rpcReqId;
    rpcHandlers.set(id, { resolve, reject });
    try {
      window.ipc.postMessage(JSON.stringify({ id, op, payload }));
    } catch (error) {
      rpcHandlers.delete(id);
      reject(error);
    }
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
let activeMacroCategory = "all";
let cachedMacroIndices = [];
let activeSectorFilter = "all";
let cachedSectorMomentum = [];
let cachedMarketRumors = [];

async function initLiveDesk() {
  await Promise.all([
    updateSessionStatus(),
    updateAccountCash(),
    loadWatchlistItems(),
    loadAlertEvents(),
    loadMacroIndices(),
    loadSectorMomentum(),
    loadMarketRumors(),
  ]);
  renderLiveChart(activeLiveSymbol, currentLivePeriod);
}

async function loadSectorMomentum() {
  try {
    const list = await window.__af_rpc("market.sector.momentum");
    cachedSectorMomentum = Array.isArray(list) ? list : [];
    renderSectorMomentum();
  } catch (err) {
    console.error("Failed to fetch sector momentum", err);
  }
}

function renderSectorMomentum() {
  const grid = $("sectorMomentumGrid");
  if (!grid) return;
  const filtered = activeSectorFilter === "all"
    ? cachedSectorMomentum
    : cachedSectorMomentum.filter((s) => s.direction === activeSectorFilter);

  if (!filtered.length) {
    grid.innerHTML = `<div class="muted" style="padding:15px; font-size:12px;">暂无该分类题材数据</div>`;
    return;
  }

  grid.innerHTML = filtered.map((item) => {
    const isGain = item.direction === "gain";
    const sign5d = item.chg_5d > 0 ? "+" : "";
    const signToday = item.chg_today > 0 ? "+" : "";
    const badgeClass = isGain ? "badge-up" : "badge-down";
    const roleTagClass = isGain ? "leader" : "lagging";
    const stockSign = item.key_stock.pct_chg > 0 ? "+" : "";
    const stockChgClass = item.key_stock.pct_chg > 0 ? "up" : "down";

    return `
      <div class="sector-item-card" data-sector-id="${item.id}" data-direction="${item.direction}" data-symbol="${item.key_stock.symbol}" title="${item.name} · 5日涨跌: ${sign5d}${item.chg_5d.toFixed(2)}% · ${item.logic_summary}">
        <div class="sector-item-top">
          <span class="sector-name">${item.name}</span>
          <div class="sector-rates">
            <span class="${badgeClass}">5日 ${sign5d}${item.chg_5d.toFixed(2)}%</span>
            <span class="${item.chg_today >= 0 ? "up" : "down"}">今日 ${signToday}${item.chg_today.toFixed(2)}%</span>
          </div>
        </div>
        <div class="sector-stock-highlight" data-symbol="${item.key_stock.symbol}">
          <div class="stock-headline">
            <div>
              <strong>${item.key_stock.name}</strong> <small class="muted">(${item.key_stock.symbol})</small>
            </div>
            <div class="stock-price-meta">
              <span>¥${item.key_stock.price.toFixed(2)}</span>
              <span class="${stockChgClass}">${stockSign}${item.key_stock.pct_chg.toFixed(2)}%</span>
            </div>
          </div>
          <div style="display:flex; align-items:center; gap:6px;">
            <span class="stock-tag-pill ${roleTagClass}">${item.key_stock.role_tag}</span>
          </div>
          <div class="stock-reason-text">${item.key_stock.reason}</div>
        </div>
        <div class="sector-logic-summary">${item.logic_summary}</div>
      </div>
    `;
  }).join("");

  grid.querySelectorAll(".sector-item-card").forEach((card) => {
    card.onclick = () => {
      const sym = card.dataset.symbol;
      const found = cachedSectorMomentum.find((s) => s.key_stock.symbol === sym);
      if (found) {
        notice(`题材【${found.name}】核心标的: ${found.key_stock.name} (${found.key_stock.symbol}) · ${found.key_stock.role_tag} · 报价 ¥${found.key_stock.price.toFixed(2)} (${found.key_stock.pct_chg >= 0 ? "+" : ""}${found.key_stock.pct_chg.toFixed(2)}%)`);
        const planSym = $("planSymbolInput");
        if (planSym) planSym.value = found.key_stock.symbol;
        if (typeof selectLiveSymbol === "function") selectLiveSymbol(found.key_stock.symbol);
      }
    };
  });
}

async function loadMarketRumors() {
  try {
    const list = await window.__af_rpc("market.narratives.rumors");
    cachedMarketRumors = Array.isArray(list) ? list : [];
    renderMarketRumors();
  } catch (err) {
    console.error("Failed to fetch market rumors", err);
  }
}

function renderMarketRumors() {
  const track = $("marketRumorsTrack");
  if (!track) return;

  if (!cachedMarketRumors.length) {
    track.innerHTML = `<div class="muted" style="padding:15px; font-size:12px;">暂无市场热点传闻</div>`;
    return;
  }

  if ($("rumorCountBadge")) {
    $("rumorCountBadge").textContent = `实时追踪 · ${cachedMarketRumors.length} 条核心传闻`;
  }

  track.innerHTML = cachedMarketRumors.map((item) => {
    const impactClass = item.impact_type.includes("利好")
      ? "impact-bull"
      : (item.impact_type.includes("利空") ? "impact-bear" : "impact-neutral");

    const symbolChips = item.related_symbols.map((sym) => {
      return `<span class="rumor-symbol-chip" data-symbol="${sym}" title="点击联动标的 ${sym}">${sym}</span>`;
    }).join("");

    return `
      <div class="rumor-item-card" data-rumor-id="${item.id}">
        <div class="rumor-meta-row">
          <div class="rumor-left-meta">
            <span class="rumor-time">🕒 ${item.time}</span>
            <span class="rumor-sector-tag">${item.sector}</span>
            <span class="rumor-impact-tag ${impactClass}">${item.impact_type}</span>
          </div>
          <span class="rumor-rel-badge">可靠度: ${item.reliability}</span>
        </div>
        <div class="rumor-title-text">${item.title}</div>
        <div class="rumor-content-text">${item.content}</div>
        <div class="rumor-stocks-bar">
          <span class="muted">关联标的:</span>
          ${symbolChips}
        </div>
        <div class="rumor-risk-alert">
          <span>🛡️</span>
          <div><strong>AI 研判与风控提示:</strong> ${item.ai_risk_alert}</div>
        </div>
      </div>
    `;
  }).join("");

  track.querySelectorAll(".rumor-symbol-chip").forEach((chip) => {
    chip.onclick = (e) => {
      e.stopPropagation();
      const sym = chip.dataset.symbol;
      notice(`小作文关联标的: ${sym} 已带入盯盘与交易计划`);
      const planSym = $("planSymbolInput");
      if (planSym) planSym.value = sym;
      if (typeof selectLiveSymbol === "function") selectLiveSymbol(sym);
    };
  });
}

async function loadMacroIndices() {
  try {
    const list = await window.__af_rpc("market.macro.indices");
    cachedMacroIndices = Array.isArray(list) ? list : [];
    renderMacroIndices();
  } catch (err) {
    console.error("Failed to fetch macro indices", err);
  }
}

function renderMacroIndices() {
  const track = $("macroIndicesTrack");
  if (!track) return;

  if (!cachedMacroIndices.length) {
    track.innerHTML = `<div class="muted" style="padding:10px 14px; font-size:12px;">正在加载全球主流股指与加密资产行情…</div>`;
    return;
  }

  const categoryNames = {
    CN_A: "🇨🇳 A股",
    HK: "🇭🇰 港股",
    US: "🇺🇸 美股",
    APAC: "🌏 亚太",
    CRYPTO: "🪙 虚拟货币",
  };

  track.innerHTML = cachedMacroIndices.map((item) => {
    const isUp = item.pct_chg > 0;
    const isDown = item.pct_chg < 0;
    const chgClass = isUp ? "up" : (isDown ? "down" : "flat");
    const sign = isUp ? "+" : "";
    const statusTagClass = item.is_crypto
      ? "macro-status-tag crypto-pulse"
      : (item.is_active ? "macro-status-tag live" : "macro-status-tag");
    const formattedPrice = typeof item.price === "number"
      ? item.price.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })
      : item.price;
    const catLabel = categoryNames[item.category] || item.category;

    return `
      <div class="macro-index-card" data-symbol="${item.symbol}" data-category="${item.category}" title="${item.name} (${item.symbol}) · ${catLabel} · ${item.session_desc} · 成交/振幅: ${item.volume_desc}">
        <div class="macro-card-top">
          <span class="macro-name">${item.name}</span>
          <span class="${statusTagClass}">${item.session_desc}</span>
        </div>
        <div class="macro-card-bottom">
          <span class="macro-price">${item.currency_symbol}${formattedPrice}</span>
          <span class="macro-chg ${chgClass}">${sign}${item.pct_chg.toFixed(2)}%</span>
        </div>
      </div>
    `;
  }).join("");

  track.querySelectorAll(".macro-index-card").forEach((card) => {
    card.onclick = () => {
      const sym = card.dataset.symbol;
      const found = cachedMacroIndices.find((i) => i.symbol === sym);
      if (found) {
        notice(`${found.name} (${found.symbol}): 当前报价 ${found.currency_symbol}${found.price} (涨跌 ${found.pct_chg >= 0 ? "+" : ""}${found.pct_chg}%) · 状态: ${found.session_desc} · 成交: ${found.volume_desc}`);
        if (found.market_id === "CN_A") {
          const planSym = $("planSymbolInput");
          if (planSym) planSym.value = found.symbol;
        }
      }
    };
  });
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
      const bars = demoCandles(item.symbol, "1d");
      const last = bars.at(-1), previous = bars.at(-2);
      const change = (last.close / previous.close - 1) * 100;
      const averageVolume = bars.slice(-6, -1).reduce((sum, bar) => sum + bar.volume, 0) / 5;
      node(node(tr, "td", ""), "strong", item.symbol);
      node(tr, "td", fmt(last.close));
      node(tr, "td", (change >= 0 ? "+" : "") + fmt(change) + "%", change >= 0 ? "text-red" : "text-green");
      node(tr, "td", fmt(last.volume / averageVolume));
      node(node(tr, "td", ""), "button", "图表", "sm-btn");
      tr.onclick = () => selectLiveSymbol(item.symbol);
      tbody.appendChild(tr);
    });
  } catch (e) {
    tbody.innerHTML = `<tr><td colspan="5" class="error text-center">加载自选失败: ${e.message}</td></tr>`;
  }
}

function selectLiveSymbol(sym) {
  if (sym !== $("planSymbolInput").value) {
    plannerDraft = null;
    savedDeskPlan = null;
    showPosition(0, 0, 0);
  }
  activeLiveSymbol = sym;
  if ($("planSymbolInput")) $("planSymbolInput").value = sym;
  if ($("chartSymbolName")) $("chartSymbolName").textContent = sym;
  renderLiveChart(sym, currentLivePeriod);
}

// The watchlist and chart share the same reproducible demonstration prices.
function demoCandles(symbol, period) {
  const code = symbol.split(".")[0];
  const reference = code === "600519" ? 1756 : code === "000001" ? 11.85 : 28.5;
  const count = period === "1m" ? 60 : 30;
  const scale = { "1m": 0.001, "5m": 0.002, "15m": 0.003, "60m": 0.005, "1d": 0.01 }[period];
  const price = step => reference * (1 + scale * (Math.sin(step * 0.45) + step * 0.04));
  return Array.from({ length: count }, (_, i) => {
    const step = i - count + 1, close = price(step), open = price(step - 1);
    return {
      open, close,
      high: Math.max(open, close) + reference * scale * 0.2,
      low: Math.min(open, close) - reference * scale * 0.2,
      volume: Math.round(100000 * (1 + 0.2 * Math.cos(step))),
    };
  });
}

// ============================================================================
// MULTI-STRATEGY OVERLAY ENGINE (选股与复盘多策略同图叠加与管理系统)
// ============================================================================

const STRATEGY_CATALOG = [
  // 选股策略库
  {
    type: "breakout",
    name: "放量突破选股",
    category: "选股",
    icon: "🎯",
    color: "#6366f1", // Indigo
    entryRatio: 0.995,
    stopRatio: 0.955,
    targetRatio: 1.075,
    signalOffset: -4,
    desc: "突破前期平台高点放量确认，量比 ≥ 1.8 倍",
  },
  {
    type: "macross",
    name: "均线多头金叉",
    category: "选股",
    icon: "⚡",
    color: "#f59e0b", // Amber
    entryRatio: 0.985,
    stopRatio: 0.95,
    targetRatio: 1.055,
    signalOffset: -2,
    desc: "MA5 上穿 MA20 形成均线多头排列，回踩买入",
  },
  {
    type: "smart_money",
    name: "主力资金异动",
    category: "选股",
    icon: "💎",
    color: "#06b6d4", // Cyan
    entryRatio: 0.99,
    stopRatio: 0.96,
    targetRatio: 1.085,
    signalOffset: -3,
    desc: "机构大单净买入，筹码主升浪加速吸筹",
  },
  {
    type: "pullback",
    name: "缩量回踩年线",
    category: "选股",
    icon: "🔄",
    color: "#0ea5e9", // Sky Blue
    entryRatio: 0.975,
    stopRatio: 0.945,
    targetRatio: 1.065,
    signalOffset: -5,
    desc: "回踩中长期均线缩量企稳，胜率高安全边际充足",
  },
  {
    type: "ai_momentum",
    name: "AI多模态动量",
    category: "选股",
    icon: "🤖",
    color: "#ec4899", // Pink
    entryRatio: 1.0,
    stopRatio: 0.962,
    targetRatio: 1.09,
    signalOffset: -1,
    desc: "Scanner Agent 评分 88，量化动量因子共振",
  },
  {
    type: "leader_relay",
    name: "龙头首板接力",
    category: "选股",
    icon: "🚀",
    color: "#f43f5e", // Rose
    entryRatio: 1.01,
    stopRatio: 0.97,
    targetRatio: 1.10,
    signalOffset: -1,
    desc: "热点领涨龙头首板放量承接，分时回封跟进",
  },

  // 复盘与风控策略库
  {
    type: "post_close",
    name: "收盘量价复盘",
    category: "复盘",
    icon: "🌙",
    color: "#8b5cf6", // Purple
    entryRatio: 1.0,
    stopRatio: 0.965,
    targetRatio: 1.05,
    signalOffset: 0,
    desc: "收盘价站稳均线，多头结构完好，安全边际良好",
  },
  {
    type: "t1_overnight",
    name: "T+1隔夜超短",
    category: "复盘",
    icon: "🔮",
    color: "#10b981", // Emerald
    entryRatio: 1.0,
    stopRatio: 0.97,
    targetRatio: 1.045,
    signalOffset: 0,
    isT1: true,
    desc: "次日冲高分批止盈，A股T+1持仓权限允许离场",
  },
  {
    type: "trailing_stop",
    name: "波段跟踪止损",
    category: "复盘",
    icon: "🛡️",
    color: "#d97706", // Dark Amber
    entryRatio: 0.98,
    stopRatio: 0.968,
    targetRatio: 1.07,
    signalOffset: -2,
    desc: "沿MA5均线动态抬升保护止损位，防止利润回撤",
  },
  {
    type: "support_resist",
    name: "支撑阻力结构",
    category: "复盘",
    icon: "📐",
    color: "#475569", // Slate
    entryRatio: 0.99,
    stopRatio: 0.955,
    targetRatio: 1.08,
    signalOffset: -4,
    desc: "箱体下轨确立有效支撑，突破阻力位上看更高目标",
  },
];

let activeStrategyOverlays = [];
let activeOverlayStock = "";

function createDefaultStrategyOverlays(basePrice) {
  return [
    {
      id: "strat_breakout_" + Date.now(),
      type: "breakout",
      name: "放量突破选股",
      category: "选股",
      icon: "🎯",
      color: "#6366f1",
      entry: +(basePrice * 0.995).toFixed(2),
      stop: +(basePrice * 0.955).toFixed(2),
      target: +(basePrice * 1.075).toFixed(2),
      signalOffset: -4,
      desc: "20日高点突破放量确认，量比 1.8 倍",
    },
    {
      id: "strat_macross_" + (Date.now() + 1),
      type: "macross",
      name: "均线多头金叉",
      category: "选股",
      icon: "⚡",
      color: "#f59e0b",
      entry: +(basePrice * 0.985).toFixed(2),
      stop: +(basePrice * 0.95).toFixed(2),
      target: +(basePrice * 1.055).toFixed(2),
      signalOffset: -2,
      desc: "MA5 上穿 MA20 形成均线多头排列",
    },
    {
      id: "strat_post_close_" + (Date.now() + 2),
      type: "post_close",
      name: "收盘量价复盘",
      category: "复盘",
      icon: "🌙",
      color: "#8b5cf6",
      entry: +basePrice.toFixed(2),
      stop: +(basePrice * 0.965).toFixed(2),
      target: +(basePrice * 1.05).toFixed(2),
      signalOffset: 0,
      desc: "收盘价站稳均线，多头结构完好",
    },
    {
      id: "strat_t1_overnight_" + (Date.now() + 3),
      type: "t1_overnight",
      name: "T+1隔夜超短",
      category: "复盘",
      icon: "🔮",
      color: "#10b981",
      entry: +basePrice.toFixed(2),
      stop: +(basePrice * 0.97).toFixed(2),
      target: +(basePrice * 1.045).toFixed(2),
      signalOffset: 0,
      isT1: true,
      desc: "次日冲高止盈，A股T+1持仓权限允许离场",
    },
  ];
}

function ensureStrategyOverlaysForStock(sym, basePrice) {
  if (activeOverlayStock !== sym || activeStrategyOverlays.length === 0) {
    activeOverlayStock = sym;
    activeStrategyOverlays = createDefaultStrategyOverlays(basePrice);
  } else {
    // Re-scale entry, stop, target if stock changed price scale
    const sample = activeStrategyOverlays[0];
    if (sample && Math.abs(sample.entry - basePrice) / basePrice > 0.4) {
      activeStrategyOverlays.forEach((strat) => {
        const catItem = STRATEGY_CATALOG.find((c) => c.type === strat.type);
        const entryRatio = catItem ? catItem.entryRatio : strat.entry / sample.entry;
        const stopRatio = catItem ? catItem.stopRatio : strat.stop / sample.entry;
        const targetRatio = catItem ? catItem.targetRatio : strat.target / sample.entry;
        strat.entry = +(basePrice * entryRatio).toFixed(2);
        strat.stop = +(basePrice * stopRatio).toFixed(2);
        strat.target = +(basePrice * targetRatio).toFixed(2);
      });
    }
  }
  renderStrategyChips();
}

function renderStrategyChips() {
  const container = $("strategyChipsWrap");
  const countBadge = $("strategyLayerCount");
  if (!container) return;

  if (countBadge) {
    countBadge.textContent = activeStrategyOverlays.length + " 种叠加";
  }

  if (activeStrategyOverlays.length === 0) {
    container.innerHTML = '<span class="muted" style="font-size:11px; padding:4px 0;">当前未叠加任何策略图层，点击上方「+ 叠加策略」选择选股或复盘策略</span>';
    return;
  }

  container.innerHTML = "";
  activeStrategyOverlays.forEach((strat) => {
    const chip = document.createElement("span");
    chip.className = "strat-chip";
    chip.style.borderLeft = `3px solid ${strat.color}`;
    const isSelect = strat.category === "选股";
    chip.innerHTML = `
      <span class="strat-chip-icon">${strat.icon || "📌"}</span>
      <span class="strat-cat-tag ${isSelect ? "cat-select" : "cat-review"}">${strat.category}</span>
      <span class="strat-chip-name">${strat.name}</span>
      <span class="strat-chip-levels">买:¥${strat.entry} 止:¥${strat.stop} 盈:¥${strat.target}</span>
      <button class="strat-chip-del" data-id="${strat.id}" title="从图表中删除此策略图层">×</button>
    `;

    const delBtn = chip.querySelector(".strat-chip-del");
    if (delBtn) {
      delBtn.onclick = (e) => {
        e.stopPropagation();
        removeStrategyOverlay(strat.id);
      };
    }
    container.appendChild(chip);
  });
}

function removeStrategyOverlay(id) {
  const removed = activeStrategyOverlays.find((s) => s.id === id);
  activeStrategyOverlays = activeStrategyOverlays.filter((s) => s.id !== id);
  renderStrategyChips();
  renderLiveChart(activeLiveSymbol, currentLivePeriod);
  if (removed && typeof notice === "function") {
    notice("已从图表中删除「" + removed.name + "」策略图层");
  }
}

function clearAllStrategyOverlays() {
  activeStrategyOverlays = [];
  renderStrategyChips();
  renderLiveChart(activeLiveSymbol, currentLivePeriod);
  if (typeof notice === "function") {
    notice("已清空图表上的所有策略图层");
  }
}

function resetStrategyOverlays() {
  const prices = demoCandles(activeLiveSymbol, currentLivePeriod);
  const basePrice = prices[prices.length - 1].close;
  activeStrategyOverlays = createDefaultStrategyOverlays(basePrice);
  renderStrategyChips();
  renderLiveChart(activeLiveSymbol, currentLivePeriod);
  if (typeof notice === "function") {
    notice("已恢复默认选股与复盘策略图层");
  }
}

function addStrategyOverlayFromPreset(item, basePrice) {
  const id = "strat_" + item.type + "_" + Date.now();
  const newStrat = {
    id,
    type: item.type,
    name: item.name,
    category: item.category,
    icon: item.icon,
    color: item.color,
    entry: +(basePrice * item.entryRatio).toFixed(2),
    stop: +(basePrice * item.stopRatio).toFixed(2),
    target: +(basePrice * item.targetRatio).toFixed(2),
    signalOffset: item.signalOffset,
    isT1: item.isT1 || false,
    desc: item.desc,
  };
  activeStrategyOverlays.push(newStrat);
  renderStrategyChips();
  renderLiveChart(activeLiveSymbol, currentLivePeriod);
  if (typeof notice === "function") {
    notice("已在图表中叠加「" + item.name + "」");
  }
}

function addCurrentPlanAsOverlay() {
  const entry = parseFloat($("planEntryHighInput")?.value || "0");
  const stop = parseFloat($("planStopLossInput")?.value || "0");
  const target = parseFloat($("planTakeProfitInput")?.value || "0");
  if (!(entry > 0 && stop > 0)) {
    alert("请先填写有效的买入区间上限和计划止损价。");
    return;
  }
  const colors = ["#6366f1", "#10b981", "#f59e0b", "#ec4899", "#8b5cf6", "#06b6d4"];
  const color = colors[activeStrategyOverlays.length % colors.length];
  activeStrategyOverlays.push({
    id: "strat_plan_" + Date.now(),
    type: "custom_plan",
    name: "定仓计划 #" + (activeStrategyOverlays.length + 1),
    category: "选股",
    icon: "📋",
    color,
    entry,
    stop,
    target: target > 0 ? target : +(entry * 1.08).toFixed(2),
    signalOffset: 0,
    isT1: false,
    desc: "人工风控定仓计划",
  });
  renderStrategyChips();
  renderLiveChart(activeLiveSymbol, currentLivePeriod);
  if (typeof notice === "function") {
    notice("已将当前风控计划作为新策略图层叠加到图表中");
  }
}

function addOrUpdatePlannerStrategy(draft) {
  const existingIdx = activeStrategyOverlays.findIndex((s) => s.type === "ai_planner");
  const strat = {
    id: "strat_ai_planner_" + Date.now(),
    type: "ai_planner",
    name: "AI规划师 [" + (draft.role || "Planner") + "]",
    category: "选股",
    icon: "🤖",
    color: "#ec4899",
    entry: draft.entry_high,
    stop: draft.stop_loss,
    target: draft.take_profits?.[0]?.target_price || +(draft.entry_high * 1.08).toFixed(2),
    signalOffset: -1,
    isT1: false,
    desc: draft.thesis || "AI 盘前交易计划",
  };
  if (existingIdx >= 0) {
    activeStrategyOverlays[existingIdx] = strat;
  } else {
    activeStrategyOverlays.push(strat);
  }
  renderStrategyChips();
}

function initStrategyModal() {
  const selectGrid = $("presetSelectGrid");
  const reviewGrid = $("presetReviewGrid");
  if (!selectGrid || !reviewGrid) return;

  selectGrid.innerHTML = "";
  reviewGrid.innerHTML = "";

  STRATEGY_CATALOG.forEach((item) => {
    const card = document.createElement("div");
    card.className = "strat-pick-item";
    card.innerHTML = `
      <span class="strat-pick-icon">${item.icon}</span>
      <div class="strat-pick-info">
        <div class="strat-pick-name">${item.name}</div>
        <div class="strat-pick-desc">${item.desc}</div>
      </div>
    `;
    card.onclick = () => {
      const prices = demoCandles(activeLiveSymbol, currentLivePeriod);
      const basePrice = prices[prices.length - 1].close;
      addStrategyOverlayFromPreset(item, basePrice);
      if ($("addStrategyModal")) $("addStrategyModal").hidden = true;
    };

    if (item.category === "选股") {
      selectGrid.appendChild(card);
    } else {
      reviewGrid.appendChild(card);
    }
  });

  const modal = $("addStrategyModal");
  if (modal) {
    modal.onclick = (e) => {
      if (e.target === modal) modal.hidden = true;
    };
  }
}

function renderLiveChart(sym, period) {
  const canvas = $("liveChartCanvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  const dpr = window.devicePixelRatio || 1;
  const parentW = canvas.parentElement.clientWidth || 540;
  const parentH = 370;
  canvas.width = parentW * dpr;
  canvas.height = parentH * dpr;
  canvas.style.width = parentW + "px";
  canvas.style.height = parentH + "px";

  ctx.save();
  ctx.scale(dpr, dpr);
  const w = parentW;
  const h = parentH;

  ctx.clearRect(0, 0, w, h);

  const prices = demoCandles(sym, period);
  const count = prices.length;
  if ($("chartSymbolName")) $("chartSymbolName").textContent = sym;
  const latest = prices[prices.length - 1];
  const prev = prices.length > 1 ? prices[prices.length - 2] : latest;
  if ($("chartCurrentPrice")) {
    $("chartCurrentPrice").textContent = fmt(latest.close) + " 元";
  }

  // Ensure strategy overlays exist and match the current stock scale
  ensureStrategyOverlaysForStock(sym, latest.close);

  // Sync inputs with first active strategy if available
  const firstStrat = activeStrategyOverlays[0];
  if (firstStrat) {
    if (
      $("planEntryHighInput") &&
      (!$("planEntryHighInput").value ||
        Math.abs($("planEntryHighInput").value - latest.close) / latest.close > 0.4)
    ) {
      $("planEntryHighInput").value = firstStrat.entry;
    }
    if (
      $("planStopLossInput") &&
      (!$("planStopLossInput").value ||
        Math.abs($("planStopLossInput").value - latest.close) / latest.close > 0.4)
    ) {
      $("planStopLossInput").value = firstStrat.stop;
    }
    if (
      $("planTakeProfitInput") &&
      (!$("planTakeProfitInput").value ||
        Math.abs($("planTakeProfitInput").value - latest.close) / latest.close > 0.4)
    ) {
      $("planTakeProfitInput").value = firstStrat.target;
    }
  }

  // Calculate Moving Averages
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
  const latestMa5 = ma5.length > 0 ? ma5[ma5.length - 1].val : latest.close;
  const latestMa20 = ma20.length > 0 ? ma20[ma20.length - 1].val : latest.close;
  const isBull = latestMa5 >= latestMa20 && latest.close >= latestMa5;

  // Find T+1 strategy or primary exit strategy if any
  const t1Strat =
    activeStrategyOverlays.find((s) => s.isT1) ||
    activeStrategyOverlays.find((s) => s.category === "复盘");
  const t1Target = t1Strat ? t1Strat.target : +(latest.close * 1.045).toFixed(2);
  const t1Defense = t1Strat ? t1Strat.stop : +(latest.close * 0.965).toFixed(2);
  const hasT1Zone = !!t1Strat;

  // Check Strategy Confluence (共振)
  const confluentStrats = [];
  for (let i = 0; i < activeStrategyOverlays.length; i++) {
    for (let j = i + 1; j < activeStrategyOverlays.length; j++) {
      const a = activeStrategyOverlays[i];
      const b = activeStrategyOverlays[j];
      if (Math.abs(a.entry - b.entry) / a.entry < 0.02) {
        if (!confluentStrats.includes(a)) confluentStrats.push(a);
        if (!confluentStrats.includes(b)) confluentStrats.push(b);
      }
    }
  }

  // Update DOM lifecycle strip & indicators legend
  if ($("cyclePreText")) {
    const selCount = activeStrategyOverlays.filter((s) => s.category === "选股").length;
    $("cyclePreText").textContent =
      selCount > 0 ? `${selCount} 种选股策略已叠加` : "无选股策略叠加";
  }
  if ($("cycleIntraText")) {
    $("cycleIntraText").textContent =
      "现价 ¥" + fmt(latest.close) + " · " + (isBull ? "MA5多头" : "震荡回调");
  }
  if ($("cyclePostText")) {
    const revCount = activeStrategyOverlays.filter((s) => s.category === "复盘").length;
    $("cyclePostText").textContent =
      revCount > 0
        ? `收盘 ¥${fmt(latest.close)} · ${revCount} 种复盘基准`
        : `收盘 ¥${fmt(latest.close)}`;
  }
  if ($("cycleT1Text")) {
    $("cycleT1Text").textContent = hasT1Zone
      ? `${t1Strat.name}: 目标 ¥${fmt(t1Target)}`
      : "未叠加 T+1 策略";
  }
  if ($("indMa5")) $("indMa5").textContent = latestMa5.toFixed(2);
  if ($("indMa20")) $("indMa20").textContent = latestMa20.toFixed(2);
  if ($("planEntryLvl")) $("planEntryLvl").textContent = firstStrat ? fmt(firstStrat.entry) : "—";
  if ($("planSlLvl")) $("planSlLvl").textContent = firstStrat ? fmt(firstStrat.stop) : "—";
  if ($("planTpLvl")) $("planTpLvl").textContent = firstStrat ? fmt(firstStrat.target) : "—";
  if ($("planT1Lvl"))
    $("planT1Lvl").textContent = hasT1Zone
      ? `¥${fmt(t1Target)} (防守 ¥${fmt(t1Defense)})`
      : "—";

  if ($("confluenceLvl")) {
    if (confluentStrats.length >= 2) {
      const cMin = Math.min(...confluentStrats.map((s) => s.entry));
      const cMax = Math.max(...confluentStrats.map((s) => s.entry));
      $("confluenceLvl").textContent = `${confluentStrats.length}个策略重合于 ¥${cMin.toFixed(2)}~¥${cMax.toFixed(2)}`;
    } else {
      $("confluenceLvl").textContent = "各策略独立运行 (暂无显著重叠)";
    }
  }

  // Layout boundaries
  const t1ZoneW = Math.max(145, Math.min(185, Math.floor(w * 0.28)));
  const t1StartX = w - t1ZoneW;
  const chartLeft = 46;
  const mainW = t1StartX - chartLeft;
  const topMargin = 34;
  const bottomMargin = 48;

  // Y scale calculations
  const allPrices = [
    ...prices.map((p) => p.low),
    ...prices.map((p) => p.high),
  ];
  activeStrategyOverlays.forEach((s) => {
    if (s.entry > 0) allPrices.push(s.entry);
    if (s.stop > 0) allPrices.push(s.stop);
    if (s.target > 0) allPrices.push(s.target);
  });
  if (hasT1Zone) {
    allPrices.push(t1Target, t1Defense);
  }

  const minP = Math.min(...allPrices) * 0.992;
  const maxP = Math.max(...allPrices) * 1.008;
  const range = maxP - minP || 1;
  const chartH = h - topMargin - bottomMargin;
  const getY = (val) => (h - bottomMargin) - ((val - minP) / range) * chartH;

  // Helper for rounded rectangles
  const roundRect = (rx, ry, rw, rh, rad) => {
    ctx.beginPath();
    ctx.moveTo(rx + rad, ry);
    ctx.arcTo(rx + rw, ry, rx + rw, ry + rh, rad);
    ctx.arcTo(rx + rw, ry + rh, rx, ry + rh, rad);
    ctx.arcTo(rx, ry + rh, rx, ry, rad);
    ctx.arcTo(rx, ry, rx + rw, ry, rad);
    ctx.closePath();
  };

  // 1. BACKGROUND & GRID
  ctx.strokeStyle = "#f1f5f9";
  ctx.lineWidth = 1;
  for (let step = 0; step <= 4; step++) {
    const yVal = minP + (range / 4) * step;
    const y = getY(yVal);
    ctx.beginPath();
    ctx.moveTo(chartLeft, y);
    ctx.lineTo(t1StartX - 4, y);
    ctx.stroke();

    ctx.fillStyle = "#94a3b8";
    ctx.font = "10px 'SF Mono', Menlo, Consolas, monospace";
    ctx.fillText(yVal.toFixed(1), 6, y + 3);
  }

  // T+1 Strategy Zone Background
  const t1Grad = ctx.createLinearGradient(t1StartX, 0, w, 0);
  t1Grad.addColorStop(0, "rgba(99, 102, 241, 0.04)");
  t1Grad.addColorStop(1, "rgba(16, 185, 129, 0.07)");
  ctx.fillStyle = t1Grad;
  ctx.fillRect(t1StartX, 0, t1ZoneW, h);

  // T+1 Dividing dashed line
  ctx.strokeStyle = "rgba(148, 163, 184, 0.5)";
  ctx.lineWidth = 1;
  ctx.setLineDash([4, 4]);
  ctx.beginPath();
  ctx.moveTo(t1StartX, 6);
  ctx.lineTo(t1StartX, h - 6);
  ctx.stroke();
  ctx.setLineDash([]);

  // Top Zone Headers on Canvas
  ctx.fillStyle = "#475569";
  ctx.font = "bold 10px sans-serif";
  ctx.fillText("📊 选股与复盘多策略同图叠加  ·  共振分析", chartLeft, 18);

  // T+1 Zone Top Header Pill
  ctx.fillStyle = "rgba(255, 255, 255, 0.85)";
  roundRect(t1StartX + 6, 8, t1ZoneW - 12, 20, 4);
  ctx.fill();
  ctx.strokeStyle = "rgba(203, 213, 225, 0.8)";
  ctx.stroke();
  ctx.fillStyle = "#0f172a";
  ctx.font = "bold 10px sans-serif";
  ctx.fillText("🔮 T+1 / 次日策略区", t1StartX + 12, 22);

  ctx.fillStyle = "#64748b";
  ctx.font = "9px sans-serif";
  ctx.fillText("次日 (T+1) 交易窗口", t1StartX + 12, h - 12);

  // 2. CONFLUENCE HIGHLIGHT ZONE (若存在多策略买点共振)
  if (confluentStrats.length >= 2) {
    const cMin = Math.min(...confluentStrats.map((s) => s.entry));
    const cMax = Math.max(...confluentStrats.map((s) => s.entry));
    const topY = getY(cMax);
    const botY = getY(cMin);
    ctx.fillStyle = "rgba(245, 158, 11, 0.07)";
    ctx.fillRect(chartLeft, topY, mainW - 4, Math.max(8, botY - topY));

    ctx.strokeStyle = "rgba(245, 158, 11, 0.5)";
    ctx.lineWidth = 1;
    ctx.setLineDash([2, 2]);
    ctx.strokeRect(chartLeft, topY, mainW - 4, Math.max(8, botY - topY));
    ctx.setLineDash([]);

    ctx.fillStyle = "#d97706";
    ctx.font = "bold 9px sans-serif";
    ctx.fillText(
      `🎯 ${confluentStrats.length}策略共振买区 (¥${cMin.toFixed(2)}~¥${cMax.toFixed(2)})`,
      chartLeft + 6,
      topY - 3
    );
  }

  // 3. CANDLESTICKS & VOLUME
  const maxVol = Math.max(...prices.map((p) => p.volume)) || 1;
  const candleStep = (mainW - 12) / count;
  const candleW = Math.max(3, Math.min(12, candleStep - 2.5));

  let latestCandleX = 0;
  let latestCandleCloseY = 0;

  prices.forEach((p, i) => {
    const x = chartLeft + 6 + i * candleStep + (candleStep - candleW) / 2;
    const openY = getY(p.open);
    const closeY = getY(p.close);
    const highY = getY(p.high);
    const lowY = getY(p.low);
    const isUp = p.close >= p.open;

    if (i === count - 1) {
      latestCandleX = x + candleW / 2;
      latestCandleCloseY = closeY;
    }

    // Volume bar at bottom
    const volH = Math.min(26, (p.volume / maxVol) * 26);
    ctx.fillStyle = isUp ? "rgba(239, 68, 68, 0.28)" : "rgba(16, 185, 129, 0.28)";
    ctx.fillRect(x, h - 8 - volH, candleW, volH);

    // Candle Wick
    ctx.strokeStyle = isUp ? "#ef4444" : "#10b981";
    ctx.lineWidth = 1.2;
    ctx.beginPath();
    ctx.moveTo(x + candleW / 2, highY);
    ctx.lineTo(x + candleW / 2, lowY);
    ctx.stroke();

    // Candle Body
    ctx.fillStyle = isUp ? "#ef4444" : "#10b981";
    ctx.fillRect(x, Math.min(openY, closeY), candleW, Math.max(2, Math.abs(closeY - openY)));
  });

  // MA5 Line
  if (ma5.length > 0) {
    ctx.strokeStyle = "#f59e0b";
    ctx.lineWidth = 1.6;
    ctx.beginPath();
    ma5.forEach((pt, idx) => {
      const x = chartLeft + 6 + pt.i * candleStep + candleStep / 2;
      const y = getY(pt.val);
      if (idx === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    });
    ctx.stroke();
  }

  // MA20 Line
  if (ma20.length > 0) {
    ctx.strokeStyle = "#2563eb";
    ctx.lineWidth = 1.6;
    ctx.beginPath();
    ma20.forEach((pt, idx) => {
      const x = chartLeft + 6 + pt.i * candleStep + candleStep / 2;
      const y = getY(pt.val);
      if (idx === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    });
    ctx.stroke();
  }

  // Live price pulse dot & label
  if (latestCandleX > 0) {
    ctx.strokeStyle = "rgba(239, 68, 68, 0.35)";
    ctx.lineWidth = 2.5;
    ctx.beginPath();
    ctx.arc(latestCandleX, latestCandleCloseY, 6, 0, Math.PI * 2);
    ctx.stroke();

    ctx.fillStyle = "#ef4444";
    ctx.beginPath();
    ctx.arc(latestCandleX, latestCandleCloseY, 3, 0, Math.PI * 2);
    ctx.fill();

    ctx.fillStyle = "rgba(15, 23, 42, 0.88)";
    roundRect(latestCandleX - 44, latestCandleCloseY - 22, 88, 16, 3);
    ctx.fill();
    ctx.fillStyle = "#ffffff";
    ctx.font = "bold 9.5px sans-serif";
    ctx.textAlign = "center";
    ctx.fillText("⚡ 现价 ¥" + latest.close.toFixed(2), latestCandleX, latestCandleCloseY - 10);
    ctx.textAlign = "left";
  }

  // 4. DRAW ALL ACTIVE STRATEGY OVERLAYS (同一图中叠加所有选股与复盘策略)
  if (activeStrategyOverlays.length === 0) {
    ctx.fillStyle = "#94a3b8";
    ctx.font = "12px sans-serif";
    ctx.textAlign = "center";
    ctx.fillText(
      "已清空所有策略叠加 · 可点击上方「+ 叠加策略」选择选股或复盘策略",
      chartLeft + mainW / 2,
      h / 2
    );
    ctx.textAlign = "left";
  } else {
    activeStrategyOverlays.forEach((strat, stratIdx) => {
      const color = strat.color || "#6366f1";

      // Entry / Trigger Line
      if (strat.entry > 0) {
        const ey = getY(strat.entry);
        ctx.strokeStyle = color;
        ctx.lineWidth = 1.2;
        ctx.setLineDash([4, 4]);
        ctx.beginPath();
        ctx.moveTo(chartLeft, ey);
        ctx.lineTo(t1StartX - 4, ey);
        ctx.stroke();
        ctx.setLineDash([]);

        // Staggered tag on line
        const tagX = chartLeft + 4 + (stratIdx % 4) * 115;
        ctx.fillStyle = "rgba(255, 255, 255, 0.95)";
        roundRect(tagX, ey - 14, 110, 14, 3);
        ctx.fill();
        ctx.strokeStyle = color;
        ctx.lineWidth = 1;
        ctx.stroke();

        ctx.fillStyle = color;
        ctx.font = "bold 9px sans-serif";
        ctx.fillText(
          `[${strat.category}] ${strat.name.slice(0, 4)}: ¥${strat.entry.toFixed(2)}`,
          tagX + 4,
          ey - 3
        );
      }

      // Stop Line
      if (strat.stop > 0) {
        const sy = getY(strat.stop);
        ctx.strokeStyle = "rgba(239, 68, 68, 0.75)";
        ctx.lineWidth = 1;
        ctx.setLineDash([2, 4]);
        ctx.beginPath();
        ctx.moveTo(chartLeft, sy);
        ctx.lineTo(t1StartX - 4, sy);
        ctx.stroke();
        ctx.setLineDash([]);
      }

      // Target Line
      if (strat.target > 0) {
        const ty = getY(strat.target);
        ctx.strokeStyle = "rgba(16, 185, 129, 0.75)";
        ctx.lineWidth = 1;
        ctx.setLineDash([2, 4]);
        ctx.beginPath();
        ctx.moveTo(chartLeft, ty);
        ctx.lineTo(t1StartX - 4, ty);
        ctx.stroke();
        ctx.setLineDash([]);
      }

      // Signal marker on K-Line candle
      if (strat.signalOffset !== undefined) {
        const barIdx = Math.max(0, Math.min(count - 1, count - 1 + strat.signalOffset));
        const candleX =
          chartLeft + 6 + barIdx * candleStep + (candleStep - candleW) / 2 + candleW / 2;
        const candleLowY = getY(prices[barIdx].low);

        // Marker pointing up to candle
        ctx.fillStyle = color;
        ctx.beginPath();
        ctx.moveTo(candleX, candleLowY + 3);
        ctx.lineTo(candleX - 4, candleLowY + 11);
        ctx.lineTo(candleX + 4, candleLowY + 11);
        ctx.closePath();
        ctx.fill();

        ctx.font = "8.5px sans-serif";
        ctx.textAlign = "center";
        ctx.fillStyle = color;
        ctx.fillText((strat.icon || "▲") + strat.name.slice(0, 4), candleX, candleLowY + 22);
        ctx.textAlign = "left";
      }
    });
  }

  // 5. T+1 NEXT-DAY PROJECTION & STRATEGY DIRECTIVE (if T+1 active)
  if (hasT1Zone && latestCandleX > 0) {
    const t1EndX = w - 16;
    const t1TargetY = getY(t1Target);
    const t1DefenseY = getY(t1Defense);

    // Projection cone
    const coneGrad = ctx.createLinearGradient(latestCandleX, 0, t1EndX, 0);
    coneGrad.addColorStop(0, "rgba(99, 102, 241, 0.12)");
    coneGrad.addColorStop(1, "rgba(16, 185, 129, 0.16)");

    ctx.fillStyle = coneGrad;
    ctx.beginPath();
    ctx.moveTo(latestCandleX, latestCandleCloseY);
    ctx.lineTo(t1EndX, t1TargetY);
    ctx.lineTo(t1EndX, t1DefenseY);
    ctx.closePath();
    ctx.fill();

    // Upper target line
    ctx.strokeStyle = "#10b981";
    ctx.lineWidth = 1.3;
    ctx.setLineDash([4, 3]);
    ctx.beginPath();
    ctx.moveTo(latestCandleX, latestCandleCloseY);
    ctx.lineTo(t1EndX, t1TargetY);
    ctx.stroke();

    // Lower defense line
    ctx.strokeStyle = "#ef4444";
    ctx.lineWidth = 1.3;
    ctx.setLineDash([4, 3]);
    ctx.beginPath();
    ctx.moveTo(latestCandleX, latestCandleCloseY);
    ctx.lineTo(t1EndX, t1DefenseY);
    ctx.stroke();
    ctx.setLineDash([]);

    // Target point
    ctx.fillStyle = "#10b981";
    ctx.beginPath();
    ctx.arc(t1EndX, t1TargetY, 3.5, 0, Math.PI * 2);
    ctx.fill();

    ctx.fillStyle = "#047857";
    ctx.font = "bold 9.5px sans-serif";
    ctx.textAlign = "right";
    ctx.fillText("🎯 T+1 目标: ¥" + t1Target.toFixed(2), t1EndX - 6, t1TargetY - 3);

    // Defense point
    ctx.fillStyle = "#ef4444";
    ctx.beginPath();
    ctx.arc(t1EndX, t1DefenseY, 3.5, 0, Math.PI * 2);
    ctx.fill();

    ctx.fillStyle = "#b91c1c";
    ctx.font = "bold 9.5px sans-serif";
    ctx.textAlign = "right";
    ctx.fillText("🛡️ T+1 防守: ¥" + t1Defense.toFixed(2), t1EndX - 6, t1DefenseY + 12);
    ctx.textAlign = "left";

    // T+1 Recommendation Card
    const cardW = t1ZoneW - 20;
    const cardH = 56;
    const cardX = t1StartX + 10;
    const cardY = Math.max(
      topMargin + 6,
      Math.min(h - bottomMargin - cardH, (t1TargetY + t1DefenseY) / 2 - cardH / 2)
    );

    ctx.fillStyle = "#1e1b4b";
    roundRect(cardX, cardY, cardW, cardH, 6);
    ctx.fill();
    ctx.strokeStyle = "#10b981";
    ctx.lineWidth = 1.5;
    ctx.stroke();

    ctx.fillStyle = "#10b981";
    ctx.font = "bold 11px sans-serif";
    ctx.fillText("🔮 T+1: " + (t1Strat ? t1Strat.name : "冲高止盈"), cardX + 8, cardY + 17);

    ctx.fillStyle = "#e2e8f0";
    ctx.font = "9px sans-serif";
    ctx.fillText(t1Strat?.desc?.slice(0, 20) || "次日冲高减仓锁定利润", cardX + 8, cardY + 33);

    ctx.fillStyle = "#94a3b8";
    ctx.font = "8px sans-serif";
    ctx.fillText("A股T+1规则 · 持仓支持次日离场", cardX + 8, cardY + 47);
  } else if (!hasT1Zone) {
    ctx.fillStyle = "#94a3b8";
    ctx.font = "10px sans-serif";
    ctx.textAlign = "center";
    ctx.fillText("未叠加 T+1 / 复盘策略", t1StartX + t1ZoneW / 2, h / 2);
    ctx.fillText("点击「+ 叠加策略」添加", t1StartX + t1ZoneW / 2, h / 2 + 16);
    ctx.textAlign = "left";
  }

  ctx.restore();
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

let savedDeskPlan = null;
let plannerDraft = null;

function deskSymbol(value) {
  const symbol = value.trim().toUpperCase();
  if (!/^\d{6}$/.test(symbol)) return symbol;
  if (/^(6|900)/.test(symbol)) return symbol + ".SH";
  if (/^[023]/.test(symbol)) return symbol + ".SZ";
  if (/^([48]|920)/.test(symbol)) return symbol + ".BJ";
  return symbol;
}

function planTerms() {
  return {
    symbol: deskSymbol($("planSymbolInput").value),
    entry_price: $("planEntryHighInput").valueAsNumber,
    stop_loss: $("planStopLossInput").valueAsNumber,
    target_price: $("planTakeProfitInput").valueAsNumber,
    max_risk_amt: $("planMaxRiskInput").valueAsNumber,
  };
}

function showPosition(qty, capital, ratio) {
  $("calcQty").textContent = qty;
  $("calcHand").textContent = fmt(qty / 100);
  $("calcRatio").textContent = fmt(ratio);
  $("calcCapital").textContent = fmt(capital);
}

async function sizePlan(terms) {
  if (!terms.symbol || !(terms.entry_price > terms.stop_loss && terms.stop_loss > 0 && terms.target_price > terms.entry_price && terms.max_risk_amt > 0)) {
    throw Error("请填写标的、有效的止损价、买入价、止盈价和风险金额。");
  }
  const size = await window.__af_rpc("trade.plan.calculate_position", { account_id: 1, ...terms });
  if (JSON.stringify(terms) !== JSON.stringify(planTerms())) throw Error("参数已变更，请重新计算。");
  showPosition(size.planned_qty, size.planned_capital, size.risk_reward_ratio);
  return size;
}

function applyPlannerDraft(draft) {
  if (page !== "liveDesk") tab("liveDesk");
  $("phaseIntraBtn").click();
  selectLiveSymbol(deskSymbol(draft.symbol));
  $("planEntryHighInput").value = draft.entry_high;
  $("planStopLossInput").value = draft.stop_loss;
  $("planTakeProfitInput").value = draft.take_profits[0]?.target_price ?? "";
  $("planMaxRiskInput").value = draft.max_risk_amt;
  plannerDraft = draft;
  savedDeskPlan = null;
  showPosition(draft.planned_qty, draft.planned_qty * (draft.entry_low + draft.entry_high) / 2, draft.risk_reward_ratio);
  addOrUpdatePlannerStrategy(draft);
  renderLiveChart(activeLiveSymbol, currentLivePeriod);
  notice(draft.thesis);
}

async function submitPaperOrder(order) {
  if (!order.symbol || !(order.price > 0) || !Number.isSafeInteger(order.qty) || order.qty <= 0) {
    throw Error("请填写有效的证券代码、价格和股数。");
  }
  const preview = await window.__af_rpc("trade.broker.preview", order);
  if (!preview.risk_check.passed) throw Error(preview.risk_check.errors.join("；"));
  const side = order.side === "BUY" ? "买入" : "卖出";
  if (!confirm("确认模拟" + side + " " + order.symbol + " " + order.qty + " 股？价格 " + fmt(order.price) + " 元，预计税费 " + fmt(preview.total_fee) + " 元。")) return null;
  return window.__af_rpc("trade.broker.submit", { ...order, confirm_token: preview.confirm_token });
}

function bindLiveDeskEvents() {
  initStrategyModal();

  if ($("addStrategyOverlayBtn")) {
    $("addStrategyOverlayBtn").onclick = () => {
      initStrategyModal();
      if ($("addStrategyModal")) $("addStrategyModal").hidden = false;
    };
  }

  if ($("closeAddStrategyModalBtn")) {
    $("closeAddStrategyModalBtn").onclick = () => {
      if ($("addStrategyModal")) $("addStrategyModal").hidden = true;
    };
  }

  if ($("clearStrategyOverlaysBtn")) {
    $("clearStrategyOverlaysBtn").onclick = () => clearAllStrategyOverlays();
  }

  if ($("resetStrategyOverlaysBtn")) {
    $("resetStrategyOverlaysBtn").onclick = () => resetStrategyOverlays();
  }

  if ($("addPlanToChartBtn")) {
    $("addPlanToChartBtn").onclick = () => addCurrentPlanAsOverlay();
  }

  if ($("submitCustomStratBtn")) {
    $("submitCustomStratBtn").onclick = () => {
      const name = $("customStratName")?.value.trim() || "自定义策略";
      const cat = $("customStratType")?.value || "选股";
      const prices = demoCandles(activeLiveSymbol, currentLivePeriod);
      const basePrice = prices[prices.length - 1].close;

      const userEntry = parseFloat($("customStratEntry")?.value || "0");
      const userStop = parseFloat($("customStratStop")?.value || "0");
      const userTarget = parseFloat($("customStratTarget")?.value || "0");
      const note =
        $("customStratNote")?.value.trim() ||
        (cat === "选股" ? "自定义选股条件触发" : "自定义复盘标注");

      const entry = userEntry > 0 ? userEntry : +(basePrice * 0.995).toFixed(2);
      const stop = userStop > 0 ? userStop : +(basePrice * 0.955).toFixed(2);
      const target = userTarget > 0 ? userTarget : +(basePrice * 1.075).toFixed(2);

      const colors = ["#6366f1", "#10b981", "#f59e0b", "#ec4899", "#8b5cf6", "#06b6d4", "#f43f5e"];
      const color = colors[activeStrategyOverlays.length % colors.length];

      activeStrategyOverlays.push({
        id: "strat_custom_" + Date.now(),
        type: "custom",
        name,
        category: cat,
        icon: cat === "选股" ? "🎯" : "🌙",
        color,
        entry,
        stop,
        target,
        signalOffset: 0,
        isT1: cat === "复盘" || name.includes("T+1"),
        desc: note,
      });

      renderStrategyChips();
      renderLiveChart(activeLiveSymbol, currentLivePeriod);
      if ($("addStrategyModal")) $("addStrategyModal").hidden = true;
      notice("已添加自定义策略「" + name + "」到图表");
    };
  }

  for (const input of document.querySelectorAll(".plan-card input")) {
    input.oninput = () => {
      savedDeskPlan = null;
      plannerDraft = null;
      showPosition(0, 0, 0);
      renderLiveChart(activeLiveSymbol, currentLivePeriod);
    };
  }
  $("planSymbolInput").onchange = () => {
    const sym = deskSymbol($("planSymbolInput").value);
    if (sym) selectLiveSymbol(sym);
  };
  $("calcPlanBtn").onclick = () => sizePlan(planTerms()).catch(showError);
  $("savePlanBtn").onclick = async () => {
    const button = $("savePlanBtn");
    button.disabled = true;
    try {
      const terms = planTerms();
      const draft = plannerDraft;
      const qty = draft?.planned_qty ?? (await sizePlan(terms)).planned_qty;
      if (!(qty > 0)) throw Error("请先核对计划仓位。");
      const plan = {
        id: savedDeskPlan?.id ?? 0, account_id: 1, symbol: terms.symbol, side: "BUY",
        entry_low: draft?.entry_low ?? terms.entry_price * 0.98,
        entry_high: terms.entry_price, stop_loss: terms.stop_loss,
        take_profits: draft?.take_profits ?? [{ target_price: terms.target_price, close_ratio: 1 }],
        max_risk_amt: terms.max_risk_amt, planned_qty: qty, status: "active",
        thesis: draft?.thesis ?? null,
      };
      const saved = await window.__af_rpc("trade.plan.save", plan);
      if (JSON.stringify(terms) === JSON.stringify(planTerms())) savedDeskPlan = saved;
      notice("已激活交易计划 #" + saved.id + " 和对应预警。");
    } catch (error) {
      showError(error);
    } finally {
      button.disabled = false;
    }
  };
  for (const [id, side] of [["quickBuyBtn", "BUY"], ["quickSellBtn", "SELL"]]) {
    const button = $(id);
    button.onclick = async () => {
      button.disabled = true;
      try {
        const terms = planTerms();
        const qty = side === "SELL" ? 100 : (plannerDraft?.planned_qty ?? (await sizePlan(terms)).planned_qty);
        const receipt = await submitPaperOrder({
          account_id: 1, symbol: terms.symbol, side, price: terms.entry_price, qty,
          plan_id: side === "BUY" ? savedDeskPlan?.id : undefined,
        });
        if (receipt) {
          if (side === "BUY") savedDeskPlan = null;
          notice("模拟成交 #" + receipt.fill_id + " · " + receipt.qty + " 股 · 税费 " + fmt(receipt.total_fee) + " 元");
          await updateAccountCash();
        }
      } catch (error) {
        showError(error);
      } finally {
        button.disabled = false;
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
          symbol: deskSymbol(sym),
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

  document.querySelectorAll(".macro-tab-btn").forEach((btn) => {
    btn.onclick = () => {
      document.querySelectorAll(".macro-tab-btn").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      activeMacroCategory = btn.dataset.cat;
      renderMacroIndices();
    };
  });

  document.querySelectorAll(".momentum-filter-pills .pill-btn").forEach((btn) => {
    btn.onclick = () => {
      document.querySelectorAll(".momentum-filter-pills .pill-btn").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      activeSectorFilter = btn.dataset.dir;
      renderSectorMomentum();
    };
  });
}

// 2. PORTFOLIO & LEDGER CONTROLLER
let portfolioRequest = 0;
async function loadPortfolioData() {
  const ticket = ++portfolioRequest;
  const accountSelect = $("portfolioAccountSelect");
  try {
    const accounts = await window.__af_rpc("trade.ledger.accounts");
    if (ticket !== portfolioRequest) return;
    const current = Number(accountSelect.value);
    setOptions(accountSelect, accounts.map(a => ({
      value: a.id, label: a.name + (a.mode === "paper" ? "（模拟盘）" : "（手工账本）"),
    })), accounts.some(a => a.id === current) ? current : accounts[0]?.id);
    accountSelect.onchange = () => loadPortfolioData().catch(showError);
  } catch (error) {
    showError(error);
    return;
  }

  const aid = parseInt(accountSelect?.value) || 1;
  try {
    const summary = await window.__af_rpc("trade.ledger.summary", { account_id: aid });
    if (ticket !== portfolioRequest) return;
    if ($("portTotalAssets")) $("portTotalAssets").textContent = fmt(summary.total_asset);
    if ($("portCash")) $("portCash").textContent = fmt(summary.account.cash);
    if ($("portMarketVal")) $("portMarketVal").textContent = fmt(summary.market_val);
    if ($("portTotalPnl")) {
      $("portTotalPnl").textContent = (summary.total_pnl >= 0 ? "+" : "") + fmt(summary.total_pnl);
      $("portTotalPnl").className = summary.total_pnl >= 0 ? "text-red" : "text-green";
    }
    if ($("portTotalPnlRatio")) {
      const r = summary.total_pnl_ratio * 100;
      $("portTotalPnlRatio").textContent = (r >= 0 ? "+" : "") + r.toFixed(2) + "%";
      $("portTotalPnlRatio").className = r >= 0 ? "text-red" : "text-green";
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
            <td class="${isPnlUp ? 'text-red' : 'text-green'}">${isPnlUp ? '+' : ''}${fmt(p.unrealized_pnl)}</td>
            <td class="${isPnlUp ? 'text-red' : 'text-green'}">${isPnlUp ? '+' : ''}${(p.pnl_ratio * 100).toFixed(2)}%</td>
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
              btn.disabled = true;
              const receipt = await submitPaperOrder({ account_id: aid, symbol: sym, side: "SELL", price, qty: Number(qty) });
              if (!receipt) return;
              notice("模拟卖出已成交 · 流水 #" + receipt.fill_id);
              await loadPortfolioData();
            } catch (err) {
              showError(err);
            } finally {
              btn.disabled = false;
            }
          };
        });
      }
    }

    // Fills Table
    const fBody = $("fillsBody");
    if (fBody) {
      const fills = await window.__af_rpc("trade.ledger.fills", { account_id: aid, limit: 30 });
      if (ticket !== portfolioRequest) return;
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
    showError(err);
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
function bindBacktestEvents() {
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
  const dpr = window.devicePixelRatio || 1;
  const parentW = canvas.parentElement.clientWidth || 800;
  const parentH = 240;
  canvas.width = parentW * dpr;
  canvas.height = parentH * dpr;
  canvas.style.width = parentW + "px";
  canvas.style.height = parentH + "px";

  ctx.save();
  ctx.scale(dpr, dpr);
  const w = parentW;
  const h = parentH;

  ctx.clearRect(0, 0, w, h);

  const navs = navSeries.map((d) => d.nav);
  const minNav = Math.min(0.98, ...navs);
  const maxNav = Math.max(1.05, ...navs);
  const range = maxNav - minNav || 1;

  const getY = (val) => h - 25 - ((val - minNav) / range) * (h - 45);

  // Grid lines
  ctx.strokeStyle = "#f1f5f9";
  ctx.lineWidth = 1;
  for (let step = 0; step <= 3; step++) {
    const val = minNav + (range / 3) * step;
    const y = getY(val);
    ctx.beginPath();
    ctx.moveTo(50, y);
    ctx.lineTo(w - 20, y);
    ctx.stroke();
    ctx.fillStyle = "#94a3b8";
    ctx.font = "10px 'SF Mono', Menlo, monospace";
    ctx.fillText(val.toFixed(2), 10, y + 3);
  }

  // Base 1.0 Line
  const base1Y = getY(1.0);
  ctx.strokeStyle = "#cbd5e1";
  ctx.lineWidth = 1;
  ctx.setLineDash([4, 4]);
  ctx.beginPath();
  ctx.moveTo(50, base1Y);
  ctx.lineTo(w - 20, base1Y);
  ctx.stroke();
  ctx.setLineDash([]);
  ctx.fillStyle = "#64748b";
  ctx.font = "10px 'SF Mono', Menlo, monospace";
  ctx.fillText("基准 (1.00)", 10, base1Y - 4);

  // Gradient Area under curve
  const grad = ctx.createLinearGradient(0, getY(maxNav), 0, h - 25);
  grad.addColorStop(0, "rgba(37, 99, 235, 0.22)");
  grad.addColorStop(1, "rgba(37, 99, 235, 0.0)");
  ctx.fillStyle = grad;
  ctx.beginPath();
  ctx.moveTo(50, h - 25);
  navSeries.forEach((d, i) => {
    const x = 50 + (i / (navSeries.length - 1)) * (w - 70);
    const y = getY(d.nav);
    ctx.lineTo(x, y);
  });
  ctx.lineTo(w - 20, h - 25);
  ctx.closePath();
  ctx.fill();

  // NAV Curve
  ctx.strokeStyle = "#2563eb";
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
  ctx.fillStyle = "#2563eb";
  ctx.beginPath();
  ctx.arc(lastX, lastY, 4, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = "#1e40af";
  ctx.font = "bold 11px 'SF Mono', Menlo, monospace";
  ctx.fillText(navSeries[navSeries.length - 1].nav.toFixed(3), lastX - 38, lastY - 8);

  ctx.restore();
}

// 4. REVIEW & JOURNAL CONTROLLER
let journal = null;
let reviewReport = null;
let reviewRequest = 0;
let savingJournal = false;
const journalDirty = () => journal && $("journalContent").value !== journal.content;

function updateJournalActions() {
  $("saveJournalBtn").disabled = savingJournal || !journalDirty();
  $("reloadJournalBtn").disabled = !journal || savingJournal;
  $("appendReviewBtn").disabled = !journal || reviewReport?.review_date !== journal.day;
}

function renderReviewReport() {
  const panel = $("aiEvidenceBox");
  panel.hidden = !reviewReport || reviewReport.review_date !== journal?.day;
  if (!panel.hidden) {
    const report = reviewReport;
    const body = $("aiEvidenceList");
    body.replaceChildren();
    node(body, "p", report.summary_notes);
    for (const line of report.execution_deviations) node(body, "p", line);
    if (report.proposed_rules.length) node(body, "p", "新提议可在下方「AI 记忆提议」中审阅。");
    node(body, "small", "依据记录 · " + report.evidence_ids.join("、"));
  }
  updateJournalActions();
}

async function loadReviewData() {
  const request = ++reviewRequest;
  const pinDay = journalDirty() || savingJournal;
  const { execution, content } = await window.__af_rpc("trade.review.day", {
    account_id: 1, ...(pinDay ? { day: journal.day } : {}),
  });
  if (request !== reviewRequest || page !== "review") return;
  if (!journalDirty() && !savingJournal) {
    journal = { day: execution.day, content };
    $("journalContent").value = content;
    $("journalContent").disabled = false;
    $("journalStatus").textContent = "";
  }
  $("reviewDay").textContent = execution.day + " · 上海 · 默认模拟账户";
  const run = view?.runs.find(r => r.day === execution.day);
  $("attrSignalsList").textContent = run
    ? (run.picks.length ? run.picks.map(p => p.symbol).join("、") : "当日筛选无入选证券")
    : "当日无在线筛选记录";
  const plans = $("attrPlansList"), fills = $("attrFillsList");
  plans.replaceChildren();
  fills.replaceChildren();
  for (const p of execution.plans) node(plans, "div", p.symbol + " · 计划 #" + p.id + " · " + p.planned_qty + " 股");
  if (!execution.plans.length) node(plans, "span", "当日无关联计划", "muted");
  for (const f of execution.fills) node(fills, "div", f.symbol + " · " + (f.side === "BUY" ? "买入" : "卖出") + " " + f.qty + " 股 · " + fmt(f.price) + " 元");
  if (!execution.fills.length) node(fills, "span", "当日无成交记录", "muted");
  renderReviewReport();
  await loadMemoryData();
}

$("journalContent").oninput = () => {
  $("journalStatus").textContent = journalDirty() ? "有未保存的修改" : "";
  updateJournalActions();
};
$("appendReviewBtn").onclick = () => {
  const editor = $("journalContent");
  const report = reviewReport;
  if (!journal || report?.review_date !== journal.day) return;
  const lines = [report.summary_notes, ...report.execution_deviations, ...report.proposed_rules.map(r => r.title + " · " + r.reasoning)];
  const draft = lines.join("\n");
  if (!editor.value.includes(draft)) editor.value = [editor.value, draft].filter(Boolean).join("\n\n");
  editor.oninput();
  editor.focus();
};
$("saveJournalBtn").onclick = async () => {
  if (!journalDirty() || savingJournal) return;
  const content = $("journalContent").value;
  savingJournal = true;
  updateJournalActions();
  try {
    await window.__af_rpc("trade.review.save", { account_id: 1, day: journal.day, content, previous: journal.content });
    journal.content = content;
    $("journalStatus").textContent = journalDirty() ? "有新的未保存修改" : "已保存到本地账本";
  } catch (error) {
    $("journalStatus").textContent = error.message;
  } finally {
    savingJournal = false;
    updateJournalActions();
  }
};
$("reloadJournalBtn").onclick = async () => {
  if (!journal || savingJournal || (journalDirty() && !confirm("重新读取将放弃本窗口尚未保存的笔记，继续吗？"))) return;
  const editor = $("journalContent");
  const current = journal, draft = editor.value;
  try {
    const loaded = await window.__af_rpc("trade.review.day", { account_id: 1, day: current.day });
    if (journal !== current || editor.value !== draft || savingJournal) return;
    journal.content = loaded.content;
    editor.value = loaded.content;
    editor.oninput();
  } catch (error) {
    $("journalStatus").textContent = error.message;
  }
};
$("aiDraftReviewBtn").onclick = async () => {
  const button = $("aiDraftReviewBtn");
  button.disabled = true;
  try {
    const reply = await window.__af_rpc("ai.agent.run", { role: "reviewer", account_id: 1 });
    reviewReport = reply.report;
    if (page === "review") await loadReviewData();
  } catch (error) {
    showError(error);
  } finally {
    button.disabled = false;
  }
};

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
    if (phase === "pre_market" && !scannerLoaded && !$("runScannerBtn").disabled) runScanner();

  }

  btns.forEach(b => {
    if (b.btn) {
      b.btn.onclick = () => setPhase(b.phase);
    }
  });

  if ($("runScannerBtn")) {
    $("runScannerBtn").onclick = () => runScanner();
  }
  $("phasePostBtn").onclick = () => tab("review");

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

let scannerLoaded = false;
let scanRequest = 0;
function renderCandidates(candidates) {
  scannerLoaded = true;
  const grid = $("scannerCandidateGrid");
  grid.replaceChildren();
  if (!candidates.length) node(grid, "p", "本次扫描无候选标的", "muted");
  for (const c of candidates) {
    const card = node(grid, "article", "", "candidate-card");
    const head = node(card, "div", "", "card-top");
    const title = node(head, "div", "");
    node(title, "h4", c.name);
    node(title, "small", c.symbol + " · " + c.sector, "muted");
    node(head, "div", fmt(c.current_price), "price-tag");
    const levels = node(card, "div", "", "candidate-levels");
    node(levels, "span", "支撑 " + fmt(c.support));
    node(levels, "span", "阻力 " + fmt(c.resistance));
    node(levels, "span", "ATR " + fmt(c.atr));
    node(card, "p", c.bull_thesis, "candidate-thesis");
    node(card, "p", c.bear_risk, "candidate-bear");
    const actions = node(card, "div", "", "actions");
    node(actions, "small", c.evidence_ids.join("、"), "muted");
    actionButton(actions, "起草交易计划", () => draftPlanForCandidate(c.symbol), "primary sm-btn");
  }
}

async function runScanner() {
  const request = ++scanRequest;
  $("runScannerBtn").disabled = true;
  try {
    const result = await window.__af_rpc("ai.agent.run", { role: "scanner", query: "盘前放量突破候选" });
    if (request === scanRequest) renderCandidates(result.candidates);
  } catch (error) {
    showError(error);
  } finally {
    $("runScannerBtn").disabled = false;
  }
}

async function draftPlanForCandidate(symbol) {
  try {
    const result = await window.__af_rpc("ai.agent.run", { role: "planner", symbol, account_id: 1 });
    applyPlannerDraft(result.draft);
  } catch (error) {
    showError(error);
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

  let commandRequest = 0;
  function openPalette() {
    if (modal) modal.hidden = false;
    if (input) {
      input.value = "";
      input.focus();
    }
    if (resArea) resArea.hidden = true;
  }

  function closePalette() {
    ++commandRequest;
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

  async function openHarness(draft) {
    const request = ++commandRequest;
    await tab("assistant", harnessWorkspace);
    if (request !== commandRequest || page !== "assistant" || activeWorkspace !== harnessWorkspace) return;
    const composer = $("st-chat-input");
    if (draft) {
      const combined = [composer.value, draft].filter(Boolean).join("\n");
      if (combined.length > composer.maxLength) {
        resArea.hidden = false;
        resTitle.textContent = "研究指令过长";
        resRole.textContent = "研究 Harness";
        resContent.textContent = "研究草稿和补充内容合计最多 " + composer.maxLength + " 字，请缩短后再转入。";
        resEvidence.textContent = "";
        input.focus();
        return;
      }
      composer.value = combined;
    }
    closePalette();
    composer.focus();
  }

  async function executeCmd(text) {
    const query = text.trim();
    if (!query) return;
    const harness = query.match(/^(?:研究\s*)?(?:harness|herness)(?:[\s:：]+([\s\S]*))?$/i);
    if (harness) return openHarness(harness[1]?.trim());
    const request = ++commandRequest;
    resArea.hidden = false;
    resTitle.textContent = "正在执行…";
    resContent.replaceChildren();
    resEvidence.textContent = "";
    try {
      const res = await window.__af_rpc("ai.command_palette", { text });
      if (request !== commandRequest) return;
      if (res.role === "reviewer") {
        reviewReport = res.report;
        closePalette();
        tab("review");
        return;
      }
      if (res.role === "scanner") {
        ++scanRequest;
        renderCandidates(res.candidates);
        closePalette();
        tab("liveDesk");
        $("phasePreBtn").click();
        return;
      }
      resTitle.textContent = res.draft ? "交易计划草稿" : "指令结果";
      resRole.textContent = res.role;
      node(resContent, "p", res.summary);
      if (res.draft) {
        node(resContent, "p", res.draft.thesis);
        for (const reason of res.draft.risk_errors) node(resContent, "p", reason, "error");
        const apply = node(resContent, "button", "带入交易计划");
        apply.onclick = () => { closePalette(); applyPlannerDraft(res.draft); };
      }
      resEvidence.textContent = (res.evidence_citations ?? []).join("、");
    } catch (error) {
      if (request === commandRequest) {
        resTitle.textContent = "指令执行失败";
        resContent.textContent = error.message;
      }
    }
  }

  if (input) {
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        executeCmd(input.value);
      }
    });
  }

  $("paletteHarnessBtn").onclick = () => openHarness(input.value.trim()).catch(showError);
  $("paletteRulesBtn").onclick = () => {
    closePalette();
    tab("review");
    $("memRulesTab").click();
  };
  document.querySelectorAll(".pal-shortcut[data-cmd]").forEach(b => {
    b.onclick = () => {
      const cmd = b.getAttribute("data-cmd");
      if (input) input.value = cmd;
      executeCmd(cmd);
    };
  });
}

// 8. LLM GATEWAY SETTINGS CONTROLLER
async function initLlmSettings() {
  if (!$("llmProvider")) return;
  try {
    const cfg = await window.__af_rpc("ai.gateway.config", {});
    if (cfg) {
      if ($("llmProvider")) $("llmProvider").value = cfg.provider || "deepseek";
      if ($("llmBaseUrl")) $("llmBaseUrl").value = cfg.base_url || "https://api.deepseek.com/v1";
      if ($("llmApiKey") && cfg.api_key) $("llmApiKey").value = cfg.api_key;
      if ($("llmScannerModel")) $("llmScannerModel").value = cfg.model_scanner || "deepseek-reasoner";
      if ($("llmPlannerModel")) $("llmPlannerModel").value = cfg.model_planner || "deepseek-reasoner";
      if ($("llmWatcherModel")) $("llmWatcherModel").value = cfg.model_watcher || "deepseek-chat";
      if ($("llmReviewerModel")) $("llmReviewerModel").value = cfg.model_reviewer || "deepseek-reasoner";
    }
  } catch (e) {
    console.error("Failed to load LLM config", e);
  }

  $("saveLlmBtn")?.addEventListener("click", async () => {
    try {
      const config = {
        provider: $("llmProvider")?.value || "deepseek",
        base_url: $("llmBaseUrl")?.value || "https://api.deepseek.com/v1",
        api_key: $("llmApiKey")?.value || null,
        model_scanner: $("llmScannerModel")?.value || "deepseek-reasoner",
        model_planner: $("llmPlannerModel")?.value || "deepseek-reasoner",
        model_watcher: $("llmWatcherModel")?.value || "deepseek-chat",
        model_reviewer: $("llmReviewerModel")?.value || "deepseek-reasoner",
        timeout_sec: 30,
        monthly_budget_tokens: 2000000,
        used_tokens: 0,
      };
      await window.__af_rpc("ai.gateway.save_config", { config });
      if ($("llmStatus")) {
        $("llmStatus").textContent = "✓ 大模型网关配置已保存生效";
        setTimeout(() => { if ($("llmStatus")) $("llmStatus").textContent = ""; }, 3000);
      }
    } catch (e) {
      if ($("llmStatus")) $("llmStatus").textContent = "保存失败: " + e.message;
    }
  });

  $("llmProvider")?.addEventListener("change", () => {
    const val = $("llmProvider").value;
    if (val === "deepseek") {
      $("llmBaseUrl").value = "https://api.deepseek.com/v1";
      $("llmScannerModel").value = "deepseek-reasoner";
      $("llmPlannerModel").value = "deepseek-reasoner";
      $("llmWatcherModel").value = "deepseek-chat";
      $("llmReviewerModel").value = "deepseek-reasoner";
    } else if (val === "openai") {
      $("llmBaseUrl").value = "https://api.openai.com/v1";
      $("llmScannerModel").value = "gpt-4o";
      $("llmPlannerModel").value = "gpt-4o";
      $("llmWatcherModel").value = "gpt-4o-mini";
      $("llmReviewerModel").value = "gpt-4o";
    } else if (val === "qwen") {
      $("llmBaseUrl").value = "https://dashscope.aliyuncs.com/compatible-mode/v1";
      $("llmScannerModel").value = "qwen-max";
      $("llmPlannerModel").value = "qwen-max";
      $("llmWatcherModel").value = "qwen-turbo";
      $("llmReviewerModel").value = "qwen-max";
    } else if (val === "ollama") {
      $("llmBaseUrl").value = "http://localhost:11434/v1";
      $("llmScannerModel").value = "qwen2.5:32b";
      $("llmPlannerModel").value = "qwen2.5:32b";
      $("llmWatcherModel").value = "qwen2.5:7b";
      $("llmReviewerModel").value = "qwen2.5:32b";
    }
  });
}

document.addEventListener("DOMContentLoaded", () => {
  bindLiveDeskEvents();
  bindBacktestEvents();
  initPhaseNavigation();
  initCommandPalette();
  initLlmSettings();
  const start = document.body.dataset.startPage;
  if (start === "assistant" || start === "desk") tab(start, harnessWorkspace);
  else tab("liveDesk");
}, { once: true });
