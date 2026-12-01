import { useEffect, useState } from "react";
import { Calculator, ShieldAlert, ShieldCheck, Sparkles } from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type { TradePlan } from "../../ipc/types";
import { useTradeStore } from "../../stores/tradeStore";

interface TradePlanCardProps {
  symbol: string;
  latestPrice: number;
  onPlanActivated?: () => void;
}

export function TradePlanCard({ symbol, latestPrice, onPlanActivated }: TradePlanCardProps) {
  const { activeAccountId, plans, savePlan, loadPortfolio } = useTradeStore();

  const [entryHigh, setEntryHigh] = useState("");
  const [stopLoss, setStopLoss] = useState("");
  const [takeProfit, setTakeProfit] = useState("");
  const [maxRisk, setMaxRisk] = useState("10000");
  const [thesis, setThesis] = useState("");

  const [plannedQty, setPlannedQty] = useState(0);
  const [riskReward, setRiskReward] = useState(0);
  const [plannedCapital, setPlannedCapital] = useState(0);
  const [riskErrors, setRiskErrors] = useState<string[]>([]);
  const [riskWarnings, setRiskWarnings] = useState<string[]>([]);
  const [statusMsg, setStatusMsg] = useState("");
  const [busy, setBusy] = useState(false);
  const entryCents = Math.round(Number(entryHigh) * 100);
  const alreadyActive = plans.some((p) =>
    p.account_id === activeAccountId && p.symbol === symbol && p.side === "BUY" &&
    p.status === "active" && Math.round(p.entry_high * 100) === entryCents
  );

  useEffect(() => {
    if (latestPrice > 0) {
      setEntryHigh(latestPrice.toFixed(2));
      setStopLoss((latestPrice * 0.93).toFixed(2));
      setTakeProfit((latestPrice * 1.15).toFixed(2));
    } else {
      setEntryHigh("");
      setStopLoss("");
      setTakeProfit("");
    }
  }, [symbol, latestPrice]);

  async function calculateSizing() {
    setBusy(true);
    setStatusMsg("");
    try {
      const res = await ipcInvoke<{
        sizing: {
          planned_qty: number;
          planned_capital: number;
          risk_reward_ratio: number;
        };
        risk: {
          passed: boolean;
          warnings: string[];
          errors: string[];
        };
      }>("desk_plan_calculate", {
        accountId: activeAccountId,
        symbol,
        entryPrice: Number(entryHigh),
        stopLoss: Number(stopLoss),
        targetPrice: Number(takeProfit),
        maxRiskAmt: Number(maxRisk),
      });
      setPlannedQty(res.sizing.planned_qty);
      setPlannedCapital(res.sizing.planned_capital);
      setRiskReward(res.sizing.risk_reward_ratio);
      setRiskErrors(res.risk.errors);
      setRiskWarnings(res.risk.warnings);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function draftWithAi() {
    setBusy(true);
    setStatusMsg("AI 正在调用市场水位与记忆规则起草计划…");
    try {
      const res = await ipcInvoke<{
        draft: {
          entry_high: number;
          stop_loss: number;
          take_profits: Array<{ target_price: number }>;
          max_risk_amt: number;
          planned_qty: number;
          risk_reward_ratio: number;
          thesis: string;
        };
        risk_check: { errors: string[]; warnings: string[] };
        evidence_ids: string[];
      }>("desk_plan_draft_ai", {
        symbol,
        accountId: activeAccountId,
        maxRiskAmt: Number(maxRisk),
      });
      setEntryHigh(res.draft.entry_high.toFixed(2));
      setStopLoss(res.draft.stop_loss.toFixed(2));
      if (res.draft.take_profits?.[0]) {
        setTakeProfit(res.draft.take_profits[0].target_price.toFixed(2));
      }
      setPlannedQty(res.draft.planned_qty);
      setRiskReward(res.draft.risk_reward_ratio);
      setPlannedCapital(res.draft.planned_qty * res.draft.entry_high);
      setThesis(res.draft.thesis);
      setRiskErrors(res.risk_check?.errors ?? []);
      setRiskWarnings(res.risk_check?.warnings ?? []);
      setStatusMsg(`AI 计划已生成（证据 ${res.evidence_ids[0] ?? "local"}）`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function activatePlan() {
    setBusy(true);
    setStatusMsg("");
    try {
      const ep = Number(entryHigh);
      const sl = Number(stopLoss);
      const tp = Number(takeProfit);
      const qty = plannedQty > 0 ? plannedQty : 100;
      const plan: TradePlan = {
        id: 0,
        account_id: activeAccountId,
        symbol,
        side: "BUY",
        entry_low: Number((ep * 0.985).toFixed(2)),
        entry_high: ep,
        stop_loss: sl,
        take_profits: [{ target_price: tp, close_ratio: 1.0 }],
        max_risk_amt: Number(maxRisk),
        planned_qty: qty,
        status: "active",
        thesis,
      };
      await savePlan(plan);
      setStatusMsg(`已激活 ${symbol} 计划并联动 K 线预警线`);
      onPlanActivated?.();
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function submitPaperOrder(side: "BUY" | "SELL") {
    const qty = plannedQty >= 100 ? plannedQty : 100;
    const price = Number(entryHigh) || latestPrice;
    if (!window.confirm(`确认向模拟盘提交 ${side === "BUY" ? "买入" : "卖出"} ${symbol} ${qty} 股 @ ¥${price.toFixed(2)}？`)) {
      return;
    }
    setBusy(true);
    try {
      const req = {
        account_id: activeAccountId,
        symbol,
        side,
        price,
        qty,
        plan_id: null,
        source_run_id: null,
      };
      const prev = await ipcInvoke<{ confirm_token: string; risk_check: { passed: boolean; errors: string[] } }>(
        "desk_paper_order_preview",
        { req },
      );
      if (!prev.risk_check.passed) {
        setRiskErrors(prev.risk_check.errors);
        setStatusMsg("风控拦截：请检查红线提示");
        return;
      }
      await ipcInvoke("desk_paper_order_submit", { req, confirmToken: prev.confirm_token });
      await loadPortfolio(activeAccountId);
      setStatusMsg(`模拟成交成功：${side} ${symbol} ${qty} 股`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-2.5 rounded-lg border border-slate-800 bg-[#111620] p-3 text-xs">
      <div className="flex items-center justify-between">
        <span className="font-semibold text-slate-100">交易计划与风控定仓 · {symbol}</span>
        <button
          type="button"
          onClick={() => void draftWithAi()}
          disabled={busy}
          className="flex items-center gap-1 rounded border border-amber-500/40 bg-amber-500/10 px-2 py-0.5 text-[11px] text-amber-300 hover:bg-amber-500/20"
        >
          <Sparkles className="h-3 w-3" />
          AI 起草
        </button>
      </div>

      <div className="grid grid-cols-2 gap-2">
        <label className="space-y-1">
          <span className="text-[11px] text-slate-400">买入上限 (¥)</span>
          <input
            type="number"
            step="0.01"
            value={entryHigh}
            onChange={(e) => setEntryHigh(e.target.value)}
            className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100 tabular-nums"
          />
        </label>
        <label className="space-y-1">
          <span className="text-[11px] text-slate-400">计划止损 (¥)</span>
          <input
            type="number"
            step="0.01"
            value={stopLoss}
            onChange={(e) => setStopLoss(e.target.value)}
            className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-emerald-300 tabular-nums"
          />
        </label>
        <label className="space-y-1">
          <span className="text-[11px] text-slate-400">目标止盈 (¥)</span>
          <input
            type="number"
            step="0.01"
            value={takeProfit}
            onChange={(e) => setTakeProfit(e.target.value)}
            className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-amber-300 tabular-nums"
          />
        </label>
        <label className="space-y-1">
          <span className="text-[11px] text-slate-400">单笔风险预算 (¥)</span>
          <input
            type="number"
            step="500"
            value={maxRisk}
            onChange={(e) => setMaxRisk(e.target.value)}
            className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100 tabular-nums"
          />
        </label>
      </div>

      <input
        type="text"
        value={thesis}
        onChange={(e) => setThesis(e.target.value)}
        placeholder="买入逻辑与失效条件"
        className="w-full rounded border border-slate-800 bg-[#0b0e14] px-2 py-1 text-[11px] text-slate-300"
      />

      <div className="flex items-center justify-between rounded bg-[#0b0e14] px-2.5 py-1.5 tabular-nums">
        <span className="text-slate-400">
          定仓：<strong className="text-slate-100">{plannedQty}</strong> 股 ({Math.floor(plannedQty / 100)} 手)
        </span>
        <span className="text-slate-400">
          R：<strong className="text-amber-300">{riskReward.toFixed(2)}</strong> · 资金 ¥
          {plannedCapital.toFixed(0)}
        </span>
      </div>

      {riskErrors.length > 0 && (
        <div className="flex items-start gap-1.5 rounded border border-red-800/80 bg-red-950/30 p-2 text-[11px] text-red-300">
          <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <div>{riskErrors.join("；")}</div>
        </div>
      )}
      {riskWarnings.length > 0 && riskErrors.length === 0 && (
        <div className="flex items-start gap-1.5 rounded border border-amber-800/70 bg-amber-950/20 p-2 text-[11px] text-amber-300">
          <ShieldCheck className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <div>{riskWarnings.join("；")}</div>
        </div>
      )}

      <div className="grid grid-cols-2 gap-2">
        <button
          type="button"
          onClick={() => void calculateSizing()}
          disabled={busy}
          className="flex items-center justify-center gap-1 rounded border border-slate-700 bg-slate-800/70 py-1.5 text-slate-200 hover:bg-slate-700"
        >
          <Calculator className="h-3.5 w-3.5" />
          定仓与风控体检
        </button>
        <button
          type="button"
          onClick={() => void activatePlan()}
          disabled={busy || alreadyActive}
          title={alreadyActive ? "更改同价计划前，请先在交易计划列表中作废原计划" : undefined}
          className="rounded bg-amber-500 py-1.5 font-medium text-slate-950 hover:bg-amber-400 disabled:opacity-60"
        >
          {alreadyActive ? "该买点已激活" : "激活计划与预警线"}
        </button>
      </div>

      <div className="grid grid-cols-2 gap-2 border-t border-slate-800 pt-2">
        <button
          type="button"
          onClick={() => void submitPaperOrder("BUY")}
          disabled={busy}
          className="rounded bg-red-600/80 py-1.5 font-medium text-white hover:bg-red-500"
        >
          快捷模拟买入
        </button>
        <button
          type="button"
          onClick={() => void submitPaperOrder("SELL")}
          disabled={busy}
          className="rounded bg-emerald-600/80 py-1.5 font-medium text-white hover:bg-emerald-500"
        >
          快捷模拟卖出
        </button>
      </div>

      {statusMsg && <p className="text-[11px] text-sky-300">{statusMsg}</p>}
    </div>
  );
}
