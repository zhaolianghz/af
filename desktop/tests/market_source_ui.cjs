// Run with node desktop/tests/market_source_ui.cjs [path/to/af-desktop].
// The browser is offline. Market replies are fixtures; project switching uses the native lab.
const assert = require("node:assert/strict");
const path = require("node:path");
const { isDeepStrictEqual } = require("node:util");
const { expect } = require(require.resolve("@playwright/test", {
  paths: [__dirname, path.resolve(__dirname, "../../frontend")],
}));
const { run, openPage } = require("./desktop_ui.cjs");

async function exercise(page, lab) {
  await openPage(page, "desk");
  const loc = (id) => page.locator("#" + id);
  const click = (id) => loc(id).click();
  const official = "https://fuyao.aicubes.cn/mcp/a-share";
  const local = "http://127.0.0.1:17233/market";
  const quoteTime = "2026-11-20T15:00:00+08:00";
  const customTool = "lookup_fixture_symbol";
  const rawName = "<b>行情样本</b>";
  await loc("verdict").getByText("入选", { exact: true }).waitFor();
  const state = await page.evaluate(() => structuredClone(view));
  const replies = (action, extra = {}) => ({ action, view: state, enabled: false, ...extra });
  let failSnapshot = false, conflicts = 0;
  const gates = new Map();
  function pauseMarket(action) {
    let resume;
    gates.set(action, new Promise((resolve) => { resume = resolve; }));
    return resume;
  }
  const requests = [];
  await page.exposeFunction("marketFixture", async (req) => {
    requests.push(req);
    const action = req.action;
    const publicCatalog = action === "mcpDiscover" && req.body?.publicPreset === true;
    await gates.get(action);
    if (publicCatalog) {
      assert.deepEqual(req, { action: "mcpDiscover", body: { publicPreset: true } });
    } else if (action.startsWith("mcp") || action === "test" || action === "tick") {
      assert.ok(req.config, "Market actions must identify the saved configuration");
      if (!isDeepStrictEqual(req.config, state.config)) {
        conflicts++;
        return replies(action, { error: "行情设置已更新。" });
      }
      assert.deepEqual(Object.keys(req).sort(), action === "mcpCall"
        ? ["action", "body", "config"] : ["action", "config"]);
    }
    if (action === "save") {
      assert.equal(req.key, "");
      state.configured = true;
      state.config = { ...req.config, symbols: [...new Set(req.config.symbols)].sort() };
      return replies(action, { notice: "设置已保存" });
    }
    if (action === "mcpDiscover") {
      const officialSource = publicCatalog || state.config.kind === "hithink_mcp";
      const names = officialSource ? ["calendar", "history", "snapshot", customTool] : [customTool];
      return { action, mcp: {
        server_info: { name: "测试行情服务", version: "1.0" }, protocol_version: "2025-03-26",
        capabilities: { calendar: officialSource, history: officialSource, snapshot: officialSource },
        tools: names.map((name) => ({ name, description: rawName, inputSchema: {
          type: "object", properties: { symbol: { type: "string" } },
        } })),
      } };
    }
    if (action === "test") return replies(action, { notice: "筛选数据测试完成" });
    if (action === "mcpSnapshot") {
      if (failSnapshot) return replies(action, { error: "此服务未授权查询快照" });
      return { action, mcp: { tool: "snapshot", snapshots: [
        { symbol: "000001.SZ", name: rawName, as_of: quoteTime, price: 12.345 },
        { symbol: "600519.SH", price: 1000 },
      ] } };
    }
    if (action === "mcpCall") {
      assert.deepEqual(req.body, { tool: customTool, arguments: { symbol: "000001.SZ" } });
      return { action, mcp: { tool: customTool, result: { content: [{ type: "text", text: rawName }] } } };
    }
    if (action === "mcpStudy") {
      const project = await lab("data.project.create", { name: "MCP 行情验收项目" });
      return { action, mcp: { project, dataset: {}, pool: {} } };
    }
    if (action === "tick") {
      state.runs = [{
        id: 70, day: "2026-11-20", source: state.config.kind, address: state.config.address,
        adjust: state.config.adjust, symbols: state.config.symbols, suspended: [], picks: [],
      }];
      return replies(action, { notice: "筛选完成" });
    }
    if (action === "review")
      return { action, id: req.id, snapshot: { legacy: true, prices: {}, days: [], metrics: [] } };
    throw Error("意外的行情动作 " + action);
  });
  await page.evaluate(() => {
    const original = window.ipc.postMessage.bind(window.ipc);
    window.ipc.postMessage = (raw) => {
      const req = JSON.parse(raw);
      if (req.op) return original(raw);
      window.marketFixture(req).then(window.receive, (error) =>
        window.receive({ action: req.action, error: error.message }));
    };
  });
  const refresh = (extra = {}) => page.evaluate((msg) => window.receive(msg), replies("state", extra));
  const checkEnabled = (id, value) => expect.poll(() => loc(id).isEnabled()).toBe(value);
  const contains = (id, text) => expect.poll(() => loc(id).textContent()).toContain(text);

  await openPage(page, "settings");
  await loc("kind").selectOption("hithink_mcp");
  assert.equal(await loc("address").inputValue(), official);
  assert.equal(await loc("address").isEditable(), false);
  assert.equal(await loc("key").inputValue(), "");
  await checkEnabled("mcpDiscover", true);
  await checkEnabled("mcpSnapshot", false);
  await checkEnabled("mcpStudy", false);
  await checkEnabled("test", false);
  const resumePublic = pauseMarket("mcpDiscover");
  await click("mcpDiscover");
  await loc("kind").selectOption("http");
  await loc("kind").selectOption("hithink_mcp");
  resumePublic();
  await checkEnabled("mcpDiscover", true);
  assert.equal(await loc("mcpCatalog").isHidden(), true, "Discard a result from the previous selection");
  await loc("key").fill("unsaved draft");
  await click("mcpDiscover");
  await contains("mcpStatus", "公开目录列出 4 个工具");
  await contains("mcpScope", "无需密钥");
  await loc("mcpTools").locator("summary").first().click();
  await loc("mcpTool").selectOption(customTool);
  await contains("mcpSchema", "symbol");
  assert.equal(await loc("mcpInvocation").isHidden(), true);
  await checkEnabled("mcpCall", false);
  assert.equal(await loc("key").inputValue(), "unsaved draft");
  assert.equal(state.configured, false);
  assert.deepEqual(requests.map((req) => req.action), ["mcpDiscover", "mcpDiscover"]);
  await loc("key").fill("");
  await click("save");
  await checkEnabled("mcpDiscover", true);
  assert.equal(await loc("mcpCatalog").isHidden(), true, "A public catalog must not enable saved tool calls");
  const resumeDiscovery = pauseMarket("mcpDiscover");
  await click("mcpDiscover");
  await checkEnabled("mcpSnapshot", false);
  const pool = await loc("symbols").inputValue();
  await loc("symbols").fill("600000.SH");
  await refresh();
  assert.equal(await loc("symbols").inputValue(), "600000.SH");
  await loc("symbols").fill(pool);
  await checkEnabled("mcpDiscover", false);
  resumeDiscovery();
  await contains("mcpStatus", "已发现 4 个工具");
  await contains("mcpServer", "测试行情服务");
  assert.equal(await loc("mcpCapabilities").getByText("已发现对应工具").count(), 3);
  await loc("mcpTools").locator("summary").first().click();
  await loc("mcpTool").selectOption(customTool);
  await contains("mcpSchema", "symbol");
  assert.equal(await loc("mcpToolDescription").textContent(), rawName);
  assert.equal(await loc("mcpToolDescription").locator("b").count(), 0);
  await loc("mcpArguments").fill("[]");
  await click("mcpCall");
  await contains("mcpStatus", "需要 JSON 对象");
  assert.equal(requests.filter((req) => req.action === "mcpCall").length, 0);
  const args = JSON.stringify({ symbol: "000001.SZ" });
  await loc("mcpArguments").fill(args);
  await refresh();
  assert.equal(await loc("mcpArguments").inputValue(), args);
  await click("mcpCall");
  await contains("mcpOutput", rawName);
  assert.equal(await loc("mcpOutput").locator("b").count(), 0);

  await click("mcpSnapshot");
  const rows = loc("mcpQuoteTable").locator("tbody tr");
  await expect.poll(() => rows.count()).toBe(2);
  assert.equal(await loc("mcpQuoteTable").locator("th").last().textContent(), "批次快照时间");
  assert.deepEqual(await rows.first().locator("td").allTextContents(), ["000001.SZ", rawName, "12.345", quoteTime]);
  assert.deepEqual(await rows.last().locator("td").allTextContents(), ["600519.SH", "—", "1000", "—"]);
  assert.equal(await rows.first().locator("b").count(), 0);
  failSnapshot = true;
  await click("mcpSnapshot");
  await contains("mcpStatus", "未授权查询快照");
  await checkEnabled("mcpSnapshot", true);
  failSnapshot = false;
  await click("mcpSnapshot");
  await contains("mcpStatus", "已收到 2 只股票的快照");
  await click("mcpStudy");
  await loc("library").waitFor({ state: "visible" });
  await contains("libraryCaption", "MCP 行情验收项目");
  assert.equal(await loc("projectChoice").locator("option:checked").textContent(), "MCP 行情验收项目");

  await openPage(page, "settings");
  await click("saveRun");
  await loc("desk").waitFor({ state: "visible" });
  await contains("context", "同花顺 MCP");
  await contains("chartSource", "同花顺 MCP");
  assert.equal(await loc("chartDate").textContent(), "2026-11-20");
  await openPage(page, "archive");
  await contains("archives", "同花顺 MCP");
  await openPage(page, "settings");
  await loc("kind").selectOption("mcp");
  assert.equal(await loc("address").isEditable(), true);
  await loc("key").fill("unsaved draft");
  await loc("address").fill(local);
  assert.equal(await loc("key").inputValue(), "");
  await loc("key").fill("unsaved draft");
  await loc("mcpAuth").selectOption("bearer");
  assert.equal(await loc("key").inputValue(), "");
  await contains("keyLabel", "Bearer Token");
  await checkEnabled("mcpDiscover", false);
  await click("save");
  await checkEnabled("mcpDiscover", true);
  assert.equal(state.config.mcp_auth, "bearer");
  const resumeSnapshot = pauseMarket("mcpSnapshot");
  await click("mcpSnapshot");
  await loc("kind").selectOption("hithink_mcp");
  resumeSnapshot();
  await checkEnabled("mcpDiscover", true);
  assert.equal(await loc("mcpQuotes").isHidden(), true);
  assert.equal(await loc("mcpQuoteTable").locator("tbody tr").count(), 0);
  await loc("kind").selectOption("mcp");
  await loc("mcpAuth").selectOption("x_api_key");
  await checkEnabled("mcpDiscover", false);
  await loc("mcpAuth").selectOption("bearer");
  await click("mcpDiscover");
  await contains("mcpStatus", "已发现 1 个工具");
  assert.equal(await loc("mcpCapabilities").getByText("未发现对应工具").count(), 3);
  await checkEnabled("mcpSnapshot", false);
  await checkEnabled("mcpStudy", false);
  await checkEnabled("mcpCall", true);
  await contains("test", "测试盘后筛选数据");
  await click("test");
  await contains("feedback", "筛选数据测试完成");
  await loc("kind").selectOption("http");
  assert.equal(await loc("mcpPanel").isHidden(), true);
  await contains("test", "测试已保存的行情源");
  await loc("kind").selectOption("mcp");
  assert.equal(await loc("address").inputValue(), local);
  assert.equal(await loc("key").inputValue(), "");
  // Change the persisted source between rendering and a worker processing the request.
  const newAddress = local + "/next";
  state.config = { ...state.config, address: newAddress };
  await click("mcpDiscover");
  await contains("mcpStatus", "可重新发现行情工具");
  assert.equal(await loc("address").inputValue(), newAddress);
  assert.equal(await loc("mcpCatalog").isHidden(), true);
  await click("mcpDiscover");
  await contains("mcpStatus", "已发现 1 个工具");
  const resumeConflict = pauseMarket("mcpDiscover");
  await click("mcpDiscover");
  await loc("symbols").fill("600000.SH");
  state.config = { ...state.config, address: local };
  resumeConflict();
  await contains("feedback", "表单保留了编辑内容");
  assert.equal(await loc("symbols").inputValue(), "600000.SH");
  assert.equal(await loc("address").inputValue(), newAddress);
  await checkEnabled("mcpDiscover", false);
  assert.equal(conflicts, 2);
  await loc("kind").selectOption("hithink_mcp");
  await checkEnabled("mcpDiscover", true);
  await click("mcpDiscover");
  await contains("mcpStatus", "公开目录列出 4 个工具");
  assert.equal(state.config.kind, "mcp");
  await checkEnabled("mcpSnapshot", false);
  await checkEnabled("mcpCall", false);
  const savedMcp = state.config;
  for (const [action, kind, address] of [
    ["test", "http", local + "/bars"],
    ["tick", "cli", "/fixture/market-adapter"],
  ]) {
    await loc("kind").selectOption(kind);
    await loc("address").fill(address);
    await click("save");
    await contains("feedback", "设置已保存");
    const displayed = state.config;
    state.config = savedMcp;
    if (action === "tick") await openPage(page, "desk");
    await click(action === "test" ? "test" : "run");
    await contains("feedback", "行情设置已更新");
    assert.deepEqual(requests.filter((req) => req.action === action).at(-1), { action, config: displayed });
    if (action === "tick") await openPage(page, "settings");
  }
  await loc("kind").selectOption("hithink_mcp");
  await refresh({ offline: true });
  await checkEnabled("mcpDiscover", false);
  await checkEnabled("save", false);
  return { marketFixtureActions: requests.map((req) => req.action), nativeProjectSelection: true };
}

run(exercise).catch((error) => { console.error(error); process.exitCode = 1; });
