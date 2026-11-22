// Promise bridge to the same local Rust dispatcher used by --lab.
const labReplies = new Map();
let labSequence = 0,
  labState = null,
  offlineReport = null,
  replayView = null,
  comparison = null;
let deskGeneration = 0,
  symbolGeneration = 0,
  loadedProject = null,
  researchBusy = false;
function labApi(op, fields = {}) {
  const id = ++labSequence;
  return new Promise((resolve, reject) => {
    labReplies.set(id, { resolve, reject });
    try {
      post("lab", { id, body: { ...fields, op } });
    } catch (e) {
      labReplies.delete(id);
      reject(e);
    }
  });
}
function resolveLab(msg) {
  const p = labReplies.get(msg.id);
  if (!p) return;
  labReplies.delete(msg.id);
  if (msg.error) p.reject(new Error(msg.error));
  else p.resolve(msg.payload);
}
const showError = (e) => notice(e?.message || String(e), true);
function listen(id, fn, event = "click") {
  $(id).addEventListener(event, (e) => {
    Promise.resolve()
      .then(() => fn(e))
      .catch(showError);
  });
}
function actionButton(parent, label, fn, cls = "") {
  const b = node(parent, "button", label, cls);
  b.type = "button";
  b.onclick = () => Promise.resolve().then(fn).catch(showError);
  return b;
}
function setOptions(el, items, value) {
  el.replaceChildren();
  for (const item of items) {
    const o = node(el, "option", item.label);
    o.value = item.value;
  }
  if (value != null) el.value = String(value);
}
function grid(parent, headers, rows) {
  const wrap = node(parent, "div", "", "scrollbox"),
    table = node(wrap, "table", ""),
    head = node(node(table, "thead", ""), "tr", ""),
    body = node(table, "tbody", "");
  for (const h of headers) node(head, "th", h);
  for (const row of rows) {
    const tr = node(body, "tr", "");
    for (const value of row) {
      const td = node(tr, "td", "");
      if (value instanceof HTMLElement) td.append(value);
      else td.textContent = value ?? "—";
    }
  }
  if (!rows.length) {
    const td = node(node(body, "tr", ""), "td", "无匹配记录");
    td.colSpan = headers.length;
  }
  return wrap;
}
function facts(parent, entries) {
  parent.replaceChildren();
  for (const [k, v] of entries) {
    const d = node(parent, "div", "");
    node(d, "small", k);
    node(d, "b", v ?? "—");
  }
}
function dialog(title) {
  const el = $("labDialog");
  $("dialogTitle").textContent = title;
  $("dialogBody").replaceChildren();
  if (!el.open) el.showModal();
  return $("dialogBody");
}
$("dialogClose").onclick = () => $("labDialog").close();
const byId = (list, id) => list?.find((x) => x.id === Number(id));
const activeDataset = () => byId(labState?.datasets, labState?.active.dataset);
const activePool = () => byId(labState?.pools, labState?.active.pool);
const activeStrategy = () =>
  byId(labState?.strategies, labState?.active.strategy);
const sourceName = (s) => sources[s] ?? s ?? "";
const versionName = (x) => (x ? x.name + " · v" + x.version : "未选择版本");
function labelDataset(id) {
  const x = byId(labState?.datasets, id);
  return x ? sourceName(x.source) + " / " + versionName(x) : "本地研究";
}
const stateText = {
  queued: "排队",
  running: "执行中",
  waiting: "等待行情",
  success: "已完成",
  partial: "部分覆盖",
  failed: "失败",
  interrupted: "已中断",
  cancelled: "已取消",
  skipped: "已跳过",
};
function labContext() {
  if (!labState) throw Error("正在载入本地项目");
  return {
    project: labState.active.id,
    dataset: labState.active.dataset,
    pool: labState.active.pool,
    strategy: labState.active.strategy,
    start: $("rangeStart").value,
    end: $("rangeEnd").value,
    coverage: $("coverage").value,
  };
}
function basicDates() {
  const ds = activeDataset();
  if (!ds?.days.length) return;
  for (const id of ["rangeStart", "rangeEnd", "rawDate"]) {
    $(id).min = ds.days[0];
    $(id).max = ds.days.at(-1);
  }
  $("rangeStart").value = ds.days.at(-Math.min(20, ds.days.length));
  $("rangeEnd").value = ds.days.at(-1);
  $("rawDate").value = ds.days.at(-1);
}
function projectFields() {
  const p = labState.active,
    ds = activeDataset(),
    pool = activePool(),
    s = activeStrategy();
  setOptions(
    $("projectChoice"),
    labState.projects.map((x) => ({ value: x.id, label: x.name })),
    p.id,
  );
  setOptions(
    $("datasetChoice"),
    labState.datasets.map((x) => ({
      value: x.id,
      label: sourceName(x.source) + " / " + versionName(x),
    })),
    p.dataset,
  );
  setOptions(
    $("poolChoice"),
    labState.pools.map((x) => ({
      value: x.id,
      label: versionName(x) + " · " + x.symbols.length + " 只",
    })),
    p.pool,
  );
  const strategies = labState.strategies.map((x) => ({
    value: x.id,
    label: versionName(x) + (x.published ? " · 已发布" : " · 草稿"),
  }));
  const templates = labState.strategy_templates;
  setOptions($("strategyTemplate"), templates.map(t => ({value: t.key, label: t.name})),
    $("strategyTemplate").value || templates[0].key);
  showTemplateIdea();
  const previousBase = $("baseStrategy").value;
  setOptions($("strategyChoice"), strategies, p.strategy);
  setOptions(
    $("baseStrategy"),
    strategies,
    byId(labState.strategies, previousBase)?.id ?? p.strategy,
  );
  setOptions(
    $("importBase"),
    [
      { value: "", label: "创建新数据集" },
      ...labState.datasets
        .filter((d) => d.source === "import")
        .map((x) => ({ value: x.id, label: "修订 " + versionName(x) })),
    ],
    "",
  );
  $("poolName").value = pool.name;
  $("poolMembers").value = pool.symbols.join(", ");
  $("strategyName").value = s.name;
  $("paramN").value = s.rules.n;
  $("paramM").value = s.rules.m;
  $("paramK").value = s.rules.k;
  $("strategyStatus").textContent = s.published
    ? "已发布 v" + s.version
    : s.trial
      ? "草稿 · 已试跑"
      : "草稿 · 待试跑";
  $("strategyPublish").disabled = s.published || !s.trial;
  $("runInputs").textContent =
    ds.name + " · " + pool.name + " · " + pool.symbols.length + " 只";
  $("libraryCaption").textContent = p.name + " · 版本变更后仍可重开原运行";
  if (localDesk)
    $("railSource").textContent = sourceName(ds.source) + " · 本机执行";
  const cov = ds.coverage ?? {};
  facts($("datasetMeta"), [
    ["来源", sourceName(ds.source)],
    ["覆盖日历", ds.days[0] + " ～ " + ds.days.at(-1)],
    ["日线记录", fmt(cov.records, 0)],
    ["日历口径", ds.calendar === "mcp" ? "行情服务交易日历" : ds.calendar === "explicit" ? "指定日历" : "样本日期并集"],
    ["价格口径", adjustments[ds.adjust]],
    ...(ds.endpoint
      ? [["MCP 服务", ds.endpoint], ["日线工具", ds.history_tool]]
      : [["原始文件", ds.filename || "内置样本"]]),
    ["证券范围", ds.symbols.length + " 只"],
    ["数据版本", String(ds.digest ?? ds.id)],
  ]);
  setOptions(
    $("rawSymbol"),
    ds.symbols.map((s) => ({
      value: s,
      label: [s, ds.names?.[s]].filter(Boolean).join("  "),
    })),
    ds.symbols.includes(symbol) ? symbol : ds.symbols[0],
  );
}
async function syncLab(resetDates = false) {
  labState = await labApi("data.state");
  const key = labState.active.id + "/" + labState.active.dataset;
  projectFields();
  if (resetDates || key !== loadedProject) {
    basicDates();
    loadedProject = key;
  }
  return labState;
}
async function setProject(fields, op = "data.project.update") {
  ++deskGeneration;
  await labApi(op, {
    ...fields,
    id: labState.active.id,
    run: null,
  });
  await syncLab();
  replayView = null;
  offlineReport = null;
  localDesk = true;
  snapshot = null;
  symbol = "";
  setOptions($("replayDay"), []);
  render();
}
function showResearchPage(name) {
  if (!labState) return;
  if (name === "strategy")
    $("runInputs").textContent =
      labelDataset(labState.active.dataset) + " / " + activePool().name;
}
function activeVersions() {
  const { dataset, pool, strategy } = labState.active;
  return [dataset, pool, strategy].join("/");
}
async function restoreDesk() {
  const project = labState.active.id,
    focus = await labApi("desk.restore", { project });
  if (project !== labState.active.id) return true;
  if (focus?.versions === activeVersions() && focus.run) {
    await openLabRun(focus.run, focus.day, focus.symbol, focus.node);
    return true;
  }
  if (labState.active.run) {
    await openLabRun(
      labState.active.run,
      labState.active.date,
      labState.active.symbol,
    );
    return true;
  }
  return false;
}
async function startingDesk() {
  await syncLab(true);
  localDesk = true;
  try {
    if (await restoreDesk()) return;
  } catch (e) {
    showError(e);
  }
  if (activeDataset().source === "sample") await researchRun("screen", true);
  else render();
}
async function backToResearch() {
  localDesk = true;
  resetSelection();
  if (replayView) {
    showResearchDay(replayView.day);
    tab("desk");
  } else await startingDesk();
}
function textStatus(target, msg) {
  $(target).textContent = msg;
}
function dryRules() {
  const rules = {
    n: Number($("paramN").value),
    m: Number($("paramM").value),
    k: Number($("paramK").value),
  };
  if (
    !Number.isInteger(rules.n) ||
    !Number.isInteger(rules.m) ||
    rules.n < 1 ||
    rules.n > 120 ||
    rules.m < 1 ||
    rules.m > 120 ||
    !(rules.k >= 0.1 && rules.k <= 20)
  )
    throw Error("N/M 为 1 至 120 的整数，K 为 0.1 至 20。");
  return rules;
}
async function saveStrategy(force) {
  const old = activeStrategy(),
    rules = dryRules(),
    name = $("strategyName").value.trim();
  if (!name) throw Error("请填写策略名称");
  if (
    !force &&
    old.name === name &&
    Object.keys(rules).every((k) => old.rules[k] === rules[k])
  )
    return old;
  const next = await labApi("data.strategy.save", {
    base: old.id,
    name,
    rules,
  });
  await setProject({ strategy: next.id });
  return next;
}
async function waitLab(id, progress) {
  for (;;) {
    const run = await labApi("engine.get", { id });
    if (progress) progress(run);
    if (!["running", "queued"].includes(run.status)) return run;
    await new Promise((resolve) => setTimeout(resolve, 150));
  }
}
async function runPlan(plan, origin = "manual") {
  const { id } = await labApi("engine.run", {
    plan,
    origin,
    project: labState.active.id,
  });
  const run = await waitLab(id, (r) => {
    const done = r.steps?.filter((x) => x.status === "success").length ?? 0;
    notice(
      "任务 #" +
        id +
        " · " +
        (stateText[r.status] ?? r.status) +
        " · " +
        done +
        " / " +
        plan.nodes.length +
        " 步",
    );
  });
  if (!["success", "partial"].includes(run.status)) {
    await openJob(id);
    throw Error(
      "任务 #" +
        id +
        " " +
        (stateText[run.status] ?? run.status) +
        " · " +
        (run.error || "请检查节点"),
    );
  }
  return id;
}
async function researchRun(kind, boot = false) {
  if (researchBusy) return;
  researchBusy = true;
  for (const id of ["run", "runTrial", "runCompare"]) $(id).disabled = true;
  const project = labState.active.id;
  try {
    const base = Number($("baseStrategy").value);
    if (page === "strategy" && !boot) await saveStrategy(false);
    const ctx = labContext(),
      plan = await labApi("engine.template", { kind, context: ctx });
    if (kind === "compare") {
      const a = byId(labState.strategies, base),
        b = activeStrategy();
      if (!a || !b) throw Error("请选择两个比较版本");
      plan.nodes.find((n) => n.id === "check").params = {
        strategy: a.id,
        rules: a.rules,
      };
      plan.nodes.find((n) => n.id === "check_b").params = {
        strategy: b.id,
        rules: b.rules,
      };
    }
    const id = await runPlan(plan);
    if (project !== labState.active.id) return;
    await syncLab();
    await openLabRun(
      id,
      undefined,
      undefined,
      kind === "compare" ? "compare" : undefined,
      !boot || page === "desk",
    );
    notice("任务 #" + id + " 的研究产物已保存");
  } finally {
    researchBusy = false;
    for (const id of ["run", "runTrial", "runCompare"]) $(id).disabled = false;
  }
}
const findNode = (plan, id) => plan.nodes.find((n) => n.id === id);
async function openLabRun(id, day, selectedSymbol, nodeId, navigate = true) {
  const generation = ++deskGeneration,
    project = labState.active.id;
  const run = await labApi("engine.get", { id });
  if (generation !== deskGeneration) return;
  if (!["success", "partial"].includes(run.status)) {
    await openJob(id);
    return;
  }
  const plan = run.plan;
  let target =
    findNode(plan, nodeId) ||
    (run.origin.startsWith("skill:") && plan.nodes.at(-1)) ||
    [...plan.nodes].reverse().find((n) => n.tool === "compare") ||
    plan.nodes.find((n) => n.tool === "replay") ||
    plan.nodes.find((n) => isSignalPattern(n.tool));
  if (!target) {
    await openJob(id);
    return;
  }
  if (isSignalPattern(target.tool)) {
    await showPatternResult(id, target.id, day, selectedSymbol);
    return;
  }
  if (target.tool === "report" || target.tool === "explain") {
    if (target.tool === "report") {
      await showSkillReport(id, target.id);
      return;
    }
    day = day || target.params?.date;
    selectedSymbol = selectedSymbol || target.params?.symbol;
    target = findNode(plan, target.inputs.result);
  }
  if (target && isSignalPattern(target.tool)) {
    await showPatternResult(id, target.id, day, selectedSymbol);
    return;
  }
  if (!target || !["replay", "compare"].includes(target.tool)) {
    await openJob(id);
    return;
  }
  const result = await labApi("engine.artifact", { id, node: target.id });
  if (generation !== deskGeneration) return;
  if (target.tool === "compare") {
    comparison = {
      id,
      node: target.id,
      data: result,
      a: target.inputs.a,
      b: target.inputs.b,
    };
    if (navigate) tab("strategy");
    showComparison(day, selectedSymbol);
    if (navigate) $("differences").scrollIntoView({ block: "nearest" });
    return;
  }
  replayView = {
    id,
    run,
    node: target.id,
    result,
    day: day || result.days.at(-1)?.date,
  };
  localDesk = true;
  const options = result.days.map((d) => ({
    value: d.date,
    label: d.date + " · " + (d.valid ? d.hits + " 只入选" : "无可计算标的"),
  }));
  setOptions($("replayDay"), options, replayView.day);
  if (project !== labState.active.id) return;
  if (navigate) tab("desk");
  showResearchDay(replayView.day, selectedSymbol);
}
function buildChanges(rows, prior) {
  const previous = new Map((prior?.rows ?? []).map((r) => [r.symbol, r]));
  const m = new Map();
  for (const row of rows) {
    const old = previous.get(row.symbol);
    let text = "—";
    if (!prior) text = "暂无可比记录";
    else if (!old) text = "股票池新增";
    else if (!["hit", "miss"].includes(row.status))
      text =
        { suspended: "当日停牌", short: "历史不足", gap: "当日数据缺口" }[
          row.status
        ] || "覆盖变化";
    else if (!["hit", "miss"].includes(old.status)) text = "恢复可计算";
    else if (row.status === "hit")
      text = old.status === "hit" ? "持续入选" : "新入选";
    else if (old.status === "hit") text = "退出";
    m.set(row.symbol, text);
  }
  return m;
}
function showResearchDay(date, preferred) {
  if (!replayView) return;
  const { id, result } = replayView;
  const idx = result.days.findIndex((d) => d.date === date),
    i = idx < 0 ? result.days.length - 1 : idx;
  const d = result.days[i];
  if (!d) return;
  replayView.day = d.date;
  $("replayDay").value = d.date;
  const prev = result.days[i - 1],
    rows = d.rows,
    ctx = result.context;
  const strategy = byId(labState.strategies, ctx.strategy);
  offlineReport = {
    run: id,
    state: stateText[replayView.run.status],
    completed: new Date(replayView.run.finished_at).toLocaleString("zh-CN", {
      timeZone: "Asia/Shanghai",
      hour12: false,
    }),
    ctx,
    rules: result.rules,
    day: d.date,
    valid: d.valid,
    source: result.source,
    adjust: result.adjust,
    names: result.names,
    symbols: result.symbols,
    picks: rows.filter((r) => r.status === "hit"),
    suspended: rows
      .filter((r) => r.status === "suspended")
      .map((r) => r.symbol),
    bySymbol: new Map(rows.map((r) => [r.symbol, r])),
    changes: buildChanges(rows, prev),
    scope_label:
      (ctx.coverage === "strict" ? "严格覆盖" : "仅计算完整样本") +
      " · " +
      versionName(byId(labState.pools, ctx.pool)),
    strategy_name: strategy ? versionName(strategy) : "放量突破",
    coverage_label:
      "有效 " +
      d.valid +
      " / " +
      rows.length +
      " · 停牌 " +
      d.suspended +
      " · 历史不足 " +
      d.short +
      " · 缺口 " +
      d.gap,
  };
  symbol = offlineReport.symbols.includes(preferred)
    ? preferred
    : (offlineReport.picks[0]?.symbol ?? offlineReport.symbols[0] ?? "");
  $("filter").value = "all";
  $("search").value = "";
  snapshot = null;
  render();
  selectLocalSymbol(symbol).catch(showError);
  $("changeScope").replaceChildren();
  if (!prev && i === 0) priorSignals(offlineReport).catch(() => {});
}
async function priorSignals(report) {
  // Compare an earlier complete run only on the immediately preceding calendar session.
  const ds = byId(labState.datasets, report.ctx.dataset),
    k = ds?.days.indexOf(report.day);
  if (!k || k < 1) return;
  const prevDay = ds.days[k - 1];
  const { runs } = await labApi("engine.list", {
    date: prevDay,
    status: "success",
    limit: 100,
    project: labState.active.id,
  });
  if (offlineReport !== report) return;
  for (const r of runs) {
    if (r.id >= report.run) continue;
    const { plan } = await labApi("engine.get", { id: r.id });
    const n = plan.nodes.find((n) => n.tool === "replay");
    if (!n) continue;
    const prev = await labApi("engine.artifact", { id: r.id, node: n.id });
    if (offlineReport !== report) return;
    if (
      r.context.dataset !== report.ctx.dataset ||
      r.context.strategy !== report.ctx.strategy ||
      !["n", "m", "k"].every((key) => prev.rules?.[key] === report.rules[key])
    ) {
      $("changeScope").textContent =
        "前一交易日的运行 #" +
        r.id +
        " 使用不同的数据或策略版本。可在任务档案中对齐输入再比较。";
      return;
    }
    const prevData = prev.days.find((d) => d.date === prevDay);
    if (offlineReport !== report) return;
    if (prevData) {
      report.changes = buildChanges([...report.bySymbol.values()], prevData);
      if (r.context.pool !== report.ctx.pool) {
        const dest = $("changeScope");
        dest.replaceChildren();
        node(dest, "span", "与运行 #" + r.id + " 的股票池版本不同。");
        for (const old of prevData.rows.filter(
          (v) => !report.bySymbol.has(v.symbol),
        ))
          actionButton(dest, old.symbol + " · 移出股票池", () =>
            openLabRun(r.id, prevDay, old.symbol, n.id),
          );
      }
      renderTable();
      return;
    }
  }
}
async function selectLocalSymbol(s) {
  const version = ++symbolGeneration,
    r = offlineReport,
    project = labState.active.id;
  if (!localDesk || !r || !s) return;
  snapshot = null;
  plot();
  const bars = await labApi("data.bars", {
    dataset: r.ctx.dataset,
    symbol: s,
    end: r.day,
    limit: Math.max(21, r.rules.n + 1, r.rules.m + 1),
  });
  if (
    version !== symbolGeneration ||
    r !== offlineReport ||
    s !== symbol ||
    project !== labState.active.id
  )
    return;
  const rows = bars.rows;
  snapshot = {
    days: rows.map((x) => x.date),
    prices: {
      [s]: rows.map((x) => [x.close, x.volume, x.open, x.high, x.low]),
    },
    raw: rows,
  };
  $("candleLabel").hidden = !(
    bars.ohlc &&
    rows.some((x) => Number.isFinite(x.open) && Number.isFinite(x.low))
  );
  plot();
  await labApi("desk.remember", {
    project,
    view: {
      versions: activeVersions(),
      run: r.run,
      day: r.day,
      symbol: s,
      node: replayView.node,
    },
  });
  if (
    version === symbolGeneration &&
    project === labState.active.id &&
    labState.active.dataset === r.ctx.dataset &&
    labState.active.pool === r.ctx.pool &&
    labState.active.strategy === r.ctx.strategy
  ) {
    await labApi("data.project.update", {
      id: project,
      run: r.run,
      date: r.day,
      symbol: s,
    });
  }
}
function showComparison(date, highlighted) {
  const c = comparison;
  if (!c) return;
  const panel = $("differences"),
    dest = $("differenceData");
  panel.hidden = false;
  dest.replaceChildren();
  const rows = c.data.days || [];
  setOptions(
    $("differenceDay"),
    rows.map((d) => ({ value: d.date, label: d.date })),
    date || rows.at(-1)?.date,
  );
  const d = rows.find((x) => x.date === $("differenceDay").value);
  if (!d) return;
  labApi("desk.remember", {
    project: labState.active.id,
    view: { versions: activeVersions(), run: c.id, day: d.date, node: c.node },
  }).catch(showError);
  node(
    dest,
    "p",
    d.shared_valid === 0
      ? "当日没有两支都可计算的标的。请检查下方覆盖原因。"
      : "新增 " +
          d.added.length +
          " 只 · 退出 " +
          d.removed.length +
          " 只 · 共同 " +
          d.common.length +
          " 只 · 可比较 " +
          d.shared_valid +
          " 只",
    "comparisonSummary",
  );
  const ruleSummary = (r) => `前高 ${r.n} 日 · 均量 ${r.m} 日 × ${r.k}`;
  node(dest, "p", "A 版 " + ruleSummary(c.data.rules_a) + "　/　B 版 " + ruleSummary(c.data.rules_b));
  const resultTable = grid(
    dest,
    ["证券", "变化", "A 版实测量比", "B 版实测量比", "依据"],
    d.rows.map((row) => {
      const buttons = document.createElement("span");
      actionButton(buttons, "查看 A 版", () =>
        openLabRun(c.id, d.date, row.symbol, c.a),
      );
      actionButton(buttons, "查看 B 版", () =>
        openLabRun(c.id, d.date, row.symbol, c.b),
      );
      return [
        row.symbol,
        {
          added: "新增",
          removed: "退出",
          common: "共同入选",
          unchanged: "均未入选",
          unavailable: "覆盖不足",
        }[row.change],
        fmt(row.a?.volume_ratio),
        fmt(row.b?.volume_ratio),
        buttons,
      ];
    }),
  );
  if (highlighted) {
    const index = d.rows.findIndex((row) => row.symbol === highlighted);
    if (index >= 0)
      resultTable
        .querySelectorAll("tbody tr")
        [index]?.classList.add("evidence-row");
  }
}
listen(
  "differenceDay",
  () => showComparison($("differenceDay").value),
  "change",
);
listen(
  "replayDay",
  () => showResearchDay($("replayDay").value, symbol),
  "change",
);
listen("toStrategy", () => tab("strategy"));
listen("askFocus", () =>
  studioAskStock({
    run: offlineReport.run,
    date: offlineReport.day,
    symbol,
    context: offlineReport.ctx,
    node: replayView.node,
  }),
);
listen("viewRaw", async () => {
  const r = offlineReport;
  if (!r) return;
  const body = dialog(symbol + " · " + r.day + " 的原始日线");
  const obj = await labApi("data.bars", {
    dataset: r.ctx.dataset,
    symbol,
    end: r.day,
    limit: Math.max(r.rules.n, r.rules.m) + 1,
  });
  rawTable(body, obj.rows);
  node(body, "small", labelDataset(r.ctx.dataset) + " · 元 / 股");
});
function rawTable(dest, rows) {
  grid(
    dest,
    [
      "日期",
      "状态",
      "开盘（元）",
      "最高",
      "最低",
      "收盘",
      "成交量（股）",
      "原始记录",
    ],
    rows.map((r) => {
      let original = r.line ?? "—";
      if (r.raw && Object.keys(r.raw).length) {
        original = document.createElement("details");
        node(original, "summary", r.line == null ? "MCP 返回字段" : "第 " + r.line + " 行");
        const fields = node(original, "dl", "", "raw-fields");
        for (const [column, value] of Object.entries(r.raw)) {
          node(fields, "dt", column);
          node(fields, "dd", value);
        }
      }
      return [
        r.date,
        { ok: "有效", suspended: "停牌", gap: "缺口" }[r.status] ?? r.status,
        fmt(r.open, 4),
        fmt(r.high, 4),
        fmt(r.low, 4),
        fmt(r.close, 4),
        fmt(r.volume, 0),
        original,
      ];
    }),
  );
}
$("chart").onclick = async (e) => {
  if (!localDesk || !replayView || !snapshot?.days?.length) return;
  const days = snapshot.days.slice(-span);
  const i = Math.max(
    0,
    Math.min(
      days.length - 1,
      Math.round(
        ((e.offsetX - 5) / Math.max(1, $("chart").clientWidth - 47)) *
          (days.length - 1),
      ),
    ),
  );
  const date = days[i];
  if (replayView.result.days.some((d) => d.date === date))
    showResearchDay(date, symbol);
  else notice(date + " 属于预热窗口；可在策略研究中扩大回放区间。");
};

function editName(title, label, initial, callback) {
  const body = dialog(title),
    f = node(body, "form", ""),
    l = node(f, "label", label, "field"),
    input = node(l, "input", "");
  input.value = initial;
  input.required = true;
  input.maxLength = 80;
  const submit = node(f, "button", "保存", "primary");
  submit.type = "submit";
  f.onsubmit = async (e) => {
    e.preventDefault();
    submit.disabled = true;
    try {
      await callback(input.value.trim());
      $("labDialog").close();
    } catch (err) {
      node(f, "p", err.message, "inlineError");
    } finally {
      submit.disabled = false;
    }
  };
  input.focus();
  input.select();
}
listen("newProject", () =>
  editName("新建研究项目", "项目名称", "", async (name) => {
    const p = await labApi("data.project.create", {
      name,
      dataset: activeDataset().id,
      pool: activePool().id,
      strategy: activeStrategy().id,
    });
    await chooseProject(p.id);
  }),
);
async function chooseProject(id) {
  ++deskGeneration;
  await labApi("data.project.select", { id });
  await syncLab(true);
  localDesk = true;
  offlineReport = null;
  replayView = null;
  snapshot = null;
  comparison = null;
  $("differences").hidden = true;
  if (!(await restoreDesk())) {
    tab("desk");
    render();
  }
}
listen(
  "projectChoice",
  () => chooseProject(Number($("projectChoice").value)),
  "change",
);
listen(
  "datasetChoice",
  () => setProject({ dataset: Number($("datasetChoice").value) }),
  "change",
);
listen(
  "poolChoice",
  () => setProject({ pool: Number($("poolChoice").value) }),
  "change",
);
listen(
  "strategyChoice",
  () => setProject({ strategy: Number($("strategyChoice").value) }),
  "change",
);
listen("rawLoad", async () => {
  const raw = await labApi("data.bars", {
    dataset: activeDataset().id,
    symbol: $("rawSymbol").value,
    end: $("rawDate").value,
    limit: 21,
  });
  const dest = $("rawData");
  dest.replaceChildren();
  rawTable(dest, raw.rows);
});
listen("resetSample", async () => {
  await labApi("data.sample.reset", { project: labState.active.id });
  await syncLab(true);
  offlineReport = null;
  replayView = null;
  notice("已建立新的示例版本，可重新运行回放。");
});
listen("poolCopy", () =>
  editName(
    "复制股票池",
    "新股票池名称",
    activePool().name + " 副本",
    async (name) => {
      const p = await labApi("data.pool.copy", { id: activePool().id, name });
      await setProject({ pool: p.id });
      notice("已复制 " + name);
    },
  ),
);
for (const id of ["poolNew", "poolSave"])
  listen(id, async () => {
    const args = {
      name: $("poolName").value.trim(),
      symbols: $("poolMembers")
        .value.split(/[\s,，、;；]+/)
        .filter(Boolean),
    };
    if (id === "poolSave") args.base = activePool().id;
    const p = await labApi("data.pool.save", args);
    await setProject({ pool: p.id });
    notice("已保存 " + versionName(p));
  });
function showTemplateIdea() {
  const template = labState.strategy_templates.find(t => t.key === $("strategyTemplate").value);
  $("templateIdea").textContent = template.idea;
}
listen("strategyTemplate", showTemplateIdea, "change");
listen("createTemplateDraft", async () => {
  const button = $("createTemplateDraft");
  if (button.disabled) return;
  button.disabled = true;
  try {
    await setProject({ template: $("strategyTemplate").value }, "data.strategy.from_template");
    notice("已建立草稿，可试跑或与原版本比较。");
  } finally {
    button.disabled = false;
  }
});
listen("strategySave", async () =>
  notice("已保存 " + versionName(await saveStrategy(true))),
);
listen("strategyPublish", async () => {
  await saveStrategy(false);
  const s = await labApi("data.strategy.publish", { id: activeStrategy().id });
  await syncLab();
  notice("已发布 " + versionName(s));
});
listen("strategyDesk", () => tab("desk"));
listen("runTrial", () => researchRun("screen"));
listen("runCompare", () => researchRun("compare"));
let csvFile = "",
  validatedCsv = null,
  previewToken = 0;
const csvKeys = {
  symbol: "证券代码",
  date: "交易日",
  high: "最高价",
  close: "收盘价",
  volume: "成交量",
  open: "开盘价",
  low: "最低价",
  status: "交易状态",
  name: "证券名称",
  exchange: "交易所",
};
function invalidateCsv() {
  validatedCsv = null;
  previewToken++;
  $("confirmCsv").disabled = true;
  $("importPreview").replaceChildren();
}
function setCsv(text, name) {
  $("csvText").value = text;
  csvFile = name;
  $("fileMeta").textContent = name;
  $("importName").value = name.replace(/\.csv$/i, "");
  $("importFields").hidden = true;
  invalidateCsv();
}
listen("sampleCsv", async () => {
  const r = await labApi("file.sample");
  showFile(r.path);
});
function showFile(path) {
  const body = dialog("文件已保存");
  node(body, "p", path, "filePath");
  actionButton(body, "在 Finder 中显示", () => labApi("file.reveal", { path }));
}
listen("pickCsv", async () => {
  const v = await labApi("file.pick_csv");
  if (v) {
    setCsv(v.csv, v.filename);
    await inspectCsv();
  }
});
listen(
  "csvText",
  () => {
    csvFile = "";
    $("fileMeta").textContent = "粘贴的 CSV";
    $("importFields").hidden = true;
    invalidateCsv();
  },
  "input",
);
async function inspectCsv() {
  invalidateCsv();
  const result = await labApi("data.import.inspect", {
    csv: $("csvText").value,
  });
  $("importFields").hidden = false;
  const parent = $("csvMap");
  parent.replaceChildren();
  for (const [key, label] of Object.entries(csvKeys)) {
    const l = node(parent, "label", label, "field"),
      s = node(l, "select", "");
    s.dataset.key = key;
    setOptions(
      s,
      [
        { value: "", label: "未映射" },
        ...result.headers.map((h) => ({ value: h, label: h })),
      ],
      result.mapping[key] ?? "",
    );
    s.onchange = invalidateCsv;
  }
  if (!$("importName").value.trim())
    $("importName").value = csvFile || "本地日线";
  const dest = $("importPreview");
  node(dest, "h3", "文件前 20 行");
  grid(dest, result.headers, result.preview);
}
listen("inspectCsv", inspectCsv);
for (const id of [
  "importName",
  "priceUnit",
  "volumeUnit",
  "importAdjust",
  "importCalendar",
  "calendarDays",
  "importBase",
])
  listen(
    id,
    () => {
      $("calendarBox").hidden = $("importCalendar").value !== "explicit";
      invalidateCsv();
    },
    "input",
  );
function importPayload() {
  if (!$("importCalendar").value) throw Error("请明确选择交易日历口径");
  const fields = {
    project: labState.active.id,
    name: $("importName").value.trim(),
    filename: csvFile || "粘贴.csv",
    csv: $("csvText").value,
    mapping: {},
    price_unit: $("priceUnit").value,
    volume_unit: $("volumeUnit").value,
    adjust: $("importAdjust").value,
    calendar: $("importCalendar").value,
  };
  if ($("importBase").value) fields.base = Number($("importBase").value);
  if (fields.calendar === "explicit")
    fields.calendar_days = $("calendarDays")
      .value.split(/[\s,，、]+/)
      .filter(Boolean);
  $("csvMap")
    .querySelectorAll("select")
    .forEach((s) => {
      if (s.value) fields.mapping[s.dataset.key] = s.value;
    });
  return fields;
}
listen("previewCsv", async () => {
  const data = importPayload(),
    token = ++previewToken;
  const v = await labApi("data.import.preview", data);
  if (token !== previewToken) return;
  const dest = $("importPreview");
  dest.replaceChildren();
  node(
    dest,
    "p",
    "共 " +
      v.stats.rows +
      " 行 · 唯一 " +
      v.stats.unique +
      " · 完全重复 " +
      v.stats.duplicates +
      " · 错误 " +
      v.stats.errors,
  );
  if (v.errors.length)
    grid(
      dest,
      ["行", "字段", "问题"],
      v.errors.map((e) => [e.line, e.field, e.message]),
    );
  grid(
    dest,
    ["文件行", "证券", "日期", "最高价", "收盘价", "成交量（股）"],
    v.preview.map((x) => [
      x.line,
      x.symbol,
      x.date,
      fmt(x.high, 4),
      fmt(x.close, 4),
      fmt(x.volume, 0),
    ]),
  );
  validatedCsv = v.ok ? data : null;
  $("confirmCsv").disabled = !v.ok;
});
listen("confirmCsv", async () => {
  if (!validatedCsv) return;
  $("confirmCsv").disabled = true;
  try {
    const d = await labApi("data.import.confirm", validatedCsv);
    invalidateCsv();
    await syncLab(true);
    offlineReport = null;
    replayView = null;
    snapshot = null;
    $("importPreview").textContent =
      "已导入 " + versionName(d) + "，股票池已切换为文件中的证券。";
    notice("可在「策略研究」中试跑新数据集。");
  } finally {
    $("confirmCsv").disabled = !validatedCsv;
  }
});

function formSelect(parent, label, items, id) {
  const l = node(parent, "label", label),
    s = node(l, "select", "");
  if (id) s.id = id;
  setOptions(s, items);
  return s;
}
function formInput(parent, label, type, id) {
  const l = node(parent, "label", label),
    input = node(l, "input", "");
  input.type = type;
  if (id) input.id = id;
  return input;
}
let jobSelection = null,
  archiveQuery = {},
  archiveGeneration = 0;
let schedulePreset = null;
async function openLabSchedule(id) {
  const published = await labApi("flow.version", { id });
  if (published.project !== labState.active.id)
    throw Error("请在该流程所属项目中绑定任务");
  schedulePreset = { version: id, pool: published.plan.context.pool };
  tab("archive");
}
async function showJobs() {
  if (!labState) return;
  const project = labState.active.id,
    token = ++archiveGeneration;
  const [found, flows, scheduled] = await Promise.all([
    labApi("engine.list", { ...archiveQuery, project, limit: 100 }),
    labApi("flow.list", { project }),
    labApi("schedule.list", { project }),
  ]);
  if (token !== archiveGeneration || page !== "archive") return;
  const parent = $("jobConsole");
  parent.replaceChildren();
  const section = node(parent, "article", "", "archivePanel"),
    filters = node(section, "div", "", "formline");
  const date = formInput(filters, "目标交易日", "date");
  date.value = archiveQuery.date || "";
  const source = formSelect(filters, "数据来源", [
    { value: "", label: "全部来源" },
    { value: "sample", label: "合成示例" },
    { value: "import", label: "本地导入" },
    { value: "hithink_mcp", label: "同花顺 MCP" },
    { value: "mcp", label: "自定义 MCP" },
  ]);
  source.value = archiveQuery.source || "";
  const statuses = formSelect(filters, "任务状态", [
    { value: "", label: "全部状态" },
    ...Object.entries(stateText)
      .filter(([k]) => k !== "skipped")
      .map(([value, label]) => ({ value, label })),
  ]);
  statuses.value = archiveQuery.status || "";
  const strat = formSelect(filters, "策略版本", [
    { value: "", label: "全部版本" },
    ...labState.strategies.map((s) => ({ value: s.id, label: versionName(s) })),
  ]);
  strat.value = archiveQuery.strategy || "";
  actionButton(filters, "查询", async () => {
    archiveQuery = {};
    if (date.value) archiveQuery.date = date.value;
    if (source.value) archiveQuery.source = source.value;
    if (statuses.value) archiveQuery.status = statuses.value;
    if (strat.value) archiveQuery.strategy = Number(strat.value);
    await showJobs();
  });
  const records = found.runs.map((r) => {
    const b = document.createElement("button");
    b.textContent = "打开 #" + r.id;
    b.onclick = () => openJob(r.id).catch(showError);
    return [
      "#" + r.id,
      stateText[r.status] ?? r.status,
      sourceName(r.source),
      r.context?.end,
      r.origin,
      b,
    ];
  });
  grid(section, ["任务", "状态", "来源", "截至日", "入口", "轨迹"], records);
  const comparable = found.runs.filter(r => r.has_replay && ["success", "partial"].includes(r.status));
  if (comparable.length > 1) {
    const f = node(section, "div", "", "formline"),
      opts = comparable.map(r => ({value: r.id, label: "#" + r.id + " · " + r.context.end}));
    const a = formSelect(f, "基准运行", opts);
    a.selectedIndex = 1;
    const b = formSelect(f, "对照运行", opts);
    actionButton(f, "比较已存结果", async () => {
      const args = { a_run: Number(a.value), b_run: Number(b.value) },
        v = await labApi("engine.compare", args),
        body = dialog("运行结果比较");
      if (!v.comparable) {
        node(body, "p", "口径不同：" + (v.differences || []).join("、"));
        actionButton(body, "使用同一输入重跑", async () => {
          const plan = await labApi("engine.align", args);
          $("labDialog").close();
          await openLabRun(await runPlan(plan));
        });
        return;
      }
      grid(
        body,
        ["日期", "新增", "退出", "共同入选", "可比分母"],
        v.days.map((d) => [
          d.date,
          d.added.join("、") || "—",
          d.removed.join("、") || "—",
          d.common.join("、") || "—",
          d.shared_valid,
        ]),
      );
    });
  }
  buildSchedules(parent, flows.versions, scheduled.schedules);
}
async function openJob(id) {
  tab("archive");
  jobSelection = id;
  const body = dialog("任务 #" + id);
  const paint = async () => {
    const r = await labApi("engine.get", { id });
    if (
      !$("labDialog").open ||
      jobSelection !== id ||
      $("dialogTitle").textContent !== "任务 #" + id
    )
      return;
    body.replaceChildren();
    node(
      body,
      "p",
      (stateText[r.status] ?? r.status) +
        " · 尝试 " +
        r.attempt +
        " · " +
        r.created_at +
        (r.parent ? " · 来源任务 #" + r.parent : ""),
    );
    if (r.error) node(body, "p", r.error, "inlineError");
    for (const step of r.steps) {
      const d = node(body, "details", "", "stepInfo");
      node(
        d,
        "summary",
        step.id +
          " · " +
          (stateText[step.status] ?? step.status) +
          " · " +
          (step.elapsed_ms ?? 0) +
          " ms",
      );
      node(
        d,
        "p",
        "输入 " +
          JSON.stringify(step.input_summary ?? "—") +
          " · 输出 " +
          JSON.stringify(step.output_summary ?? "—"),
      );
      if (step.error) node(d, "p", step.error, "inlineError");
      if (
        (["replay", "compare", "explain", "report"].includes(step.tool) || isSignalPattern(step.tool)) &&
        ["success", "partial"].includes(r.status) &&
        step.status === "success"
      )
        actionButton(d, "查看该步结果", () => {
          $("labDialog").close();
          return openLabRun(id, undefined, undefined, step.id);
        });
    }
    const actions = node(body, "div", "", "actions");
    if (["running", "queued"].includes(r.status)) {
      actionButton(actions, "取消任务", async () => {
        await labApi("engine.cancel", { id });
        await paint();
      });
      setTimeout(() => paint().catch(showError), 450);
    } else if (
      ["failed", "waiting", "cancelled", "interrupted"].includes(r.status)
    )
      actionButton(actions, "重试", async () => {
        const next = await labApi("engine.retry", { id });
        await openJob(next.id);
      });
    else if (["success", "partial"].includes(r.status)) {
      actionButton(
        actions,
        "打开研究结果",
        () => {
          $("labDialog").close();
          return openLabRun(id);
        },
        "primary",
      );
      for (const format of ["md", "csv"])
        actionButton(actions, "导出 " + format.toUpperCase(), async () =>
          showFile((await labApi("engine.export", { id, format })).path),
        );
    }
  };
  await paint();
}
function buildSchedules(parent, versions, schedules) {
  const panel = node(parent, "article", "", "archivePanel");
  node(panel, "h2", "离线调度演练");
  node(
    panel,
    "p",
    "用上海时间的测试时钟检查最近到期交易日，绑定已发布的工作流版本。",
    "muted",
  );
  if (versions.length) {
    const f = node(panel, "div", "", "formline"),
      name = formInput(f, "任务名", "text");
    name.value = "盘后复盘";
    const ver = formSelect(
      f,
      "固定工作流",
      versions.map((v) => ({
        value: v.id,
        label: v.name + " · v" + v.version,
      })),
    );
    const pool = formSelect(
      f,
      "股票池",
      labState.pools.map((p) => ({ value: p.id, label: versionName(p) })),
    );
    pool.value = labState.active.pool;
    if (
      schedulePreset &&
      versions.some((v) => v.id === schedulePreset.version)
    ) {
      ver.value = String(schedulePreset.version);
      pool.value = String(schedulePreset.pool);
      schedulePreset = null;
      requestAnimationFrame(() => {
        panel.scrollIntoView({ block: "center" });
        name.focus({ preventScroll: true });
      });
    }
    const coverage = formSelect(f, "覆盖策略", [
      { value: "strict", label: "严格覆盖" },
      { value: "partial", label: "完整样本" },
    ]);
    const t = formInput(f, "上海时间", "time");
    t.value = "16:30";
    actionButton(f, "保存调度", async () => {
      await labApi("schedule.save", {
        project: labState.active.id,
        name: name.value,
        workflow_version: Number(ver.value),
        pool: Number(pool.value),
        coverage: coverage.value,
        time: t.value,
        enabled: true,
      });
      await showJobs();
    });
  } else
    node(panel, "small", "先在「工作流」试跑并发布一个版本，即可创建计划。");
  for (const s of schedules) {
    const row = node(panel, "div", "", "scheduleRow");
    node(row, "strong", s.name);
    node(
      row,
      "small",
      " · 版本 #" +
        s.workflow_version +
        " · " +
        s.time +
        (s.enabled ? " · 已启用" : " · 暂停"),
    );
    const f = node(row, "div", "", "formline");
    const at = formInput(f, "测试时钟", "datetime-local");
    const ds = byId(labState.datasets, s.dataset);
    const last = ds?.days?.at(-1) ?? activeDataset().days.at(-1);
    at.value = last + "T18:00";
    const result = node(row, "p", "", "muted");
    actionButton(f, "预览到期日", async () => {
      const v = await labApi("schedule.preview", { id: s.id, at: at.value });
      result.textContent =
        "最近到期 " +
        (v.due ?? "—") +
        " · 下次交易日 " +
        (v.next ?? "日历以外");
    });
    actionButton(f, "模拟触发", async () => {
      const v = await labApi("schedule.tick", { id: s.id, at: at.value });
      result.textContent = v.id
        ? "任务 #" + v.id + (v.deduplicated ? " · 已复用原任务" : " · 已触发")
        : (v.reason ?? "尚未到期");
      if (v.id) await openJob(v.id);
    });
    actionButton(f, s.enabled ? "暂停计划" : "启用计划", async () => {
      await labApi("schedule.save", { ...s, enabled: !s.enabled });
      await showJobs();
    });
  }
}
$("candleToggle").onchange = plot;
window.addEventListener(
  "DOMContentLoaded",
  () => startingDesk().catch(showError),
  { once: true },
);
