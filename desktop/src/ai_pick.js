const aiPick = (() => {
  const api = (op, fields) => nativeRequest("aiPick", op, fields);
  const pageSize = 40;
  const defaultLocalModel = "Qwen3-4B-Instruct-2507";
  const defaultBase = "http://localhost:11434/v1";
  const dates = new Intl.DateTimeFormat("zh-CN", {
    timeZone: "Asia/Shanghai", year: "numeric", month: "2-digit", day: "2-digit",
    hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23",
  });
  let settings = {}, source = "", offline = false, localAvailable = false, localModel = defaultLocalModel;
  let run = null, resultPage = 0, draftEdited = false, ready = false;
  let fetching = false, polling = false, mutation = "", revision = 0, timer;
  let issue = "", retry = false;

  function stamp(value) {
    if (value == null || value === "" || value === 0) return "—";
    const time = new Date(value);
    return Number.isFinite(time.getTime()) ? dates.format(time) : "—";
  }
  function active() {
    return run?.status === "planning" || run?.status === "loading";
  }
  function marketName(value) {
    return Object.hasOwn(sources, value) ? sources[value] : value || "待确定";
  }
  function applyRun(next) {
    if (run?.id !== next?.id) resultPage = 0;
    run = next;
    if (run && !draftEdited) $("pickPrompt").value = run.prompt;
  }
  function applyState(state) {
    settings = state.settings;
    marketProfiles.setList(state.mcpProfiles);
    source = state.source;
    offline = state.offline;
    localAvailable = state.localAvailable === true;
    localModel = state.localModel || defaultLocalModel;
    ready = true;
    applyRun(state.run);
  }
  function schedulePoll() {
    clearTimeout(timer);
    if (page === "aiPick" && active() && !mutation && !fetching && !polling && !retry)
      timer = setTimeout(poll, 850);
  }
  async function poll() {
    if (page !== "aiPick" || !active() || mutation || fetching || polling) return;
    const ticket = revision, runId = run.id;
    polling = true;
    try {
      const next = await api("poll", { runId });
      if (ticket === revision && run?.id === runId) applyRun(next);
    } catch (error) {
      if (ticket === revision) {
        issue = error.message;
        retry = true;
      }
    } finally {
      polling = false;
      render();
      schedulePoll();
    }
  }
  async function open() {
    if (fetching || mutation) return;
    clearTimeout(timer);
    ++revision;
    issue = "";
    retry = false;
    if (!window.ipc?.postMessage) {
      ready = false;
      render();
      return;
    }
    fetching = true;
    render();
    try {
      applyState(await api("state"));
    } catch (error) {
      issue = error.message;
      retry = true;
    } finally {
      fetching = false;
      render();
      schedulePoll();
    }
  }
  function stage() {
    if (run.status === "error") {
      const message = run.message || "";
      if (run.error_kind === "clarification") return "需要补充选股条件";
      if (/401|403|鉴权|认证|授权|密钥|API[ -]?Key/i.test(message)) return "服务认证未通过";
      if (/离线/.test(message)) return "离线模式下无法访问服务";
      if (run.error_kind === "model") return "模型解析失败";
      if (run.error_kind === "market") return "行情读取失败";
      return "选股未完成";
    }
    return ({
      planning: "模型正在解析条件", loading: "正在扫描全 A 股",
      done: "筛选完成", cancelled: "选股已取消",
    })[run.status] || "选股状态";
  }
  function render() {
    const preview = !window.ipc?.postMessage;
    const model = settings.provider === "local"
      ? (localAvailable ? localModel : "当前安装缺少内置模型") : settings.model || "待配置";
    $("pickMode").hidden = !preview && !offline;
    $("pickMode").textContent = preview
      ? "网页预览。请打开 AF Selector 桌面应用运行 AI 选股。"
      : "离线窗口可使用本地模型及本机行情 MCP，也可查看上次结果。";
    $("pickConnection").textContent = ready ? "模型 " + model + "　·　行情 " + marketName(source)
      : fetching ? "正在读取本机设置…" : "";
    $("pickStart").disabled = !ready || fetching || !!mutation || retry || active();
    $("pickStart").textContent = mutation === "start" ? "正在提交…" : "开始选股";
    $("pickCancel").hidden = !active();
    $("pickCancel").disabled = fetching || !!mutation;
    $("pickCancel").textContent = mutation === "cancel" ? "正在取消…" : "取消选股";
    $("pickSettingsOpen").disabled = !ready || fetching || !!mutation;
    $("pickConnectionIssue").hidden = !issue;
    $("pickError").textContent = issue;
    $("pickReconnect").hidden = !retry;
    $("pickRun").hidden = !run || mutation === "start";
    $("pickResult").hidden = !run?.result || mutation === "start";
    if ($("pickRun").hidden) return;

    $("pickRun").dataset.status = run.status;
    $("pickStage").textContent = stage();
    if ($("pickRunMessage").textContent !== (run.message || "")) $("pickRunMessage").textContent = run.message || "";
    $("pickRunMessage").hidden = !run.message;
    $("pickFix").hidden = run.status !== "error";
    $("pickFix").textContent = run.error_kind === "clarification" ? "修改选股条件" : "检查连接设置";
    $("pickProgress").hidden = !active();
    $("pickProgressCount").textContent = "";
    if (run.status === "loading") {
      $("pickProgressCount").textContent = "已读取 " + fmt(run.loaded) + " / " +
        (run.total > 0 ? fmt(run.total) : "待确认") + " 只";
    }
    if (run.status === "loading" && run.total > 0) {
      $("pickProgress").max = run.total;
      $("pickProgress").value = run.loaded;
    } else $("pickProgress").removeAttribute("value");
    $("pickRunPrompt").textContent = "本次条件　" + run.prompt;
    const criteria = run.criteria || [];
    $("pickCriteriaBox").hidden = !criteria.length;
    $("pickCriteria").replaceChildren();
    for (const criterion of criteria) node($("pickCriteria"), "li", criterion);
    $("pickProvenance").textContent = [
      run.model && "模型 " + run.model, run.source && "行情 " + marketName(run.source),
      run.result?.fallback_from && "东方财富未完成查询，已切换到腾讯财经",
      run.started_at && "发起于 " + stamp(run.started_at) + " 上海",
    ].filter(Boolean).join("　·　");
    if (run.result) renderResult();
  }
  function renderResult() {
    const result = run.result, candidates = result.candidates || [];
    const sortOnly = result.sort_only === true;
    $("pickResultTitle").textContent = sortOnly ? "全 A 股排名" : "选股结果";
    $("pickMatchedLabel").textContent = sortOnly ? "可参与排名" : "已确认符合条件";
    $("pickEvaluatedLabel").textContent = sortOnly ? "本次展示" : "已判定";
    const unknown = result.evaluated === 0 && result.matched === 0;
    $("pickMatched").textContent = sortOnly ? fmt(result.rankable) : unknown ? "—" : fmt(result.matched);
    $("pickTotal").textContent = fmt(result.total);
    $("pickEvaluated").textContent = fmt(sortOnly ? candidates.length : result.evaluated);
    $("pickMissing").textContent = fmt(result.missing);
    const first = stamp(result.start_ms), last = stamp(result.end_ms);
    $("pickRange").textContent = "行情快照时间（上海）　" +
      ([...new Set([first, last])].filter((value) => value !== "—").join(" 至 ") || "未提供");
    const partialRank = result.ranking_complete === false || result.sort_missing > 0;
    $("pickRankNote").hidden = !partialRank;
    $("pickRankNote").textContent =
      (result.sort_missing > 0 ? fmt(result.sort_missing) + " 只股票缺少排序值。" : "") +
      "本次排序不完整。";
    const ranked = result.sort_missing > 0 || candidates.some((stock) => Number.isInteger(stock.rank));
    $("pickRankHeading").textContent = ranked ? (partialRank ? "可核验排名" : "排名") : "序号";
    $("pickEmpty").hidden = !!candidates.length;
    if (!candidates.length) {
      $("pickEmpty").textContent = sortOnly ? "本次没有可展示的排名。"
        : result.matched > 0
        ? "有股票符合条件，本次没有可展示的排序结果。"
        : result.total === 0 ? "本次行情未覆盖任何 A 股，无法判断是否有符合条件的股票。"
        : unknown
          ? "数据不足，本次无法判定哪些股票符合条件。"
          : "已判定的股票中没有符合条件的股票。" +
            (result.missing > 0 ? "另有 " + fmt(result.missing) + " 只因数据不足无法判定。" : "");
    }
    $("pickTableWrap").hidden = !candidates.length;
    const pages = Math.ceil(candidates.length / pageSize);
    resultPage = Math.max(0, Math.min(resultPage, pages - 1));
    const start = resultPage * pageSize, end = Math.min(start + pageSize, candidates.length);
    const rows = document.createDocumentFragment();
    for (let i = start; i < end; i++) {
      const stock = candidates[i], row = node(rows, "tr", "");
      node(row, "td", ranked ? stock.rank ?? "—" : i + 1, "num");
      const security = node(row, "td", "");
      node(security, "strong", stock.name || "—");
      node(security, "small", stock.symbol);
      node(row, "td", fmt(stock.price, 4), "num");
      const reasons = node(node(row, "td", ""), "ul", "", "pick-reasons");
      for (const reason of stock.reasons || []) node(reasons, "li", reason);
      const dataTime = node(row, "td", stamp(stock.quote_ms));
      if (stock.valuation_ms != null) node(dataTime, "small", "估值批次 " + stamp(stock.valuation_ms));
    }
    $("pickRows").replaceChildren(rows);
    $("pickPager").hidden = !candidates.length;
    $("pickPageRange").textContent = "显示 " + (start + 1) + "–" + end + " / " + fmt(candidates.length) + " 只";
    if ($("pickPage").options.length !== pages) {
      const options = document.createDocumentFragment();
      for (let i = 0; i < pages; i++) node(options, "option", (i + 1) + " / " + pages).value = i;
      $("pickPage").replaceChildren(options);
    }
    $("pickPage").value = resultPage;
    $("pickPrev").disabled = resultPage === 0;
    $("pickNext").disabled = resultPage >= pages - 1;
  }
  function goToPage(index) {
    resultPage = index;
    renderResult();
    $("pickTableWrap").scrollTop = 0;
  }
  function connectionFields() {
    const local = $("pickProvider").value === "local", market = $("pickMarket").value;
    $("pickLocalHint").hidden = !local;
    $("pickModelFields").hidden = local;
    for (const id of ["pickBase", "pickModel", "pickModelKey"]) $(id).disabled = local;
    $("pickAutoHint").hidden = market !== "auto";
    $("pickKeyHint").hidden = local;
    $("pickProfileFields").hidden = !isMcpSource(market);
    $("pickProfile").required = market === "mcp" && !(settings.market === "mcp" && settings.marketUrl);
    $("pickTdxHint").hidden = market !== "tdx_mcp";
  }
  function fillProfile() {
    const market = $("pickMarket").value;
    marketProfiles.fill($("pickProfile"), market === settings.market ? settings.marketProfile : "", market);
    if (market === "mcp" && market === settings.market && settings.marketUrl && !settings.marketProfile)
      $("pickProfile").options[0].text = "使用已保存的 MCP 连接";
  }
  function showSettings() {
    if (!ready) return;
    $("pickProvider").querySelector('[value="local"]').disabled = !localAvailable;
    $("pickProvider").value = localAvailable ? settings.provider || "local" : "compatible";
    $("pickLocalHint").textContent = localModel + " · 在本机解析选股条件";
    $("pickBase").value = settings.base || defaultBase;
    $("pickModel").value = settings.model || "";
    $("pickMarket").value = settings.market || "auto";
    fillProfile();
    $("pickModelKey").value = "";
    $("pickSettingsFeedback").textContent = "";
    connectionFields();
    $("pickSettings").showModal();
  }
  function saveFields() {
    const provider = $("pickProvider").value, market = $("pickMarket").value;
    const fields = {
      provider, market,
      base: provider === "local" ? settings.base || defaultBase : $("pickBase").value.trim(),
      model: provider === "local" ? settings.model || "" : $("pickModel").value.trim(),
    };
    if (provider === "compatible" && $("pickModelKey").value) fields.modelKey = $("pickModelKey").value;
    if (isMcpSource(market)) {
      fields.marketProfile = $("pickProfile").value;
      if (!fields.marketProfile && market === "mcp" && market === settings.market && settings.marketUrl) {
        fields.marketUrl = settings.marketUrl;
        fields.marketAuth = settings.marketAuth;
      }
    }
    return fields;
  }
  async function submit(op, fields) {
    if (mutation || fetching || !ready) return;
    clearTimeout(timer);
    ++revision;
    mutation = op;
    issue = "";
    retry = false;
    const saving = op === "save";
    if (saving) {
      $("pickSettingsFeedback").textContent = "";
      for (const id of ["pickSettingsFields", "pickMarketFields", "pickSettingsClose", "pickSettingsSave"]) $(id).disabled = true;
    }
    render();
    try {
      const response = await api(op, fields);
      if (saving) {
        applyState(response);
        $("pickSettings").close();
        notice("选股设置已保存");
      } else applyRun(response);
    } catch (error) {
      if (saving) $("pickSettingsFeedback").textContent = error.message;
      else {
        issue = error.message;
        // Another window may already have started, cancelled or replaced this run.
        try { applyState(await api("state")); }
        catch (stateError) { issue += " " + stateError.message; retry = true; }
      }
    } finally {
      mutation = "";
      if (saving) {
        for (const id of ["pickSettingsFields", "pickMarketFields", "pickSettingsClose", "pickSettingsSave"]) $(id).disabled = false;
      }
      render();
      schedulePoll();
    }
  }
  $("pickForm").onsubmit = (event) => {
    event.preventDefault();
    const input = $("pickPrompt"), prompt = input.value.trim();
    if (!prompt || [...prompt].length > 2000) {
      input.setCustomValidity(prompt ? "选股条件最多 2000 字。" : "请输入选股条件。");
      input.reportValidity();
    } else if (!active() && !retry) submit("start", { prompt });
  };
  $("pickPrompt").oninput = () => {
    draftEdited = true;
    $("pickPrompt").setCustomValidity("");
  };
  $("pickCancel").onclick = () => { if (active()) submit("cancel", { runId: run.id }); };
  $("pickBack").onclick = () => { tab("desk"); $("openAiPick").focus(); };
  $("pickReconnect").onclick = open;
  $("pickPrev").onclick = () => goToPage(resultPage - 1);
  $("pickNext").onclick = () => goToPage(resultPage + 1);
  $("pickPage").onchange = () => goToPage(Number($("pickPage").value));
  $("pickFix").onclick = () => {
    if (run?.error_kind === "clarification") $("pickPrompt").focus();
    else showSettings();
  };
  $("pickSettingsOpen").onclick = showSettings;
  $("pickSettingsClose").onclick = () => $("pickSettings").close();
  $("pickSettings").oncancel = (event) => { if (mutation === "save") event.preventDefault(); };
  $("pickSettings").onclose = () => {
    $("pickModelKey").value = "";
  };
  $("pickProvider").onchange = connectionFields;
  $("pickMarket").onchange = () => { fillProfile(); connectionFields(); };
  $("pickProfileEdit").onclick = () => marketProfiles.open($("pickMarket").value, $("pickProfile"));
  $("pickBase").oninput = () => { $("pickModelKey").value = ""; };
  $("pickSettingsForm").onsubmit = (event) => { event.preventDefault(); submit("save", saveFields()); };
  return { open };
})();
