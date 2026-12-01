import { useState } from "react";
import { CheckCircle2, Globe, KeyRound, ShieldAlert, Sparkles, X } from "lucide-react";
import { ipcInvoke } from "../ipc/client";
import type { AppPreferences } from "../ipc/types";

interface OnboardingModalProps {
  preferences: AppPreferences;
  forceOpenOnboarding?: boolean;
  onSavePreferences: (next: AppPreferences) => Promise<void>;
  onCloseOnboarding?: () => void;
  onRefreshAfterSetup?: () => Promise<void>;
}

const MARKETS = [
  { id: "CN_A", name: "中国 A 股 (沪深京)", desc: "T+1 / 100股整数手 / 涨跌停规则" },
  { id: "HK", name: "港股观察视野", desc: "T+2 / 恒生与港股通指数对照" },
  { id: "US", name: "美股观察视野", desc: "纳指 / 标普 / 道指隔夜锚定" },
];

export function OnboardingModal({
  preferences,
  forceOpenOnboarding = false,
  onSavePreferences,
  onCloseOnboarding,
  onRefreshAfterSetup,
}: OnboardingModalProps) {
  const needsDisclaimer = !preferences.disclaimer_accepted_at;
  const needsOnboarding =
    !needsDisclaimer && (!preferences.onboarding_completed || forceOpenOnboarding);

  const [agreed, setAgreed] = useState(false);
  const [selectedMarket, setSelectedMarket] = useState(preferences.default_market || "CN_A");
  const [sourceKind, setSourceKind] = useState<"tencent" | "eastmoney">("tencent");
  const [deepseekKey, setDeepseekKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState("");

  if (!needsDisclaimer && !needsOnboarding) {
    return null;
  }

  async function acceptDisclaimer() {
    if (!agreed) return;
    setBusy(true);
    setErrorMsg("");
    try {
      await onSavePreferences({
        ...preferences,
        disclaimer_accepted_at: new Date().toISOString(),
      });
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function completeOnboarding(skipConfig = false) {
    setBusy(true);
    setErrorMsg("");
    try {
      if (!skipConfig) {
        await ipcInvoke("settings_save_market_source", {
          config: {
            kind: sourceKind,
            address: "",
            mcp_profile: "",
            mcp_auth: "x_api_key",
            symbols: [],
            adjust: "none",
            time: "16:30:00",
          },
          key: null,
        });
        if (deepseekKey.trim()) {
          await ipcInvoke("settings_save_llm", {
            config: {
              provider: "deepseek",
              base_url: "https://api.deepseek.com/v1",
              model_strong: "deepseek-reasoner",
              model_fast: "deepseek-chat",
              timeout_sec: 35,
              monthly_budget_tokens: 2_000_000,
              used_tokens: 0,
              budget_month: "",
            },
            apiKey: deepseekKey.trim(),
            jevApiKey: null,
          });
        }
      }
      await onSavePreferences({
        ...preferences,
        default_market: selectedMarket,
        onboarding_completed: true,
      });
      if (onRefreshAfterSetup) {
        await onRefreshAfterSetup();
      }
      onCloseOnboarding?.();
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  if (needsDisclaimer) {
    return (
      <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 p-4">
        <div className="w-full max-w-lg rounded-2xl border border-amber-500/40 bg-[#111620] p-6 shadow-2xl">
          <div className="flex items-center gap-2 text-amber-400">
            <ShieldAlert className="h-5 w-5" />
            <h2 className="text-base font-bold text-slate-100">合规使用须知与免责声明</h2>
          </div>
          <div className="mt-3 space-y-2 rounded-lg border border-slate-800 bg-[#0b0e14] p-3.5 text-xs leading-relaxed text-slate-300">
            <p className="font-semibold text-amber-300">
              本工具仅用于个人数据整理、策略研究与模拟/手工记账，不构成任何投资建议，不提供实盘自动交易。
            </p>
            <p>1. 所有行情、历史回测与 AI 研判结果仅供量化研究参考，过往模拟收益不代表未来实盘表现。</p>
            <p>2. 所有账本流水、自选策略与 API Key 均仅保存于您的本地设备及系统安全钥匙串，不会上传第三方服务器。</p>
            <p>3. 股市有风险，任何实际交易决策请结合自身风险承受能力独立判断。</p>
          </div>
          <label className="mt-4 flex cursor-pointer items-center gap-2 text-xs text-slate-200">
            <input
              type="checkbox"
              checked={agreed}
              onChange={(e) => setAgreed(e.target.checked)}
              className="rounded border-slate-600"
            />
            <span>我已阅读并同意上述免责条款</span>
          </label>
          {errorMsg && <p className="mt-2 text-xs text-red-400">{errorMsg}</p>}
          <div className="mt-5 flex justify-end">
            <button
              type="button"
              disabled={!agreed || busy}
              onClick={() => void acceptDisclaimer()}
              className="rounded-lg bg-amber-500 px-5 py-2 text-xs font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-40"
            >
              {busy ? "保存中…" : "确认并继续"}
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4">
      <div className="w-full max-w-2xl rounded-2xl border border-slate-700 bg-[#111620] p-6 shadow-2xl">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Sparkles className="h-5 w-5 text-amber-400" />
            <h2 className="text-base font-bold text-slate-100">欢迎使用 AF Selector · 30 秒快速配置</h2>
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={() => void completeOnboarding(true)}
            className="text-slate-400 hover:text-slate-100"
            title="跳过引导"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="mt-4 space-y-4 text-xs">
          {/* Step 1: Market */}
          <div className="rounded-xl border border-slate-800 bg-[#0b0e14] p-3.5">
            <div className="mb-2 flex items-center gap-1.5 font-semibold text-slate-200">
              <Globe className="h-3.5 w-3.5 text-sky-400" />
              <span>1. 选择主交易市场（可在系统设置随时调整）</span>
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
              {MARKETS.map((m) => (
                <button
                  key={m.id}
                  type="button"
                  onClick={() => setSelectedMarket(m.id)}
                  className={`rounded-lg border p-2.5 text-left transition ${
                    selectedMarket === m.id
                      ? "border-amber-500 bg-amber-500/15 text-amber-200"
                      : "border-slate-800 bg-[#111620] text-slate-300 hover:border-slate-700"
                  }`}
                >
                  <div className="font-semibold">{m.name}</div>
                  <div className="mt-1 text-[10px] text-slate-400">{m.desc}</div>
                </button>
              ))}
            </div>
          </div>

          {/* Step 2: Public Quote Source */}
          <div className="rounded-xl border border-slate-800 bg-[#0b0e14] p-3.5">
            <div className="mb-2 flex items-center gap-1.5 font-semibold text-slate-200">
              <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400" />
              <span>2. 选择免密默认行情源（推荐直连）</span>
            </div>
            <div className="flex flex-wrap gap-2">
              {(
                [
                  { id: "tencent", label: "腾讯财经公开行情（默认 · 沪深京与分钟K线）" },
                  { id: "eastmoney", label: "东方财富公开行情（免密全市场快照与日线）" },
                ] as const
              ).map((src) => (
                <button
                  key={src.id}
                  type="button"
                  onClick={() => setSourceKind(src.id)}
                  className={`rounded-lg border px-3 py-2 text-left text-[11px] ${
                    sourceKind === src.id
                      ? "border-emerald-500/60 bg-emerald-500/15 text-emerald-300"
                      : "border-slate-800 bg-[#111620] text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {src.label}
                </button>
              ))}
            </div>
          </div>

          {/* Step 3: Optional AI API Key */}
          <div className="rounded-xl border border-slate-800 bg-[#0b0e14] p-3.5">
            <div className="mb-2 flex items-center gap-1.5 font-semibold text-slate-200">
              <KeyRound className="h-3.5 w-3.5 text-amber-400" />
              <span>3. 配置 AI 大模型 Key（可选 · 不填亦可零费用离线选股/回测）</span>
            </div>
            <input
              type="password"
              value={deepseekKey}
              onChange={(e) => setDeepseekKey(e.target.value)}
              placeholder="输入 DeepSeek API Key（默认绑定 deepseek-reasoner / deepseek-chat），留空则跳过"
              className="w-full rounded border border-slate-700 bg-[#111620] px-3 py-2 text-xs text-slate-100 placeholder:text-slate-600 focus:border-amber-500 focus:outline-none"
            />
          </div>
        </div>

        {errorMsg && <p className="mt-3 text-xs text-red-400">{errorMsg}</p>}

        <div className="mt-5 flex items-center justify-between">
          <button
            type="button"
            disabled={busy}
            onClick={() => void completeOnboarding(true)}
            className="rounded border border-slate-700 px-3 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
          >
            跳过，直接使用默认配置
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void completeOnboarding(false)}
            className="rounded-lg bg-amber-500 px-5 py-2 text-xs font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-40"
          >
            {busy ? "正在初始化…" : "保存并进入工作台"}
          </button>
        </div>
      </div>
    </div>
  );
}
