// Run with node desktop/tests/data_acceptance.cjs desktop/target/release/af-desktop.
// The shared desktop harness dispatches --state and --lab to the network-denied Rust binary.
const assert = require("node:assert/strict");
const { expect } = require("@playwright/test");
const { run, openPage } = require("./desktop_ui.cjs");

const symbols = ["600101.SH", "600102.SH", "600103.SH", "600104.SH"];
const [miss, halt, removed, gap] = symbols;
const previous = "2026-11-19", target = "2026-11-20";

function fixture() {
  const days = [];
  const cursor = new Date(target + "T12:00:00Z");
  while (days.length < 22) {
    if (cursor.getUTCDay() % 6 !== 0) days.unshift(cursor.toISOString().slice(0, 10));
    cursor.setUTCDate(cursor.getUTCDate() - 1);
  }
  const source = ["证券代码,证券简称,日期,最高报价（分）,收盘价（分）,成交量（手）,状态"];
  const sourceLine = new Map();
  for (const [i, code] of symbols.entries()) {
    for (const date of days) {
      if (code === gap && date === target) continue;
      const values = date === previous ? "1200,1150,2,正常" :
        date !== target ? "1000,990,1,正常" : code === halt ? ",,,停牌" : "1190,1180,1.8,正常";
      source.push([code, ["落选样本", "停牌样本", "移池样本", "缺口样本"][i], date, values].join(","));
      sourceLine.set(code + date, source.length);
    }
  }
  const original = source[sourceLine.get(miss + previous) - 1];
  source.push(original);
  const valid = source.join("\n");
  return {
    days, valid, sourceLine,
    invalid: [valid, original.replace("1150", "1160"), "600105.SZ,错行,2026-02-30,1200,1300,-1,正常"].join("\n"),
  };
}

// Primitive assertions also work when a locally installed WebKit uses a different driver.
async function readText(locator) {
  return (await locator.textContent() || "").replace(/\s+/g, " ").trim();
}

async function exercise(page, lab) {
  await openPage(page, "desk");
  const { days, valid, invalid, sourceLine } = fixture();
  const loc = (id) => page.locator("#" + id);
  const press = (id) => loc(id).click();
  const stock = (code) => loc("stocks").getByRole("row").filter({ has: page.getByRole("button", { name: code, exact: true }) });
  const selectDate = async (day, coverage) => {
    await openPage(page, "strategy");
    await loc("rangeStart").fill(day);
    await loc("rangeEnd").fill(day);
    await loc("coverage").selectOption(coverage);
    await press("runTrial");
  };
  const readRaw = async (container, symbol, day) => {
    const row = container.locator("tbody tr").filter({ has: page.getByRole("cell", { name: day, exact: true }) });
    await expect.poll(() => row.count()).toBe(1);
    await row.locator("summary").click();
    await expect.poll(() => readText(row.locator("summary"))).toBe("第 " + sourceLine.get(symbol + day) + " 行");
    const rawClose = row.getByText("收盘价（分）", { exact: true }).locator("+ dd");
    await expect.poll(() => readText(rawClose)).toBe("1150");
    await expect.poll(() => readText(row.getByText("成交量（手）", { exact: true }).locator("+ dd"))).toBe("2");
    await expect.poll(() => readText(row.locator("td").nth(5))).toBe("11.5");
    await expect.poll(() => readText(row.locator("td").nth(6))).toBe("200");
  };
  const inspect = async (csv) => {
    await loc("csvText").fill(csv);
    await press("inspectCsv");
    await loc("importFields").waitFor({ state: "visible" });
    await expect.poll(() => readText(loc("importPreview"))).toContain("文件前 20 行");
    await expect.poll(() => loc("importPreview").locator("tbody tr").count()).toBe(20);
    await loc("importName").fill("覆盖与池版本验收");
    await loc("importCalendar").selectOption("explicit");
    await loc("calendarDays").fill(days.join("\n"));
  };
  const mapUnits = async () => {
    await loc("csvMap").locator('select[data-key="high"]').selectOption("最高报价（分）");
    await loc("priceUnit").selectOption("fen");
    await loc("volumeUnit").selectOption("lots");
  };

  await expect.poll(() => readText(loc("verdict"))).toBe("入选");
  await expect.poll(() => loc("stocks").getByRole("row").count()).toBe(3);
  const initial = await lab("data.state");
  await openPage(page, "library");
  await inspect(invalid);
  await press("previewCsv");
  await expect.poll(() => readText(loc("importPreview"))).toContain("缺少必需列的映射");
  await expect.poll(() => readText(loc("importPreview"))).toContain("单位与表头");
  await expect.poll(() => loc("confirmCsv").isEnabled()).toBe(false);
  await mapUnits();
  await press("previewCsv");
  await expect.poll(() => readText(loc("importPreview"))).toContain("2026-02-30");
  await expect.poll(() => readText(loc("importPreview"))).toContain("冲突");
  await expect.poll(() => readText(loc("importPreview"))).toContain("收盘价高于最高价");
  await expect.poll(() => readText(loc("importPreview"))).toContain("成交量不能为负");
  const conflict = loc("importPreview").getByRole("row").filter({ hasText: "冲突" });
  await expect.poll(() => readText(conflict.locator("td").first())).toBe("90");
  await expect.poll(() => readText(conflict)).toContain("第 " + sourceLine.get(miss + previous) + " 行");
  await expect.poll(() => readText(conflict)).toContain("收盘价（分）");
  await expect.poll(() => loc("confirmCsv").isEnabled()).toBe(false);
  assert.deepEqual((await lab("data.state")).datasets, initial.datasets);

  await inspect(valid);
  await mapUnits();
  await press("previewCsv");
  await expect.poll(() => readText(loc("importPreview"))).toContain("唯一 87 · 完全重复 1 · 错误 0");
  await expect.poll(() => loc("confirmCsv").isEnabled()).toBe(true);
  await press("confirmCsv");
  await expect.poll(() => readText(loc("importPreview"))).toContain("已导入");
  await expect.poll(() => readText(loc("datasetMeta"))).toContain("指定日历");
  await expect.poll(() => readText(loc("datasetMeta"))).toContain("粘贴.csv");
  const imported = await lab("data.state");
  const dataset = imported.datasets.find((d) => d.id === imported.active.dataset);
  assert.equal(dataset.coverage.gap, 1);
  assert.equal(dataset.coverage.suspended, 1);
  assert.deepEqual(dataset.symbols, symbols);
  await loc("library").getByText("原始证券日", { exact: true }).click();
  await loc("rawSymbol").selectOption(removed);
  await loc("rawDate").fill(previous);
  await press("rawLoad");
  await readRaw(loc("rawData"), removed, previous);

  await selectDate(previous, "partial");
  await loc("desk").waitFor({ state: "visible" });
  await expect.poll(() => readText(loc("day"))).toBe(previous);
  await expect.poll(() => readText(loc("winners"))).toBe("4");
  const original = (await lab("engine.list", { source: "import", date: previous })).runs[0];
  assert.equal(original.status, "success");
  await openPage(page, "library");
  await loc("poolMembers").fill([miss, halt, gap].join(", "));
  await press("poolSave");
  await expect.poll(() => readText(loc("poolChoice").locator("option:checked"))).toContain("v2");
  const revised = (await lab("data.state")).active.pool;
  assert.notEqual(revised, original.context.pool);

  await selectDate(target, "strict");
  await expect.poll(() => readText(loc("dialogBody"))).toContain("等待行情");
  await expect.poll(() => readText(loc("dialogBody"))).toContain(gap + " " + target);
  const waiting = (await lab("engine.list", { status: "waiting" })).runs[0];
  assert.equal(waiting.context.pool, revised);
  await press("dialogClose");
  await selectDate(target, "partial");
  await loc("desk").waitFor({ state: "visible" });
  await expect.poll(() => readText(loc("day"))).toBe(target);
  await expect.poll(() => readText(loc("poolScope"))).toContain("有效 1 / 3 · 停牌 1 · 历史不足 0 · 缺口 1");
  await expect.poll(() => readText(loc("winners"))).toBe("0");
  await expect.poll(() => readText(stock(miss).locator("td").last())).toBe("退出");
  await expect.poll(() => readText(stock(halt).locator("td").last())).toBe("当日停牌");
  await expect.poll(() => readText(stock(gap).locator("td").last())).toContain("缺口");
  await stock(miss).getByRole("button").click();
  await expect.poll(() => readText(loc("verdict"))).toBe("未入选");
  await expect.poll(() => readText(loc("conditions"))).toContain("收盘 11.8 元");
  await stock(halt).getByRole("button").click();
  await expect.poll(() => readText(loc("conditions"))).toContain("目标交易日已确认停牌");
  await loc("filter").selectOption("missing");
  await expect.poll(() => loc("stocks").getByRole("row").count()).toBe(1);
  await stock(gap).waitFor({ state: "visible" });
  await expect.poll(() => stock(removed).count()).toBe(0);
  const today = (await lab("engine.list", { date: target, source: "import", status: "partial" })).runs[0];

  await expect.poll(() => readText(loc("changeScope"))).toContain("股票池版本不同");
  await loc("changeScope").getByRole("button", { name: removed + " · 移出股票池" }).click();
  await expect.poll(() => readText(loc("day"))).toBe(previous);
  await expect.poll(() => readText(loc("chartName"))).toContain(removed);
  await expect.poll(() => readText(loc("status"))).toContain("任务 #" + original.id);
  await expect.poll(() => loc("stocks").getByRole("row").count()).toBe(4);
  await expect.poll(() => readText(loc("winners"))).toBe("4");
  await expect.poll(() => readText(loc("conditions"))).toContain("收盘 11.5 元");
  await press("viewRaw");
  await readRaw(loc("dialogBody"), removed, previous);
  await expect.poll(() => loc("dialogBody").getByRole("cell", { name: target, exact: true }).count()).toBe(0);
  await press("dialogClose");
  assert.equal((await lab("data.state")).active.pool, revised);
  const snapshot = await lab("engine.artifact", { id: original.id, node: "replay" });
  assert.deepEqual(snapshot.symbols, symbols);
  await page.reload();
  await openPage(page, "desk");
  await expect.poll(() => readText(loc("status"))).toContain("任务 #" + original.id);
  await expect.poll(() => readText(loc("chartDate"))).toBe(previous);
  await expect.poll(() => readText(loc("chartName"))).toContain(removed);
  await expect.poll(() => loc("stocks").getByRole("row").count()).toBe(4);
  await openPage(page, "strategy");
  await loc("strategyTemplate").selectOption("volume-20-v1");
  await press("createTemplateDraft");
  await expect.poll(() => loc("paramM").inputValue()).toBe("20");
  await expect.poll(() => loc("strategyPublish").isDisabled()).toBe(true);
  const withDraft = await lab("data.state");
  const draft = withDraft.strategies.find(s => s.id === withDraft.active.strategy);
  assert.equal(draft.template, "volume-20-v1");
  assert.deepEqual(draft.rules, {n: 20, m: 20, k: 1.5});
  assert.equal(draft.family, draft.id);
  await loc("rangeStart").fill(previous);
  await loc("rangeEnd").fill(previous);
  await press("runCompare");
  await expect.poll(() => readText(loc("differenceData"))).toContain("均量 20 日 × 1.5");
  return {
    cases: ["A02", "A03", "A14"], dataset: dataset.id, source_digest: dataset.digest,
    old_pool: original.context.pool, new_pool: revised, prior_run: original.id, waiting_run: waiting.id,
    partial_run: today.id, removed_evidence_line: sourceLine.get(removed + previous),
  };
}

run(exercise).catch((error) => { console.error(error); process.exitCode = 1; });
