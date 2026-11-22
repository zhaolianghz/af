// Native assistant and workflow views share the Rust tool catalog, plans and run artifacts.
(() => {
  "use strict";

  const el = (tag, text, cls) => {
    const element = document.createElement(tag);
    if (text != null) element.textContent = text;
    if (cls) element.className = cls;
    return element;
  };
  const clone = (value) => JSON.parse(JSON.stringify(value));
  const empty = (element) => element.replaceChildren();
  const api = (op, fields = {}) => labApi(op, fields);
  const statuses = {
    queued: "已排队", running: "运行中", waiting: "等待行情", success: "成功",
    partial: "部分覆盖", failed: "失败", interrupted: "已中断", cancelled: "已取消",
    skipped: "已跳过", hit: "入选", miss: "未入选", short: "历史不足",
    gap: "未知缺口", suspended: "停牌", added: "新增", removed: "退出",
    common: "共同入选", unchanged: "未入选", unavailable: "数据不足",
  };
  const toolNames = {
    load: "读取数据集", check: "校验策略窗口", replay: "执行策略回放",
    compare: "比较回放", explain: "解释判定", report: "生成复盘摘要",
  };
  const icons = { load: "▦", check: "✓", replay: "↗", compare: "⇄", explain: "◎", report: "≡" };
  const portNames = { data: "数据", window: "窗口", result: "结果", a: "回放 A", b: "回放 B" };
  const typeNames = { load: "数据引用", dataset: "数据引用", data: "数据引用", window: "策略窗口", check: "策略窗口",
    replay: "信号表", signals: "信号表", compare: "差异表", comparison: "差异表",
    explanation: "判定依据", explain: "判定依据", report: "复盘报告" };
  const templateNames = { screen: "盘后筛选", compare: "参数比较", explain: "个股复盘" };
  const examples = [
    ["区间回放", "用这个股票池回放最近 20 个交易日，解释最后一天的入选结果"],
    ["参数比较", "把量比门槛从 2 改成 1.5，和上一版比一下"],
    ["个股复盘", "解释这只股票在最后一个交易日的判定"],
  ];
  const number = (value, digits = 2) => typeof value === "number" && Number.isFinite(value)
    ? value.toLocaleString("zh-CN", { maximumFractionDigits: digits }) : "—";
  const describe = (value) => typeof value === "object" && value !== null ? JSON.stringify(value) : String(value ?? "—");
  const localTime = new Intl.DateTimeFormat("zh-CN", {
    timeZone: "Asia/Shanghai", year: "numeric", month: "2-digit", day: "2-digit",
    hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23",
  });
  const time = (value) => {
    if (!value) return "";
    const stamp = new Date(value);
    return Number.isNaN(stamp.getTime()) ? String(value) : localTime.format(stamp).replaceAll("/", "-") + " 上海";
  };
  const isLive = (status) => status === "queued" || status === "running";
  const completed = (status) => status === "success" || status === "partial";
  const state = () => typeof labState !== "undefined" ? labState : null;
  const active = () => state()?.active || {};
  const project = () => active().id;
  const context = () => clone(labContext());
  const byId = (list, id) => (state()?.[list] || []).find((item) => item.id === Number(id));
  const version = (item, fallback) => item ? item.name + " v" + item.version : fallback;
  const sourceName = (dataset) => dataset?.filename || sources[dataset?.source] || dataset?.name || "";
  const adjustName = (value) => ({ none: "不复权", forward: "前复权", backward: "后复权" }[value] || value || "");
  const toolName = (id) => catalog.get(id)?.name || toolNames[id] || id;
  const typeName = (type) => typeNames[type] || type;
  const statusTag = (status) => {
    const tag = el("span", statuses[status] || status, "st-status");
    tag.dataset.state = status;
    return tag;
  };
  function say(message = "", error = false, area = currentPage) {
    const target = $(area === "assistant" ? "st-chat-status" : "st-flow-status");
    target.dataset.error = String(error);
    target.textContent = message;
  }
  async function guarded(action, area = currentPage) {
    try { await action(); } catch (error) { say(error.message || String(error), true, area); }
  }
  function button(label, action, cls = "") {
    const item = el("button", label, cls);
    item.type = "button";
    item.onclick = () => guarded(action);
    return item;
  }
  function opt(select, value, label) {
    const item = el("option", label);
    item.value = value;
    select.append(item);
  }
  function field(parent, text, control) {
    const label = el("label", "", "st-field");
    label.append(el("span", text), control);
    parent.append(label);
    return control;
  }
  function facts(parent, pairs) {
    const dl = el("dl", "", "st-facts");
    for (const [key, value] of pairs) {
      if (value == null || value === "") continue;
      dl.append(el("dt", key), el("dd", value));
    }
    parent.append(dl);
  }
  function table(parent, headers, rows) {
    const wrap = el("div", "", "st-tablescroll");
    wrap.tabIndex = 0;
    wrap.setAttribute("role", "region");
    wrap.setAttribute("aria-label", headers.join("、"));
    const grid = el("table"), tr = el("tr"), head = el("thead"), body = el("tbody");
    for (const label of headers) {
      const th = el("th", label); th.scope = "col"; tr.append(th);
    }
    head.append(tr);
    for (const values of rows) {
      const row = el("tr");
      for (const value of values) {
        const cell = el("td");
        if (value instanceof Node) cell.append(value);
        else cell.textContent = value ?? "—";
        row.append(cell);
      }
      body.append(row);
    }
    grid.append(head, body); wrap.append(grid); parent.append(wrap);
  }
  function scope(ctx, detail = false) {
    if (!ctx) return "";
    const dataset = byId("datasets", ctx.dataset), pool = byId("pools", ctx.pool), strategy = byId("strategies", ctx.strategy);
    const fields = [detail ? version(dataset, "数据版本 #" + ctx.dataset) : sourceName(dataset),
      version(pool, "股票池 #" + ctx.pool), version(strategy, "策略 #" + ctx.strategy)];
    if (detail && dataset) fields.push(sourceName(dataset), adjustName(dataset.adjust));
    if (ctx.start && ctx.end) fields.push(ctx.start === ctx.end ? ctx.end : ctx.start + " 至 " + ctx.end);
    if (detail) fields.push(ctx.coverage === "strict" ? "严格覆盖" : "仅计算完整样本");
    return fields.filter(Boolean).join(" · ");
  }
  function ruleString(rules) {
    return rules ? "前高 " + rules.n + " 日 · 均量 " + rules.m + " 日 · " + rules.k + " 倍" : "";
  }
  function rulesFor(item, plan) {
    return item?.params?.rules || byId("strategies", item?.params?.strategy || plan?.context?.strategy)?.rules;
  }
  function memory(key, value) {
    try {
      if (value !== undefined) localStorage.setItem("af.studio." + key, String(value));
      else return localStorage.getItem("af.studio." + key);
    } catch { /* about:blank WebViews may disable localStorage. Drafts and conversations live in SQLite. */ }
  }

  let currentPage = "", pageSequence = 0, catalogRequest;
  const catalog = new Map();
  const chat = { session: null, sessions: [], project: null, pinned: null, busy: false, generation: 0 };
  let flow = null, flowLibrary = { drafts: [], versions: [] }, zoom = 1, armed = null;
  async function loadCatalog() {
    if (!catalogRequest) catalogRequest = api("engine.catalog").then(({ tools }) => {
      for (const item of tools) {
        catalog.set(item.id, item);
        if (item.output === "pattern") opt($("st-template"), item.id, item.name);
      }
    }).catch((error) => { catalogRequest = null; throw error; });
    await catalogRequest;
  }
  function setInput(text) {
    $("st-chat-input").value = text;
    $("st-chat-input").focus();
  }
  function renderReference() {
    const holder = $("st-reference"); empty(holder);
    const ref = chat.pinned;
    holder.hidden = !ref;
    if (!ref) return;
    holder.append(el("b", "引用证据"), el("span", [ref.run && "运行 #" + ref.run, ref.date, ref.symbol].filter(Boolean).join(" · ")),
      button("移除", () => { chat.pinned = null; renderChatHeader(); }, "st-text-btn"));
  }
  function renderChatHeader() {
    const session = chat.session;
    $("st-chat-project").textContent = active().name || "研究项目";
    $("st-session-title").textContent = session?.name || "新会话";
    $("st-rename-session").hidden = !session;
    const ctx = chat.pinned?.context || context();
    const selected = chat.pinned?.symbol || active().symbol;
    $("st-chat-context").textContent = [scope(ctx, true), selected && "选中 " + selected].filter(Boolean).join(" · ");
    renderReference();
  }
  function renderSessionList() {
    const list = $("st-session-list"); empty(list);
    if (!chat.sessions.length) list.append(el("p", "尚无已保存会话", "st-muted"));
    for (const session of chat.sessions) {
      const entry = button(session.name, () => selectSession(session.id));
      entry.setAttribute("aria-current", session.id === chat.session?.id ? "true" : "false");
      if (session.updated_at || session.created_at) entry.append(el("small", String(session.updated_at || session.created_at).slice(0,10)));
      list.append(entry);
    }
  }
  async function getSession(id, { select = false, scroll = "keep" } = {}) {
    const ticket = ++chat.generation;
    if (select) await api("chat.select", { id });
    const session = await api("chat.get", { id });
    if (ticket !== chat.generation || session.project && session.project !== project()) return;
    chat.session = session;
    memory("session." + project(), session.id);
    renderSessionList(); renderChatHeader(); renderConversation(scroll);
  }
  async function selectSession(id) {
    if (chat.busy) return;
    chat.pinned = null;
    $("st-chat-input").value = "";
    $("st-rename-form").hidden = true;
    await getSession(id, { select: true, scroll: "bottom" });
  }
  async function listSessions() {
    const pid = project();
    const result = await api("chat.list", { project: pid });
    if (pid === project()) chat.sessions = result.sessions || [];
    return result;
  }
  async function enterChat() {
    const pid = project(), ticket = pageSequence;
    if (chat.project !== pid) {
      chat.project = pid; chat.session = null; chat.pinned = null; chat.generation++;
      $("st-chat-input").value = "";
    }
    const result = await listSessions();
    if (ticket !== pageSequence || pid !== project()) return;
    const desired = chat.session?.id || result.active || Number(memory("session." + pid));
    const id = chat.sessions.find((s) => s.id === desired)?.id || chat.sessions[0]?.id;
    if (id) await getSession(id, { scroll: chat.session?.id === id ? "keep" : "bottom" });
    else { renderSessionList(); renderChatHeader(); renderConversation(); }
  }
  async function newSession(name = "新的研究会话") {
    const pid = project();
    const session = await api("chat.create", { project: pid, name });
    if (pid !== project()) return;
    chat.pinned = null;
    await listSessions();
    await getSession(session.id, { scroll: "bottom" });
    return session;
  }
  function lastEvidence() {
    const messages = chat.session?.messages || [];
    for (let index = messages.length - 1; index >= 0; index--) {
      const m = messages[index];
      if (m.evidence?.run) return m.evidence;
      if (m.run && completed(runs.get(m.run)?.status)) return { run: m.run, date: m.date, symbol: m.symbol, context: m.context };
    }
    return {};
  }
  async function sendText(text, overrides = {}) {
    text = text.trim();
    if (!text || chat.busy) return;
    chat.busy = true;
    $("st-send").disabled = true; $("st-send").textContent = "解析中…"; say("", false, "assistant");
    for (const b of $("st-transcript").querySelectorAll("[data-execute]")) b.disabled = true;
    const pinned = chat.pinned;
    try {
      if (!chat.session) await newSession(text.slice(0, 24));
      const id = chat.session.id;
      const prior = pinned || lastEvidence();
      const response = await api("chat.ask", {
        id, text, context: pinned?.context || context(),
        symbol: prior.symbol || active().symbol || null, date: prior.date || active().date || null,
        reference_run: prior.run || null, reference_node: prior.node || null, ...overrides,
      });
      if (chat.session?.id !== id) return;
      if (response.plan?.nodes.some((n) => n.params?.strategy && !byId("strategies", n.params.strategy))) await syncLab();
      chat.pinned = null;
      $("st-chat-input").value = "";
      await listSessions();
      await getSession(id, { scroll: "bottom" });
    } finally {
      chat.busy = false; $("st-send").disabled = false; $("st-send").textContent = "发送指令 ↗";
      for (const b of $("st-transcript").querySelectorAll("[data-execute]")) b.disabled = false;
    }
  }
  function welcome(parent) {
    const box = el("div", "", "st-empty-chat"), prompts = el("div", "", "st-prompt-list");
    box.append(el("h3", "开始一项研究"));
    for (const [name, text] of examples) {
      const entry = button("", () => setInput(text), "st-prompt");
      entry.append(el("b", name), el("small", text), el("span", "↗"));
      prompts.append(entry);
    }
    box.append(prompts); parent.append(box);
  }
  function renderConversation(scroll = "keep") {
    const log = $("st-transcript"), previousTop = log.scrollTop;
    const atBottom = log.scrollHeight - log.clientHeight - log.scrollTop < 80;
    empty(log);
    const messages = chat.session?.messages || [];
    if (!messages.length) welcome(log);
    const seen = new Set();
    const lastRun = messages.map((m) => m.run || m.evidence?.run).filter(Boolean).pop();
    const executions = new Map(messages.filter((m) => m.run && m.source_message).map((m) => [m.source_message, m.run]));
    for (const [index, msg] of messages.entries()) {
      const isUser = msg.role === "user";
      const box = el("div", "", "st-message" + (isUser ? " st-user" : ""));
      const header = el("header", msg.role === "user" ? "你" : msg.role === "tool" ? "执行结果" : "研究助手");
      if (msg.at || msg.created_at) header.append(el("time", time(msg.at || msg.created_at)));
      box.append(header);
      if (msg.text) box.append(el("p", msg.text, "st-message-text"));
      if (msg.context) {
        const details = el("details", "", "st-msg-context");
        details.append(el("summary", "当次上下文"), el("p", [scope(msg.context, true), msg.symbol, msg.date].filter(Boolean).join(" · ")));
        box.append(details);
      }
      if (msg.plan && (msg.role !== "tool" || !msg.source_message)) {
        renderChatPlan(box, { ...msg, run: executions.get(msg.id) || msg.run });
      }
      if (msg.needs && index === messages.length - 1) renderClarification(box, msg);
      const id = msg.run || msg.evidence?.run;
      if (msg.evidence?.run) {
        const ref = msg.evidence;
        const actions = el("div", "", "st-run-actions");
        actions.append(button("打开引用证据", () => openEvidence(ref.run, ref.date, ref.symbol, ref.node), "st-evidence-link"),
          button("引用并追问", () => { chat.pinned = ref; renderChatHeader(); $("st-chat-input").focus(); }, "st-text-btn"));
        box.append(actions);
      }
      if (id && !seen.has(id)) {
        seen.add(id);
        if (id === lastRun) {
          const host = el("div"); box.append(host); mountRun(host, id, "chat");
        } else {
          const details = el("details", "", "st-details"), host = el("div");
          details.append(el("summary", "查看运行 #" + id), host);
          details.ontoggle = () => { if (details.open && !host.dataset.stRuntime) mountRun(host, id, "chat"); };
          box.append(details);
        }
      }
      log.append(box);
    }
    if (scroll === "bottom" || atBottom) log.scrollTop = log.scrollHeight;
    else log.scrollTop = previousTop;
  }
  function renderChatPlan(parent, msg) {
    const plan = msg.plan, panel = el("div", "", "st-plan"), head = el("div", "", "st-plan-heading");
    head.append(el("b", "研究计划"), el("span", plan.nodes.length + " 个工具", "st-muted")); panel.append(head);
    panel.append(el("div", scope(plan.context, true), "st-meta"));
    const topology = el("div", "", "st-plan-topology");
    for (const [index, n] of plan.nodes.entries()) {
      const label = el("span");
      label.append(el("code", String(index + 1).padStart(2, "0")), el("span", toolName(n.tool)));
      topology.append(label);
    }
    panel.append(topology);
    for (const check of plan.nodes.filter((n) => n.tool === "check")) {
      const rules = rulesFor(check, plan);
      if (rules) panel.append(el("div", check.id + " · " + ruleString(rules), "st-meta"));
    }
    const actions = el("div", "", "st-run-actions");
    const execute = button(msg.run ? "按此计划重跑" : "执行计划", async () => {
      if (chat.busy) return;
      execute.disabled = true;
      try {
        const sessionId = chat.session.id;
        // Ask Rust to execute the saved revision. JS cannot preserve the distinction
        // between JSON 2.0 and 2 when serializing a plan back across IPC.
        const proposal = msg.role === "tool" ? { plan } : { message: msg.id };
        const run = await api("chat.execute", { id: sessionId, ...proposal, rerun: Boolean(msg.run) });
        if (chat.session?.id === sessionId) await getSession(sessionId, { scroll: "bottom" });
        say("已提交运行 #" + run.id, false, "assistant");
      } finally { execute.disabled = false; }
    }, "primary");
    execute.dataset.execute = String(msg.id);
    execute.disabled = chat.busy;
    actions.append(execute, button(msg.run ? "保存为工作流" : "编辑工作流", () => graphFromChat(msg)));
    panel.append(actions); parent.append(panel);
  }
  function renderClarification(parent, msg) {
    const actions = el("div", "", "st-run-actions"); parent.append(actions);
    const ctx = msg.context || chat.pinned?.context || lastEvidence().context || context();
    if (msg.needs === "symbol") {
      const members = byId("pools", ctx.pool)?.symbols || [];
      if (members.length <= 8) {
        for (const code of members) actions.append(button(code, () => sendText(code, { symbol: code })));
      } else {
        const codes = el("select"); codes.setAttribute("aria-label", "补充证券代码");
        for (const code of members) opt(codes, code, code);
        actions.append(codes, button("确认证券", () => sendText(codes.value, { symbol: codes.value })));
      }
    } else if (msg.needs === "baseline") {
      const list = el("select"); list.setAttribute("aria-label", "选择基准运行"); actions.append(list);
      const confirm = button("使用此基准", () => sendText("以此为基准", { reference_run: Number(list.value) }));
      confirm.disabled = true; actions.append(confirm);
      guarded(async () => {
        const result = await api("engine.list", { project: project(), limit: 100 });
        const available = result.runs.filter((run) => completed(run.status));
        for (const r of available) opt(list, r.id, "#" + r.id + " · " + r.context.end + " · " + statuses[r.status]);
        confirm.disabled = !available.length;
        if (!available.length) { opt(list, "", "暂无已完成回放"); actions.append(button("先回放最近 20 日", () => setInput(examples[0][1]))); }
      }, "assistant");
    } else if (msg.needs === "date") {
      const dates = byId("datasets", ctx.dataset)?.days || [], select = el("select");
      for (const day of dates) opt(select, day, day);
      select.value = dates.includes(active().date) ? active().date : ctx.end;
      select.setAttribute("aria-label", "补充交易日"); actions.append(select, button("确认日期", () => sendText(select.value, { date: select.value })));
    } else if (msg.needs === "multiple") {
      const input = el("input"); input.type = "number"; input.step = "any"; input.min = "0.1"; input.max = "20";
      input.setAttribute("aria-label", "补充放量倍数"); input.placeholder = "放量倍数";
      actions.append(input, button("确认倍数", () => { if (input.reportValidity() && input.value) return sendText(input.value); }));
    } else if (msg.needs === "workflow") {
      guarded(async () => {
        const { versions } = await api("flow.list", { project: project() });
        for (const name of new Set(versions.map((v) => v.name))) actions.append(button(name, () => sendText("运行" + name)));
      }, "assistant");
    } else {
      if (msg.original) actions.append(button("编辑原指令", () => setInput(msg.original)));
      for (const [title, example] of examples) actions.append(button(title, () => setInput(example)));
    }
  }

  function newEditor(record, readonly = false) {
    const layout = clone(record.layout || {});
    layout.positions ||= {};
    layout.collapsed ||= {};
    return { id: readonly ? record.draft : record.id, version: readonly ? record.id : null,
      versionNumber: readonly ? record.version : null, name: record.name, project: record.project || project(),
      plan: clone(record.plan), layout, selected: record.plan.nodes[0]?.id || null,
      trial: layout.trial || record.trial || null, undo: [], errors: null, save: Promise.resolve(),
      sequence: 0, savedSequence: record.id ? 0 : -1, validateTicket: 0 };
  }
  function rememberEditor() {
    if (flow) memory("flow." + flow.project, flow.version ? "v:" + flow.version : "d:" + flow.id);
  }
  async function listFlows() {
    const pid = project();
    const result = await api("flow.list", { project: pid });
    if (pid !== project()) return;
    flowLibrary = result;
    const select = $("st-workflows"); empty(select);
    opt(select, "", "选择草稿或已发布版本");
    for (const [kind, items, label] of [["d", result.drafts, "草稿"], ["v", result.versions, "已发布版本"]]) {
      if (!items.length) continue;
      const group = el("optgroup"); group.label = label;
      for (const item of items) opt(group, kind + ":" + item.id, item.name + (kind === "v" ? " · v" + item.version : " · 草稿 #" + item.id));
      select.append(group);
    }
    if (flow) select.value = flow.version ? "v:" + flow.version : "d:" + flow.id;
    $("st-open-flow").disabled = !select.value;
  }
  async function saveDraft(draft = flow) {
    if (!draft || draft.version) return;
    clearTimeout(draft.timer);
    const next = draft.save.catch(() => {}).then(async () => {
      if (draft.savedSequence === draft.sequence) return;
      const sequence = draft.sequence, name = draft.name.trim();
      if (!name) throw new Error("请填写工作流名称。");
      const saved = await api("flow.draft.save", {
        id: draft.id || null, project: draft.project, name, plan: draft.plan, layout: draft.layout,
      });
      draft.id = saved.id; draft.savedSequence = sequence;
      if (flow === draft) {
        rememberEditor();
        if (!flowLibrary.drafts.some((item) => item.id === saved.id && item.name === saved.name)) await listFlows();
        showSaved();
      }
    });
    draft.save = next;
    return next;
  }
  function dirty(draft = flow, delay = 0) {
    draft.sequence++; showSaved(); clearTimeout(draft.timer);
    draft.timer = setTimeout(() => guarded(() => saveDraft(draft), "flows"), delay);
  }
  function showSaved() {
    if (!flow) return;
    $("st-flow-saved").textContent = flow.version ? "已发布 v" + flow.versionNumber
      : flow.savedSequence === flow.sequence ? "草稿已保存" : "正在保存…";
  }
  function keepUndo() {
    flow.undo.push({ plan: clone(flow.plan), layout: clone(flow.layout), selected: flow.selected, trial: flow.trial });
    if (flow.undo.length > 35) flow.undo.shift();
  }
  function changePlan(change) {
    if (!flow || flow.version) return;
    keepUndo(); change(flow);
    flow.trial = null; delete flow.layout.trial;
    flow.errors = null; armed = null; dirty(); renderEditor(); scheduleValidation();
  }
  function changeLayout(change) {
    if (!flow || flow.version) return;
    keepUndo(); change(flow); dirty(); renderGraph(); renderInspector(); updateCommands();
  }
  function undo() {
    if (!flow?.undo.length || flow.version) return;
    const previous = flow.undo.pop();
    Object.assign(flow, previous, { errors: null });
    armed = null; dirty(); renderEditor(); scheduleValidation();
  }
  async function showFlow(record, readonly = false) {
    const previous = flow;
    if (previous && !previous.version) await saveDraft(previous);
    flow = newEditor(record, readonly);
    armed = null; zoom = 1;
    renderEditor();
    $("st-viewport").scrollTo(0, 0);
    if (!flow.id) await saveDraft();
    rememberEditor();
    await listFlows();
    scheduleValidation(0);
  }
  async function fromTemplate(kind, name) {
    const plan = await api("engine.template", { kind, context: context() });
    await showFlow({ name: uniqueName(name || templateNames[kind] || toolName(kind)), project: project(), plan });
    say("已创建“" + flow.name + "”草稿。");
  }
  async function openFlow(value) {
    if (!value) return;
    const [kind, raw] = value.split(":"), id = Number(raw), readonly = kind === "v";
    const record = await api(readonly ? "flow.version" : "flow.draft.get", { id });
    await showFlow(record, readonly); say("");
  }
  async function enterFlow() {
    const pid = project(), ticket = pageSequence;
    $("st-flow-project").textContent = active().name || "研究项目";
    await listFlows();
    if (ticket !== pageSequence || pid !== project()) return;
    if (flow?.project === pid) { renderEditor(); return; }
    const remembered = memory("flow." + pid), options = Array.from($("st-workflows").options);
    const first = options.find((o) => o.value === remembered)?.value || options.find((o) => o.value)?.value;
    if (first) await openFlow(first);
    else await fromTemplate("screen");
  }
  async function graphFromChat(msg) {
    await loadCatalog();
    await listFlows();
    const session = chat.session;
    const layout = { from: { session: session.id, plan: clone(msg.plan) } };
    if (msg.run) layout.trial = msg.run;
    await showFlow({ project: project(), name: uniqueName(session.name + " · 工作流"), plan: msg.plan, layout });
    tab("flows");
  }
  async function backToChat() {
    if (!flow) return;
    await saveDraft();
    const check = await validate(true);
    if (!check.valid) return;
    const draft = flow, from = draft.layout.from;
    let sessionId = from?.session || (chat.project === project() && chat.session?.id);
    if (!sessionId) {
      const sessions = await listSessions();
      sessionId = sessions.active || sessions.sessions[0]?.id;
      if (!sessionId) sessionId = (await newSession(draft.name)).id;
    }
    await api("chat.attach", { id: sessionId, plan: draft.plan, text: "工作流“" + draft.name + "”已带回会话", baseline_plan: from?.plan || null });
    if (!draft.version) { draft.layout.from = { session: sessionId, plan: clone(draft.plan) }; dirty(); await saveDraft(draft); }
    chat.project = project(); chat.pinned = null;
    await getSession(sessionId, { select: true, scroll: "bottom" });
    tab("assistant");
  }
  function selectInput(items, value, labelFn, onChange, blank) {
    const select = el("select");
    if (blank) opt(select, "", blank);
    for (const item of items) opt(select, item.id ?? item, labelFn(item));
    select.value = value ?? "";
    select.disabled = !!flow?.version;
    select.onchange = () => guarded(() => onChange(select.value));
    return select;
  }
  function renderContext() {
    const holder = $("st-flow-context"), ctx = flow.plan.context, readonly = !!flow.version;
    empty(holder); $("st-flow-scope").textContent = scope(ctx);
    const update = (key, value) => changePlan((draft) => {
      draft.plan.context[key] = value;
      if (key === "dataset") {
        const dates = byId("datasets", value)?.days || [];
        if (!dates.includes(draft.plan.context.end)) draft.plan.context.end = dates.at(-1) || "";
        if (!dates.includes(draft.plan.context.start) || draft.plan.context.start > draft.plan.context.end) draft.plan.context.start = draft.plan.context.end;
      }
    });
    for (const [key, group, name] of [["dataset", "datasets", "数据版本"], ["pool", "pools", "股票池版本"], ["strategy", "strategies", "策略版本"]]) {
      field(holder, name, selectInput(state()?.[group] || [], ctx[key], (v) => version(v), (val) => update(key, Number(val))));
    }
    const dates = byId("datasets", ctx.dataset)?.days || [];
    for (const [key, label] of [["start", "起始交易日"], ["end", "截至交易日"]]) {
      field(holder, label, selectInput(dates, ctx[key], (v) => v, (val) => update(key, val)));
    }
    field(holder, "覆盖口径", selectInput(["partial", "strict"], ctx.coverage, (v) => v === "strict" ? "严格覆盖" : "仅计算完整样本", (val) => update("coverage", val)));
    if (!readonly) {
      holder.append(button("只试跑截至日", () => update("start", ctx.end)),
        button("使用工作台范围", () => changePlan((draft) => { draft.plan.context = context(); })));
    }
  }
  function updateCommands() {
    if (!flow) return;
    const readonly = !!flow.version;
    $("st-flow-name").readOnly = readonly;
    $("st-undo").disabled = readonly || !flow.undo.length;
    $("st-publish").hidden = readonly;
    $("st-copy-version").hidden = !readonly;
    $("st-bind-schedule").hidden = !readonly;
    $("st-flow-run").textContent = readonly ? "运行已发布版本" : "试跑草稿";
    $("st-flow-run").disabled = !!flow.submitting || isLive(runs.get(flow.trial)?.status);
    $("st-arrange").disabled = readonly;
  }
  function renderEditor() {
    if (!flow) return;
    $("st-flow-project").textContent = active().name || "研究项目";
    $("st-flow-name").value = flow.name;
    showSaved(); updateCommands(); renderContext(); renderCatalog(); renderGraph(); renderInspector(); renderIssues();
    const trace = $("st-flow-trace");
    if (flow.trial) {
      if (Number(trace.dataset.stRuntime) !== flow.trial) mountRun(trace, flow.trial, "flow");
    } else { empty(trace); delete trace.dataset.stRuntime; delete trace.dataset.node; }
  }
  function renderCatalog() {
    const holder = $("st-catalog"); empty(holder);
    for (const item of catalog.values()) {
      const b = button("＋ " + item.name, () => addNode(item.id));
      b.title = item.description + " · v" + item.version; b.disabled = !!flow.version; holder.append(b);
    }
  }
  function nextId(tool) {
    const known = new Set(flow.plan.nodes.map((n) => n.id));
    if (!known.has(tool)) return tool;
    let serial = 2;
    while (known.has(tool + "_" + serial)) serial++;
    return tool + "_" + serial;
  }
  function addNode(tool, copy) {
    changePlan((draft) => {
      const id = nextId(tool), item = copy ? { ...clone(copy), id } : { id, tool, version: catalog.get(tool).version, inputs: {}, params: {} };
      draft.plan.nodes.push(item); draft.selected = id;
    });
    revealSelection();
  }
  function deleteNode(id) {
    changePlan((draft) => {
      draft.plan.nodes = draft.plan.nodes.filter((n) => n.id !== id);
      for (const n of draft.plan.nodes) {
        for (const [port, upstream] of Object.entries(n.inputs || {})) if (upstream === id) delete n.inputs[port];
      }
      delete draft.layout.positions[id]; delete draft.layout.collapsed[id];
      draft.selected = draft.plan.nodes[0]?.id || null;
    });
  }
  function connect(target, port, upstream) {
    changePlan(() => {
      target.inputs ||= {};
      if (upstream) target.inputs[port] = upstream;
      else delete target.inputs[port];
      flow.selected = target.id;
    });
  }
  function scheduleValidation(delay = 250) {
    const draft = flow;
    if (!draft) return;
    clearTimeout(draft.validationTimer); draft.validateTicket++;
    draft.validationTimer = setTimeout(() => {
      if (draft === flow) guarded(() => validate(false), "flows");
    }, delay);
  }
  async function validate(focus) {
    const draft = flow, ticket = ++draft.validateTicket;
    clearTimeout(draft.validationTimer);
    const result = await api("engine.validate", { plan: draft.plan });
    if (draft !== flow || ticket !== draft.validateTicket) return result;
    draft.errors = result.errors || [];
    if (focus && draft.errors[0]?.node) { draft.selected = draft.errors[0].node; renderInspector(); }
    else if (!$("st-inspector").contains(document.activeElement)) renderInspector();
    renderIssues(); renderGraph();
    if (focus && draft.errors[0]?.node) revealSelection();
    return result;
  }
  function renderIssues() {
    const dest = $("st-issues"); empty(dest);
    if (!flow.errors) return;
    dest.dataset.invalid = String(!!flow.errors.length);
    if (!flow.errors.length) { dest.textContent = "校验通过"; return; }
    dest.append(el("b", "校验发现 " + flow.errors.length + " 项问题"));
    for (const error of flow.errors) {
      const text = [error.node, error.port, error.message].filter(Boolean).join(" · ");
      if (error.node) dest.append(button(text, () => { selectNode(error.node); revealSelection(); }));
      else dest.append(el("p", text));
    }
  }

  function positions(plan) {
    const nodes = plan.nodes, level = new Map(), ids = new Set(nodes.map((n) => n.id));
    // Remove resolved dependencies by level. Cyclic and incomplete drafts remain visible and editable.
    for (let depth = 0; depth < nodes.length; depth++) {
      const ready = nodes.filter((n) => !level.has(n.id) &&
        Object.values(n.inputs || {}).every((id) => !ids.has(id) || level.has(id)));
      if (!ready.length) break;
      for (const n of ready) level.set(n.id, depth);
    }
    const last = Math.max(-1, ...level.values()) + 1;
    const rows = [];
    for (const n of nodes) (rows[level.get(n.id) ?? last] ||= []).push(n);
    const colGap = 200, rowGap = 111, cardWidth = 168;
    const viewport = $("st-viewport");
    const width = Math.max(255, viewport.clientWidth / zoom, ...rows.map((row) => row.length * colGap + 20));
    const result = new Map();
    for (const [depth, row] of rows.entries()) {
      row.forEach((n, column) => {
        const offset = (width - (row.length - 1) * colGap - cardWidth) / 2;
        const stored = flow.layout.positions[n.id];
        result.set(n.id, stored && Number.isFinite(stored.x) && Number.isFinite(stored.y) ? stored
          : { x: offset + column * colGap, y: 21 + depth * rowGap });
      });
    }
    return { points: result, width: Math.max(width, ...[...result.values()].map((p) => p.x + cardWidth + 16)),
      height: Math.max(120, ...[...result.values()].map((p) => p.y + 98)) };
  }
  function summary(n) {
    const ctx = flow.plan.context;
    const meta = runs.get(flow.trial)?.steps?.find((step) => step.id === n.id);
    if (meta?.output_summary) return stepSummary(meta);
    switch (n.tool) {
      case "load": return sourceName(byId("datasets", ctx.dataset)) + " · " + (ctx.end || "");
      case "check": {
        const rules = rulesFor(n, flow.plan);
        return rules ? "K " + rules.k + "× · N " + rules.n + " / M " + rules.m : "";
      }
      case "replay": return ctx.start === ctx.end ? ctx.end : (ctx.start || "") + " 至 " + (ctx.end || "");
      case "compare": return (n.inputs?.a || "回放 A") + " ↔ " + (n.inputs?.b || "回放 B");
      case "explain": return [n.params?.date || ctx.end, n.params?.symbol || "当日证券"].filter(Boolean).join(" · ");
      case "report": return "Markdown / CSV";
      default: return n.id;
    }
  }
  function branchLabels(nodes) {
    const byNode = new Map(nodes.map((item) => [item.id, item])), labels = new Map();
    for (const merge of nodes.filter((item) => item.tool === "compare")) {
      function ancestry(id, found = new Set()) {
        if (!id || found.has(id) || !byNode.has(id)) return found;
        found.add(id);
        for (const upstream of Object.values(byNode.get(id).inputs || {})) ancestry(upstream, found);
        return found;
      }
      const a = ancestry(merge.inputs?.a), b = ancestry(merge.inputs?.b);
      for (const id of a) if (!b.has(id)) labels.set(id, "A");
      for (const id of b) if (!a.has(id)) labels.set(id, "B");
    }
    return labels;
  }
  function renderGraph() {
    const dest = $("st-nodes"), canvas = $("st-canvas"), sizer = $("st-canvas-size");
    empty(dest);
    if (!flow) return;
    const { points, width, height } = positions(flow.plan);
    canvas.style.width = width + "px"; canvas.style.height = height + "px"; canvas.style.transform = "scale(" + zoom + ")";
    sizer.style.width = Math.ceil(width * zoom) + "px"; sizer.style.height = Math.ceil(height * zoom) + "px";
    $("st-zoom").value = Math.round(zoom * 100) + "%";
    $("st-zoom-in").disabled = zoom >= 1.5;
    $("st-zoom-out").disabled = zoom <= 0.6;
    const count = flow.plan.nodes.reduce((acc, n) => acc + Object.keys(n.inputs || {}).length, 0);
    $("st-graph-count").textContent = flow.plan.nodes.length + " 个节点 · " + count + " 条连线";
    $("st-wire-help").textContent = flow.version ? "已发布版本 · 点击节点检查输入、参数与产物。"
      : armed ? "已选择 " + armed + " 的输出。点击目标输入端口，或按 Esc 取消。"
      : "点击输出端口，再点击目标输入端口连线。拖动节点标题可调整位置。";
    const branches = branchLabels(flow.plan.nodes);
    for (const n of flow.plan.nodes) {
      const card = el("div", "", "st-graph-node"), pos = points.get(n.id), type = catalog.get(n.tool);
      card.dataset.id = n.id; card.dataset.selected = String(n.id === flow.selected);
      card.dataset.invalid = String(!!flow.errors?.some((issue) => issue.node === n.id));
      card.setAttribute("role", "group"); card.setAttribute("aria-label", toolName(n.tool) + " " + n.id);
      card.setAttribute("aria-invalid", card.dataset.invalid);
      card.style.left = pos.x + "px"; card.style.top = pos.y + "px";
      const ins = el("div", "", "st-ports st-ports-in");
      for (const port of Object.keys(type?.inputs || {})) {
        const b = button(portNames[port] || port, () => {
          if (armed && !flow.version) connect(n, port, armed);
          else { selectNode(n.id); $("st-inspector").querySelector('[data-port="' + port + '"]')?.focus(); }
        }, "st-port");
        b.dataset.port = port;
        b.title = n.id + " 输入 " + port + " · " + (n.inputs?.[port] || "尚未连接");
        b.setAttribute("aria-label", b.title); ins.append(b);
      }
      const heading = el("div", "", "st-node-title"), main = el("button", "", "st-node-main");
      main.type = "button"; main.title = n.id + " · " + toolName(n.tool);
      main.setAttribute("aria-label", "选择节点 " + n.id + " " + toolName(n.tool));
      main.setAttribute("aria-pressed", String(n.id === flow.selected));
      const icon = el("span", icons[n.tool] || "◇", "st-node-type"); icon.dataset.tool = n.tool; icon.setAttribute("aria-hidden", "true");
      main.append(icon, el("strong", toolName(n.tool)));
      const branch = branches.get(n.id);
      if (branch) {
        const tag = el("span", branch, "st-branch");
        tag.setAttribute("aria-label", "分支 " + branch); tag.dataset.branch = branch; main.append(tag);
      }
      attachDrag(main, n, card, pos);
      const collapsed = !!flow.layout.collapsed[n.id];
      card.dataset.collapsed = String(collapsed);
      const collapse = button(collapsed ? "▸" : "▾", () => {
        if (flow.version) {
          flow.layout.collapsed[n.id] = !collapsed; renderGraph();
        } else changeLayout((d) => { d.layout.collapsed[n.id] = !collapsed; });
      }, "st-collapse");
      collapse.title = (collapsed ? "展开" : "折叠") + "节点摘要";
      collapse.setAttribute("aria-label", collapse.title + " " + n.id); collapse.setAttribute("aria-expanded", String(!collapsed));
      heading.append(main, collapse);
      card.append(ins, heading);
      const line = el("div", "", "st-node-summary");
      const step = runs.get(flow.trial)?.steps?.find((s) => s.id === n.id);
      if (step) line.append(statusTag(step.status), document.createTextNode(" "));
      line.append(document.createTextNode(collapsed && !step ? n.id : summary(n)));
      line.title = line.textContent; card.append(line);
      const out = el("div", "", "st-ports st-ports-out");
      const outlet = button(typeName(type?.output || n.tool), () => {
        if (flow.version) { selectNode(n.id); return; }
        armed = armed === n.id ? null : n.id; selectNode(n.id, true);
      }, "st-port");
      outlet.title = n.id + " 输出 " + typeName(type?.output || n.tool);
      outlet.setAttribute("aria-label", outlet.title); outlet.dataset.armed = String(armed === n.id);
      out.append(outlet); card.append(out); dest.append(card);
    }
    drawWires();
  }
  function drawWires() {
    const svg = $("st-wires");
    for (const p of svg.querySelectorAll(":scope > path")) p.remove();
    if (!$("st-viewport").clientWidth) return;
    const frame = svg.getBoundingClientRect(), cards = new Map();
    for (const card of $("st-nodes").children) cards.set(card.dataset.id, card);
    const anchor = (port, output) => {
      const box = port.getBoundingClientRect();
      return { x: (box.left + box.width / 2 - frame.left) / zoom, y: ((output ? box.bottom : box.top) - frame.top) / zoom + (output ? 5 : -5) };
    };
    for (const target of flow.plan.nodes) {
      for (const [port, id] of Object.entries(target.inputs || {})) {
        const start = cards.get(id)?.querySelector(".st-ports-out button");
        const end = Array.from(cards.get(target.id)?.querySelectorAll(".st-ports-in button") || []).find((p) => p.dataset.port === port);
        if (!start || !end) continue;
        const a = anchor(start, true), b = anchor(end, false);
        let d;
        if (b.y > a.y + 18) {
          const midpoint = (a.y + b.y) / 2;
          d = "M" + a.x + " " + a.y + " C" + a.x + " " + midpoint + " " + b.x + " " + midpoint + " " + b.x + " " + b.y;
        } else {
          const side = Math.max(a.x, b.x) + 98;
          d = "M" + a.x + " " + a.y + " C" + a.x + " " + (a.y + 22) + " " + side + " " + (a.y + 22) + " " + side + " " + a.y
            + " L" + side + " " + b.y + " C" + side + " " + (b.y - 22) + " " + b.x + " " + (b.y - 22) + " " + b.x + " " + b.y;
        }
        const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
        path.setAttribute("d", d); path.setAttribute("marker-end", "url(#st-arrow)");
        if (id === flow.selected || target.id === flow.selected) path.classList.add("st-wire-selected");
        svg.append(path);
      }
    }
  }
  function attachDrag(main, n, card, position) {
    let gesture = null, suppress = false;
    main.onclick = () => { if (!suppress) selectNode(n.id); suppress = false; };
    main.onpointerdown = (event) => {
      if (event.button !== 0 || flow.version) return;
      gesture = { x: event.clientX, y: event.clientY, moved: false };
      main.setPointerCapture(event.pointerId);
    };
    main.onpointermove = (event) => {
      if (!gesture) return;
      const dx = (event.clientX - gesture.x) / zoom, dy = (event.clientY - gesture.y) / zoom;
      if (!gesture.moved && Math.abs(dx) + Math.abs(dy) < 5) return;
      gesture.moved = true;
      gesture.position = { x: Math.max(8, position.x + dx), y: Math.max(8, position.y + dy) };
      card.style.left = gesture.position.x + "px"; card.style.top = gesture.position.y + "px"; drawWires();
    };
    main.onpointerup = () => {
      if (gesture?.moved) {
        suppress = true; const point = gesture.position;
        changeLayout((draft) => { draft.selected = n.id; draft.layout.positions[n.id] = point; });
      }
      gesture = null;
    };
    main.onpointercancel = () => { gesture = null; renderGraph(); };
  }
  function selectNode(id, keepWire = false) {
    if (!flow?.plan.nodes.some((item) => item.id === id)) return;
    flow.selected = id; if (!keepWire) armed = null;
    renderGraph(); renderInspector();
  }
  function revealSelection() {
    const viewport = $("st-viewport");
    const card = [...$("st-nodes").children].find((item) => item.dataset.id === flow.selected);
    if (!card) return;
    const top = card.offsetTop * zoom, left = card.offsetLeft * zoom;
    if (top < viewport.scrollTop || top + card.offsetHeight * zoom > viewport.scrollTop + viewport.clientHeight) viewport.scrollTop = Math.max(0, top - viewport.clientHeight / 3);
    if (left < viewport.scrollLeft || left + card.offsetWidth * zoom > viewport.scrollLeft + viewport.clientWidth) viewport.scrollLeft = Math.max(0, left - 20);
  }
  function renderInspector() {
    const holder = $("st-inspector"); empty(holder);
    const n = flow.plan.nodes.find((item) => item.id === flow.selected);
    $("st-node-id").textContent = n?.id || "";
    if (!n) { holder.append(el("p", "从工具目录添加节点，或在画布上选择已有节点。")); return; }
    const type = catalog.get(n.tool);
    if (!type) { holder.append(el("p", "本机工具目录中没有 " + n.tool)); if (!flow.version) holder.append(button("删除节点", () => deleteNode(n.id))); return; }
    const heading = el("div", "", "st-tool-heading"); heading.append(el("h3", type.name), el("small", "v" + (n.version || type.version))); holder.append(heading, el("p", type.description));
    for (const error of flow.errors || []) {
      if (error.node === n.id) holder.append(el("div", [error.port, error.message].filter(Boolean).join(" · "), "st-error st-field-error"));
    }
    const contract = el("details", "", "st-details");
    contract.append(el("summary", "工具契约"));
    facts(contract, [["工具 ID", type.id], ["输出类型", typeName(type.output)], ["运行条件", type.condition], ["执行环境", type.network ? "需要联网" : "本机离线"],
      ["读写行为", type.side_effect ? (typeof type.side_effect === "string" ? type.side_effect : "生成文件") : "只读计算"],
      ["超时", type.timeout_seconds + " 秒"], ["失败重试", type.retryable ? "可重试" : "不重试"]]);
    holder.append(contract);
    for (const [port, accepted] of Object.entries(type.inputs || {})) {
      const candidates = flow.plan.nodes;
      const select = selectInput(candidates, n.inputs?.[port], (item) => item.id + " · " + toolName(item.tool),
        (upstream) => connect(n, port, upstream), "尚未连接");
      select.dataset.port = port;
      field(holder, (portNames[port] || port) + " 输入 · " + accepted.map(typeName).join(" / "), select);
    }
    if (n.tool === "check") rulesInspector(holder, n);
    if (n.tool === "explain") explainInspector(holder, n);
    if (n.tool === "load") facts(holder, [["数据版本", version(byId("datasets", flow.plan.context.dataset), "—")], ["股票池", version(byId("pools", flow.plan.context.pool), "—")]]);
    const step = runs.get(flow.trial)?.steps?.find((s) => s.id === n.id);
    if (step) {
      const block = el("div", "", "st-details");
      block.append(statusTag(step.status)); facts(block, [["输入", inputSummary(step)], ["输出", stepSummary(step)], ["耗时", step.elapsed_ms != null ? step.elapsed_ms + " ms" : null], ["提示", step.error]]);
      if (step.artifact) block.append(button("查看此节点产物", () => showRunArtifact($("st-flow-trace"), step.id, true), "st-evidence-link"));
      holder.append(block);
    }
    if (!flow.version) {
      const actions = el("div", "", "st-run-actions");
      actions.append(button("复制节点", () => addNode(n.tool, n)), button("删除节点", () => deleteNode(n.id)));
      holder.append(actions);
    }
  }
  function rulesInspector(holder, n) {
    const ctx = flow.plan.context, params = n.params || {};
    const strategy = byId("strategies", params.strategy || ctx.strategy);
    const select = selectInput(state()?.strategies || [], params.strategy, (v) => version(v),
      (value) => changePlan(() => { n.params ||= {}; if (value) n.params.strategy = Number(value); else delete n.params.strategy; delete n.params.rules; }),
      "继承工作流策略");
    field(holder, "分支策略版本", select);
    const group = el("div", "", "st-rule-fields"), rules = rulesFor(n, flow.plan) || {};
    for (const [key, name, min, max, step] of [["n", "前高 N", 1, 120, 1], ["m", "均量 M", 1, 120, 1], ["k", "倍数 K", 0.1, 20, "any"]]) {
      const input = el("input"); input.type = "number"; input.min = min; input.max = max; input.step = step; input.value = rules[key] ?? ""; input.disabled = !!flow.version;
      input.onchange = () => changePlan(() => { n.params ||= {}; n.params.rules = { ...rules, [key]: input.value === "" ? null : Number(input.value) }; });
      field(group, name, input);
    }
    holder.append(group);
    if (params.rules && !flow.version) holder.append(button("恢复策略参数", () => changePlan(() => { delete n.params.rules; }), "st-text-btn"));
    else if (strategy) holder.append(el("p", "继承 " + version(strategy)));
  }
  function explainInspector(holder, n) {
    const ctx = flow.plan.context;
    const dates = (byId("datasets", ctx.dataset)?.days || []).filter((d) => d >= ctx.start && d <= ctx.end);
    for (const [key, label, options, blank] of [["date", "解释交易日", dates, "截至交易日"], ["symbol", "证券代码", byId("pools", ctx.pool)?.symbols || [], "当日全部证券"]]) {
      field(holder, label, selectInput(options, n.params?.[key], (v) => v, (val) => changePlan(() => {
        n.params ||= {}; if (val) n.params[key] = val; else delete n.params[key];
      }), blank));
    }
  }
  async function runFlow() {
    const draft = flow;
    if (!draft || draft.submitting) return;
    draft.submitting = true; updateCommands(); say("");
    try {
      await saveDraft(draft);
      const plan = clone(draft.plan), frozen = JSON.stringify(plan);
      const result = await validate(true);
      if (!result.valid || draft !== flow || frozen !== JSON.stringify(draft.plan)) return;
      const run = draft.version ? await api("flow.run", { version: draft.version, project: draft.project, origin: "workflow" })
        : await api("engine.run", { plan, project: draft.project, origin: "workflow" });
      if (draft !== flow || frozen !== JSON.stringify(draft.plan)) {
        say("运行 #" + run.id + " 已按提交时的草稿启动，可在任务与档案查看。", false, "flows"); return;
      }
      draft.trial = run.id;
      if (!draft.version) { draft.layout.trial = run.id; dirty(draft, 0); await saveDraft(draft); }
      renderEditor(); say("已提交运行 #" + run.id);
    } finally { draft.submitting = false; updateCommands(); }
  }
  async function publishFlow() {
    if (!flow || flow.version) return;
    const draft = flow;
    await saveDraft(draft);
    const result = await validate(true);
    if (!result.valid || draft !== flow) return;
    if (!draft.trial) { say("请先试跑当前草稿，再发布版本。", true); return; }
    const record = await api("flow.publish", { id: draft.id, trial: draft.trial });
    await showFlow(record, true);
    say("已发布“" + record.name + "” v" + record.version + "。现在可从会话按名称运行。");
  }

  const runs = new Map(), fetching = new Map(), timers = new Map(), artifacts = new Map();
  function inputSummary(step) {
    const input = step.input_summary;
    if (!input) return "";
    if (typeof input !== "object") return String(input);
    const parts = [];
    for (const [key, value] of Object.entries(input.inputs || input.ports || {})) parts.push((portNames[key] || key) + " ← " + value);
    if (input.context) parts.push(scope(input.context));
    if (input.params?.rules) parts.push(ruleString(input.params.rules));
    return parts.length ? parts.join(" · ") : describe(input);
  }
  function stepSummary(step) {
    const out = step?.output_summary;
    if (!out) return step?.error || "";
    switch (step.tool) {
      case "load": return out.symbols + " 只证券 · " + out.days + " 个日历日";
      case "check": return "有效 " + out.coverage?.valid + " / " + out.coverage?.total + " 个证券日";
      case "replay": return out.days + " 个交易日 · " + (out.coverage?.valid > 0 ? out.hits + " 次入选" : "无可计算标的");
      case "compare":
        if (out.shared_valid === 0) return "无可比较证券日";
        if (out.shared_valid > 0 || Object.values(out.totals || {}).some((value) => value > 0)) {
          return "新增 " + out.totals.added + " · 退出 " + out.totals.removed + " 个证券日";
        }
        return out.days + " 个交易日 · 差异表";
      case "explain": return out.date + " · " + out.symbols + " 份判定";
      case "report": return Object.keys(out.files || {}).length + " 份文件";
      default: return describe(out);
    }
  }
  function runHosts(id) {
    return [...document.querySelectorAll('[data-st-runtime="' + Number(id) + '"]')]
      .filter((item) => !item.closest("section[hidden]"));
  }
  async function fetchRun(id) {
    id = Number(id);
    if (!fetching.has(id)) fetching.set(id, api("engine.get", { id }).then((run) => {
      runs.set(id, run); return run;
    }).finally(() => fetching.delete(id)));
    return fetching.get(id);
  }
  function track(id) {
    if (timers.has(id)) return;
    timers.set(id, setTimeout(async () => {
      timers.delete(id);
      const hosts = runHosts(id);
      if (!hosts.length) return;
      try {
        const run = await fetchRun(id);
        for (const host of runHosts(id)) renderRun(host, run);
        if (flow?.trial === id && currentPage === "flows") { renderGraph(); renderInspector(); updateCommands(); }
        if (isLive(run.status)) track(id);
        else await finalizeChat(run);
      } catch (error) { for (const host of hosts) renderRunError(host, id, error); }
    }, 350));
  }
  async function finalizeChat(run) {
    if (currentPage !== "assistant" || $("assistant").hidden) return;
    const id = chat.session?.id;
    const pending = chat.session?.messages?.some((m) => m.role === "tool" && m.run === run.id && !m.finalized);
    if (pending && id) await getSession(id);
  }
  function renderRunError(host, id, error) {
    empty(host); host.append(el("p", error.message || String(error), "st-error"),
      button("重新读取运行 #" + id, () => mountRun(host, id, host.dataset.mode)));
  }
  function mountRun(host, id, mode) {
    const changed = Number(host.dataset.stRuntime) !== Number(id);
    if (changed) { delete host.dataset.node; delete host.dataset.day; }
    host.dataset.stRuntime = id; host.dataset.mode = mode;
    const cached = runs.get(Number(id));
    if (cached) {
      renderRun(host, cached);
      if (isLive(cached.status)) track(Number(id));
      return;
    }
    host.textContent = "正在读取运行 #" + id + "…";
    fetchRun(id).then((run) => {
      if (Number(host.dataset.stRuntime) !== Number(id)) return;
      renderRun(host, run);
      if (flow?.trial === run.id && currentPage === "flows") { renderGraph(); renderInspector(); updateCommands(); }
      if (isLive(run.status)) track(Number(id)); else guarded(() => finalizeChat(run), "assistant");
    }).catch((error) => renderRunError(host, id, error));
  }
  function inspectStep(host, run, step) {
    if (host.dataset.mode === "flow" && flow?.trial === run.id) { selectNode(step.id); revealSelection(); }
    return showRunArtifact(host, step.id, true);
  }
  function renderRun(host, run) {
    const detailsOpen = host.querySelector(".st-steps")?.open, mode = host.dataset.mode;
    const log = host.closest("#st-transcript");
    const followBottom = log && log.scrollHeight - log.scrollTop - log.clientHeight < 36;
    empty(host);
    const card = el("div", "", "st-run-card"), heading = el("div", "", "st-run-heading");
    heading.append(el("b", "运行 #" + run.id), statusTag(run.status)); card.append(heading);
    const origin = { online: "在线盘后选股", chat: "研究会话", workflow: "工作流", schedule: "定时任务", manual: "手动运行" }[run.origin] || run.origin;
    card.append(el("div", [origin, run.workflow_version && "工作流版本 #" + run.workflow_version, run.parent && "源运行 #" + run.parent,
      "开始 " + (time(run.started_at) || "待开始"), run.finished_at && "结束 " + time(run.finished_at)].filter(Boolean).join(" · "), "st-meta"));
    if (run.error) card.append(el("p", run.error, "st-error"));
    const details = el("details", "", "st-details st-steps");
    const count = run.steps.filter((s) => completed(s.status)).length;
    details.open = detailsOpen ?? (mode === "flow" || isLive(run.status));
    details.append(el("summary", "工具轨迹 · " + count + " / " + run.steps.length + " 步完成"));
    for (const step of run.steps) {
      const line = el("div", "", "st-trace-line");
      line.append(el("b", toolName(step.tool)), el("code", step.id + " · v" + step.version), statusTag(step.status));
      if (step.elapsed_ms != null) line.append(el("span", number(step.elapsed_ms, 0) + " ms", "st-muted"));
      if (step.artifact) line.append(button("查看产物", () => inspectStep(host, run, step), "st-evidence-link"));
      const detail = el("details", "", "st-details");
      detail.append(el("summary", stepSummary(step) || (step.status === "queued" ? "等待依赖" : "步骤详情")));
      facts(detail, [["输入", inputSummary(step)], ["开始", time(step.started_at)], ["结束", time(step.finished_at)],
        ["复用自", step.reused_from && "运行 #" + step.reused_from], ["原因", step.error]]);
      details.append(line, detail);
    }
    card.append(details);
    const actions = el("div", "", "st-run-actions");
    if (isLive(run.status)) {
      const cancel = button(run.cancel_requested ? "正在取消…" : "取消运行", async () => {
        await api("engine.cancel", { id: run.id }); track(run.id);
      });
      cancel.disabled = !!run.cancel_requested; actions.append(cancel);
    } else if (!completed(run.status)) {
      actions.append(button("重试此运行", async () => {
        if (mode === "chat") {
          const sessionId = chat.session.id;
          const next = await api("chat.retry", { id: sessionId, run: run.id });
          if (chat.session?.id === sessionId) await getSession(sessionId, { scroll: "bottom" });
          say("重试运行 #" + next.id + " · 原尝试 #" + run.id);
          return;
        }
        const next = await api("engine.retry", { id: run.id });
        if (mode === "flow" && flow?.trial === run.id) {
          flow.trial = next.id;
          if (!flow.version) { flow.layout.trial = next.id; dirty(); }
          renderEditor();
        }
        say("重试运行 #" + next.id + " · 原尝试 #" + run.id);
      }));
    }
    if (completed(run.status)) actions.append(button("打开运行快照", () => openLabRun(run.id)));
    card.append(actions);
    const holder = el("div", "", "st-artifact"); card.append(holder); host.append(card);
    const available = run.steps.filter((step) => step.artifact);
    const defaultStep = ["explain", "compare", "replay"].map((id) => available.findLast((s) => s.tool === id)).find(Boolean);
    const nodeId = host.dataset.node || defaultStep?.id || (!isLive(run.status) && available.at(-1)?.id);
    if (followBottom) log.scrollTop = log.scrollHeight;
    if (nodeId) guarded(() => showRunArtifact(host, nodeId, false), mode === "flow" ? "flows" : "assistant");
  }
  function getArtifact(run, id) {
    const key = run.id + ":" + id;
    if (!artifacts.has(key)) {
      if (artifacts.size >= 10) artifacts.delete(artifacts.keys().next().value);
      artifacts.set(key, api("engine.artifact", { id: run.id, node: id }).catch((error) => { artifacts.delete(key); throw error; }));
    }
    return artifacts.get(key);
  }
  async function showRunArtifact(host, nodeId, bringIntoView = false) {
    const id = Number(host.dataset.stRuntime), run = runs.get(id);
    const n = run?.plan.nodes.find((item) => item.id === nodeId);
    const holder = host.querySelector(".st-artifact");
    if (!n || !holder) return;
    const log = host.closest("#st-transcript"), topBefore = log?.scrollTop;
    const followBottom = log && log.scrollHeight - log.scrollTop - log.clientHeight < 36;
    if (host.dataset.node !== nodeId) delete host.dataset.day;
    host.dataset.node = nodeId; holder.textContent = "读取节点产物…";
    const data = await getArtifact(run, nodeId);
    if (Number(host.dataset.stRuntime) !== id || host.dataset.node !== nodeId || !holder.isConnected) return;
    empty(holder);
    const head = el("div", "", "st-artifact-title");
    head.append(el("h3", toolName(n.tool) + " · 产物"));
    const options = el("select");
    options.setAttribute("aria-label", "选择运行产物");
    for (const s of run.steps.filter((step) => step.artifact)) opt(options, s.id, s.id + " · " + toolName(s.tool));
    options.value = n.id; options.onchange = () => guarded(() => inspectStep(host, run, { id: options.value }));
    head.append(options); holder.append(head);
    if (n.tool === "replay" || n.tool === "compare") renderDaily(holder, run, n, data, host);
    else if (isSignalPattern(n.tool)) holder.append(button("查看心法逐日复盘", () => showPatternResult(run.id, n.id)));
    else if (n.tool === "explain") renderExplanation(holder, run, n, data);
    else if (n.tool === "load") {
      facts(holder, [["数据集", version(data.dataset, "—")], ["来源", sourceName(data.dataset)], ["复权", adjustName(data.adjust)],
        ["截止", data.as_of], ["股票池", version(data.pool, "—")], ["有序成员", (data.symbols || []).join("、")], ["冻结区间", [data.context.start, data.context.end].join(" 至 ")]]);
    } else if (n.tool === "check") {
      const c = data.coverage;
      facts(holder, [["窗口", ruleString(data.rules)], ["有效证券日", c.valid + " / " + c.total], ["停牌 / 历史不足 / 未知缺口", [c.suspended, c.short, c.gap].join(" / ")]]);
      if (data.issues?.length) table(holder, ["证券", "交易日", "状态", "原因"], data.issues.slice(0, 120).map((row) => [row.symbol, row.date, statuses[row.status], row.reason]));
      if (data.issues?.length > 120) holder.append(el("small", "显示前 120 条，共 " + data.issues.length + " 条。"));
    } else if (n.tool === "report") {
      facts(holder, [["Markdown", data.files?.md], ["CSV", data.files?.csv]]);
      const files = el("div", "", "st-run-actions");
      for (const [extension, path] of Object.entries(data.files || {})) {
        files.append(button("在访达中显示 " + extension.toUpperCase(), () => api("file.reveal", { path })));
      }
      holder.append(files);
      const details = el("details", "", "st-details"); details.append(el("summary", "展开复盘摘要"), el("p", data.summary)); holder.append(details);
    }
    if (bringIntoView) holder.scrollIntoView({ block: "nearest" });
    else if (followBottom && log.scrollTop >= topBefore - 3) log.scrollTop = log.scrollHeight;
  }
  function openEvidence(id, date, symbol, nodeId) {
    return openLabRun(id, date || undefined, symbol || undefined, nodeId || undefined);
  }
  function dailySource(data) {
    const dataset = byId("datasets", data.context?.dataset);
    return [sourceName(dataset) || sources[data.source], adjustName(data.adjust), "价格 元 / 成交量 股"].filter(Boolean).join(" · ");
  }
  function renderDaily(holder, run, n, data, host) {
    if (data.comparable === false) { holder.append(el("p", "输入口径不同：" + data.differences.join("、"))); return; }
    const days = data.days || [];
    if (!days.length) { holder.append(el("p", "本次产物没有交易日记录。")); return; }
    const compare = n.tool === "compare", latestDiff = compare && days.findLast((d) => d.added.length || d.removed.length);
    const date = host.dataset.day || latestDiff?.date || days.at(-1).date;
    const selector = el("select");
    selector.setAttribute("aria-label", "产物交易日");
    for (const d of days) {
      const result = compare
        ? d.shared_valid > 0 ? "新增 " + d.added.length + " / 退出 " + d.removed.length : "无可比较证券日"
        : d.valid > 0 ? "入选 " + d.hits + " / 有效 " + d.valid : "无可计算标的";
      opt(selector, d.date, d.date + " · " + result);
    }
    selector.value = date;
    const body = el("div");
    function renderDay() {
      empty(body); const d = days.find((item) => item.date === selector.value); host.dataset.day = d.date;
      if (compare) {
        body.append(el("p", d.shared_valid > 0
          ? "新增 " + d.added.length + " 只，退出 " + d.removed.length + " 只，共同入选 " + d.common.length + " 只。共同有效 " + d.shared_valid + " 只。"
          : "无可比较证券日 · 两支没有共同有效的标的。"));
        const sorted = [...d.rows].sort((left, right) => Number(!["added","removed"].includes(left.change)) - Number(!["added","removed"].includes(right.change)));
        table(body, ["证券", "变化", "A 门槛", "B 门槛", "实测量比"], sorted.map((row) => {
          const side = row.change === "removed" ? "a" : "b";
          return [button(row.symbol, () => openEvidence(run.id, d.date, row.symbol, n.inputs[side]), "st-evidence-link"),
            statuses[row.change] || row.change, number(data.rules_a.k) + "×", number(data.rules_b.k) + "×", number(row[side]?.volume_ratio)];
        }));
      } else {
        const outcome = d.valid > 0 ? "入选 " + d.hits + " / 有效 " + d.valid + " 只" : "无可计算标的";
        body.append(el("p", outcome + " · 停牌 " + d.suspended + " · 历史不足 " + d.short + " · 未知缺口 " + d.gap));
        table(body, ["证券", "判定", "收盘价", "前高", "实测量比"], d.rows.map((row) => [
          button(row.symbol, () => openEvidence(run.id, d.date, row.symbol, n.id), "st-evidence-link"), statusTag(row.status),
          number(row.close), number(row.previous_high), number(row.volume_ratio)]));
      }
    }
    selector.onchange = renderDay;
    holder.append(selector, el("div", dailySource(data), "st-meta"), body); renderDay();
  }
  function renderExplanation(holder, run, n, data) {
    holder.append(el("div", data.date + " · " + dailySource(data), "st-meta"));
    for (const row of data.rows || []) {
      const line = el("div", "", "st-trace-line");
      line.append(el("b", row.symbol), statusTag(row.status),
        button("打开证券日证据", () => openEvidence(run.id, data.date, row.symbol, n.id), "st-evidence-link"));
      holder.append(line);
      for (const [side, info] of row.a && row.b ? [["A", row.a], ["B", row.b]] : [["", row]]) {
        if (side) holder.append(el("b", "策略 " + side + " · " + ruleString(info.rules)));
        if (info.conditions?.length) table(holder, ["条件", "实测值", "要求", "结果"], info.conditions.map((c) =>
          [c.label, number(c.actual, 4) + (c.unit || ""), c.operator + " " + number(c.threshold, 4) + (c.unit || ""), c.passed ? "命中" : "未命中"]));
        if (info.reason) holder.append(el("p", info.reason));
        const ev = info.evidence || {};
        const parts = [ev.price_start && "价格窗口始于 " + ev.price_start, ev.volume_start && "均量窗口始于 " + ev.volume_start, ev.previous_date && "窗口截至 " + ev.previous_date];
        if (parts.some(Boolean)) holder.append(el("div", parts.filter(Boolean).join(" · "), "st-meta"));
      }
      const raw = el("details", "", "st-details");
      const content = el("div"); raw.append(el("summary", "查看当日原始日线"), content);
      raw.ontoggle = () => {
        if (!raw.open || content.childNodes.length) return;
        content.textContent = "正在读取…";
        api("data.bars", { dataset: data.context.dataset, symbol: row.symbol, start: data.date, end: data.date, limit: 1 })
          .then((result) => {
            empty(content);
            if (!result.rows.length) { content.textContent = "此数据版本没有该证券日的原始记录。"; return; }
            table(content, ["日期", "状态", "最高价", "收盘价", "成交量", "来源行"], result.rows.map((bar) =>
              [bar.date, statuses[bar.status] || "有行情", number(bar.high, 4), number(bar.close, 4), number(bar.volume),
                bar.line ?? (bar.status === "gap" ? "无原始记录" : result.source === "sample" ? "内置样本" : sources[result.source] || "—")]));
          })
          .catch((error) => { content.textContent = error.message; });
      };
      holder.append(raw);
    }
  }

  function uniqueName(base) {
    const names = new Set(flowLibrary.drafts.map((d) => d.name));
    if (!names.has(base)) return base;
    let serial = 2;
    while (names.has(base + " (" + serial + ")")) serial++;
    return base + " (" + serial + ")";
  }
  function bind(id, action) { $(id).onclick = () => guarded(action); }
  bind("st-new-session", async () => {
    if (chat.busy) return;
    await newSession(); setInput(""); $("st-rename-form").hidden = true;
  });
  bind("st-rename-session", () => {
    $("st-rename-form").hidden = false; $("st-rename-input").value = chat.session.name;
    $("st-rename-input").focus(); $("st-rename-input").select();
  });
  bind("st-rename-cancel", () => { $("st-rename-form").hidden = true; });
  $("st-rename-form").onsubmit = (e) => {
    e.preventDefault(); guarded(async () => {
      const id = chat.session.id;
      await api("chat.rename", { id, name: $("st-rename-input").value.trim() });
      await listSessions(); await getSession(id); $("st-rename-form").hidden = true;
    }, "assistant");
  };
  $("st-chat-form").onsubmit = (e) => { e.preventDefault(); guarded(() => sendText($("st-chat-input").value), "assistant"); };
  $("st-chat-input").onkeydown = (e) => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !e.isComposing) {
      e.preventDefault(); guarded(() => sendText($("st-chat-input").value), "assistant");
    }
  };
  bind("st-create-flow", () => fromTemplate($("st-template").value));
  $("st-workflows").onchange = () => { $("st-open-flow").disabled = !$("st-workflows").value; };
  bind("st-open-flow", () => openFlow($("st-workflows").value));
  bind("st-copy-version", () => showFlow({ name: uniqueName(flow.name + " 副本"), project: flow.project, plan: flow.plan,
    layout: { positions: flow.layout.positions, collapsed: flow.layout.collapsed } }));
  bind("st-undo", undo);
  bind("st-validate", () => validate(true));
  bind("st-flow-run", runFlow);
  bind("st-publish", publishFlow);
  bind("st-return-chat", backToChat);
  bind("st-bind-schedule", () => { if (flow?.version) return openLabSchedule(flow.version); });
  $("st-flow-name").oninput = () => {
    if (!flow || flow.version) return;
    flow.name = $("st-flow-name").value; dirty(flow, 300);
  };
  $("st-flow-name").onchange = () => guarded(() => saveDraft(), "flows");
  window.addEventListener("pagehide", () => {
    if (flow && !flow.version && flow.savedSequence !== flow.sequence) guarded(() => saveDraft(), "flows");
  });
  for (const [id, delta] of [["st-zoom-in", 0.1], ["st-zoom-out", -0.1]]) bind(id, () => {
    zoom = Math.max(0.6, Math.min(1.5, Math.round((zoom + delta) * 10) / 10)); renderGraph(); revealSelection();
  });
  bind("st-arrange", () => changeLayout((draft) => { draft.layout.positions = {}; }));
  document.addEventListener("keydown", (e) => {
    if ($("flows").hidden || !flow || e.isComposing) return;
    if (e.key === "Escape" && armed) { armed = null; renderGraph(); }
    if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key.toLowerCase() === "z" && !e.target.closest("input,select,textarea,[contenteditable=true]")) {
      e.preventDefault(); undo();
    }
  });
  let lastWidth = 0;
  new ResizeObserver(() => {
    const w = $("st-viewport").clientWidth;
    if (w && w !== lastWidth && flow) { lastWidth = w; renderGraph(); }
  }).observe($("st-viewport"));
  let entryTask = Promise.resolve();
  window.studioPage = (name) => {
    currentPage = name; const ticket = ++pageSequence;
    entryTask = guarded(async () => {
      if (!state()) await syncLab();
      await loadCatalog();
      if (ticket !== pageSequence) return;
      if (name === "assistant") await enterChat();
      else if (name === "flows") await enterFlow();
    }, name);
    return entryTask;
  };
  window.studioEditSkill = async (title, pid, plan) => {
    await loadCatalog();
    await listFlows();
    if (pid !== project()) return;
    await showFlow({name: uniqueName(title), project: pid, plan});
    $("labDialog").close();
    tab("flows");
  };
  window.studioAskStock = async (reference) => {
    tab("assistant");
    await entryTask;
    chat.pinned = clone(reference); renderChatHeader();
    setInput("解释这只股票在 " + reference.date + " 的判定");
  };
})();
