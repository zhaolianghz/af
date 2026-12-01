import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { DockviewReact, themeAbyss, type DockviewApi, type DockviewReadyEvent } from "dockview-react";
import {
  Activity,
  Bell,
  ChevronDown,
  ChevronUp,
  LineChart,
  Plus,
  Radio,
  RefreshCw,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type { PageId, SkillEvalResult } from "../../ipc/types";
import { useHarnessStore } from "../../stores/harnessStore";
import { formatPct, quoteReadout, useMarketStore } from "../../stores/marketStore";
import { useTradeStore } from "../../stores/tradeStore";
import {
  TradingChart,
  type CompareSeriesItem,
  type OverlayLine,
} from "../../components/chart/TradingChart";
import { TradePlanCard } from "../../components/trade/TradePlanCard";

const PERIODS: Array<{
  id: "1m" | "5m" | "5d" | "15m" | "60m" | "1d" | "1w";
  label: string;
}> = [
  { id: "1m", label: "1m" },
  { id: "5m", label: "5m" },
  { id: "5d", label: "5日" },
  { id: "15m", label: "15m" },
  { id: "60m", label: "60m" },
  { id: "1d", label: "1d" },
  { id: "1w", label: "1w" },
];

const COMPARE_COLORS = ["#38bdf8", "#a855f7", "#10b981", "#fb7185", "#eab308"];

function WatchlistPanel() {
  const {
    quotes,
    activeSymbol,
    chartPeriod,
    compareSymbols,
    selectSymbol,
    addCompareSymbol,
    removeCompareSymbol,
  } = useMarketStore();
  const {
    watchlistItems,
    accountSummary,
    addWatchlistSymbol,
    removeWatchlistSymbol,
  } = useTradeStore();

  const [newSym, setNewSym] = useState("");
  const [newNote, setNewNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [addError, setAddError] = useState("");
  const [suggestions, setSuggestions] = useState<
    Array<{ symbol: string; name: string; industry?: string }>
  >([]);

  useEffect(() => {
    const q = newSym.trim();
    if (!q) {
      setSuggestions([]);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const res = await ipcInvoke<{
          items?: Array<{ symbol: string; name: string; industry?: string }>;
        }>("desk_search_symbols", { query: q });
        if (!cancelled) {
          setSuggestions(res.items ?? []);
        }
      } catch {
        if (!cancelled) setSuggestions([]);
      }
    }, 100);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [newSym]);

  async function handleAdd(overrideSym?: string) {
    const sym = (overrideSym ?? newSym).trim();
    if (!sym) return;
    setBusy(true);
    setAddError("");
    setSuggestions([]);
    try {
      const resolved = await addWatchlistSymbol(sym, newNote.trim() || undefined);
      setNewSym("");
      setNewNote("");
      await selectSymbol(resolved, chartPeriod);
    } catch (e) {
      setAddError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex h-full flex-col overflow-hidden bg-[#111620] text-xs">
      <div className="border-b border-slate-800 p-2.5">
        <div className="mb-1.5 flex items-center justify-between text-[11px] font-semibold text-slate-300">
          <span>自选观察池 ({watchlistItems.length})</span>
          <span className="text-[10px] text-slate-500">点击切换 K 线</span>
        </div>
        <div className="relative flex gap-1.5">
          <input
            value={newSym}
            onChange={(e) => {
              setNewSym(e.target.value);
              setAddError("");
            }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter") {
                e.preventDefault();
                void handleAdd(suggestions[0]?.symbol);
              } else if (e.key === "Escape") {
                setSuggestions([]);
              }
            }}
            placeholder="名称或代码，如 四川长虹 / 600839"
            className="min-w-0 flex-1 rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-[11px] text-slate-100 placeholder:text-slate-600 focus:border-amber-500 focus:outline-none"
          />
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleAdd()}
            title="加入观察池"
            className="rounded bg-amber-500/90 px-2 py-1 text-slate-950 hover:bg-amber-400 disabled:opacity-50"
          >
            <Plus className="h-3.5 w-3.5" />
          </button>
          {suggestions.length > 0 && (
            <div className="absolute top-full right-0 left-0 z-30 mt-1 max-h-52 overflow-y-auto rounded-lg border border-slate-700 bg-[#0d121b] p-1 shadow-xl">
              {suggestions.map((s) => (
                <button
                  key={s.symbol}
                  type="button"
                  onMouseDown={(e) => {
                    e.preventDefault();
                    void handleAdd(s.symbol);
                  }}
                  className="flex w-full items-center justify-between rounded px-2 py-1 text-left text-[11px] text-slate-200 hover:bg-amber-500/15"
                >
                  <span className="truncate font-medium">
                    {s.symbol} {s.name}
                  </span>
                  {s.industry && (
                    <span className="ml-2 shrink-0 text-[10px] text-slate-500">{s.industry}</span>
                  )}
                </button>
              ))}
            </div>
          )}
        </div>
        {addError && <div className="mt-1 text-[10px] text-red-400">{addError}</div>}
      </div>

      <div className="flex-1 overflow-y-auto divide-y divide-slate-800/70">
        {watchlistItems.map((item) => {
          const q = quotes[item.symbol];
          const isActive = item.symbol === activeSymbol;
          const readout = quoteReadout(item.symbol, q);
          return (
            <div
              key={item.symbol}
              onClick={() => void selectSymbol(item.symbol)}
              className={`group flex cursor-pointer items-center justify-between px-2.5 py-2 transition ${
                isActive ? "bg-amber-500/10 border-l-2 border-l-amber-400" : "hover:bg-slate-800/40"
              }`}
            >
              <div className="min-w-0">
                <div className="flex items-center gap-1.5">
                  <span className="font-semibold text-slate-100">{item.symbol}</span>
                  {q?.name && (
                    <span className="truncate text-[11px] text-slate-400">{q.name}</span>
                  )}
                </div>
                <div className="mt-0.5 flex items-center gap-2 text-[10px] text-slate-500 tabular-nums">
                  <span>{readout?.label ?? "暂无行情"}</span>
                  {q?.volume_ratio != null && <span>量比 {q.volume_ratio.toFixed(2)}</span>}
                  {item.note && <span className="truncate max-w-[95px]">{item.note}</span>}
                </div>
              </div>

              <div className="flex items-center gap-2 text-right tabular-nums">
                <div>
                  <div className="font-medium text-slate-100">
                    {readout ? `¥${readout.price.toFixed(2)}` : "—"}
                  </div>
                  <div
                    className={`text-[11px] font-medium ${
                      (readout?.pct ?? 0) >= 0 ? "text-red-400" : "text-emerald-400"
                    }`}
                  >
                    {formatPct(readout?.pct ?? null)}
                  </div>
                </div>
                <div className="flex items-center gap-1">
                  {(!isActive || compareSymbols.length > 0) && (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        const inCompare =
                          compareSymbols.includes(item.symbol) ||
                          (isActive && compareSymbols.length > 0);
                        if (inCompare) {
                          removeCompareSymbol(item.symbol);
                        } else {
                          void addCompareSymbol(item.symbol);
                        }
                      }}
                      title={
                        compareSymbols.includes(item.symbol) ||
                        (isActive && compareSymbols.length > 0)
                          ? "移出同图对比"
                          : "叠加到当前图表对比"
                      }
                      className={`rounded border px-1.5 py-0.5 text-[10px] transition ${
                        compareSymbols.includes(item.symbol) ||
                        (isActive && compareSymbols.length > 0)
                          ? "border-sky-500/60 bg-sky-500/20 text-sky-300"
                          : "border-slate-700 text-slate-400 opacity-0 group-hover:opacity-100 hover:border-sky-500/50 hover:text-sky-300"
                      }`}
                    >
                      {compareSymbols.includes(item.symbol) ||
                      (isActive && compareSymbols.length > 0)
                        ? "对比中"
                        : "+叠"}
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      void removeWatchlistSymbol(item.symbol);
                    }}
                    title="移出自选"
                    className="opacity-0 group-hover:opacity-100 rounded p-1 text-slate-500 hover:bg-slate-800 hover:text-red-400"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              </div>
            </div>
          );
        })}
      </div>

      {accountSummary && accountSummary.positions.length > 0 && (
        <div className="border-t border-slate-800 bg-[#0d121b] p-2.5">
          <div className="mb-1.5 text-[11px] font-semibold text-slate-400">当前持仓</div>
          <div className="space-y-1">
            {accountSummary.positions.map((pos) => (
              <button
                key={pos.symbol}
                type="button"
                onClick={() => void selectSymbol(pos.symbol)}
                className="flex w-full items-center justify-between rounded bg-[#111620] px-2 py-1 text-left text-[11px] tabular-nums hover:bg-slate-800"
              >
                <span className="text-slate-200">{pos.symbol}</span>
                <span className="text-slate-400">{pos.total_qty}股</span>
                <span className={pos.pnl_ratio >= 0 ? "text-red-400" : "text-emerald-400"}>
                  {pos.pnl_ratio >= 0 ? "+" : ""}
                  {(pos.pnl_ratio * 100).toFixed(1)}%
                </span>
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

function ChartPanel() {
  const {
    quotes,
    activeSymbol,
    chartPeriod,
    chart,
    chartLoading,
    compareSymbols,
    compareCharts,
    setPeriod,
    selectSymbol,
    addCompareSymbol,
    removeCompareSymbol,
    clearCompareSymbols,
    clearActiveChart,
  } = useMarketStore();
  const { watchlistItems, plans, alerts, activeEntity, activeAccountId, savePlan } = useTradeStore();
  const { skills } = useHarnessStore();

  const [bottomTab, setBottomTab] = useState<"plans" | "entity" | "alerts">("plans");
  const [skillSignals, setSkillSignals] = useState<Array<{ id: string; name: string; hit: boolean }>>(
    [],
  );
  const [checkingSkills, setCheckingSkills] = useState(false);
  const [showComparePicker, setShowComparePicker] = useState(false);
  const [compareQuery, setCompareQuery] = useState("");
  const [compareHits, setCompareHits] = useState<
    Array<{ symbol: string; name: string; industry?: string }>
  >([]);

  useEffect(() => {
    if (!showComparePicker) {
      setCompareHits([]);
      return;
    }
    const q = compareQuery.trim();
    if (!q) {
      setCompareHits([]);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const res = await ipcInvoke<{
          items?: Array<{ symbol: string; name: string; industry?: string }>;
        }>("desk_search_symbols", { query: q });
        if (!cancelled) {
          setCompareHits(res.items ?? []);
        }
      } catch {
        if (!cancelled) setCompareHits([]);
      }
    }, 100);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [showComparePicker, compareQuery]);

  const compareSeries = useMemo<CompareSeriesItem[]>(
    () =>
      compareSymbols
        .map((sym, idx) => {
          const ch = compareCharts[sym];
          if (!ch || ch.candles.length === 0) return null;
          return {
            symbol: ch.symbol,
            name: ch.name || ch.symbol,
            color: COMPARE_COLORS[idx % COMPARE_COLORS.length],
            candles: ch.candles,
          };
        })
        .filter((x): x is CompareSeriesItem => x !== null),
    [compareSymbols, compareCharts],
  );

  const symbolPlans = useMemo(
    () => plans.filter((p) =>
      p.account_id === activeAccountId && p.symbol === activeSymbol && p.status === "active"
    ),
    [plans, activeAccountId, activeSymbol],
  );

  const overlays = useMemo<OverlayLine[]>(() => {
    if (!chart) return [];
    const res: OverlayLine[] = [];
    if (chart.high_20d) {
      res.push({
        id: "high20",
        label: "20日高点",
        price: chart.high_20d,
        color: "#f59e0b",
      });
    }
    if (chart.low_20d) {
      res.push({
        id: "low20",
        label: "20日低点",
        price: chart.low_20d,
        color: "#64748b",
      });
    }
    return res;
  }, [chart]);

  async function scanMultiStrategy() {
    if (!activeSymbol || skills.length === 0) return;
    setCheckingSkills(true);
    try {
      const targetSkills = skills.filter((s) => s.status === "installed").slice(0, 4);
      const checked = await Promise.all(
        targetSkills.map(async (s) => {
          try {
            const res = await ipcInvoke<SkillEvalResult>("skills_run", {
              skillId: s.id,
              paramOverrides: null,
              targetDate: null,
              symbols: [activeSymbol],
            });
            return { id: s.id, name: s.name, hit: res.hits.length > 0 };
          } catch {
            return { id: s.id, name: s.name, hit: false };
          }
        }),
      );
      setSkillSignals(checked);
    } finally {
      setCheckingSkills(false);
    }
  }

  useEffect(() => {
    setSkillSignals([]);
  }, [activeSymbol]);

  const readout = quoteReadout(activeSymbol, quotes[activeSymbol], chart);
  const priceLabel = readout ? `¥${readout.price.toFixed(2)} (${formatPct(readout.pct)}) · ${readout.label}` : "暂无行情";

  return (
    <div className="flex h-full flex-col overflow-hidden bg-[#0d121b] text-xs">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800 bg-[#111620] px-3 py-2">
        {compareSymbols.length > 0 ? (
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-sm font-bold text-slate-100">
              多股走势对比 ({compareSymbols.length + 1}只)
            </span>
            <span className="max-w-md truncate text-xs text-slate-400">
              {[
                chart?.name || activeSymbol,
                ...compareSymbols.map((sym) => compareCharts[sym]?.name || sym),
              ].join(" · ")}
            </span>
            <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[11px] text-amber-300">
              {chartPeriod === "5d" ? "5日" : chartPeriod} 相对涨跌幅
            </span>
          </div>
        ) : !activeSymbol ? (
          <div className="text-xs font-medium text-slate-400">
            暂无显示标的 · 请在左侧自选观察池搜索并添加股票
          </div>
        ) : (
          <div className="flex items-center gap-3 tabular-nums">
            <div>
              <span className="text-sm font-bold text-slate-100">{activeSymbol}</span>
              <span className="ml-2 text-xs text-slate-400">{chart?.name ?? ""}</span>
            </div>
            <span
              className={`text-sm font-bold ${(readout?.pct ?? 0) >= 0 ? "text-red-400" : "text-emerald-400"}`}
            >
              {priceLabel}
            </span>
            {chart?.atr14 != null && (
              <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[11px] text-slate-300">
                ATR14 ¥{chart.atr14.toFixed(2)}
              </span>
            )}
          </div>
        )}

        <div className="relative flex items-center gap-2">
          <button
            type="button"
            onClick={() => setShowComparePicker((v) => !v)}
            className={`flex items-center gap-1 rounded border px-2 py-1 text-[11px] ${
              compareSymbols.length > 0 || showComparePicker
                ? "border-amber-500/60 bg-amber-500/15 text-amber-300"
                : "border-slate-700 bg-slate-800/60 text-slate-300 hover:border-amber-500/40"
            }`}
          >
            <LineChart className="h-3 w-3" />
            {compareSymbols.length > 0 ? `同图对比 (${compareSymbols.length + 1}只)` : "+ 叠加对比"}
          </button>

          {showComparePicker && (
            <div className="absolute top-full right-0 z-30 mt-1.5 w-64 rounded-xl border border-slate-700 bg-[#0d121b] p-2.5 shadow-2xl">
              <div className="mb-2 flex items-center justify-between text-[11px] font-medium text-slate-300">
                <span>同图叠加多只股票</span>
                <button
                  type="button"
                  onClick={() => setShowComparePicker(false)}
                  className="rounded p-0.5 text-slate-500 hover:text-slate-200"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
              <input
                value={compareQuery}
                onChange={(e) => setCompareQuery(e.target.value)}
                placeholder="搜名称或代码叠加，如 300308"
                className="mb-2 w-full rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-[11px] text-slate-100 placeholder:text-slate-600 focus:border-amber-500 focus:outline-none"
              />
              <div className="max-h-48 space-y-1 overflow-y-auto">
                {(compareQuery.trim()
                  ? compareHits.filter((h) => h.symbol !== activeSymbol)
                  : watchlistItems
                      .filter((w) => w.symbol !== activeSymbol)
                      .map((w) => ({
                        symbol: w.symbol,
                        name: compareCharts[w.symbol]?.name || w.symbol,
                        industry: "",
                      }))
                ).map((item) => {
                  const selected = compareSymbols.includes(item.symbol);
                  return (
                    <button
                      key={item.symbol}
                      type="button"
                      onClick={() => {
                        if (selected) {
                          removeCompareSymbol(item.symbol);
                        } else {
                          void addCompareSymbol(item.symbol);
                        }
                      }}
                      className={`flex w-full items-center justify-between rounded px-2 py-1 text-left text-[11px] ${
                        selected
                          ? "bg-amber-500/15 text-amber-200"
                          : "text-slate-300 hover:bg-slate-800"
                      }`}
                    >
                      <span className="truncate">
                        {item.symbol} {item.name !== item.symbol ? item.name : ""}
                      </span>
                      <span className="ml-2 shrink-0 text-[10px]">
                        {selected ? "已叠加 ✓" : "+ 叠加"}
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>
          )}

          <button
            type="button"
            disabled={checkingSkills}
            onClick={() => void scanMultiStrategy()}
            className="flex items-center gap-1 rounded border border-sky-500/40 bg-sky-500/10 px-2 py-1 text-[11px] text-sky-300 hover:bg-sky-500/20 disabled:opacity-50"
          >
            <Sparkles className="h-3 w-3" />
            {checkingSkills ? "检测策略共振…" : "多策略信号叠加"}
          </button>

          <div className="flex rounded border border-slate-800 bg-[#0b0e14] p-0.5">
            {PERIODS.map((p) => (
              <button
                key={p.id}
                type="button"
                onClick={() => void setPeriod(p.id)}
                className={`rounded px-2 py-0.5 text-[11px] ${
                  chartPeriod === p.id
                    ? "bg-amber-500 font-semibold text-slate-950"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                {p.label}
              </button>
            ))}
          </div>
        </div>
      </div>

      {skillSignals.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5 border-b border-slate-800/80 bg-[#0f141e] px-3 py-1.5 text-[11px]">
          <span className="text-slate-500">策略叠加检测：</span>
          {skillSignals.map((sig) => (
            <span
              key={sig.id}
              className={`rounded-full border px-2 py-0.5 ${
                sig.hit
                  ? "border-red-500/60 bg-red-500/15 text-red-300"
                  : "border-slate-700 bg-slate-800/50 text-slate-500"
              }`}
            >
              {sig.name}：{sig.hit ? "命中触发" : "未触发"}
            </span>
          ))}
        </div>
      )}

      {compareSymbols.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800/80 bg-[#0f141e] px-3 py-1.5 text-[11px]">
          <div className="flex flex-wrap items-center gap-2">
            <span className="flex items-center gap-1.5 rounded bg-slate-800/80 px-2 py-0.5 text-slate-200">
              <span className="h-2 w-2 rounded-full bg-red-500" />
              <span>
                {activeSymbol} {chart?.name ?? ""}
              </span>
              <span className="text-slate-400">
                {priceLabel}
              </span>
              <button
                type="button"
                onClick={() => removeCompareSymbol(activeSymbol)}
                className="rounded p-0.5 text-slate-400 hover:bg-slate-700 hover:text-slate-100"
                title="移除该对比标的"
              >
                <X className="h-3 w-3" />
              </button>
            </span>
            {compareSymbols.map((sym, idx) => {
              const ch = compareCharts[sym];
              const compare = quoteReadout(sym, quotes[sym], ch);
              const col = COMPARE_COLORS[idx % COMPARE_COLORS.length];
              return (
                <span
                  key={sym}
                  className="flex items-center gap-1.5 rounded bg-slate-800/80 px-2 py-0.5 text-slate-200"
                >
                  <span className="h-2 w-2 rounded-full" style={{ backgroundColor: col }} />
                  <span>
                    {sym} {ch?.name && ch.name !== sym ? ch.name : ""}
                  </span>
                  <span className="text-slate-400">
                    {compare ? `¥${compare.price.toFixed(2)} (${formatPct(compare.pct)}) · ${compare.label}` : "暂无行情"}
                  </span>
                  <button
                    type="button"
                    onClick={() => removeCompareSymbol(sym)}
                    className="rounded p-0.5 text-slate-400 hover:bg-slate-700 hover:text-slate-100"
                    title="移除该对比标的"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </span>
              );
            })}
          </div>
          <div className="flex items-center gap-2 text-[10px] text-slate-400">
            <span>起点归一化涨跌幅对比</span>
            <button
              type="button"
              onClick={clearCompareSymbols}
              className="rounded border border-slate-700 px-1.5 py-0.5 text-slate-300 hover:border-amber-500/50 hover:text-amber-300"
            >
              还原单股 K 线
            </button>
            <button
              type="button"
              onClick={clearActiveChart}
              className="rounded border border-slate-700 px-1.5 py-0.5 text-slate-400 hover:border-red-500/50 hover:text-red-300"
            >
              清空图表
            </button>
          </div>
        </div>
      )}

      <div className="relative flex-1 min-h-[260px] p-2">
        {chartLoading && (
          <div className="absolute right-4 top-4 z-10 rounded bg-slate-900/90 px-2 py-1 text-[11px] text-amber-300">
            加载 K 线中…
          </div>
        )}
        {!activeSymbol && compareSeries.length === 0 ? (
          <div className="flex h-[350px] items-center justify-center rounded border border-dashed border-slate-800 bg-[#0b0e14] text-xs text-slate-500">
            自选观察池为空，添加股票或从「选股 Harness / 行业板块」点选标的后将在此展示 K 线与对比曲线
          </div>
        ) : !chart?.candles.length && compareSeries.length === 0 ? (
          <div className="flex h-[350px] items-center justify-center text-xs text-slate-500">
            {chartLoading ? "正在加载行情…" : "暂无该周期的 K 线数据"}
          </div>
        ) : (
          <TradingChart
            candles={chart?.candles ?? []}
            period={chart?.period ?? chartPeriod}
            primaryLabel={chart?.name || activeSymbol}
            activePlans={symbolPlans}
            overlays={overlays}
            compareSeries={compareSeries}
            height={350}
          />
        )}
      </div>

      <div className="border-t border-slate-800 bg-[#111620]">
        <div className="flex items-center gap-3 border-b border-slate-800/80 px-3 py-1.5 text-[11px]">
          {[
            { id: "plans" as const, label: `交易计划 (${plans.length})` },
            { id: "entity" as const, label: "标的研究档案" },
            { id: "alerts" as const, label: `盯盘事件 (${alerts.length})` },
          ].map((t) => (
            <button
              key={t.id}
              type="button"
              onClick={() => setBottomTab(t.id)}
              className={`rounded px-2 py-0.5 ${
                bottomTab === t.id
                  ? "bg-slate-800 font-medium text-amber-300"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              {t.label}
            </button>
          ))}
        </div>

        <div className="max-h-36 overflow-y-auto p-2.5">
          {bottomTab === "plans" && (
            <div className="space-y-1.5 tabular-nums">
              {plans.length === 0 ? (
                <p className="text-slate-500">暂无计划，可在右侧交易计划面板起草并激活预警线。</p>
              ) : (
                plans.map((p) => (
                  <div
                    key={p.id}
                    className="flex items-center justify-between rounded border border-slate-800 bg-[#0b0e14] px-2.5 py-1.5"
                  >
                    <button
                      type="button"
                      onClick={() => void selectSymbol(p.symbol)}
                      className="text-left hover:text-amber-300"
                    >
                      <span className="font-semibold text-slate-200">{p.symbol}</span>
                      <span className="ml-2 text-slate-400">
                        买入 ¥{p.entry_low.toFixed(2)}~{p.entry_high.toFixed(2)} · 止损 ¥
                        {p.stop_loss.toFixed(2)} · {p.planned_qty}股
                      </span>
                    </button>
                    <div className="flex items-center gap-2">
                      <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-amber-300">
                        {p.status}
                      </span>
                      {p.status === "active" && (
                        <button
                          type="button"
                          onClick={() => void savePlan({ ...p, status: "invalidated" })}
                          className="text-[10px] text-slate-500 hover:text-red-400"
                        >
                          作废
                        </button>
                      )}
                    </div>
                  </div>
                ))
              )}
            </div>
          )}

          {bottomTab === "entity" && (
            <div className="space-y-1 text-[11px] text-slate-300">
              {activeEntity ? (
                <>
                  <div className="font-semibold text-amber-300">
                    {activeEntity.symbol} · {activeEntity.name} ({activeEntity.sector ?? "未分类"})
                  </div>
                  {activeEntity.business_logic && <p>逻辑：{activeEntity.business_logic}</p>}
                  {activeEntity.catalysts && <p>催化：{activeEntity.catalysts}</p>}
                  {activeEntity.historical_lessons.length > 0 && (
                    <p className="text-slate-400">
                      历史教训：{activeEntity.historical_lessons.join("；")}
                    </p>
                  )}
                </>
              ) : (
                <p className="text-slate-500">当前标的尚未沉淀语义档案，可在「复盘与记忆」补充。</p>
              )}
            </div>
          )}

          {bottomTab === "alerts" && (
            <div className="space-y-1 tabular-nums">
              {alerts.length === 0 ? (
                <p className="text-slate-500">暂无预警触发记录。</p>
              ) : (
                alerts.slice(0, 10).map((a) => (
                  <div
                    key={`${a.id}-${a.triggered_at}`}
                    className="flex items-center justify-between rounded bg-[#0b0e14] px-2.5 py-1 text-[11px]"
                  >
                    <span className="text-amber-300">
                      {a.symbol} · {a.message}
                    </span>
                    <span className="text-slate-500">{a.triggered_at.slice(11, 19)}</span>
                  </div>
                ))
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function RightPanel() {
  const { activeSymbol, chart, quotes } = useMarketStore();
  const { watcherCards, loadPortfolio } = useTradeStore();

  const latestPrice = quoteReadout(activeSymbol, quotes[activeSymbol], chart)?.price ?? 0;
  const [simPrice, setSimPrice] = useState("");
  const [simBusy, setSimBusy] = useState(false);
  const [simNote, setSimNote] = useState("");

  useEffect(() => {
    setSimPrice(latestPrice > 0 ? (latestPrice * 1.035).toFixed(2) : "");
  }, [activeSymbol, latestPrice]);

  async function triggerTick() {
    const p = Number(simPrice);
    if (!Number.isFinite(p) || p <= 0) return;
    setSimBusy(true);
    setSimNote("");
    try {
      const res = await ipcInvoke<{ triggered_count: number }>("desk_simulate_tick", {
        symbol: activeSymbol,
        price: p,
      });
      setSimNote(
        res.triggered_count > 0
          ? `触发 ${res.triggered_count} 条规则，已唤醒 Watcher 异动归因`
          : `模拟报价 ¥${p.toFixed(2)}，当前无匹配价位报警`,
      );
    } catch (e) {
      setSimNote(e instanceof Error ? e.message : String(e));
    } finally {
      setSimBusy(false);
    }
  }

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto bg-[#0d121b] p-2.5 text-xs">
      <TradePlanCard
        symbol={activeSymbol}
        latestPrice={latestPrice}
        onPlanActivated={() => {
          void loadPortfolio();
        }}
      />

      <div className="rounded-lg border border-slate-800 bg-[#111620] p-3">
        <div className="mb-2 flex items-center justify-between">
          <span className="flex items-center gap-1.5 font-semibold text-slate-100">
            <Radio className="h-3.5 w-3.5 text-amber-400" />
            Watcher 异动哨兵 (去抖防洪)
          </span>
          <span className="text-[10px] text-slate-500">fast 模型</span>
        </div>

        <div className="mb-2.5 flex items-center gap-1.5">
          <input
            type="number"
            step="0.01"
            value={simPrice}
            onChange={(e) => setSimPrice(e.target.value)}
            className="w-24 rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100 tabular-nums"
          />
          <button
            type="button"
            disabled={simBusy}
            onClick={() => void triggerTick()}
            className="flex-1 rounded border border-amber-500/40 bg-amber-500/15 py-1 text-[11px] font-medium text-amber-300 hover:bg-amber-500/25 disabled:opacity-50"
          >
            {simBusy ? "推流中…" : "模拟行情 Tick 检测"}
          </button>
        </div>
        {simNote && <p className="mb-2 text-[11px] text-sky-300">{simNote}</p>}

        <div className="space-y-2">
          {watcherCards.length === 0 ? (
            <div className="rounded border border-dashed border-slate-800 p-3 text-center text-[11px] text-slate-500">
              <Bell className="mx-auto mb-1 h-4 w-4 text-slate-600" />
              价格触发预警规则后，此处实时推送 AI 异动归因与证据卡片。
            </div>
          ) : (
            watcherCards.map((c, idx) => (
              <div
                key={`${c.symbol}-${c.trigger_price}-${idx}`}
                className="rounded border border-amber-500/30 bg-[#0b0e14] p-2.5"
              >
                <div className="mb-1 flex items-center justify-between tabular-nums">
                  <span className="font-semibold text-amber-300">
                    {c.symbol} · {c.rule_type}
                  </span>
                  <span className="text-red-400">¥{c.trigger_price.toFixed(2)}</span>
                </div>
                <p className="text-[11px] leading-relaxed text-slate-300">{c.attribution}</p>
                {c.jev_decision && (
                  <div className="mt-1.5 flex flex-wrap gap-1.5 text-[10px]">
                    <span className="rounded bg-sky-500/15 px-1.5 py-0.5 text-sky-300">
                      {c.jev_decision.action_bias_label}
                    </span>
                    <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-amber-300">
                      {c.jev_decision.risk_severity_label}
                    </span>
                    <span className="rounded bg-slate-800 px-1.5 py-0.5 text-slate-300 tabular-nums">
                      置信度 {(c.jev_decision.confidence * 100).toFixed(0)}% ·{" "}
                      {c.jev_decision.latency_ms}ms
                    </span>
                    {c.jev_decision.escalated_to_llm && (
                      <span className="rounded bg-purple-500/15 px-1.5 py-0.5 text-purple-300">
                        已升级大模型
                      </span>
                    )}
                  </div>
                )}
                <div className="mt-1.5 flex items-center justify-between text-[10px] text-slate-500">
                  <span>model: {c.model_used}</span>
                  <span>证据: {c.evidence_ids.join(", ")}</span>
                </div>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}

const DOCKVIEW_COMPONENTS = {
  watchlist: WatchlistPanel,
  chart: ChartPanel,
  right: RightPanel,
};

function LiveSectorMomentum() {
  const { sectorSnapshot: snapshot, sectorLoading, sectorError, refreshSectorMomentum, sessionActive, selectSymbol } = useMarketStore();
  useEffect(() => {
    void refreshSectorMomentum();
    if (!sessionActive) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refreshSectorMomentum();
    }, 60_000);
    return () => window.clearInterval(timer);
  }, [refreshSectorMomentum, sessionActive]);

  return (
    <section aria-label="新浪大类行业榜" aria-busy={sectorLoading}>
      <div className="mb-2 flex flex-wrap items-center justify-between gap-2 text-[11px] text-slate-400">
        <span>
          新浪财经 · 行业平均涨跌幅
          {snapshot && ` · 截至 ${snapshot.as_of.slice(0, 19).replace("T", " ")}（北京时间） · 覆盖 ${snapshot.covered}/${snapshot.total} 个行业`}
        </span>
        <button type="button" disabled={sectorLoading} onClick={() => void refreshSectorMomentum()}
          className="rounded border border-slate-700 px-2 py-0.5 hover:text-amber-300 disabled:opacity-50">
          {sectorLoading ? "刷新中…" : "刷新排行"}
        </button>
      </div>
      {sectorError && <p role="status" className="mb-2 text-[11px] text-amber-300">
        {snapshot ? "刷新失败，显示上次行情" : "暂未取得行业行情"} · {sectorError}
      </p>}
      {!snapshot && !sectorError && <p className="text-[11px] text-slate-400">正在读取行业行情…</p>}
      {snapshot && <>
        <p className="mb-2 text-[10px] text-slate-400">按新浪大类行业当日平均涨跌幅取领涨、领跌各前三。近 5 日为行业日涨跌幅复合收益。</p>
        {snapshot.rows.length === 0 && <p className="text-[11px] text-slate-400">本期有报价的行业全部持平。</p>}
        <div className="grid grid-cols-1 gap-2 md:grid-cols-3">
          {snapshot.rows.map((row) => {
            const gain = row.change_pct > 0;
            const leader = row.members?.leader;
            return (
              <article key={row.code} className="rounded border border-slate-800 bg-[#0b0e14] p-2 text-[11px]">
                <div className="flex justify-between gap-2 font-semibold">
                  <span>{row.name}</span>
                  <span className={gain ? "text-red-400" : "text-emerald-400"}>{gain ? "领涨" : "领跌"} {formatPct(row.change_pct)}</span>
                </div>
                <p className="mt-1 text-slate-300">近 5 日 {formatPct(row.five_day_pct)}</p>
                <p className="mt-1 text-slate-400">{row.members
                  ? `上涨 ${row.members.advancers} · 下跌 ${row.members.decliners} · 有效成交 ${row.members.traded}/${row.members.listed} 家`
                  : "成分股明细暂缺"}</p>
                {leader && <button type="button" onClick={() => void selectSymbol(leader.symbol)}
                  className="mt-1.5 rounded bg-slate-800 px-2 py-0.5 text-sky-300 hover:bg-slate-700">
                  {gain ? "领涨股" : "领跌股"} {leader.name}（{leader.symbol}） {formatPct(leader.change_pct)}
                </button>}
              </article>
            );
          })}
        </div>
      </>}
    </section>
  );
}

interface DeskViewProps {
  onNavigate: (page: PageId) => void;
}

export function DeskView({ onNavigate }: DeskViewProps) {
  const {
    macroIndices,
    sectors,
    rumors,
    offlineDemoMode,
    sessionName,
    sessionDesc,
    sessionActive,
    activeSymbol,
    selectSymbol,
    refreshMacroIndices,
    refreshWatchlistQuotes,
    refreshActiveChartSilent,
  } = useMarketStore();

  const [phase, setPhase] = useState<"auto" | "pre" | "intra" | "post">("auto");
  const [macroTab, setMacroTab] = useState<"ALL" | "CN_A" | "HK" | "US" | "APAC" | "CRYPTO">("ALL");
  const [refreshingMacro, setRefreshingMacro] = useState(false);
  const [showContextDrawer, setShowContextDrawer] = useState(false);
  const [contextTab, setContextTab] = useState<"sectors" | "rumors">("sectors");
  const apiRef = useRef<DockviewApi | null>(null);

  useEffect(() => {
    void refreshWatchlistQuotes();
    if (!sessionActive || !activeSymbol) return;
    const timer = window.setInterval(() => {
      void refreshActiveChartSilent();
    }, 15_000);
    return () => window.clearInterval(timer);
  }, [sessionActive, activeSymbol, refreshWatchlistQuotes, refreshActiveChartSilent]);

  async function handleRefreshMacro() {
    setRefreshingMacro(true);
    try {
      await Promise.all([
        refreshMacroIndices(),
        refreshWatchlistQuotes(),
        refreshActiveChartSilent(),
      ]);
    } finally {
      setRefreshingMacro(false);
    }
  }

  const visibleMacroIndices = useMemo(
    () =>
      macroTab === "ALL"
        ? macroIndices
        : macroIndices.filter((m) => m.category === macroTab),
    [macroIndices, macroTab],
  );

  const effectivePhase =
    phase === "auto"
      ? sessionName.includes("Pre")
        ? "pre"
        : sessionName.includes("Closed")
          ? "post"
          : "intra"
      : phase;

  const onReady = useCallback((event: DockviewReadyEvent) => {
    apiRef.current = event.api;
    const chartPanel = event.api.addPanel({
      id: "desk-chart",
      component: "chart",
      title: "K线与计划叠加",
    });
    event.api.addPanel({
      id: "desk-watchlist",
      component: "watchlist",
      title: "自选观察池",
      position: { referencePanel: chartPanel, direction: "left" },
      initialWidth: 260,
    });
    event.api.addPanel({
      id: "desk-right",
      component: "right",
      title: "计划定仓 & Watcher",
      position: { referencePanel: chartPanel, direction: "right" },
      initialWidth: 330,
    });
    chartPanel.api.setActive();
  }, []);

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {/* Phase bar & compact macro indices */}
      <div className="border-b border-slate-800 bg-[#0e131c] px-3 py-1.5 text-xs">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5">
            <Activity className="h-3.5 w-3.5 text-amber-400" />
            <span className="font-medium text-slate-300">{sessionDesc}</span>
            <div className="ml-2 flex rounded border border-slate-800 bg-[#0b0e14] p-0.5 text-[11px]">
              {(
                [
                  { id: "auto", label: "自动时段" },
                  { id: "pre", label: "盘前准备" },
                  { id: "intra", label: "盘中盯盘" },
                  { id: "post", label: "盘后复盘" },
                ] as const
              ).map((item) => (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setPhase(item.id)}
                  className={`rounded px-2 py-0.5 ${
                    phase === item.id
                      ? "bg-amber-500 font-semibold text-slate-950"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {item.label}
                </button>
              ))}
            </div>
            {effectivePhase === "post" && (
              <button
                type="button"
                onClick={() => onNavigate("review")}
                className="ml-2 rounded border border-amber-500/40 bg-amber-500/10 px-2 py-0.5 text-[11px] text-amber-300 hover:bg-amber-500/20"
              >
                进入盘后复盘 →
              </button>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {(
              [
                { id: "ALL", label: `全部 (${macroIndices.length})` },
                { id: "CN_A", label: "A股" },
                { id: "HK", label: "港股" },
                { id: "US", label: "美股" },
                { id: "APAC", label: "亚太" },
                { id: "CRYPTO", label: "币圈 24/7" },
              ] as const
            ).map((tab) => (
              <button
                key={tab.id}
                type="button"
                onClick={() => setMacroTab(tab.id)}
                className={`rounded-full border px-2 py-0.5 text-[11px] transition ${
                  macroTab === tab.id
                    ? "border-amber-500/60 bg-amber-500/15 font-medium text-amber-300"
                    : "border-slate-800 bg-[#0b0e14] text-slate-400 hover:text-slate-200"
                }`}
              >
                {tab.label}
              </button>
            ))}
            <button
              type="button"
              onClick={() => void handleRefreshMacro()}
              disabled={refreshingMacro}
              title="刷新全球指数与加密资产报价"
              className="rounded border border-slate-700 bg-slate-800/70 p-1 text-slate-300 hover:text-amber-300 disabled:opacity-50"
            >
              <RefreshCw className={`h-3 w-3 ${refreshingMacro ? "animate-spin" : ""}`} />
            </button>
            <button
              type="button"
              onClick={() => setShowContextDrawer((v) => !v)}
              className="flex items-center gap-1 rounded border border-slate-700 bg-slate-800/70 px-2 py-0.5 text-[11px] text-slate-300 hover:text-amber-300"
            >
              板块动量 & 舆情
              {showContextDrawer ? (
                <ChevronUp className="h-3 w-3" />
              ) : (
                <ChevronDown className="h-3 w-3" />
              )}
            </button>
          </div>
        </div>

        {visibleMacroIndices.length === 0 && <p className="mt-1.5 text-slate-500">暂无指数行情</p>}
        {visibleMacroIndices.length > 0 && (
          <div className="mt-1.5 flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-slate-800/70 pt-1.5 tabular-nums">
            {visibleMacroIndices.map((idx) => (
              <div
                key={idx.symbol}
                title={[`${idx.name} (${idx.symbol})`, idx.session_desc,
                  idx.source ? `${idx.source}快照 · 获取于 ${new Date(idx.fetched_at!).toLocaleString("zh-CN")}` : "暂无行情",
                  idx.high != null && `最高 ${idx.high.toFixed(2)}`,
                  idx.low != null && `最低 ${idx.low.toFixed(2)}`,
                  idx.volume_desc && `成交 ${idx.volume_desc}`].filter(Boolean).join(" · ")}
                className="flex items-center gap-1.5 text-[11px]"
              >
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    idx.price != null && idx.is_active ? "bg-emerald-400" : "bg-slate-600"
                  }`}
                />
                <span className={idx.is_crypto ? "font-medium text-amber-300" : "text-slate-400"}>
                  {idx.name}
                </span>
                <span className="font-semibold text-slate-200">
                  {idx.price == null ? "暂无行情" : `${idx.is_crypto || idx.currency_symbol !== "¥" ? idx.currency_symbol : ""}${idx.price.toFixed(2)}`}
                </span>
                {idx.pct_chg != null && <span className={idx.pct_chg >= 0 ? "text-red-400" : "text-emerald-400"}>
                  {formatPct(idx.pct_chg)}
                </span>}
              </div>
            ))}
          </div>
        )}

        {showContextDrawer && (
          <div className="mt-2 rounded-lg border border-slate-800 bg-[#111620] p-2.5">
            <div className="mb-2 flex flex-wrap items-center justify-between gap-2 text-[11px]">
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => setContextTab("sectors")}
                  className={`rounded px-2 py-0.5 ${
                    contextTab === "sectors" ? "bg-slate-800 text-amber-300" : "text-slate-400"
                  }`}
                >
                  {offlineDemoMode ? "演示板块动量" : "新浪大类行业榜"}
                </button>
                <button
                  type="button"
                  onClick={() => setContextTab("rumors")}
                  className={`rounded px-2 py-0.5 ${
                    contextTab === "rumors" ? "bg-slate-800 text-amber-300" : "text-slate-400"
                  }`}
                >
                  传闻与 AI 辟谣评估 ({rumors.length})
                </button>
              </div>
              {offlineDemoMode && (sectors.length > 0 || rumors.length > 0) && (
                <span className="rounded border border-amber-500/40 bg-amber-500/15 px-2 py-0.5 text-[10px] font-medium text-amber-300">
                  演示数据 · 非真实行情与快讯
                </span>
              )}
            </div>

            {contextTab === "sectors" ? (
              !offlineDemoMode ? <LiveSectorMomentum /> : (
                <div className="grid grid-cols-1 gap-2 md:grid-cols-3">
                  {sectors.map((sec) => (
                    <div
                      key={sec.id}
                      className="rounded border border-slate-800 bg-[#0b0e14] p-2 text-[11px]"
                    >
                      <div className="flex items-center justify-between font-semibold">
                        <span className="text-slate-100">{sec.name}</span>
                        <span className={sec.chg_today >= 0 ? "text-red-400" : "text-emerald-400"}>
                          今日 {sec.chg_today >= 0 ? "+" : ""}
                          {sec.chg_today.toFixed(2)}%
                        </span>
                      </div>
                      <p className="mt-1 line-clamp-2 text-slate-400">{sec.logic_summary}</p>
                      <button
                        type="button"
                        onClick={() => void selectSymbol(sec.key_stock.symbol)}
                        className="mt-1.5 rounded bg-slate-800 px-2 py-0.5 text-[10px] text-sky-300 hover:bg-slate-700"
                      >
                        {sec.direction === "loss" ? "领跌" : "领涨"}：{sec.key_stock.name} ({sec.key_stock.symbol})
                      </button>
                    </div>
                  ))}
                </div>
              )
            ) : rumors.length === 0 ? (
              <p className="rounded border border-dashed border-slate-800 px-3 py-3 text-[11px] text-slate-400">
                暂无可核实来源的市场快讯。
              </p>
            ) : (
              <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
                {rumors.map((r) => (
                  <div
                    key={r.id}
                    className="rounded border border-slate-800 bg-[#0b0e14] p-2 text-[11px]"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-semibold text-slate-200">{r.title}</span>
                      <span className="shrink-0 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-300">
                        {r.reliability}
                      </span>
                    </div>
                    <p className="mt-1 text-slate-400">{r.ai_risk_alert}</p>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Dockview workbench */}
      <div className="min-h-0 flex-1">
        <DockviewReact
          theme={themeAbyss}
          components={DOCKVIEW_COMPONENTS}
          onReady={onReady}
        />
      </div>
    </div>
  );
}
