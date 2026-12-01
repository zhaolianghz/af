import { LegacyRun } from "../../views/skills/LegacyResearch";
import { useEffect, useState } from "react";
import {
  BookmarkPlus,
  CandlestickChart,
  CheckCircle2,
  LineChart,
  PanelRightClose,
  Table2,
} from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type { BacktestResult, HarnessArtifact, SkillEvalResult } from "../../ipc/types";
import { useHarnessStore } from "../../stores/harnessStore";
import { useMarketStore } from "../../stores/marketStore";
import { NavCurveChart } from "../chart/NavCurveChart";
import { TradingChart, type CompareSeriesItem } from "../chart/TradingChart";

const PCT_LABELS: Record<string, string> = {
  turnover_rate: "换手",
  ret_20d: "20日涨幅",
  ret_10d: "10日涨幅",
  ret_5d: "5日涨幅",
  prior_5d_ret: "前5日涨幅",
  today_pct: "当日涨幅",
};

const PRICE_LABELS: Record<string, string> = {
  stage_high: "60日高点",
  prior_high: "前期高点",
  ma5: "5日均线",
  ma10: "10日均线",
  ma20: "20日均线",
  ma_ref: "参考均线",
  ma_base: "基准均线",
};

const EVIDENCE_LABELS: Record<string, string> = {
  vol_ratio: "5日量比",
  volume_ratio: "量比",
  pe_ttm: "市盈率",
  ma20_slope: "20日斜率",
  volume: "成交量",
  seal_wan: "封单",
  lbc: "连板数",
  rsi14: "RSI14",
};

function formatEvidenceItem(key: string, value: number): string | null {
  if (key === "close" || key === "pct_chg") return null;
  if (key === "lbc") return `${Math.round(value)}连板`;
  if (key === "volume") {
    if (value >= 100_000_000) return `成交 ${(value / 100_000_000).toFixed(2)}亿股`;
    if (value >= 10_000) return `成交 ${(value / 10_000).toFixed(1)}万股`;
    return `成交 ${Math.round(value)}股`;
  }
  if (key === "seal_wan") {
    return value >= 10_000 ? `封单 ${(value / 10_000).toFixed(2)}亿` : `封单 ${Math.round(value)}万`;
  }
  const pctLabel = PCT_LABELS[key];
  if (pctLabel) {
    const sign = key !== "turnover_rate" && value > 0 ? "+" : "";
    return `${pctLabel} ${sign}${value.toFixed(2)}%`;
  }
  const priceLabel = PRICE_LABELS[key];
  if (priceLabel) return `${priceLabel} ¥${value.toFixed(2)}`;
  const label = EVIDENCE_LABELS[key] ?? key;
  return `${label} ${Number(value).toFixed(2)}`;
}

interface LiveArtifactPaneProps {
  artifact: HarnessArtifact | null;
  onDraftPlanForSymbol: (symbol: string) => void;
  onCrystallized: (skillId: string) => void;
  onCollapse?: () => void;
}

const COMPARE_COLORS = ["#38bdf8", "#a855f7", "#10b981", "#fb7185", "#eab308"];

export function LiveArtifactPane({
  artifact,
  onDraftPlanForSymbol,
  onCrystallized,
  onCollapse,
}: LiveArtifactPaneProps) {
  const { loadSkills } = useHarnessStore();
  const {
    selectSymbol,
    chart,
    activeSymbol,
    compareSymbols,
    compareCharts,
    addCompareSymbol,
    removeCompareSymbol,
    clearCompareSymbols,
  } = useMarketStore();

  const [tab, setTab] = useState<"main" | "chart">("main");
  const [crystallizeName, setCrystallizeName] = useState("");
  const [crystallizing, setCrystallizing] = useState(false);
  const [crystalMsg, setCrystalMsg] = useState("");
  const [aiPickState, setAiPickState] = useState<Record<string, unknown> | null>(null);
  const [sectorFilter, setSectorFilter] = useState<string>("ALL");

  useEffect(() => {
    setCrystalMsg("");
    setSectorFilter("ALL");
    if (artifact?.skill_draft?.name) {
      setCrystallizeName(String(artifact.skill_draft.name));
    }
    if (artifact?.kind === "whole_market" && artifact.payload.ai_pick_run) {
      const run = artifact.payload.ai_pick_run as Record<string, unknown>;
      setAiPickState(run);
    }
  }, [artifact]);

  // Poll whole-market ai_pick run when active
  useEffect(() => {
    if (!aiPickState || !["planning", "loading"].includes(String(aiPickState.status))) {
      return;
    }
    const timer = window.setInterval(async () => {
      try {
        const next = await ipcInvoke<Record<string, unknown>>("harness_ai_pick_call", {
          body: { op: "poll", runId: aiPickState.id },
        });
        setAiPickState(next);
      } catch {
        window.clearInterval(timer);
      }
    }, 500);
    return () => window.clearInterval(timer);
  }, [aiPickState]);

  async function inspectSymbol(sym: string) {
    await selectSymbol(sym, "1d");
    setTab("chart");
  }

  async function handleCrystallize() {
    if (!artifact?.skill_draft) return;
    setCrystallizing(true);
    setCrystalMsg("");
    try {
      const draft = artifact.skill_draft;
      const slug = String(draft.slug ?? `skill-${Date.now() % 10000}`);
      const detail = await ipcInvoke<{ record: { id: string } }>("harness_crystallize_skill", {
        slug,
        name: crystallizeName || String(draft.name ?? "Harness 沉淀策略"),
        category: String(draft.category ?? "trend_breakout"),
        logicMd: String(draft.logic_md ?? "由选股 Harness 研究沉淀"),
        baseSkillId: String(draft.base_skill_id ?? "af/volume-breakout"),
      });
      await loadSkills();
      setCrystalMsg(`已固化为私有 Skill：${detail.record.id}（支持绑定每日 16:30 定时调度）`);
      onCrystallized(detail.record.id);
    } catch (e) {
      setCrystalMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setCrystallizing(false);
    }
  }

  if (!artifact) {
    return (
      <div className="relative flex h-full flex-col items-center justify-center rounded-xl border border-slate-800 bg-[#111620] p-6 text-center text-xs text-slate-500">
        {onCollapse && (
          <button
            type="button"
            onClick={onCollapse}
            title="收起产物面板"
            className="absolute top-3 right-3 flex items-center gap-1 rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-[11px] text-slate-300 hover:border-amber-500/50 hover:text-amber-300"
          >
            <PanelRightClose className="h-3.5 w-3.5" />
            <span>收起</span>
          </button>
        )}
        <LineChart className="mb-3 h-10 w-10 text-slate-700" />
        <p className="text-sm font-medium text-slate-300">Live Artifact 实时画布</p>
        <p className="mt-1 max-w-xs">
          在中间对话窗口执行选股研究、全市场 AI 选股或 A/B 组合回测后，此处将联动展示候选标的、证据 K 线、净值曲线与一键沉淀 Skill 面板。
        </p>
      </div>
    );
  }

  if (artifact.kind === "legacy_research") {
    const meta = artifact.payload ?? {};
    const evidence = meta.evidence as { run?: number; node?: string } | undefined;
    const run = evidence?.run ?? meta.run ?? meta.reference_run;
    return <div className="h-full space-y-3 overflow-auto rounded-xl border border-slate-800 bg-[#111620] p-3 text-xs text-slate-200">
      <div className="flex items-center justify-between">
        <h3 className="text-sm font-semibold">{artifact.title}</h3>
        <button type="button" className="rounded border border-slate-700 px-2 py-1" onClick={onCollapse}>收起</button>
      </div>
      {typeof run === "number" && <LegacyRun key={run} id={run} initialNode={evidence?.node} />}
      <details open={typeof run !== "number"}><summary className="cursor-pointer text-slate-400">消息上下文与原始证据</summary>
        <pre className="overflow-auto whitespace-pre-wrap break-all p-2">{JSON.stringify(meta, null, 2)}</pre>
      </details>
    </div>;
  }

  const evalData = artifact.kind === "candidates" ? (artifact.payload as unknown as SkillEvalResult) : null;
  const abData =
    artifact.kind === "backtest_ab"
      ? (artifact.payload as {
          a_label: string;
          a: BacktestResult;
          b_label: string;
          b: BacktestResult;
        })
      : null;

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto rounded-xl border border-slate-800 bg-[#111620] p-3.5 text-xs">
      <div className="flex items-center justify-between border-b border-slate-800 pb-2.5">
        <div>
          <span className="text-[10px] uppercase tracking-wider text-amber-400">Live Artifact</span>
          <h3 className="text-sm font-semibold text-slate-100">{artifact.title}</h3>
        </div>
        <div className="flex gap-1">
          <button
            type="button"
            onClick={() => setTab("main")}
            className={`flex items-center gap-1 rounded px-2 py-1 text-[11px] ${
              tab === "main" ? "bg-slate-800 text-amber-300" : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <Table2 className="h-3 w-3" />
            产物视图
          </button>
          <button
            type="button"
            onClick={() => {
              setTab("chart");
              void selectSymbol(activeSymbol, "1d");
            }}
            className={`flex items-center gap-1 rounded px-2 py-1 text-[11px] ${
              tab === "chart" ? "bg-slate-800 text-amber-300" : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <CandlestickChart className="h-3 w-3" />
            {compareSymbols.length > 0
              ? `证据对比 (${compareSymbols.length + 1}只)`
              : `证据 K 线 (${activeSymbol})`}
          </button>
          {onCollapse && (
            <button
              type="button"
              onClick={onCollapse}
              title="收起产物面板"
              className="flex items-center gap-1 rounded border border-slate-700/80 px-2 py-1 text-[11px] text-slate-400 hover:border-amber-500/50 hover:text-amber-300"
            >
              <PanelRightClose className="h-3.5 w-3.5" />
              <span>收起</span>
            </button>
          )}
        </div>
      </div>

      {tab === "chart" ? (
        <div className="space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <span className="truncate font-semibold text-slate-200">
              {compareSymbols.length > 0
                ? `多股走势对比 (${compareSymbols.length + 1}只) · ${[
                    chart?.name || activeSymbol,
                    ...compareSymbols.map((s) => compareCharts[s]?.name || s),
                  ].join(" · ")}`
                : `${chart?.symbol} · ${chart?.name}`}
            </span>
            <div className="flex items-center gap-1.5">
              {compareSymbols.length > 0 && (
                <button
                  type="button"
                  onClick={clearCompareSymbols}
                  className="rounded border border-slate-700 px-2 py-0.5 text-[11px] text-slate-300 hover:border-amber-500/50"
                >
                  还原单股 K 线 ({compareSymbols.length + 1}只)
                </button>
              )}
              <button
                type="button"
                onClick={() => onDraftPlanForSymbol(activeSymbol)}
                className="rounded bg-amber-500/20 px-2.5 py-1 text-[11px] text-amber-300 hover:bg-amber-500/30"
              >
                派发到今日盯盘起草计划 →
              </button>
            </div>
          </div>
          {compareSymbols.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5 text-[10px]">
              <span className="flex items-center gap-1 rounded bg-slate-800 px-1.5 py-0.5 text-slate-200">
                <span className="h-1.5 w-1.5 rounded-full bg-red-500" />
                {activeSymbol} {chart?.name ?? ""}
                <button
                  type="button"
                  onClick={() => removeCompareSymbol(activeSymbol)}
                  className="ml-0.5 text-slate-400 hover:text-slate-100"
                >
                  ×
                </button>
              </span>
              {compareSymbols.map((sym, idx) => (
                <span
                  key={sym}
                  className="flex items-center gap-1 rounded bg-slate-800 px-1.5 py-0.5 text-slate-200"
                >
                  <span
                    className="h-1.5 w-1.5 rounded-full"
                    style={{ backgroundColor: COMPARE_COLORS[idx % COMPARE_COLORS.length] }}
                  />
                  {sym} {compareCharts[sym]?.name ?? ""}
                  <button
                    type="button"
                    onClick={() => removeCompareSymbol(sym)}
                    className="ml-0.5 text-slate-400 hover:text-slate-100"
                  >
                    ×
                  </button>
                </span>
              ))}
            </div>
          )}
          <TradingChart
            candles={chart?.candles ?? []}
            primaryLabel={chart?.name || activeSymbol}
            compareSeries={compareSymbols
              .map((sym, idx): CompareSeriesItem | null => {
                const ch = compareCharts[sym];
                if (!ch || ch.candles.length === 0) return null;
                return {
                  symbol: ch.symbol,
                  name: ch.name || ch.symbol,
                  color: COMPARE_COLORS[idx % COMPARE_COLORS.length],
                  candles: ch.candles,
                };
              })
              .filter((x): x is CompareSeriesItem => x !== null)}
            height={320}
          />
        </div>
      ) : (
        <>
          {evalData && (
            <div className="space-y-3">
              <div className="grid grid-cols-3 gap-2 text-center tabular-nums">
                <div className="rounded bg-[#0b0e14] p-2">
                  <div className="text-[11px] text-slate-500">目标交易日</div>
                  <div className="mt-0.5 font-semibold text-slate-200">{evalData.target_date}</div>
                </div>
                <div className="rounded bg-[#0b0e14] p-2">
                  <div className="text-[11px] text-slate-500">有效评估</div>
                  <div className="mt-0.5 font-semibold text-slate-200">
                    {evalData.evaluated_count} / {evalData.total_universe}
                  </div>
                </div>
                <div className="rounded bg-[#0b0e14] p-2">
                  <div className="text-[11px] text-slate-500">命中入选</div>
                  <div className="mt-0.5 font-semibold text-amber-400">{evalData.hits.length} 只</div>
                </div>
              </div>

              {evalData.sector_groups && evalData.sector_groups.length > 0 && (
                <div className="space-y-1.5 rounded border border-slate-800 bg-[#0b0e14] p-2.5">
                  <div className="flex items-center justify-between text-[11px]">
                    <span className="font-semibold text-amber-300">所属行业板块分类</span>
                    {sectorFilter !== "ALL" && (
                      <button
                        type="button"
                        onClick={() => setSectorFilter("ALL")}
                        className="text-sky-300 hover:underline"
                      >
                        显示全部 ({evalData.hits.length})
                      </button>
                    )}
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {evalData.sector_groups.slice(0, 14).map((grp) => (
                      <button
                        key={grp.name}
                        type="button"
                        onClick={() =>
                          setSectorFilter((prev) => (prev === grp.name ? "ALL" : grp.name))
                        }
                        className={`rounded-full border px-2 py-0.5 text-[11px] transition ${
                          sectorFilter === grp.name
                            ? "border-amber-500 bg-amber-500/20 text-amber-200"
                            : "border-slate-700 bg-slate-800/60 text-slate-300 hover:border-slate-500"
                        }`}
                      >
                        {grp.name} ({grp.count})
                      </button>
                    ))}
                  </div>
                  {evalData.concept_groups && evalData.concept_groups.length > 0 && (
                    <div className="border-t border-slate-800/80 pt-1.5 text-[11px] text-slate-400">
                      <span className="mr-1.5 text-sky-300">热点题材：</span>
                      {evalData.concept_groups.slice(0, 8).map((c) => (
                        <button
                          key={c.name}
                          type="button"
                          onClick={() =>
                            setSectorFilter((prev) =>
                              prev === `CONCEPT:${c.name}` ? "ALL" : `CONCEPT:${c.name}`,
                            )
                          }
                          className={`mr-1.5 mb-1 inline-block rounded px-1.5 py-0.5 ${
                            sectorFilter === `CONCEPT:${c.name}`
                              ? "bg-sky-500/25 text-sky-200 ring-1 ring-sky-400"
                              : "bg-slate-800/70 text-slate-300 hover:text-sky-300"
                          }`}
                        >
                          {c.name} ({c.count})
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              )}

              <div className="overflow-x-auto rounded border border-slate-800">
                <table className="w-full text-left text-xs tabular-nums">
                  <thead className="bg-[#0d121b] text-slate-400">
                    <tr>
                      <th className="px-2.5 py-2">代码 / 名称</th>
                      <th className="px-2.5 py-2">最新价</th>
                      <th className="px-2.5 py-2">涨跌幅</th>
                      <th className="px-2.5 py-2">
                        {evalData.hits.some((h) => h.sector || h.concepts?.length || h.board_tag)
                          ? "行业板块 / 题材 / 梯队"
                          : "关键指标"}
                      </th>
                      <th className="px-2.5 py-2 text-right">操作</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-slate-800/80">
                    {(() => {
                      const visibleHits = evalData.hits.filter((h) => {
                        if (sectorFilter === "ALL") return true;
                        if (sectorFilter.startsWith("CONCEPT:")) {
                          const tag = sectorFilter.slice(8);
                          return (h.concepts ?? []).includes(tag);
                        }
                        return (h.sector || "其他行业") === sectorFilter;
                      });
                      if (visibleHits.length === 0) {
                        return (
                          <tr>
                            <td colSpan={5} className="px-3 py-6 text-center text-slate-500">
                              当前筛选条件当日无命中标的
                            </td>
                          </tr>
                        );
                      }
                      return visibleHits.map((h) => (
                        <tr key={h.symbol} className="hover:bg-slate-800/40">
                          <td className="px-2.5 py-2">
                            <div className="font-medium text-slate-100">{h.symbol}</div>
                            <div className="text-[11px] text-slate-400">{h.name}</div>
                          </td>
                          <td className="px-2.5 py-2 text-slate-200">¥{h.close.toFixed(2)}</td>
                          <td
                            className={`px-2.5 py-2 font-medium ${
                              h.pct_chg >= 0 ? "text-red-400" : "text-emerald-400"
                            }`}
                          >
                            {h.pct_chg >= 0 ? "+" : ""}
                            {h.pct_chg.toFixed(2)}%
                          </td>
                          <td className="px-2.5 py-2 text-[11px]">
                            <div className="space-y-1">
                              {(h.sector || h.concepts?.length || h.board_tag) && (
                                <div className="space-y-0.5">
                                  <div className="flex flex-wrap items-center gap-1">
                                    {h.sector && (
                                      <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-amber-300">
                                        {h.sector}
                                      </span>
                                    )}
                                    {h.board_tag && (
                                      <span className="text-red-300">{h.board_tag}</span>
                                    )}
                                  </div>
                                  {h.concepts && h.concepts.length > 0 && (
                                    <div className="text-[10px] text-slate-400">
                                      题材：{h.concepts.join(" · ")}
                                    </div>
                                  )}
                                </div>
                              )}
                              {(() => {
                                const chips = Object.entries(h.evidence ?? {})
                                  .map(([k, v]) => formatEvidenceItem(k, Number(v)))
                                  .filter((txt): txt is string => Boolean(txt));
                                if (chips.length === 0) return null;
                                return (
                                  <div className="flex flex-wrap gap-1 text-[11px] text-slate-300">
                                    {chips.map((txt) => (
                                      <span
                                        key={txt}
                                        className="rounded bg-slate-800/80 px-1.5 py-0.5 text-slate-300"
                                      >
                                        {txt}
                                      </span>
                                    ))}
                                  </div>
                                );
                              })()}
                            </div>
                          </td>
                          <td className="px-2.5 py-2 text-right">
                            <button
                              type="button"
                              onClick={() => void inspectSymbol(h.symbol)}
                              className="mr-1 rounded border border-slate-700 px-2 py-0.5 text-[11px] text-sky-300 hover:bg-slate-800"
                            >
                              K 线
                            </button>
                            {(h.symbol !== activeSymbol || compareSymbols.length > 0) && (
                              <button
                                type="button"
                                onClick={() => {
                                  const inCompare =
                                    compareSymbols.includes(h.symbol) ||
                                    (h.symbol === activeSymbol && compareSymbols.length > 0);
                                  if (inCompare) {
                                    removeCompareSymbol(h.symbol);
                                  } else {
                                    void addCompareSymbol(h.symbol);
                                  }
                                  setTab("chart");
                                }}
                                className={`mr-1 rounded border px-1.5 py-0.5 text-[11px] ${
                                  compareSymbols.includes(h.symbol) ||
                                  (h.symbol === activeSymbol && compareSymbols.length > 0)
                                    ? "border-sky-500/60 bg-sky-500/20 text-sky-200"
                                    : "border-slate-700 text-slate-300 hover:border-sky-500/40"
                                }`}
                              >
                                {compareSymbols.includes(h.symbol) ||
                                (h.symbol === activeSymbol && compareSymbols.length > 0)
                                  ? "对比中"
                                  : "+叠"}
                              </button>
                            )}
                            <button
                              type="button"
                              onClick={() => onDraftPlanForSymbol(h.symbol)}
                              className="rounded border border-amber-600/50 bg-amber-500/10 px-2 py-0.5 text-[11px] text-amber-300 hover:bg-amber-500/20"
                            >
                              起草计划
                            </button>
                          </td>
                        </tr>
                      ));
                    })()}
                  </tbody>
                </table>
              </div>
            </div>
          )}

          {abData && (
            <div className="space-y-3">
              <NavCurveChart
                primaryLabel={abData.a_label}
                primarySeries={abData.a.daily_nav}
                secondaryLabel={abData.b_label}
                secondarySeries={abData.b.daily_nav}
                height={210}
              />
              <div className="grid grid-cols-2 gap-2.5 tabular-nums">
                {[
                  { label: `策略 A · ${abData.a_label}`, data: abData.a, color: "text-amber-300" },
                  { label: `策略 B · ${abData.b_label}`, data: abData.b, color: "text-sky-300" },
                ].map((side) => (
                  <div key={side.label} className="rounded border border-slate-800 bg-[#0b0e14] p-2.5">
                    <div className={`mb-1.5 font-semibold ${side.color}`}>{side.label}</div>
                    <div className="grid grid-cols-2 gap-y-1 text-[11px] text-slate-400">
                      <span>累计收益：</span>
                      <span className="text-right text-slate-200">
                        {side.data.total_return_pct.toFixed(2)}%
                      </span>
                      <span>最大回撤：</span>
                      <span className="text-right text-emerald-300">
                        {side.data.max_drawdown_pct.toFixed(2)}%
                      </span>
                      <span>交易胜率：</span>
                      <span className="text-right text-slate-200">
                        {side.data.win_rate_pct.toFixed(1)}%
                      </span>
                      <span>总成交笔数：</span>
                      <span className="text-right text-slate-200">{side.data.total_trades}</span>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}

          {artifact.kind === "whole_market" && aiPickState && (
            <div className="space-y-2 rounded border border-slate-800 bg-[#0b0e14] p-3">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-emerald-300">
                  全 A 股自然语言筛选任务 #{String(aiPickState.id)}
                </span>
                <span className="rounded bg-slate-800 px-2 py-0.5 text-[11px] text-amber-300">
                  {String(aiPickState.status)}
                </span>
              </div>
              <p className="text-slate-300">{String(aiPickState.message ?? "")}</p>
              {Array.isArray(aiPickState.criteria) && aiPickState.criteria.length > 0 && (
                <ul className="list-disc space-y-0.5 pl-4 text-[11px] text-slate-400">
                  {(aiPickState.criteria as string[]).map((c) => (
                    <li key={c}>{c}</li>
                  ))}
                </ul>
              )}
              {aiPickState.result != null && (
                <pre className="max-h-60 overflow-auto rounded bg-[#111620] p-2 font-mono text-[11px] text-slate-200">
                  {JSON.stringify(aiPickState.result, null, 2)}
                </pre>
              )}
            </div>
          )}
        </>
      )}

      {artifact.skill_draft && (
        <div className="mt-auto rounded-lg border border-amber-500/30 bg-amber-950/15 p-3">
          <div className="mb-2 flex items-center gap-1.5 font-semibold text-amber-300">
            <BookmarkPlus className="h-4 w-4" />
            <span>一键固化为标准 Skill（声明式 JSON DSL · 零 Token 定时跑）</span>
          </div>
          <div className="flex gap-2">
            <input
              value={crystallizeName}
              onChange={(e) => setCrystallizeName(e.target.value)}
              placeholder="输入 Skill 名称"
              className="min-w-0 flex-1 rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1 text-xs text-slate-100"
            />
            <button
              type="button"
              onClick={() => void handleCrystallize()}
              disabled={crystallizing}
              className="shrink-0 rounded bg-amber-500 px-3 py-1 font-medium text-slate-950 hover:bg-amber-400 disabled:opacity-50"
            >
              {crystallizing ? "保存中…" : "固化沉淀"}
            </button>
          </div>
          {crystalMsg && (
            <p className="mt-1.5 flex items-center gap-1 text-[11px] text-emerald-300">
              <CheckCircle2 className="h-3.5 w-3.5" />
              {crystalMsg}
            </p>
          )}
        </div>
      )}
    </div>
  );
}
