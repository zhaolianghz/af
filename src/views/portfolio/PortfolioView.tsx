import { useEffect, useMemo, useState } from "react";
import {
  Briefcase,
  Play,
  PlusCircle,
  ShieldAlert,
  ShieldCheck,
  TrendingUp,
  Upload,
} from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type { ChartSeriesResponse, PageId } from "../../ipc/types";
import { useHarnessStore } from "../../stores/harnessStore";
import { useMarketStore } from "../../stores/marketStore";
import { useTradeStore } from "../../stores/tradeStore";
import { NavCurveChart } from "../../components/chart/NavCurveChart";
import { CsvImportModal } from "../../components/trade/CsvImportModal";

interface PortfolioViewProps {
  onNavigate: (page: PageId) => void;
}

export function PortfolioView({ onNavigate }: PortfolioViewProps) {
  const {
    accounts,
    activeAccountId,
    accountSummary,
    fills,
    plans,
    riskConfig,
    riskBinding,
    activeRiskRules,
    portfolioBacktest,
    loadPortfolio,
    setRiskBinding,
    toggleMemoryRule,
    importBrokerCsv,
    recordManualFill,
    runPortfolioBacktest,
  } = useTradeStore();
  const { skills, loadSkills, selectSkill } = useHarnessStore();
  const { quotes, selectSymbol } = useMarketStore();

  const [csvOpen, setCsvOpen] = useState(false);
  const [riskQuery, setRiskQuery] = useState("");
  const [fillSymbol, setFillSymbol] = useState("603728.SH");
  const [fillName, setFillName] = useState("");
  const [fillSuggestions, setFillSuggestions] = useState<
    Array<{ symbol: string; name: string; industry?: string }>
  >([]);
  const [fillSide, setFillSide] = useState<"BUY" | "SELL">("BUY");
  const [fillQty, setFillQty] = useState("200");
  const [fillPrice, setFillPrice] = useState("62.50");
  const [fillMsg, setFillMsg] = useState("");
  const [fillError, setFillError] = useState(false);
  const [fillBusy, setFillBusy] = useState(false);

  const [btSkillId, setBtSkillId] = useState("af/volume-breakout");
  const [btBusy, setBtBusy] = useState(false);
  const [btProgress, setBtProgress] = useState("");
  const [btMsg, setBtMsg] = useState("");

  useEffect(() => {
    const onProgress = (e: Event) => {
      const detail = (e as CustomEvent<{ task_key?: string; message?: string }>).detail;
      if (detail?.task_key === "portfolio_backtest" && detail.message) {
        setBtProgress(detail.message);
      }
    };
    window.addEventListener("af:task-progress", onProgress);
    return () => window.removeEventListener("af:task-progress", onProgress);
  }, []);

  useEffect(() => {
    void loadPortfolio(activeAccountId);
    if (skills.length === 0) {
      void loadSkills();
    }
  }, [activeAccountId, loadPortfolio, skills.length, loadSkills]);

  useEffect(() => {
    const q = fillSymbol.trim();
    if (!q || /^\d{6}\.(SH|SZ|BJ)$/i.test(q)) {
      setFillSuggestions([]);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const res = await ipcInvoke<{
          items?: Array<{ symbol: string; name: string; industry?: string }>;
        }>("desk_search_symbols", { query: q });
        if (!cancelled) {
          setFillSuggestions(res.items ?? []);
        }
      } catch {
        if (!cancelled) setFillSuggestions([]);
      }
    }, 100);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [fillSymbol]);

  async function syncFillLivePrice(symbol: string, name?: string) {
    setFillSymbol(symbol);
    if (name) setFillName(name);
    setFillSuggestions([]);
    const cached = quotes[symbol]?.last;
    if (cached && cached > 0) {
      setFillPrice(cached.toFixed(2));
      return;
    }
    try {
      const res = await ipcInvoke<{ chart: ChartSeriesResponse }>("desk_chart", {
        symbol,
        period: "1d",
      });
      if (res.chart.latest_price > 0) {
        setFillPrice(res.chart.latest_price.toFixed(2));
        if (!name && res.chart.name) setFillName(res.chart.name);
      }
    } catch {
      // Allow manual price entry even if offline
    }
  }

  async function handleManualFill() {
    const rawSym = fillSymbol.trim();
    if (!rawSym) return;
    const isExactKnown = fillSuggestions.some(
      (s) => s.symbol.toUpperCase() === rawSym.toUpperCase() || s.name === rawSym,
    );
    if (fillSuggestions.length > 1 && !isExactKnown) {
      setFillError(true);
      setFillMsg("匹配到多只股票，请先在下拉列表点击选择具体标的");
      return;
    }
    const targetSym =
      fillSuggestions.length === 1 && !isExactKnown ? fillSuggestions[0].symbol : rawSym;
    setFillBusy(true);
    setFillMsg("");
    setFillError(false);
    try {
      const fill = await recordManualFill({
        symbol: targetSym,
        side: fillSide,
        qty: Math.max(100, Math.round(Number(fillQty) / 100) * 100),
        price: Number(fillPrice),
      });
      setFillSymbol(fill.symbol);
      setFillSuggestions([]);
      setFillMsg(
        `已记账：${fill.symbol} ${fill.side === "BUY" ? "买入" : "卖出"} ${fill.qty} 股 @ ¥${fill.price.toFixed(2)}（T+1 已联动）`,
      );
    } catch (e) {
      setFillError(true);
      setFillMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setFillBusy(false);
    }
  }

  async function handleRunBacktest() {
    setBtBusy(true);
    setBtProgress("");
    setBtMsg("");
    try {
      await runPortfolioBacktest(btSkillId);
    } catch (e) {
      setBtMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBtBusy(false);
      setBtProgress("");
    }
  }

  async function handleCancelBacktest() {
    try {
      await ipcInvoke("cancel_task", { taskKey: "portfolio_backtest" });
    } catch {
      // Ignore cancel errors if task already finished
    }
  }

  // Merge live streamed ticks onto persisted positions so market value & PnL move in real time
  const liveSummary = useMemo(() => {
    if (!accountSummary) return null;
    let marketVal = 0;
    const positions = accountSummary.positions.map((pos) => {
      const liveQuote = quotes[pos.symbol];
      const livePrice = liveQuote && liveQuote.last > 0 ? liveQuote.last : pos.close_price;
      const posMarketVal = pos.total_qty * livePrice;
      const unrealizedPnl = posMarketVal - pos.avg_cost * pos.total_qty;
      const pnlRatio = pos.avg_cost > 0 ? (livePrice - pos.avg_cost) / pos.avg_cost : 0;
      marketVal += posMarketVal;
      return {
        ...pos,
        name: pos.name ?? liveQuote?.name ?? null,
        close_price: livePrice,
        market_val: posMarketVal,
        unrealized_pnl: unrealizedPnl,
        pnl_ratio: pnlRatio,
      };
    });
    const totalAsset = accountSummary.account.cash + marketVal;
    const totalPnl = totalAsset - accountSummary.account.initial_cash;
    const totalPnlRatio =
      accountSummary.account.initial_cash > 0 ? totalPnl / accountSummary.account.initial_cash : 0;
    const positionRatio = totalAsset > 0 ? marketVal / totalAsset : 0;
    return {
      ...accountSummary,
      positions,
      market_val: marketVal,
      total_asset: totalAsset,
      total_pnl: totalPnl,
      total_pnl_ratio: totalPnlRatio,
      position_ratio: positionRatio,
    };
  }, [accountSummary, quotes]);

  const totalPnl = liveSummary?.total_pnl ?? 0;
  const totalPnlPct = (liveSummary?.total_pnl_ratio ?? 0) * 100;

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto p-3 text-xs">
      {/* Header & Account Switcher */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-[#111620] px-4 py-2.5">
        <div className="flex items-center gap-2">
          <Briefcase className="h-4 w-4 text-amber-400" />
          <h2 className="text-sm font-semibold text-slate-100">账本与组合风控中心</h2>
          <div className="ml-3 flex gap-1.5">
            {accounts.map((acc) => (
              <button
                key={acc.id}
                type="button"
                onClick={() => void loadPortfolio(acc.id)}
                className={`rounded-lg border px-2.5 py-1 text-[11px] ${
                  acc.id === activeAccountId
                    ? "border-amber-500 bg-amber-500/15 font-semibold text-amber-300"
                    : "border-slate-700 bg-[#0b0e14] text-slate-400 hover:text-slate-200"
                }`}
              >
                {acc.name} ({acc.mode === "paper" ? "模拟盘" : "实盘手工记账"})
              </button>
            ))}
          </div>
        </div>

        <button
          type="button"
          onClick={() => setCsvOpen(true)}
          className="flex items-center gap-1.5 rounded border border-amber-500/40 bg-amber-500/15 px-3 py-1 text-amber-300 hover:bg-amber-500/25"
        >
          <Upload className="h-3.5 w-3.5" />
          导入券商交割单 CSV
        </button>
      </div>

      {/* 4 KPI cards */}
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4 tabular-nums">
        <div className="rounded-xl border border-slate-800 bg-[#111620] p-3.5">
          <div className="text-[11px] text-slate-400">账户总资产</div>
          <div className="mt-1 text-lg font-bold text-slate-100">
            ¥{(liveSummary?.total_asset ?? 0).toLocaleString("zh-CN", { maximumFractionDigits: 2 })}
          </div>
          <div className="mt-0.5 text-[11px] text-slate-500">
            初始资金 ¥{(liveSummary?.account.initial_cash ?? 0).toLocaleString("zh-CN")}
          </div>
        </div>

        <div className="rounded-xl border border-slate-800 bg-[#111620] p-3.5">
          <div className="text-[11px] text-slate-400">累计净盈亏</div>
          <div
            className={`mt-1 text-lg font-bold ${
              totalPnl >= 0 ? "text-red-400" : "text-emerald-400"
            }`}
          >
            {totalPnl >= 0 ? "+" : ""}¥{totalPnl.toFixed(2)}
          </div>
          <div className={`mt-0.5 text-[11px] ${totalPnl >= 0 ? "text-red-400" : "text-emerald-400"}`}>
            收益率 {totalPnlPct >= 0 ? "+" : ""}
            {totalPnlPct.toFixed(2)}%
          </div>
        </div>

        <div className="rounded-xl border border-slate-800 bg-[#111620] p-3.5">
          <div className="text-[11px] text-slate-400">股票市值 / 总仓位</div>
          <div className="mt-1 text-lg font-bold text-amber-300">
            {((liveSummary?.position_ratio ?? 0) * 100).toFixed(1)}%
          </div>
          <div className="mt-0.5 text-[11px] text-slate-500">
            持仓市值 ¥{(liveSummary?.market_val ?? 0).toFixed(2)}
          </div>
        </div>

        <div className="rounded-xl border border-slate-800 bg-[#111620] p-3.5">
          <div className="text-[11px] text-slate-400">可用现金储备</div>
          <div className="mt-1 text-lg font-bold text-sky-300">
            ¥{(liveSummary?.account.cash ?? 0).toLocaleString("zh-CN", { maximumFractionDigits: 2 })}
          </div>
          <div className="mt-0.5 text-[11px] text-slate-500">
            现金占比{" "}
            {liveSummary && liveSummary.total_asset > 0
              ? ((liveSummary.account.cash / liveSummary.total_asset) * 100).toFixed(1)
              : "100.0"}
            %
          </div>
        </div>
      </div>

      {/* Main grid: T+1 Positions + Risk/Manual fill */}
      <div className="grid grid-cols-12 gap-3">
        <div className="col-span-12 rounded-xl border border-slate-800 bg-[#111620] p-3.5 lg:col-span-8">
          <div className="mb-2.5 flex items-center justify-between">
            <h3 className="font-semibold text-slate-100">持仓与 T+1 可卖股数</h3>
            <span className="text-[11px] text-slate-500">
              当日买入股数自动冻结至次日解锁
            </span>
          </div>

          <div className="overflow-x-auto">
            <table className="w-full text-left tabular-nums">
              <thead className="border-b border-slate-800 text-[11px] text-slate-400">
                <tr>
                  <th className="py-2">代码</th>
                  <th className="py-2 text-right">总持仓 / 可卖</th>
                  <th className="py-2 text-right">摊薄成本</th>
                  <th className="py-2 text-right">现价</th>
                  <th className="py-2 text-right">浮盈亏</th>
                  <th className="py-2 text-right">距计划止损</th>
                  <th className="py-2 text-right">操作</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-800/70">
                {(liveSummary?.positions.length ?? 0) === 0 ? (
                  <tr>
                    <td colSpan={7} className="py-8 text-center text-slate-500">
                      当前账户空仓，可在「今日盯盘」模拟下单或在右侧录入券商历史成交。
                    </td>
                  </tr>
                ) : (
                  liveSummary?.positions.map((pos) => {
                    const matchedPlan = plans.find(
                      (p) => p.symbol === pos.symbol && p.status === "active",
                    );
                    const stopDist =
                      matchedPlan && pos.close_price > 0
                        ? ((pos.close_price - matchedPlan.stop_loss) / pos.close_price) * 100
                        : null;
                    const t1Locked = pos.total_qty - pos.sellable_qty;
                    return (
                      <tr key={pos.symbol} className="hover:bg-slate-800/30">
                        <td className="py-2 font-semibold text-slate-100">
                          <div>{pos.symbol}</div>
                          {pos.name && (
                            <div className="text-[10px] font-normal text-slate-400">{pos.name}</div>
                          )}
                        </td>
                        <td className="py-2 text-right">
                          <span className="text-slate-200">{pos.total_qty}</span>
                          <span className="text-slate-500"> / </span>
                          <span className="text-sky-300">{pos.sellable_qty}</span>
                          {t1Locked > 0 && (
                            <span className="ml-1 rounded bg-amber-500/20 px-1 text-[10px] text-amber-300">
                              T+1锁{t1Locked}
                            </span>
                          )}
                        </td>
                        <td className="py-2 text-right text-slate-300">¥{pos.avg_cost.toFixed(2)}</td>
                        <td className="py-2 text-right text-slate-200">¥{pos.close_price.toFixed(2)}</td>
                        <td
                          className={`py-2 text-right font-medium ${
                            pos.unrealized_pnl >= 0 ? "text-red-400" : "text-emerald-400"
                          }`}
                        >
                          {pos.unrealized_pnl >= 0 ? "+" : ""}
                          {pos.unrealized_pnl.toFixed(0)} ({(pos.pnl_ratio * 100).toFixed(1)}%)
                        </td>
                        <td className="py-2 text-right">
                          {stopDist != null ? (
                            <span
                              className={`rounded px-1.5 py-0.5 text-[10px] ${
                                stopDist <= 3
                                  ? "bg-red-500/20 text-red-300"
                                  : "bg-slate-800 text-slate-300"
                              }`}
                            >
                              {stopDist.toFixed(1)}%
                            </span>
                          ) : (
                            <span className="text-slate-600">未设止损</span>
                          )}
                        </td>
                        <td className="py-2 text-right">
                          <button
                            type="button"
                            onClick={() => {
                              void selectSymbol(pos.symbol, "5m");
                              onNavigate("desk");
                            }}
                            className="rounded border border-slate-700 px-2 py-0.5 text-[11px] text-sky-300 hover:bg-slate-800"
                          >
                            盯盘 K线
                          </button>
                        </td>
                      </tr>
                    );
                  })
                )}
              </tbody>
            </table>
          </div>
        </div>

        {/* Right: RiskGate Redline & Discipline Skills Finder + Enable Toggles */}
        <div className="col-span-12 space-y-3 lg:col-span-4">
          {(() => {
            const binding = riskBinding ?? {
              redline_skill_id: "af/redline-balanced",
              redline_enabled: riskConfig?.enabled ?? true,
              disabled_discipline_ids: [],
            };
            const q = riskQuery.trim().toLowerCase();
            const redlineSkills = skills.filter((sk) => sk.category === "risk_redline");
            const filteredRedlines = q
              ? redlineSkills.filter(
                  (sk) =>
                    sk.name.toLowerCase().includes(q) || sk.id.toLowerCase().includes(q),
                )
              : redlineSkills;
            const redlineOptions =
              filteredRedlines.length > 0 ? filteredRedlines : redlineSkills;
            const activeRedline = redlineSkills.find(
              (sk) => sk.id === binding.redline_skill_id,
            );
            const disciplineSkills = skills.filter(
              (sk) =>
                sk.category === "risk_discipline" &&
                sk.status === "installed" &&
                (!q || sk.name.toLowerCase().includes(q) || sk.id.toLowerCase().includes(q)),
            );
            const filteredRules = activeRiskRules.filter(
              (r) =>
                !q ||
                r.title.toLowerCase().includes(q) ||
                r.rule_code.toLowerCase().includes(q) ||
                r.content.toLowerCase().includes(q),
            );

            return (
              <div className="rounded-xl border border-slate-800 bg-[#111620] p-3.5 space-y-2.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 font-semibold text-slate-100">
                    {binding.redline_enabled ? (
                      <ShieldCheck className="h-4 w-4 text-emerald-400" />
                    ) : (
                      <ShieldAlert className="h-4 w-4 text-slate-500" />
                    )}
                    <span>RiskGate 铁律红线</span>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      onClick={() => onNavigate("skills")}
                      className="text-[10px] text-amber-300 hover:underline"
                    >
                      策略/技能市场 →
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        void setRiskBinding({
                          ...binding,
                          redline_enabled: !binding.redline_enabled,
                        })
                      }
                      className={`rounded-full border px-2 py-0.5 text-[10px] font-semibold transition ${
                        binding.redline_enabled
                          ? "border-emerald-500/40 bg-emerald-500/15 text-emerald-300"
                          : "border-slate-700 bg-slate-800 text-slate-400"
                      }`}
                    >
                      {binding.redline_enabled ? "已启用" : "已停用"}
                    </button>
                  </div>
                </div>

                {/* Search & Select Redline Skill */}
                <div className="space-y-1.5">
                  <input
                    value={riskQuery}
                    onChange={(e) => setRiskQuery(e.target.value)}
                    placeholder="查找铁律红线 / 市场纪律 Skill…"
                    className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1 text-[11px] text-slate-100 placeholder:text-slate-600 focus:border-amber-500 focus:outline-none"
                  />
                  {redlineSkills.length > 0 && (
                    <div className="flex items-center gap-1.5">
                      <select
                        value={binding.redline_skill_id}
                        onChange={(e) =>
                          void setRiskBinding({
                            ...binding,
                            redline_skill_id: e.target.value,
                          })
                        }
                        className="min-w-0 flex-1 rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-[11px] text-slate-200 focus:border-amber-500 focus:outline-none"
                      >
                        {redlineOptions.map((sk) => (
                          <option key={sk.id} value={sk.id}>
                            {sk.name} ({sk.id})
                          </option>
                        ))}
                      </select>
                      {activeRedline && (
                        <button
                          type="button"
                          onClick={() => {
                            void selectSkill(activeRedline.id);
                            onNavigate("skills");
                          }}
                          className="shrink-0 rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-[10px] text-slate-300 hover:border-amber-500/50 hover:text-amber-300"
                        >
                          调参
                        </button>
                      )}
                    </div>
                  )}
                </div>

                {riskConfig && (
                  <div
                    className={`grid grid-cols-2 gap-1.5 rounded bg-[#0b0e14] p-2.5 text-[11px] tabular-nums ${
                      binding.redline_enabled ? "" : "opacity-50"
                    }`}
                  >
                    <span className="text-slate-400">单票上限：</span>
                    <span className="text-right text-slate-200">
                      {(riskConfig.max_single_stock_ratio * 100).toFixed(0)}%
                    </span>
                    <span className="text-slate-400">总仓位上限：</span>
                    <span className="text-right text-slate-200">
                      {(riskConfig.max_total_position_ratio * 100).toFixed(0)}%
                    </span>
                    <span className="text-slate-400">最低现金：</span>
                    <span className="text-right text-slate-200">
                      {(riskConfig.min_cash_reserve_ratio * 100).toFixed(0)}%
                    </span>
                    <span className="text-slate-400">屏蔽 ST/*ST：</span>
                    <span className="text-right text-emerald-300">
                      {riskConfig.block_st_stocks ? "严格禁止" : "放行"}
                    </span>
                  </div>
                )}

                {/* Market Discipline Skills + Procedural Rules with enable toggles */}
                {(disciplineSkills.length > 0 || filteredRules.length > 0) && (
                  <div className="space-y-1.5 border-t border-slate-800/80 pt-2">
                    <div className="flex items-center justify-between text-[10px]">
                      <span className="text-slate-400">
                        市场纪律 Skills & 硬约束 ({disciplineSkills.length + filteredRules.length})
                      </span>
                      <span className="text-slate-500">点击右侧切换启停</span>
                    </div>

                    {disciplineSkills.map((sk) => {
                      const enabled = !binding.disabled_discipline_ids.includes(sk.id);
                      return (
                        <div
                          key={sk.id}
                          className="flex items-center justify-between gap-2 rounded border border-rose-500/20 bg-[#0b0e14] px-2 py-1 text-[11px]"
                        >
                          <button
                            type="button"
                            onClick={() => {
                              void selectSkill(sk.id);
                              onNavigate("skills");
                            }}
                            title={`在策略/技能市场查看 ${sk.id}`}
                            className="min-w-0 truncate text-left text-slate-200 hover:text-amber-300"
                          >
                            {sk.name}
                          </button>
                          <button
                            type="button"
                            onClick={() => {
                              const nextDisabled = enabled
                                ? [...binding.disabled_discipline_ids, sk.id]
                                : binding.disabled_discipline_ids.filter((id) => id !== sk.id);
                              void setRiskBinding({
                                ...binding,
                                disabled_discipline_ids: nextDisabled,
                              });
                            }}
                            className={`shrink-0 rounded-full border px-2 py-0.5 text-[10px] font-medium ${
                              enabled
                                ? "border-emerald-500/40 bg-emerald-500/15 text-emerald-300"
                                : "border-slate-700 bg-slate-800 text-slate-400"
                            }`}
                          >
                            {enabled ? "已启用" : "已停用"}
                          </button>
                        </div>
                      );
                    })}

                    {filteredRules.map((r) => (
                      <div
                        key={r.id}
                        className="flex items-center justify-between gap-2 rounded border border-slate-800 bg-[#0b0e14] px-2 py-1 text-[11px]"
                      >
                        <span className="min-w-0 truncate text-slate-300">
                          <span className="text-amber-300">{r.rule_code}</span> · {r.title}
                        </span>
                        <button
                          type="button"
                          onClick={() => void toggleMemoryRule(r.id, !r.is_active)}
                          className={`shrink-0 rounded-full border px-2 py-0.5 text-[10px] font-medium ${
                            r.is_active
                              ? "border-emerald-500/40 bg-emerald-500/15 text-emerald-300"
                              : "border-slate-700 bg-slate-800 text-slate-400"
                          }`}
                        >
                          {r.is_active ? "已启用" : "已停用"}
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            );
          })()}

          <div className="rounded-xl border border-slate-800 bg-[#111620] p-3.5">
            <div className="mb-2 flex items-center justify-between gap-2 font-semibold text-slate-100">
              <div className="flex items-center gap-1.5">
                <PlusCircle className="h-4 w-4 text-amber-400" />
                <span>手工记账 / 补录成交</span>
              </div>
              {fillName && (
                <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] font-normal text-amber-300">
                  {fillName}
                </span>
              )}
            </div>
            <div className="grid grid-cols-2 gap-2">
              <div className="relative">
                <input
                  value={fillSymbol}
                  onChange={(e) => {
                    setFillSymbol(e.target.value);
                    setFillName("");
                    setFillMsg("");
                    setFillError(false);
                  }}
                  onKeyDown={(e) => {
                    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
                    if (e.key === "Enter" && fillSuggestions.length > 0) {
                      e.preventDefault();
                      const first = fillSuggestions[0];
                      void syncFillLivePrice(first.symbol, first.name);
                    } else if (e.key === "Escape") {
                      setFillSuggestions([]);
                    }
                  }}
                  placeholder="名称或代码，如 四川长虹 / 600839"
                  className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100 placeholder:text-slate-600 focus:border-amber-500 focus:outline-none"
                />
                {fillSuggestions.length > 0 && (
                  <div className="absolute top-full right-0 left-0 z-30 mt-1 max-h-48 overflow-y-auto rounded-lg border border-slate-700 bg-[#0d121b] p-1 shadow-xl">
                    {fillSuggestions.map((s) => (
                      <button
                        key={s.symbol}
                        type="button"
                        onMouseDown={(e) => {
                          e.preventDefault();
                          void syncFillLivePrice(s.symbol, s.name);
                        }}
                        className="flex w-full items-center justify-between rounded px-2 py-1 text-left text-[11px] text-slate-200 hover:bg-amber-500/15"
                      >
                        <span className="truncate font-medium">
                          {s.symbol} {s.name}
                        </span>
                        {s.industry && (
                          <span className="ml-2 shrink-0 text-[10px] text-slate-500">
                            {s.industry}
                          </span>
                        )}
                      </button>
                    ))}
                  </div>
                )}
              </div>
              <select
                value={fillSide}
                onChange={(e) => setFillSide(e.target.value as "BUY" | "SELL")}
                className="rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100"
              >
                <option value="BUY">买入 (BUY)</option>
                <option value="SELL">卖出 (SELL)</option>
              </select>
              <input
                type="number"
                step="100"
                value={fillQty}
                onChange={(e) => setFillQty(e.target.value)}
                placeholder="股数"
                className="rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100 tabular-nums"
              />
              <div className="flex gap-1">
                <input
                  type="number"
                  step="0.01"
                  value={fillPrice}
                  onChange={(e) => setFillPrice(e.target.value)}
                  placeholder="成交价"
                  className="min-w-0 flex-1 rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100 tabular-nums"
                />
                <button
                  type="button"
                  title="同步该股当前最新现价"
                  onClick={() => void syncFillLivePrice(fillSymbol.trim())}
                  className="shrink-0 rounded border border-slate-700 bg-[#0b0e14] px-1.5 py-1 text-[10px] text-amber-300 hover:border-amber-500/60"
                >
                  现价
                </button>
              </div>
            </div>
            <button
              type="button"
              disabled={fillBusy}
              onClick={() => void handleManualFill()}
              className="mt-2.5 w-full rounded bg-amber-500 py-1.5 font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-50"
            >
              {fillBusy ? "记账中…" : "追加不可篡改流水"}
            </button>
            {fillMsg && (
              <p className={`mt-1.5 text-[11px] ${fillError ? "text-red-400" : "text-emerald-300"}`}>
                {fillMsg}
              </p>
            )}
          </div>
        </div>
      </div>

      {/* Integrated Skill Backtest Runner */}
      <div className="rounded-xl border border-slate-800 bg-[#111620] p-3.5">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <TrendingUp className="h-4 w-4 text-sky-400" />
            <h3 className="font-semibold text-slate-100">组合级策略回测（零未来函数 + T+1/税费约束）</h3>
          </div>
          <div className="flex items-center gap-2">
            <select
              value={btSkillId}
              onChange={(e) => setBtSkillId(e.target.value)}
              className="rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1 text-slate-100"
            >
              {skills.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name} ({s.id})
                </option>
              ))}
            </select>
            <button
              type="button"
              disabled={btBusy}
              onClick={() => void handleRunBacktest()}
              className="flex items-center gap-1 rounded bg-sky-500 px-3 py-1 font-medium text-slate-950 hover:bg-sky-400 disabled:opacity-50"
            >
              <Play className="h-3.5 w-3.5" />
              {btBusy ? btProgress || "回测计算中…" : "运行回测"}
            </button>
            {btBusy && (
              <button
                type="button"
                onClick={() => void handleCancelBacktest()}
                className="rounded border border-red-500/40 bg-red-500/10 px-2.5 py-1 text-[11px] text-red-300 hover:bg-red-500/20"
              >
                取消回测
              </button>
            )}
          </div>
        </div>

        {btMsg && <p className="mb-2 text-red-300">{btMsg}</p>}

        {portfolioBacktest ? (
          <div className="space-y-3">
            <div className="grid grid-cols-3 gap-2 md:grid-cols-6 tabular-nums">
              {[
                { label: "累计收益", value: `${portfolioBacktest.total_return_pct.toFixed(2)}%` },
                { label: "年化收益", value: `${portfolioBacktest.annualized_return_pct.toFixed(2)}%` },
                { label: "最大回撤", value: `${portfolioBacktest.max_drawdown_pct.toFixed(2)}%` },
                { label: "夏普比率", value: portfolioBacktest.sharpe_ratio.toFixed(2) },
                { label: "交易胜率", value: `${portfolioBacktest.win_rate_pct.toFixed(1)}%` },
                { label: "总交易笔数", value: `${portfolioBacktest.total_trades}` },
              ].map((m) => (
                <div key={m.label} className="rounded bg-[#0b0e14] p-2 text-center">
                  <div className="text-[10px] text-slate-500">{m.label}</div>
                  <div className="mt-0.5 font-semibold text-slate-100">{m.value}</div>
                </div>
              ))}
            </div>
            <NavCurveChart
              primaryLabel={btSkillId}
              primarySeries={portfolioBacktest.daily_nav}
              height={210}
            />
          </div>
        ) : (
          <p className="text-slate-500">选择任意已安装的选股 Skill 并点击「运行回测」，即可查看本地 90 天净值曲线与交易明细。</p>
        )}
      </div>

      {/* Immutable Ledger Fills */}
      <div className="rounded-xl border border-slate-800 bg-[#111620] p-3.5">
        <h3 className="mb-2 font-semibold text-slate-100">不可篡改交割流水账本 ({fills.length})</h3>
        <div className="overflow-x-auto">
          <table className="w-full text-left tabular-nums">
            <thead className="border-b border-slate-800 text-[11px] text-slate-400">
              <tr>
                <th className="py-1.5">时间</th>
                <th className="py-1.5">代码</th>
                <th className="py-1.5">方向</th>
                <th className="py-1.5 text-right">数量</th>
                <th className="py-1.5 text-right">成交价</th>
                <th className="py-1.5 text-right">佣金+税费</th>
                <th className="py-1.5 text-right">流水号/引用</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-800/70">
              {fills.map((f) => (
                <tr key={f.id}>
                  <td className="py-1.5 text-slate-400">{f.trade_time}</td>
                  <td className="py-1.5 font-medium text-slate-200">{f.symbol}</td>
                  <td
                    className={`py-1.5 font-medium ${
                      f.side === "BUY" ? "text-red-400" : "text-emerald-400"
                    }`}
                  >
                    {f.side}
                  </td>
                  <td className="py-1.5 text-right text-slate-200">{f.qty}</td>
                  <td className="py-1.5 text-right text-slate-200">¥{f.price.toFixed(2)}</td>
                  <td className="py-1.5 text-right text-slate-400">
                    ¥{(f.fee_commission + f.fee_stamp + f.fee_transfer).toFixed(2)}
                  </td>
                  <td className="py-1.5 text-right font-mono text-[10px] text-slate-500">
                    {f.broker_ref ?? `#${f.id}`}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>

      <CsvImportModal open={csvOpen} onClose={() => setCsvOpen(false)} onImport={importBrokerCsv} />
    </div>
  );
}
