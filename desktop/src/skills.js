// Skills share the native lab runner and its immutable run artifacts.
let skillCatalogGeneration = 0;
async function showSkillCenter() {
  const ticket = ++skillCatalogGeneration;
  if (!labState) await syncLab();
  const project = labState.active.id;
  const [catalog, flows] = await Promise.all([
    labApi("skill.list"), labApi("flow.list", { project }),
  ]);
  if (page !== "skills" || ticket !== skillCatalogGeneration || labState.active.id !== project) return;
  $("skillContext").textContent = [labState.active.name, labelDataset(activeDataset().id),
    versionName(activePool()), versionName(activeStrategy())].join(" · ");
  const root = $("skillCatalog");
  root.replaceChildren();
  for (const category of new Set(catalog.skills.map(s => s.category))) {
    const section = node(root, "section", "");
    node(section, "h2", category);
    const cards = node(section, "div", "", "skillGrid");
    for (const skill of catalog.skills.filter(s => s.category === category)) {
      const card = node(cards, "article", "");
      node(card, "h3", skill.title);
      node(card, "p", skill.description);
      actionButton(card, "配置并运行", () => configureSkill(skill));
    }
  }
  const published = $("publishedSkills");
  published.replaceChildren();
  if (!flows.versions.length) {
    node(published, "p", "在工作流中试跑并发布后，可以在这里按固定版本运行。", "muted");
    return;
  }
  const list = node(published, "div", "", "skillGrid");
  for (const version of flows.versions) {
    const card = node(list, "article", "");
    node(card, "h3", versionName(version));
    node(card, "p", "使用发布时保存的数据、股票池和参数。");
    actionButton(card, "运行此版本", async () => {
      const body = dialog(versionName(version));
      await executeCenterSkill(body, () => labApi("flow.run", {project, version: version.id}), openJob);
    });
  }
}
listen("skillRules", () => tab("strategy"));
listen("skillFlows", () => tab("flows"));

function configureSkill(skill) {
  const body = dialog(skill.title);
  node(body, "p", skill.description);
  const scope = [labelDataset(activeDataset().id), versionName(activePool())];
  if (skill.trigger) {
    node(body, "h3", "触发条件");
    node(body, "p", skill.trigger);
    node(body, "h3", "复盘方法");
    node(body, "p", skill.review);
    if (skill.sources) {
      const sources = node(body, "details", "", "stepInfo");
      node(sources, "summary", "资料来源与参数依据");
      node(sources, "p", skill.sources.replace(/\[([^\]]+)\]\((https:\/\/[^)]+)\)/g, "$1（$2）"), "filePath");
    }
    scope.push(skill.title + " · v1");
  } else scope.push(versionName(activeStrategy()));
  node(body, "p", scope.join(" · "), "muted");
  const project = labState.active;
  const dates = activeDataset().days;
  const options = dates.map(value => ({value, label: value}));
  const form = node(body, "div", "", "formline");
  const start = skill.range ? formSelect(form, "起始交易日", options) : null;
  const end = formSelect(form, skill.range ? "结束交易日" : "目标交易日", options);
  end.value = project.date;
  if (start) start.value = dates[Math.max(0, dates.indexOf(project.date) - 19)];
  const coverage = formSelect(form, "覆盖策略", [
    {value: "partial", label: "仅计算完整样本"}, {value: "strict", label: "严格覆盖"},
  ]);
  const detail = isSignalPattern(skill.output) ? formSelect(form, "保存明细", [
    {value:"all", label:"全部证券"}, {value:"hits", label:"仅入选证券"},
  ]) : null;
  if (detail && activePool().membership) detail.value = "hits";
  let stock, baseline;
  if (skill.output === "explain") {
    stock = formSelect(form, "复盘证券", activePool().symbols.map(value => ({value, label: value})));
    stock.value = project.symbol;
  }
  if (skill.output === "compare") {
    const others = labState.strategies.filter(s => s.id !== project.strategy);
    if (!others.length) {
      node(body, "p", "比较需要两个策略版本。可在策略研究中从模板建立一个草稿。");
      actionButton(body, "建立策略草稿", () => { $("labDialog").close(); tab("strategy"); });
      return;
    }
    baseline = formSelect(form, "基准策略 A", others.map(s => ({value: s.id, label: versionName(s)})));
  }
  function inputs() {
    if (start && start.value > end.value) {
      status.textContent = "起始交易日须早于或等于结束交易日。";
      return null;
    }
    const args = {project: project.id, skill: skill.id, end: end.value, coverage: coverage.value};
    if (start) args.start = start.value;
    if (detail?.value === "hits") args.hits_only = true;
    if (stock) args.symbol = stock.value;
    if (baseline) args.baseline = Number(baseline.value);
    return args;
  }
  const run = actionButton(body, "运行技能", async () => {
    const args = inputs();
    if (!args) return;
    run.disabled = true;
    await executeCenterSkill(body, () => labApi("skill.run", args),
      id => openLabRun(id, args.end, args.symbol, skill.output));
  }, "primary");
  actionButton(body, "在工作流中编排", async () => {
    const args = inputs();
    if (!args) return;
    const plan = await labApi("skill.plan", args);
    if (!$("labDialog").open || !status.isConnected || labState.active.id !== project.id) return;
    await studioEditSkill(skill.title, project.id, plan);
  });
  const status = node(body, "p", "", "inlineError");
  status.setAttribute("role", "status");
}

async function executeCenterSkill(body, submit, openResult) {
  body.replaceChildren();
  const progress = node(body, "p", "正在创建研究任务…");
  const visible = () => progress.isConnected && $("labDialog").open;
  try {
    const {id} = await submit();
    const run = await waitLab(id, r => {
      progress.textContent = "任务 #" + id + " · " + (stateText[r.status] || r.status);
    });
    if (!visible()) return;
    $("labDialog").close();
    if (["success", "partial"].includes(run.status)) await openResult(id);
    else await openJob(id);
  } catch (error) {
    if (visible()) progress.textContent = error.message || String(error);
    else showError(error);
  }
}

async function showSkillReport(id, nodeId) {
  const data = await labApi("engine.artifact", {id, node: nodeId});
  const body = dialog("区间复盘报告 · #" + id);
  const actions = node(body, "div", "", "actions");
  for (const [format, path] of Object.entries(data.files)) {
    actionButton(actions, "在访达中显示 " + format.toUpperCase(), () => labApi("file.reveal", {path}));
  }
  actionButton(actions, "查看逐日信号", () => {
    $("labDialog").close();
    return openLabRun(id, undefined, undefined, data.input);
  });
  node(body, "pre", data.summary, "skillReport");
}

function isSignalPattern(tool) {
  return tool === "volume-breakout" || tool === "quiet-pullback";
}

async function showPatternResult(id, nodeId, selectedDay, selectedSymbol) {
  const data = await labApi("engine.artifact", {id, node:nodeId});
  const body = dialog(data.pattern + "复盘 · #" + id);
  const signalCount = data.days.reduce((sum, d) => sum + d.hits, 0);
  node(body, "p", [sourceName(data.source), data.dataset_name, data.pool_name,
    data.context.start + " 至 " + data.context.end, "有效 " + data.coverage.valid + " / " + data.coverage.total + " 个证券日",
    "入选 " + signalCount + " 次"].join(" · "));
  grid(body, ["观察日", "收盘高于" + data.reference_label, "已观察", "未到期", "停牌", "缺行情"],
    ["t1", "t5"].map((key,i) => {
      const f = data.follow_up[key];
      return ["T+" + [1,5][i], f.above_reference, f.observed, f.pending, f.suspended, f.gap];
    }));
  if (data.performance) {
    const rate = value => value == null ? "—" : fmt(100 * value, 3) + "%";
    grid(body, ["信号年份", "观察期", "有效数", "胜率", "平均涨跌幅", "剔除贡献前五", "剔除贡献前十", "个股等权"],
      data.performance.flatMap(group => ["t1", "t5"].map((key, i) => {
        const r = group[key];
        return [group.year, i ? "T+5" : "T+1", r.observed, rate(r.win_rate), rate(r.mean),
          rate(r.without_top5), rate(r.without_top10), rate(r.stock_equal_mean)];
      })));
  }
  if (data.hits_only) node(body,"p","明细仅列入选证券。");
  const controls = node(body, "div", "", "formline");
  const day = formSelect(controls, "信号交易日", data.days.map(d =>
    ({value:d.date, label:d.date + " · 入选 " + d.hits + " / 有效 " + d.valid})));
  day.value = selectedDay || data.days.at(-1).date;
  const panel = node(body, "div", "");
  const labels = {hit:"入选",miss:"落选",gap:"缺行情",short:"历史不足",suspended:"停牌",pending:"未到期"};
  function outcome(observation) {
    if (observation.status !== "observed") return labels[observation.status];
    return observation.date + " 收盘 " + fmt(observation.close,4) + " 元 · " +
      fmt(100 * observation.change,2) + "% · " + (observation.above_reference ? "高于" : "回到或低于") + data.reference_label;
  }
  function draw() {
    panel.replaceChildren();
    const d = data.days.find(item => item.date === day.value);
    node(panel, "p", "停牌 " + d.suspended + " · 历史不足 " + d.short + " · 缺行情 " + d.gap);
    for (const row of [...d.rows].sort((a,b) => Number(b.status==="hit") - Number(a.status==="hit"))) {
      const details = node(panel,"details","","stepInfo");
      details.open = row.symbol === selectedSymbol;
      node(details,"summary", row.symbol + " · " + labels[row.status]);
      if (!row.checks) { node(details,"p",row.reason); continue; }
      node(details,"p","历史窗口 " + row.window_start + " 至 " + row.previous_date);
      grid(details,["触发条件","实测值","比较值","判定"], row.checks.map(c =>
        [c.label, fmt(c.actual,4), fmt(c.threshold,4), c.passed ? "满足" : "未满足"]));
      if (row.status === "hit") {
        node(details,"p",data.reference_label + " " + fmt(row.reference,4) + " 元，信号日收盘 " + fmt(row.close,4) + " 元。");
        node(details,"p","T+1　" + outcome(row.t1));
        node(details,"p","T+5　" + outcome(row.t5));
      }
    }
  }
  day.onchange = draw;
  draw();
  const actions = node(body,"div","","actions");
  for (const format of ["md","csv"])
    actionButton(actions, "导出 " + format.toUpperCase(), async () => showFile(
      (await labApi("engine.export", {id, node:nodeId, format})).path));
}
