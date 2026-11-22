// Run from any directory: node desktop/tests/studio_acceptance.cjs [path/to/af-desktop]
const assert = require("node:assert/strict");
const { run, openPage } = require("./desktop_ui.cjs");

async function exercise(page, lab) {
  await openPage(page, "desk");
  const click = (id) => page.locator("#" + id).click();
  const log = page.locator("#st-transcript");
  const action = (within, label) => within.getByRole("button", { name: label, exact: true }).last().click();
  const textIn = (selector, text) => page.waitForFunction(([s, t]) =>
    document.querySelector(s)?.textContent.includes(t), [selector, text]);
  const homepage = () => page.waitForFunction(() =>
    document.querySelectorAll("#stocks tbody tr, #stocks > tr").length === 3 &&
    document.querySelectorAll("#conditions .condition").length === 2 &&
    document.querySelector("#verdict")?.textContent === "入选");
  async function send(text) {
    await page.locator("#st-chat-input").fill(text);
    await click("st-send");
    await page.waitForFunction(() => !document.querySelector("#st-send").disabled);
  }
  async function execute(expectedRuns) {
    await action(log, "执行计划");
    await page.waitForFunction((expected) => {
      const messages = [...document.querySelectorAll("#st-transcript .st-message")];
      const results = messages.filter((m) => m.querySelector("header")?.textContent.startsWith("执行结果"));
      const latest = results.at(-1);
      return results.length === expected && latest?.querySelector(".st-artifact table") &&
        ["success", "partial"].includes(latest.querySelector(".st-run-heading [data-state]")?.dataset.state);
    }, expectedRuns);
  }

  await homepage();
  const state = await lab("data.state");
  const project = state.active.id;
  await page.getByRole("navigation", { name: "工作区", exact: true }).getByRole("button", { name: "研究 Harness" }).click();
  await page.getByRole("heading", { name: "开始一项研究" }).waitFor();
  await log.getByRole("button", { name: /区间回放/ }).click();
  await send(await page.locator("#st-chat-input").inputValue());
  await execute(1);
  await action(log, "打开引用证据");
  await homepage();
  await click("askFocus");
  await textIn("#st-reference", state.active.symbol);
  await send("上一个交易日这只股票为什么没入选");
  await execute(2);
  await send("把量比门槛从 2 改成 1.5，和上一版比一下");
  await execute(3);
  const session = (await lab("chat.list", { project })).active;
  const history = () => lab("chat.get", { id: session });
  const results = (await history()).messages.filter((m) => m.role === "tool");
  assert.equal(results.length, 3);
  assert.equal(results[0].plan.nodes.length, 4);
  assert.equal(results[1].evidence.symbol, results[0].evidence.symbol);
  const dayIndex = state.datasets.find((d) => d.id === results[0].plan.context.dataset).days;
  assert.equal(results[1].evidence.date, dayIndex[dayIndex.indexOf(results[0].evidence.date) - 1]);
  const diff = await lab("engine.artifact", { id: results[2].run, node: "compare" });
  assert.ok(diff.totals.added > 0);
  assert.equal(diff.totals.removed, 0);
  await send("哪些股票新增？");
  const referenced = (await history()).messages.at(-1);
  assert.equal(referenced.evidence.run, results[2].run);
  assert.ok(referenced.text.includes("新增"));

  await action(log, "保存为工作流");
  await page.locator("#flows").waitFor();
  const card = (id) => page.locator('#st-nodes [data-id="' + id + '"]');
  const connect = async (source, target, port) => {
    await card(source).locator(".st-ports-out button").click();
    await card(target).locator('[data-port="' + port + '"]').click();
  };
  const validate = async (expected) => { await click("st-validate"); await textIn("#st-issues", expected); };
  await page.waitForFunction(() => document.querySelectorAll("#st-nodes .st-graph-node").length === 6 &&
    document.querySelectorAll("#st-wires > path").length === 6);
  assert.equal(await card("check_b").locator(".st-branch").innerText(), "B");
  await page.locator("#st-flow-name").fill("盘后验收");
  await page.locator("#st-flow-name").press("Tab");
  await page.locator("#st-catalog").getByRole("button", { name: /生成复盘摘要/ }).click();
  await validate("report");
  await connect("compare", "report", "result");
  await validate("校验通过");

  await connect("check_b", "compare", "a");
  await validate("类型不匹配");
  await click("st-publish");
  assert.equal((await lab("flow.list", { project })).versions.length, 0);
  await click("st-undo");
  await validate("校验通过");
  await connect("replay", "check", "data");
  await validate("环路");
  await click("st-undo");
  await validate("校验通过");

  await card("check_b").locator(".st-node-main").click();
  const inspector = page.locator("#st-inspector");
  await inspector.getByLabel("倍数 K").fill("1.4");
  await inspector.getByLabel("倍数 K").press("Tab");
  await action(inspector, "复制节点");
  assert.equal(await page.locator("#st-nodes .st-graph-node").count(), 8);
  await action(inspector, "删除节点");
  assert.equal(await page.locator("#st-nodes .st-graph-node").count(), 7);
  await click("st-flow-run");
  await page.locator("#st-flow-trace .st-run-heading [data-state=success]").waitFor();
  await card("check_b").locator(".st-node-main").click();
  await action(inspector, "查看此节点产物");
  await textIn("#st-flow-trace .st-artifact", "历史不足");
  const trial = Number(await page.locator("#st-flow-trace").getAttribute("data-st-runtime"));
  const replay = await lab("engine.artifact", { id: trial, node: "replay" });
  const zeroDay = replay.days.find((d) => d.hits === 0 && d.valid > 0);
  assert.ok(zeroDay);
  const preview = page.locator("#st-flow-trace .st-artifact");
  await preview.getByLabel("选择运行产物").selectOption("replay");
  await preview.getByLabel("产物交易日").selectOption(zeroDay.date);
  await textIn("#st-flow-trace .st-artifact", "入选 0 / 有效 " + zeroDay.valid);
  await click("st-publish");
  await textIn("#st-flow-saved", "已发布 v1");

  const published = (await lab("flow.list", { project })).versions[0];
  const version = await lab("flow.version", { id: published.id });
  assert.equal(version.plan.nodes.find((n) => n.id === "check_b").params.rules.k, 1.4);
  assert.equal(version.plan.nodes.find((n) => n.id === "report").inputs.result, "compare");
  await click("st-flow-run");
  await page.waitForFunction((previous) =>
    Number(document.querySelector("#st-flow-trace")?.dataset.stRuntime) !== previous &&
    !!document.querySelector("#st-flow-trace .st-run-heading [data-state=success]"), published.trial);
  const editorRun = Number(await page.locator("#st-flow-trace").getAttribute("data-st-runtime"));
  await click("st-return-chat");
  await page.locator("#assistant").waitFor();
  const attached = (await history()).messages.at(-1);
  assert.deepEqual(attached.plan, version.plan);
  assert.ok(attached.text.includes("1.4") && attached.text.includes("report"));

  await send("运行盘后验收");
  await textIn("#st-transcript", "运行「盘后验收」");
  await execute(4);
  const latest = (await history()).messages.filter((m) => m.role === "tool").at(-1);
  const namedRun = await lab("engine.get", { id: latest.run });
  assert.deepEqual(namedRun.plan, version.plan);
  assert.equal(namedRun.workflow_version, published.id);
  for (const node of ["replay", "replay_b", "compare"]) {
    assert.deepEqual(await lab("engine.artifact", { id: latest.run, node }),
      await lab("engine.artifact", { id: editorRun, node }), "Entry points differ at " + node);
  }
  await click("st-rename-session");
  await page.locator("#st-rename-input").fill("验收会话");
  await action(page.locator("#st-rename-form"), "保存");
  await textIn("#st-session-title", "验收会话");

  // A new session must ask for the missing baseline, then honor an explicit stock selection.
  await click("st-new-session");
  await textIn("#st-session-title", "新的研究会话");
  await send("把量比门槛从 2 改成 1.5，和上一版比一下");
  const baseline = log.getByRole("combobox", { name: "选择基准运行" });
  await baseline.selectOption(String(results[0].run));
  await action(log, "使用此基准");
  await log.locator(".st-plan").waitFor();
  const other = (await lab("chat.list", { project })).active;
  let proposal = (await lab("chat.get", { id: other })).messages.at(-1);
  assert.equal(proposal.reference_run, results[0].run);
  await send("解释 600001.SH 和 000001.SZ 为什么没有入选");
  await action(log, "000001.SZ");
  await page.waitForFunction(() => !document.querySelector("#st-send").disabled);
  proposal = (await lab("chat.get", { id: other })).messages.at(-1);
  assert.equal(proposal.plan.nodes.find((n) => n.tool === "explain").params.symbol, "000001.SZ");

  // Strict coverage waits for a missing symbol. Retrying from its card persists both attempts.
  const originalPool = state.pools.find((p) => p.id === state.active.pool);
  const withGap = await lab("data.pool.save", { name: "含缺口的验收池", symbols: [...originalPool.symbols, "000099.SZ"] });
  const strict = { ...results[0].plan.context, pool: withGap.id, coverage: "strict" };
  const waitingPlan = await lab("engine.template", { kind: "screen", context: strict });
  await lab("chat.attach", { id: other, plan: waitingPlan, text: "检查未知缺口" });
  await action(page.locator("#st-session-list"), "新的研究会话");
  await textIn("#st-transcript", "检查未知缺口");
  await action(log, "执行计划");
  await log.locator(".st-run-heading [data-state=waiting]").waitFor();
  const firstWait = (await lab("chat.get", { id: other })).messages.at(-1).run;
  await action(log, "重试此运行");
  await page.waitForFunction((old) => {
    const holder = [...document.querySelectorAll("#st-transcript [data-st-runtime]")].at(-1);
    return holder && Number(holder.dataset.stRuntime) !== old && !!holder.querySelector(".st-run-heading [data-state=waiting]");
  }, firstWait);
  const retried = (await lab("chat.get", { id: other })).messages.at(-1);
  assert.equal(retried.retry_of, firstWait);
  assert.equal((await lab("engine.get", { id: retried.run })).parent, firstWait);
  assert.equal((await lab("chat.retry", { id: other, run: firstWait })).id, retried.run);

  // A completely missing partial-coverage pool cannot turn into zero signals or changes.
  const absent = await lab("data.pool.save", { name: "全缺口验收池", symbols: ["000099.SZ"] });
  const missingPlan = await lab("engine.template", {
    kind: "compare", context: { ...strict, pool: absent.id, coverage: "partial" },
  });
  await lab("chat.attach", { id: other, plan: missingPlan, text: "检查空分母" });
  await action(page.locator("#st-session-list"), "新的研究会话");
  await textIn("#st-transcript", "检查空分母");
  await action(log, "执行计划");
  await textIn("#st-transcript .st-artifact", "无可比较证券日");
  const missing = log.locator(".st-artifact").last();
  assert.doesNotMatch(await missing.innerText(), /新增 0|退出 0/);
  await missing.getByLabel("选择运行产物").selectOption("replay");
  await textIn("#st-transcript .st-artifact", "无可计算标的");
  assert.doesNotMatch(await missing.innerText(), /入选 0/);
  await action(page.locator("#st-session-list"), "验收会话");
  await textIn("#st-session-title", "验收会话");

  await page.reload();
  await openPage(page, "desk");
  await homepage();
  await openPage(page, "assistant");
  await textIn("#st-session-title", "验收会话");
  await openPage(page, "flows");
  await textIn("#st-flow-saved", "已发布 v1");
  assert.equal(await page.locator(".st-graph-node").count(), 7);
  await page.setViewportSize({ width: 860, height: 600 });
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await click("st-bind-schedule");
  const scheduleVersion = page.locator("#archive").getByLabel("固定工作流");
  await scheduleVersion.waitFor();
  assert.equal(await scheduleVersion.inputValue(), String(published.id));
  assert.equal((await lab("schedule.list", { project })).schedules.length, 0);
  await openPage(page, "flows");
  await textIn("#st-flow-saved", "已发布 v1");

  // An unfinished graph and its inspector settings survive reload before its first trial.
  await page.locator("#st-template").selectOption("explain");
  await click("st-create-flow");
  await card("explain").locator(".st-node-main").click();
  await inspector.getByLabel("证券代码").selectOption("000001.SZ");
  await card("explain").getByRole("button", { name: /折叠节点摘要/ }).click();
  await page.locator("#st-catalog").getByRole("button", { name: /生成复盘摘要/ }).click();
  await validate("report");
  await textIn("#st-flow-saved", "草稿已保存");
  const unfinished = (await lab("flow.list", { project })).drafts.find((d) => d.name === "个股复盘");
  const saved = await lab("flow.draft.get", { id: unfinished.id });
  assert.equal(saved.plan.nodes.find((n) => n.id === "explain").params.symbol, "000001.SZ");
  assert.equal(saved.layout.collapsed.explain, true);
  await page.reload();
  await openPage(page, "desk");
  await homepage();
  await openPage(page, "flows");
  await textIn("#st-issues", "report");
  assert.equal(await page.locator("#st-flow-name").inputValue(), unfinished.name);
  assert.equal(await card("explain").getAttribute("data-collapsed"), "true");
  return { session, comparison: diff.totals, published: published.id, editorRun, chatRun: namedRun.id };
}

run(exercise).catch((error) => { console.error(error); process.exitCode = 1; });
