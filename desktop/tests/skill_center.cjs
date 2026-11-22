const assert = require("node:assert/strict");
const fs = require("node:fs");
const { run, openPage } = require("./desktop_ui.cjs");

async function exercise(page, lab) {
  await openPage(page, "desk");
  const dialog = page.locator("#labDialog");
  const result = async (skill, node) => {
    const jobs = await lab("engine.list", { origin: "skill:" + skill });
    const id = jobs.runs[0].id;
    return {id, data: await lab("engine.artifact", { id, node })};
  };
  async function openSkill(title) {
    await openPage(page, "skills");
    await page.locator("#skillCatalog article").filter({has: page.getByRole("heading", {name: title, exact: true})})
      .getByRole("button", {name: "配置并运行"}).click();
  }
  const execute = () => dialog.getByRole("button", {name: "运行技能", exact: true}).click();
  await page.locator("#verdict").getByText("入选", {exact: true}).waitFor();
  const {active, datasets} = await lab("data.state");
  const dates = datasets[0].days;
  await openSkill("盘后选股");
  await execute();
  await page.locator("#desk:not([hidden])").waitFor();
  const screen = await result("af-screen", "replay");
  assert.equal(screen.data.days.length, 1);
  assert.equal(screen.data.days[0].hits, 1);

  await openSkill("区间回放");
  await dialog.getByLabel("起始交易日").selectOption(dates.at(-5));
  await execute();
  await page.locator("#desk:not([hidden])").waitFor();
  assert.equal((await result("af-replay", "replay")).data.days.length, 5);

  await openSkill("个股复盘");
  await dialog.getByLabel("复盘证券").selectOption("000001.SZ");
  await execute();
  await page.locator("#desk:not([hidden])").waitFor();
  const review = await result("af-stock-review", "explain");
  assert.equal(review.data.rows.length, 1);
  assert.equal(review.data.rows[0].evidence.symbol, "000001.SZ");
  assert.equal(review.data.rows[0].evidence.date, dates.at(-1));

  await openSkill("区间复盘报告");
  await execute();
  await dialog.locator(".skillReport").waitFor();
  const report = await result("af-review-report", "report");
  for (const path of Object.values(report.data.files)) assert.ok(fs.statSync(path).size > 0);
  assert.equal(await dialog.locator(".skillReport").textContent(), report.data.summary);
  await page.locator("#dialogClose").click();

  await openSkill("策略对照");
  await dialog.getByRole("button", {name: "建立策略草稿"}).click();
  await page.locator("#strategyTemplate").selectOption("volume-20-v1");
  await page.locator("#createTemplateDraft").click();
  await page.waitForFunction(() => document.querySelector("#paramM").value === "20");
  await openSkill("策略对照");
  await dialog.getByLabel("基准策略 A").selectOption(String(active.strategy));
  await execute();
  await page.locator("#differences:not([hidden])").waitFor();
  const comparison = await result("af-compare", "compare");
  assert.equal(comparison.data.rules_b.m, 20);
  assert.equal(comparison.data.totals.added, 2);

  const original = await lab("engine.get", {id: report.id});
  const draft = await lab("flow.draft.save", {project:active.id, name:"量价周报", plan:original.plan});
  const version = await lab("flow.publish", {id:draft.id, trial:report.id});
  await openPage(page, "skills");
  await page.locator("#publishedSkills").getByRole("button", {name:"运行此版本"}).click();
  await dialog.getByRole("button", {name:"打开研究结果"}).waitFor();
  const job = (await lab("engine.list", {origin:"workflow"})).runs[0];
  assert.equal(job.workflow_version, version.id);
  assert.deepEqual((await lab("engine.get", {id:job.id})).plan, original.plan);
  await page.locator("#dialogClose").click();
  for (const [name, code] of [["放量突破","volume-breakout"],["缩量回踩","quiet-pullback"]]) {
    await openSkill(name);
    await dialog.getByRole("heading", {name:"触发条件"}).waitFor();
    await execute();
    await dialog.getByLabel("信号交易日").waitFor();
    const {id,data} = await result("af-" + code, code);
    assert.equal(data.pattern, name);
    assert.equal(data.coverage.valid, 60);
    assert.equal(data.days.length, 20);
    const signalCount = data.days.reduce((sum, day) => sum + day.hits, 0);
    for (const counts of Object.values(data.follow_up))
      assert.equal(counts.observed + counts.pending + counts.suspended + counts.gap, signalCount);
    await dialog.locator(".stepInfo summary").first().click();
    await dialog.getByRole("columnheader", {name:"实测值"}).first().waitFor();
    for (const format of ["csv","md"]) {
      const {path} = await lab("engine.export",{id,format,node:code});
      assert.ok(fs.readFileSync(path,"utf8").includes(name));
    }
    await page.locator("#dialogClose").click();
  }
  await openSkill("缩量回踩");
  await dialog.getByLabel("起始交易日").selectOption(dates.at(-5));
  await dialog.getByRole("button", {name:"在工作流中编排"}).click();
  await page.locator("#flows:not([hidden])").waitFor();
  assert.equal(await page.locator("#st-flow-name").inputValue(),"缩量回踩");
  const drafted = (await lab("flow.list",{project:active.id})).drafts.find(d=>d.name==="缩量回踩");
  const saved = await lab("flow.draft.get",{id:drafted.id});
  assert.equal(saved.plan.context.start,dates.at(-5));
  assert.equal(saved.plan.nodes.at(-1).tool,"quiet-pullback");
  return {builtInSkills:7, publishedVersion:version.id, verifiedReportFormats:["md","csv"]};
}

run(exercise).catch(error => { console.error(error); process.exitCode = 1; });
