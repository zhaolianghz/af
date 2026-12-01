// Run with node desktop/tests/ai_pick_ui.cjs [path/to/af-desktop].
// The AI picker uses an in-memory IPC fixture. The rest of the desk uses native --lab.
const assert = require("node:assert/strict");
const path = require("node:path");
const { expect } = require(require.resolve("@playwright/test", { paths: [__dirname, path.resolve(__dirname, "node_modules")] }));
const { run } = require("./desktop_ui.cjs");

const model = "Qwen3-4B-Instruct-2507（测试安装）", source = "东方财富";
const base = "http://localhost:11434/v1";
const prompt = "找出股价低于 20 元的 A 股，按涨幅从高到低排序。";
const state = {
  settings: { provider: "local", base, model: "", market: "auto", marketProfile: "" },
  mcpProfiles: [], source, offline: false, localAvailable: true, localModel: model, run: null,
};
const ids = new Set();
let pendingPoll, failSave = false;
const requests = [];
async function aiPick(request) {
  const { action, id, body } = request;
  assert.deepEqual(Object.keys(request).sort(), ["action", "body", "id"]);
  assert.equal(action, "aiPick");
  assert.ok(Number.isSafeInteger(id) && !ids.has(id), "Each request needs a unique id across reloads");
  ids.add(id);
  requests.push(body);
  switch (body.op) {
    case "state":
      assert.deepEqual(body, { op: "state" });
      return structuredClone(state);
    case "start":
      assert.deepEqual(Object.keys(body).sort(), ["op", "prompt"]);
      state.run = { id: (state.run?.id ?? 0) + 1, prompt: body.prompt, status: "planning", model, source,
        criteria: [], loaded: 0, total: 0, started_at: "2026-11-20T08:00:00Z", message: "正在解析自然语言条件" };
      break;
    case "poll": {
      assert.deepEqual(body, { op: "poll", runId: state.run.id });
      const observed = structuredClone(state.run);
      if (pendingPoll) {
        pendingPoll.entered = true;
        await pendingPoll.promise;
      }
      return observed;
    }
    case "cancel":
      assert.deepEqual(body, { op: "cancel", runId: state.run.id });
      Object.assign(state.run, { status: "cancelled", message: "本次选股已取消" });
      break;
    case "save": {
      if (failSave) throw Error("此服务地址只支持 HTTPS 或本机 HTTP");
      const { op, modelKey, ...prefs } = body;
      assert.ok(!("customMarketKey" in prefs || "marketKey" in prefs));
      state.settings = { ...state.settings, ...prefs };
      state.source = prefs.marketProfile ? "行情 MCP · " + prefs.marketProfile : source;
      return structuredClone(state);
    }
    default: throw Error("Unexpected picker operation " + body.op);
  }
  return structuredClone(state.run);
}
async function exercise(page) {
  const loc = (id) => page.locator("#" + id);
  const click = (id) => loc(id).click();
  // The local WebKit fallback can use a different Playwright driver from the test package.
  const textIs = (el, value) => expect.poll(() => el.textContent()).toBe(value);
  const contains = (el, value) => expect.poll(() => el.textContent()).toContain(value);
  const valueIs = (el, value) => expect.poll(() => el.inputValue()).toBe(value);
  const enabled = (el, value) => expect.poll(() => el.isEnabled()).toBe(value);
  const total = (el, count) => expect.poll(() => el.count()).toBe(count);
  if (await loc("deskTab").isVisible()) await loc("deskTab").click();
  await textIs(loc("openAiPick"), "AI 选股");
  await expect.poll(() => loc("openAiPick").getAttribute("class")).toMatch(/primary/);
  await page.getByRole("button", { name: "AI 选股" }).first().waitFor();
  await click("openAiPick");
  await contains(loc("pickConnection"), model);
  await textIs(loc("location"), "AI 选股");
  await loc("projectChoice").waitFor({ state: "hidden" });
  assert.equal(await loc("aiPick").getByText("股票池", { exact: false }).count(), 0);
  await loc("pickPrompt").fill(prompt);
  await click("pickStart");
  await textIs(loc("pickStage"), "模型正在解析条件");
  await enabled(loc("pickStart"), false);
  const criteria = ["最新价 < 20 元", "按涨跌幅降序"];
  Object.assign(state.run, { status: "loading", message: "已理解条件，正在读取全 A 股行情", criteria, loaded: 160, total: 2500 });
  await textIs(loc("pickProgressCount"), "已读取 160 / 2,500 只");
  assert.deepEqual(await loc("pickCriteria").locator("li").allTextContents(), criteria);
  await click("pickBack");
  await loc("desk").waitFor();
  await loc("projectChoice").waitFor();
  await click("aiPickTab");
  await textIs(loc("pickStage"), "正在扫描全 A 股");
  await valueIs(loc("pickPrompt"), prompt);
  assert.equal(requests.filter((r) => r.op === "start").length, 1);

  const time = Date.parse("2026-11-20T15:00:00+08:00");
  const count = 2481, name = "<b>快照样本</b>", reason = "最新价 12.34 元 < 20 元";
  const candidates = Array.from({ length: count }, (_, i) => ({
    symbol: String(600000 + i) + ".SH", name: i === 0 ? name : "样本 " + i, price: i ? 10 : 12.34,
    rank: i < count - 1 ? i + 1 : null, reasons: [reason, "<em>验证</em>"],
    quote_ms: time, valuation_ms: i === 0 ? time - 3600000 : null,
  }));
  const result = { total: 2500, evaluated: 2480, missing: 20, matched: count, sort_missing: 1,
    ranking_complete: false, candidates, start_ms: time, end_ms: time + 2000 };
  Object.assign(state.run, { status: "done", result, message: "部分数据不足，排名限于可核验行情。", loaded: 2500 });
  await textIs(loc("pickMatched"), "2,481");
  await textIs(loc("pickMissing"), "20");
  await textIs(loc("pickEvaluated"), "2,480");
  await contains(loc("pickRankNote"), "1 只股票缺少排序值");
  await contains(loc("pickRange"), "15:00:02");
  await contains(loc("pickProvenance"), source);
  await contains(loc("pickRunMessage"), "可核验行情");
  const rows = loc("pickRows").locator("tr");
  await total(rows, 40);
  await contains(rows.first(), reason);
  await contains(rows.first(), name);
  await contains(rows.first(), "估值批次");
  await contains(rows.first(), "14:00:00");
  assert.equal(await loc("pickRows").locator("b,em").count(), 0);
  await click("pickNext");
  await textIs(rows.first().locator("td").first(), "41");
  await loc("pickPage").selectOption("62");
  await total(rows, 1);
  await textIs(rows.first().locator("td").first(), "—");
  await enabled(loc("pickNext"), false);
  assert.match(await loc("pickPageRange").textContent(), /2481–2481/);
  await click("pickPrev");
  await total(rows, 40);

  await page.reload();
  await click("aiPickTab");
  await valueIs(loc("pickPrompt"), prompt);
  await textIs(loc("pickMatched"), "2,481");
  assert.equal(requests.filter((r) => r.op === "start").length, 1, "Opening saved results must not re-run them");

  await click("pickSettingsOpen");
  await loc("pickSettings").waitFor();
  await valueIs(loc("pickProvider"), "local");
  await contains(loc("pickLocalHint"), model);
  await loc("pickModelKey").waitFor({ state: "hidden" });
  await loc("pickProvider").selectOption("compatible");
  await loc("pickBase").fill(base);
  await loc("pickModel").fill("模型测试");
  await loc("pickModelKey").fill("fixture-model-secret");
  for (const market of ["eastmoney","tencent","auto"]) {
    await loc("pickMarket").selectOption(market);
    assert.equal(await loc("pickProfileFields").isHidden(), true);
  }
  await loc("pickMarket").selectOption("mcp");
  await click("pickProfileEdit");
  await enabled(loc("profileImport"), true);
  await loc("profileJson").fill(JSON.stringify({mcpServers:{"工作台测试":{type:"stdio",command:"sample-quotes"}}}));
  await click("profileImport");
  await valueIs(loc("profileChoice"), "工作台测试");
  await valueIs(loc("profileJson"), "");
  await click("profileUse");
  await valueIs(loc("pickProfile"), "工作台测试");
  await expect.poll(() => loc("pickModelKey").getAttribute("type")).toBe("password");
  failSave = true;
  await click("pickSettingsSave");
  await contains(loc("pickSettingsFeedback"), "HTTPS");
  failSave = false;
  await click("pickSettingsSave");
  await loc("pickSettings").waitFor({ state: "hidden" });
  assert.deepEqual(requests.at(-1), {
    op: "save", provider: "compatible", base, model: "模型测试", modelKey: "fixture-model-secret",
    market: "mcp", marketProfile: "工作台测试",
  });
  await contains(loc("pickConnection"), "工作台测试");
  await click("pickSettingsOpen");
  await valueIs(loc("pickModelKey"), "");
  await loc("pickMarket").selectOption("tdx_mcp");
  await click("pickProfileEdit");
  await enabled(loc("profileProbe"), true);
  await click("profileProbe");
  await contains(loc("profileToolList"), "tdx_wenda_quotes");
  await loc("profileQuestion").fill("查询 000001.SZ 的行情");
  await click("profileAsk");
  await contains(loc("profileAnswer"), "000001.SZ");
  await click("profileUse");
  await click("pickSettingsSave");
  await loc("pickSettings").waitFor({ state: "hidden" });
  assert.equal(requests.at(-1).market, "tdx_mcp");
  assert.equal(requests.at(-1).marketProfile, "");
  assert.equal(await loc("pickMarketFields").locator('input[type=password]').count(), 0);

  const changeRun = async (fields) => {
    Object.assign(state.run, fields);
    await click("pickBack");
    await click("aiPickTab");
    await enabled(loc("pickStart"), true);
  };
  const empty = { ...result, matched: 0, missing: 0, sort_missing: 0, evaluated: 2500, candidates: [], ranking_complete: true };
  await changeRun({ result: empty });
  await textIs(loc("pickEmpty"), "已判定的股票中没有符合条件的股票。");
  await loc("pickPager").waitFor({ state: "hidden" });
  await changeRun({ result: { ...empty, evaluated: 0, missing: 2500 } });
  await contains(loc("pickEmpty"), "无法判定");
  await textIs(loc("pickMatched"), "—");
  await changeRun({ result: { ...empty, evaluated: 2400, missing: 100 } });
  await contains(loc("pickEmpty"), "100 只因数据不足无法判定");
  await changeRun({ result: { ...empty, sort_only: true, rankable: 125, matched: 125, evaluated: 125,
    missing: 2375, sort_missing: 2375, ranking_complete: false, start_ms: null, end_ms: null,
    candidates: [{ ...candidates[0], quote_ms: null, valuation_ms: time }] } });
  await textIs(loc("pickMatchedLabel"), "可参与排名");
  await textIs(loc("pickMatched"), "125");
  await textIs(loc("pickEvaluatedLabel"), "本次展示");
  await textIs(loc("pickEvaluated"), "1");
  await contains(loc("pickRange"), "未提供");
  await contains(rows.first().locator("td").last(), "—估值批次");
  assert.ok(!(await loc("pickResult").innerText()).includes("1970"));
  delete state.run.result;
  await changeRun({ status: "error", error_kind: "market", message: "同花顺行情认证失败，请检查 API Key" });
  await textIs(loc("pickStage"), "服务认证未通过");
  await loc("pickCriteriaBox").waitFor();
  await loc("pickResult").waitFor({ state: "hidden" });
  await changeRun({ error_kind: "clarification", message: "请明确市值的上限" });
  await textIs(loc("pickStage"), "需要补充选股条件");
  await click("pickFix");
  await expect.poll(() => loc("pickPrompt").evaluate((e) => e === document.activeElement)).toBe(true);

  let release;
  pendingPoll = { promise: new Promise((done) => { release = done; }) };
  await loc("pickPrompt").fill("按总市值从大到小排序");
  await click("pickStart");
  await expect.poll(() => pendingPoll.entered).toBe(true);
  await click("pickCancel");
  await textIs(loc("pickStage"), "选股已取消");
  release();
  pendingPoll = null;
  await loc("pickCancel").waitFor({ state: "hidden" });
  await enabled(loc("pickStart"), true);
  await click("pickBack");
  state.offline = true;
  state.localAvailable = false;
  await click("aiPickTab");
  await contains(loc("pickMode"), "离线窗口");
  await textIs(loc("pickStage"), "选股已取消");
  await enabled(loc("pickStart"), true);
  await click("pickSettingsOpen");
  assert.equal(await loc("pickProvider").locator('[value="local"]').isDisabled(), true);
  await page.keyboard.press("Escape");
  await loc("pickSettings").waitFor({ state: "hidden" });
  await click("pickBack");
  await page.evaluate(() => { delete window.ipc; });
  await click("aiPickTab");
  await contains(loc("pickMode"), "网页预览");
  await enabled(loc("pickStart"), false);
  return { fullMarketRequests: requests.filter((r) => r.op === "start").length, fixtureCandidates: count,
    verified: ["criteria", "progress", "coverage", "provider times", "pagination", "named MCP import", "TDX quote question", "reload", "cancellation", "offline", "preview"] };
}

async function mcpProfiles({body}) {
  if (body.op === "import") {
    assert.deepEqual(Object.keys(body.config.mcpServers), ["工作台测试"]);
    state.mcpProfiles = [{name:"工作台测试", transport:"stdio", revision:"test-v1"}];
  }
  if (body.op === "list" || body.op === "import") return structuredClone(state.mcpProfiles);
  assert.equal(body.kind, "tdx_mcp");
  assert.equal(body.name, "");
  if (body.op === "discover") return {tools:[{name:"tdx_wenda_quotes"}], capabilities:{question:true}};
  assert.equal(body.op, "askTdx");
  return {content:[{type:"text",text:body.question}]};
}
run(exercise, { aiPick, mcpProfiles }).catch((error) => { console.error(error); process.exitCode = 1; });
