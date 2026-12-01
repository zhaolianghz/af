// Exercises the same compiled RPC handlers as the desktop window, in a temporary profile.
const assert = require("node:assert/strict");
const { expect } = require("@playwright/test");
const { openPage, run } = require("./desktop_ui.cjs");

async function exercise(page) {
  const loc = id => page.locator("#" + id);
  const click = id => loc(id).click();
  assert.equal(await loc("workspaceNav").getByRole("button").count(), 6);
  await loc("liveDesk").waitFor({ state: "visible" });
  await loc("globalMacroStrip").waitFor({ state: "visible" });
  await expect.poll(async () => await loc("macroIndicesTrack").locator(".macro-index-card").count()).toBeGreaterThanOrEqual(10);
  assert.equal(await loc("macroIndicesTrack").locator('[data-symbol="BTCUSDT"]').isVisible(), true);
  assert.equal(await loc("macroIndicesTrack").locator('[data-symbol="N225"]').isVisible(), true);
  assert.equal(await loc("macroIndicesTrack").locator('[data-symbol="KOSPI"]').isVisible(), true);

  await loc("sectorNarrativesSection").waitFor({ state: "visible" });
  await expect.poll(async () => await loc("sectorMomentumGrid").locator(".sector-item-card").count()).toBeGreaterThanOrEqual(6);
  assert.equal((await loc("sectorMomentumGrid").locator('.stock-tag-pill:has-text("推荐龙头")').count()) >= 1, true);
  assert.equal((await loc("sectorMomentumGrid").locator('.stock-tag-pill:has-text("跌幅最大")').count()) >= 1, true);

  // Filter 领涨
  await loc("sectorTabGain").click();
  await expect.poll(async () => await loc("sectorMomentumGrid").locator('.sector-item-card[data-direction="gain"]').count()).toBeGreaterThanOrEqual(3);
  assert.equal(await loc("sectorMomentumGrid").locator('.sector-item-card[data-direction="loss"]').count(), 0);

  // Filter 领跌
  await loc("sectorTabLoss").click();
  await expect.poll(async () => await loc("sectorMomentumGrid").locator('.sector-item-card[data-direction="loss"]').count()).toBeGreaterThanOrEqual(3);
  assert.equal(await loc("sectorMomentumGrid").locator('.sector-item-card[data-direction="gain"]').count(), 0);

  // Restore All
  await loc("sectorTabAll").click();

  // Verify Rumors
  await expect.poll(async () => await loc("marketRumorsTrack").locator(".rumor-item-card").count()).toBeGreaterThanOrEqual(3);
  assert.equal((await loc("marketRumorsTrack").locator(".rumor-risk-alert").count()) >= 3, true);

  const harness = loc("workspaceNav").getByRole("button", { name: "研究 Harness", exact: true });
  await harness.click();
  const pages = ["assistant", "flows", "skills", "strategy", "desk", "library", "archive"];
  assert.deepEqual(await loc("workspacePages").getByRole("button").allTextContents(),
    ["研究助手", "工作流", "策略中心", "策略研究", "盘后选股", "数据与股票池", "任务与档案"]);
  for (const name of pages) {
    await click(name + "Tab");
    await loc(name).waitFor({ state: "visible" });
    assert.equal(await harness.getAttribute("aria-current"), "true");
    assert.equal(await loc("projectChoice").isVisible(), true);
  }
  // Hand off a draft through the palette, without running or discarding a research instruction.
  await click("assistantTab");
  await loc("st-chat-input").fill("已有草稿");
  await click("cmdPaletteBtn");
  await loc("paletteInput").fill("回放最近 20 个交易日");
  await click("paletteHarnessBtn");
  await expect.poll(() => loc("st-chat-input").inputValue()).toBe("已有草稿\n回放最近 20 个交易日");
  const fullDraft = "研".repeat(4000);
  await loc("st-chat-input").fill(fullDraft);
  await click("cmdPaletteBtn");
  await loc("paletteInput").fill("补充");
  await click("paletteHarnessBtn");
  await expect.poll(() => loc("paletteResultContent").textContent()).toContain("4000");
  assert.equal(await page.evaluate(() => document.activeElement.id), "paletteInput");
  assert.equal(await loc("paletteInput").inputValue(), "补充");
  assert.equal(await loc("st-chat-input").inputValue(), fullDraft);
  await click("paletteCloseBtn");
  await loc("workspaceNav").getByRole("button", { name: "今日工作台" }).click();
  await click("cmdPaletteBtn");
  await loc("paletteInput").fill("herness");
  await loc("paletteInput").press("Enter");
  await loc("assistant").waitFor({ state: "visible" });
  assert.equal(await harness.getAttribute("aria-current"), "true");

  for (const name of ["desk", "assistant", "skills", "strategy", "flows", "backtest",
    "portfolio", "review", "archive", "library", "settings", "liveDesk"]) {
    await openPage(page, name);
    assert.equal(await page.locator("main > section:visible").count(), 1);
    await expect.poll(() => loc("location").textContent()).toBe(await loc(name + "Tab").textContent());
  }

  await click("phasePreBtn");
  await loc("scannerCandidateGrid").getByRole("button", { name: /起草交易计划/ }).first().click();
  await loc("intraDayPane").waitFor({ state: "visible" });
  await expect.poll(() => loc("calcQty").textContent()).not.toBe("0");
  const symbol = await loc("planSymbolInput").inputValue();
  await loc("planMaxRiskInput").fill("100");
  await click("savePlanBtn");
  await expect.poll(() => loc("feedback").textContent()).toContain("已激活交易计划 #");
  page.once("dialog", dialog => dialog.accept());
  await click("quickBuyBtn");
  await expect.poll(() => loc("feedback").textContent()).toContain("模拟成交 #");
  await openPage(page, "portfolio");
  await expect.poll(() => loc("holdingsBody").textContent()).toContain(symbol);
  const assets = Number((await loc("portTotalAssets").innerText()).replaceAll(",", ""));

  await openPage(page, "liveDesk");
  await click("phasePostBtn");
  await loc("review").waitFor({ state: "visible" });
  await expect.poll(() => loc("attrFillsList").textContent()).toContain(symbol);
  await expect.poll(() => loc("attrPlansList").textContent()).toContain("计划 #");
  await loc("journalContent").fill("手写复盘");
  await click("cmdPaletteBtn");
  await page.getByRole("button", { name: "收盘复盘", exact: true }).click();
  await expect.poll(() => loc("aiEvidenceList").textContent()).toContain(assets.toFixed(2));
  await expect.poll(() => loc("aiEvidenceList").textContent()).toContain("当日成交 1 笔，其中 1 笔");
  await expect.poll(() => loc("journalContent").inputValue()).toBe("手写复盘");
  await click("appendReviewBtn");
  const note = await loc("journalContent").inputValue();
  assert.ok(note.startsWith("手写复盘"));
  await click("saveJournalBtn");
  await expect.poll(() => loc("journalStatus").textContent()).toBe("已保存到本地账本");
  await page.reload();
  await loc("liveDesk").waitFor({ state: "visible" });
  await openPage(page, "review");
  await expect.poll(() => loc("journalContent").inputValue()).toBe(note);
  return { workspaces: 6, pages: 12, harnessPages: 7, linkedPaperFill: true, journalRestored: true };
}

run(exercise).catch(error => { console.error(error); process.exitCode = 1; });
