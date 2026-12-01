import { useCallback, useEffect, useState } from "react";
import {
  Cpu,
  Database,
  Globe,
  KeyRound,
  RefreshCw,
  Shield,
  SlidersHorizontal,
  Trash2,
  Upload,
  Download,
} from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type { AppPreferences, DbStats, JevConfig, LlmConfig, RiskConfig } from "../../ipc/types";

const DEFAULT_JEV: JevConfig = {
  enabled: false,
  base_url: "https://api.typesafe.ai",
  model: "jev-latest",
  confidence_threshold: 0.75,
  use_in_watcher: true,
  use_in_routing: true,
  use_in_planner_review: true,
  has_key_configured: false,
};

interface MarketProfileDto {
  market_id: string;
  name: string;
  timezone: string;
  currency: string;
  lot_size: number;
  settlement_days: number;
  price_limit_pct: number | null;
  is_default: boolean;
}

interface SourceConfigDto {
  kind: string;
  address: string;
  mcp_profile: string;
  mcp_auth: string;
  symbols: string[];
  adjust: string;
  time: string;
}

interface MarketSourceMeta {
  kind: string;
  name: string;
  badge: string;
  desc: string;
  needsAddress?: boolean;
  needsKey?: boolean;
  supportsFullMarket?: boolean;
}

const MARKET_SOURCES: MarketSourceMeta[] = [
  {
    kind: "tencent",
    name: "腾讯财经公开行情",
    badge: "免密公开",
    desc: "默认推荐 · 无需 Key，支持沪深京全市场快照与日线",
    supportsFullMarket: true,
  },
  {
    kind: "eastmoney",
    name: "东方财富公开行情",
    badge: "免密公开",
    desc: "无需 Key · 覆盖沪深京全市场 A 股实时行情与日线",
    supportsFullMarket: true,
  },
  {
    kind: "tdx_mcp",
    name: "通达信问小达 MCP",
    badge: "官方 MCP",
    desc: "支持自然语言问股、全市场筛选与日线数据",
    needsAddress: true,
    needsKey: true,
    supportsFullMarket: true,
  },
  {
    kind: "hithink_mcp",
    name: "同花顺问财 iFinD MCP",
    badge: "官方 MCP",
    desc: "支持估值指标、全市场快照与批量历史日线",
    needsAddress: true,
    needsKey: true,
    supportsFullMarket: true,
  },
  {
    kind: "mcp",
    name: "自定义 Streamable HTTP MCP",
    badge: "自定义 MCP",
    desc: "接入自建或第三方标准 MCP 行情服务",
    needsAddress: true,
    needsKey: true,
    supportsFullMarket: true,
  },
  {
    kind: "http",
    name: "自定义 HTTP API",
    badge: "自定义接口",
    desc: "对接私有 HTTP POST 行情与日历服务",
    needsAddress: true,
    needsKey: true,
  },
];

export function SettingsView() {
  const [tab, setTab] = useState<"market" | "llm" | "risk" | "storage">("market");
  const [profiles, setProfiles] = useState<MarketProfileDto[]>([]);
  const [sourceCfg, setSourceCfg] = useState<SourceConfigDto>({
    kind: "tencent",
    address: "",
    mcp_profile: "",
    mcp_auth: "x_api_key",
    symbols: [],
    adjust: "none",
    time: "16:30:00",
  });
  const [symbolsText, setSymbolsText] = useState("");
  const [sourceKey, setSourceKey] = useState("");
  const [mcpProfiles, setMcpProfiles] = useState<Array<{ name: string; url?: string }>>([]);
  const [enabledKinds, setEnabledKinds] = useState<string[]>(["tencent"]);
  const [expandedKind, setExpandedKind] = useState<string>("tencent");

  const [llm, setLlm] = useState<LlmConfig>({
    provider: "deepseek",
    base_url: "https://api.deepseek.com/v1",
    model_strong: "deepseek-reasoner",
    model_fast: "deepseek-chat",
    timeout_sec: 45,
    monthly_budget_tokens: 2_000_000,
    used_tokens: 0,
    budget_month: "",
    has_key_configured: false,
    jev: DEFAULT_JEV,
  });
  const [preferences, setPreferences] = useState<AppPreferences>({
    default_market: "CN_A",
    offline_demo_mode: false,
    disclaimer_accepted_at: null,
    onboarding_completed: false,
  });
  const [llmKey, setLlmKey] = useState("");
  const [jevKey, setJevKey] = useState("");
  const [jevTestLog, setJevTestLog] = useState("");
  const [fetchedModels, setFetchedModels] = useState<string[]>([]);
  const [customModelInput, setCustomModelInput] = useState(false);
  const [llmTestLog, setLlmTestLog] = useState("");

  const [risk, setRisk] = useState<RiskConfig>({
    max_single_stock_ratio: 0.25,
    max_total_position_ratio: 0.85,
    min_cash_reserve_ratio: 0.1,
    max_drawdown_limit: 0.15,
    block_st_stocks: true,
  });

  const [dbStats, setDbStats] = useState<DbStats | null>(null);
  const [backupPwd, setBackupPwd] = useState("");
  const [statusMsg, setStatusMsg] = useState("");
  const [testLog, setTestLog] = useState("");
  const [busy, setBusy] = useState(false);

  const loadSettings = useCallback(async () => {
    const res = await ipcInvoke<{
      market_profiles: MarketProfileDto[];
      source_view: {
        config?: SourceConfigDto;
        mcpProfiles?: Array<{ name: string; url?: string }>;
      };
      llm_config: LlmConfig;
      risk_config: RiskConfig;
      preferences?: AppPreferences;
      db_stats: DbStats;
    }>("settings_overview");
    setProfiles(res.market_profiles ?? []);
    if (res.source_view?.config) {
      const activeKind = res.source_view.config.kind || "tencent";
      setSourceCfg(res.source_view.config);
      setSymbolsText((res.source_view.config.symbols ?? []).join(", "));
      setExpandedKind(activeKind);
      setEnabledKinds((prev) => (prev.includes(activeKind) ? prev : [...prev, activeKind]));
    }
    setMcpProfiles(res.source_view?.mcpProfiles ?? []);
    setLlm({
      ...res.llm_config,
      jev: { ...DEFAULT_JEV, ...(res.llm_config.jev ?? {}) },
    });
    setRisk(res.risk_config);
    if (res.preferences) {
      setPreferences(res.preferences);
    }
    setDbStats(res.db_stats);
  }, []);

  useEffect(() => {
    void loadSettings();
  }, [loadSettings]);

  const jevCfg: JevConfig = { ...DEFAULT_JEV, ...(llm.jev ?? {}) };

  function updateJev(patch: Partial<JevConfig>) {
    setLlm((prev) => ({
      ...prev,
      jev: { ...DEFAULT_JEV, ...(prev.jev ?? {}), ...patch },
    }));
  }

  async function saveLlm() {
    setBusy(true);
    setStatusMsg("");
    try {
      const payload: LlmConfig = { ...llm, jev: jevCfg };
      const saved = await ipcInvoke<{ saved?: boolean; config?: LlmConfig } | LlmConfig>(
        "settings_save_llm",
        {
          config: payload,
          apiKey: llmKey.trim() || null,
          jevApiKey: jevKey.trim() || null,
        },
      );
      const nextCfg =
        "config" in saved && saved.config ? saved.config : (saved as LlmConfig);
      setLlm({
        ...nextCfg,
        jev: { ...DEFAULT_JEV, ...(nextCfg.jev ?? {}) },
      });
      setLlmKey("");
      setJevKey("");
      setStatusMsg("AI 网关与 JEV 决策模型配置已更新（API Key 仅加密存储于系统 Keychain）");
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function testLlm() {
    setBusy(true);
    setStatusMsg("");
    setLlmTestLog("");
    try {
      const res = await ipcInvoke<{ ok: boolean; latency_ms: number; models: string[] }>(
        "settings_test_llm",
        {
          config: { ...llm, jev: jevCfg },
          apiKey: llmKey.trim() || null,
        },
      );
      const models = res.models ?? [];
      setFetchedModels(models);
      setCustomModelInput(false);
      if (models.length > 0) {
        setLlm((prev) => ({
          ...prev,
          model_strong: models.includes(prev.model_strong) ? prev.model_strong : models[0],
          model_fast: models.includes(prev.model_fast) ? prev.model_fast : models[0],
        }));
      }
      setLlmTestLog(`已拉取 ${models.length} 个模型：${models.join(", ")}`);
      setStatusMsg(`模型服务连接成功（耗时 ${res.latency_ms}ms · 已拉取 ${models.length} 个模型，可在下拉框自由选择）`);
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      setLlmTestLog(msg);
      setStatusMsg(msg);
    } finally {
      setBusy(false);
    }
  }

  async function testJev() {
    setBusy(true);
    setStatusMsg("");
    setJevTestLog("");
    try {
      const res = await ipcInvoke<Record<string, unknown>>("settings_test_jev", {
        config: { ...llm, jev: jevCfg },
        jevApiKey: jevKey.trim() || null,
      });
      setJevTestLog(JSON.stringify(res, null, 2));
      setStatusMsg(
        `JEV 决策模型连通正常（模型 ${String(res.model ?? jevCfg.model)} · 耗时 ${String(res.latency_ms ?? 0)}ms）`,
      );
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function saveRisk() {
    setBusy(true);
    setStatusMsg("");
    try {
      const res = await ipcInvoke<{ saved?: boolean; config?: RiskConfig } | RiskConfig>(
        "settings_save_risk",
        { config: risk },
      );
      const saved = "config" in res && res.config ? res.config : (res as RiskConfig);
      setRisk(saved);
      setStatusMsg("全局风控红线已保存并将立即拦截超限下单");
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function toggleCardEnabled(card: MarketSourceMeta) {
    const isCurrentEnabled = enabledKinds.includes(card.kind);
    if (isCurrentEnabled) {
      const remaining = enabledKinds.filter((k) => k !== card.kind);
      setEnabledKinds(remaining);
      if (sourceCfg.kind === card.kind && remaining.length > 0) {
        const fallbackKind = remaining[0];
        const fallbackMeta = MARKET_SOURCES.find((m) => m.kind === fallbackKind);
        const nextCfg: SourceConfigDto = { ...sourceCfg, kind: fallbackKind };
        setSourceCfg(nextCfg);
        if (fallbackMeta && !fallbackMeta.needsAddress && !fallbackMeta.needsKey) {
          try {
            await ipcInvoke("settings_save_market_source", { config: nextCfg, key: null });
          } catch {
            // Keep UI state consistent even if background save fails
          }
        }
        setStatusMsg(`已停用「${card.name}」，当前主数据源保持为「${fallbackMeta?.name ?? fallbackKind}」`);
      } else {
        setStatusMsg(
          remaining.length === 0
            ? `已停用「${card.name}」，请至少启用一个行情源`
            : `已停用「${card.name}」`,
        );
      }
      return;
    }

    const nextEnabled = [...enabledKinds, card.kind];
    setEnabledKinds(nextEnabled);
    const nextCfg: SourceConfigDto = {
      ...sourceCfg,
      kind: card.kind,
      symbols: symbolsText
        .split(/[\s,，]+/)
        .map((s) => s.trim().toUpperCase())
        .filter(Boolean),
    };
    setSourceCfg(nextCfg);
    setExpandedKind(card.kind);
    if (!card.needsAddress && !card.needsKey) {
      setBusy(true);
      try {
        await ipcInvoke("settings_save_market_source", {
          config: nextCfg,
          key: null,
        });
        setStatusMsg(`已启用「${card.name}」并设为主数据源`);
      } catch (e) {
        setStatusMsg(e instanceof Error ? e.message : String(e));
      } finally {
        setBusy(false);
      }
    } else {
      setStatusMsg(`已启用「${card.name}」，请确认端点或凭证后点击保存`);
    }
  }

  async function saveMarketSource(runTest = false) {
    if (enabledKinds.length === 0) {
      setStatusMsg("请先启用至少一个行情数据源卡片");
      return;
    }
    setBusy(true);
    setStatusMsg("");
    setTestLog("");
    const cfg: SourceConfigDto = {
      ...sourceCfg,
      kind: expandedKind,
      symbols: symbolsText
        .split(/[\s,，]+/)
        .map((s) => s.trim().toUpperCase())
        .filter(Boolean),
    };
    setSourceCfg(cfg);
    if (!enabledKinds.includes(expandedKind)) {
      setEnabledKinds([...enabledKinds, expandedKind]);
    }
    try {
      await ipcInvoke("settings_save_market_source", {
        config: cfg,
        key: sourceKey.trim() || null,
      });
      setSourceKey("");
      if (runTest) {
        const res = await ipcInvoke<Record<string, unknown>>("settings_test_market_source", {
          config: cfg,
        });
        setTestLog(JSON.stringify(res, null, 2));
      }
      await loadSettings();
      setStatusMsg(runTest ? "数据源连通测试完成" : "行情数据源设置已保存");
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleExportBackup() {
    if (!backupPwd.trim()) {
      setStatusMsg("请先输入加密口令");
      return;
    }
    setBusy(true);
    try {
      const res = await ipcInvoke<{ filename: string; bytes_base64: string }>(
        "settings_export_backup",
        { password: backupPwd },
      );
      const bin = atob(res.bytes_base64);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
      const blob = new Blob([bytes], { type: "application/octet-stream" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = res.filename;
      a.click();
      URL.revokeObjectURL(url);
      setStatusMsg(`已生成 AES-256-GCM 加密备份文件 ${res.filename}`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleRestoreBackup(file: File | null) {
    if (!file || !backupPwd.trim()) {
      setStatusMsg("恢复加密备份需填写解密口令并选择 .afbak 文件");
      return;
    }
    setBusy(true);
    try {
      const buf = await file.arrayBuffer();
      const bytes = new Uint8Array(buf);
      let bin = "";
      for (let i = 0; i < bytes.length; i += 1) bin += String.fromCharCode(bytes[i]);
      await ipcInvoke("settings_restore_backup", {
        bytesBase64: btoa(bin),
        password: backupPwd,
      });
      await loadSettings();
      window.dispatchEvent(new CustomEvent("af:app-restored"));
      setStatusMsg("加密备份恢复成功！已安全停顿后台同步并重载工作台数据。");
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function toggleDemoMode(enabled: boolean) {
    setBusy(true);
    setStatusMsg("");
    try {
      const next = { ...preferences, offline_demo_mode: enabled };
      await ipcInvoke("settings_save_preferences", { preferences: next });
      setPreferences(next);
      window.dispatchEvent(new CustomEvent("af:app-restored"));
      setStatusMsg(
        enabled
          ? "已开启离线演示模式：首页板块动量与快讯将显示带有演示水印的样例数据"
          : "已关闭离线演示模式：首页仅展示真实已配置资讯源数据",
      );
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function exportDiagnostics() {
    setBusy(true);
    setStatusMsg("");
    try {
      const res = await ipcInvoke<{ filename: string; content: string }>(
        "settings_export_diagnostics",
      );
      const blob = new Blob([res.content], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = res.filename;
      a.click();
      URL.revokeObjectURL(url);
      setStatusMsg(`已导出脱敏诊断日志 ${res.filename}（严禁含 API Key / 钥匙串凭据）`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function purgeCache() {
    setBusy(true);
    try {
      const res = await ipcInvoke<{ deleted_intraday_rows: number; db_stats: DbStats }>(
        "settings_purge_cache",
      );
      setDbStats(res.db_stats);
      setStatusMsg(`已清理 ${res.deleted_intraday_rows} 条过期分时缓存并压缩 market.sqlite`);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto p-3 text-xs">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-[#111620] px-4 py-2.5">
        <div className="flex items-center gap-2">
          <SlidersHorizontal className="h-4 w-4 text-amber-400" />
          <h2 className="text-sm font-semibold text-slate-100">系统设置中心</h2>
        </div>
        <div className="flex flex-wrap gap-1.5">
          {[
            { id: "market" as const, label: "行情源 & 跨市场框架", icon: Globe },
            { id: "llm" as const, label: "AI LLM 网关 & 预算", icon: Cpu },
            { id: "risk" as const, label: "全局风控红线", icon: Shield },
            { id: "storage" as const, label: "双 SQLite & 加密备份", icon: Database },
          ].map((t) => {
            const Icon = t.icon;
            return (
              <button
                key={t.id}
                type="button"
                onClick={() => setTab(t.id)}
                className={`flex items-center gap-1.5 rounded-lg px-3 py-1 font-medium ${
                  tab === t.id
                    ? "bg-amber-500 text-slate-950"
                    : "bg-[#0b0e14] text-slate-300 hover:bg-slate-800"
                }`}
              >
                <Icon className="h-3.5 w-3.5" />
                {t.label}
              </button>
            );
          })}
        </div>
      </div>

      {statusMsg && (
        <div className="rounded-lg border border-sky-500/40 bg-sky-950/20 px-3 py-2 text-sky-300">
          {statusMsg}
        </div>
      )}

      {tab === "market" && (
        <div className="grid grid-cols-12 gap-3">
          <div className="col-span-12 space-y-3 rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-7">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h3 className="font-semibold text-slate-100">行情数据源 & 市场 MCP 适配器</h3>
                <p className="mt-0.5 text-[11px] text-slate-400">
                  卡片式独立管理，每个数据源均可单独选择「启用 / 不启用」，点击展开配置参数。
                </p>
              </div>
              <span
                className={`rounded-full px-2.5 py-0.5 text-[11px] font-medium ${
                  enabledKinds.length > 0
                    ? "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30"
                    : "bg-slate-800 text-slate-400"
                }`}
              >
                {enabledKinds.length > 0
                  ? `已启用 ${enabledKinds.length} 个 · 主源：${MARKET_SOURCES.find((m) => m.kind === sourceCfg.kind)?.name ?? sourceCfg.kind}`
                  : "未启用任何行情源"}
              </span>
            </div>

            {/* Card grid */}
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              {MARKET_SOURCES.map((card) => {
                const isEnabled = enabledKinds.includes(card.kind);
                const isPrimary = isEnabled && sourceCfg.kind === card.kind;
                const isExpanded = expandedKind === card.kind;
                return (
                  <div
                    key={card.kind}
                    className={`flex flex-col justify-between rounded-xl border p-3 transition ${
                      isPrimary
                        ? "border-amber-500/60 bg-amber-500/[0.06] shadow-sm shadow-amber-500/10"
                        : isEnabled
                          ? "border-emerald-500/40 bg-emerald-500/[0.04]"
                          : "border-slate-800 bg-[#0b0e14] hover:border-slate-700"
                    }`}
                  >
                    <div>
                      <div className="flex items-start justify-between gap-2">
                        <div>
                          <div className="flex items-center gap-1.5">
                            <span className="font-semibold text-slate-100">{card.name}</span>
                            <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
                              {card.badge}
                            </span>
                          </div>
                          <p className="mt-1 text-[11px] leading-relaxed text-slate-400">
                            {card.desc}
                          </p>
                        </div>

                        <button
                          type="button"
                          role="switch"
                          aria-checked={isEnabled}
                          disabled={busy}
                          onClick={() => void toggleCardEnabled(card)}
                          className={`shrink-0 rounded-full px-2.5 py-1 text-[11px] font-medium transition ${
                            isEnabled
                              ? "bg-emerald-500 text-slate-950 hover:bg-emerald-400"
                              : "bg-slate-800 text-slate-400 hover:bg-slate-700 hover:text-slate-200"
                          }`}
                        >
                          {isEnabled ? "已启用" : "未启用"}
                        </button>
                      </div>
                    </div>

                    <div className="mt-2.5 flex items-center justify-between border-t border-slate-800/80 pt-2 text-[11px]">
                      <span className="text-slate-500">
                        {isEnabled
                          ? symbolsText.trim() === ""
                            ? "范围：全市场 A 股"
                            : `范围：${symbolsText.split(/[\s,，]+/).filter(Boolean).length} 只自选`
                          : "点击右侧开关启用"}
                      </span>
                      <button
                        type="button"
                        onClick={() => setExpandedKind(card.kind)}
                        className={`rounded px-2 py-0.5 ${
                          isExpanded
                            ? "bg-amber-500/20 text-amber-300"
                            : "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
                        }`}
                      >
                        {isExpanded ? "正在配置" : "配置参数"}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>

            {/* Active / selected card detail panel */}
            {(() => {
              const activeCard =
                MARKET_SOURCES.find((m) => m.kind === expandedKind) ?? MARKET_SOURCES[0];
              const isCardEnabled = enabledKinds.includes(activeCard.kind);
              return (
                <div className="space-y-3 rounded-xl border border-slate-800 bg-[#0b0e14] p-3.5">
                  <div className="flex items-center justify-between">
                    <span className="font-semibold text-amber-300">
                      {activeCard.name} · 参数配置
                    </span>
                    <span className="text-[11px] text-slate-500">Kind: {activeCard.kind}</span>
                  </div>

                  <div className="grid grid-cols-2 gap-2.5">
                    <label className="space-y-1">
                      <span className="block text-[11px] text-slate-400">复权口径</span>
                      <select
                        value={sourceCfg.adjust}
                        onChange={(e) => setSourceCfg({ ...sourceCfg, adjust: e.target.value })}
                        className="h-8 w-full rounded border border-slate-700 bg-[#111620] px-2 text-xs"
                      >
                        <option value="none">不复权</option>
                        <option value="forward">前复权</option>
                        <option value="backward">后复权</option>
                      </select>
                    </label>

                    <div className="space-y-1">
                      <span className="block text-[11px] text-slate-400">当前启用状态</span>
                      <div className="flex h-8 items-center justify-between rounded border border-slate-800 bg-[#111620] px-2.5">
                        <span className="text-[11px] text-slate-300">
                          {isCardEnabled ? "已启用" : "未启用"}
                        </span>
                        <button
                          type="button"
                          onClick={() => void toggleCardEnabled(activeCard)}
                          className="text-[11px] text-amber-300 hover:underline"
                        >
                          {isCardEnabled ? "停用" : "立即启用"}
                        </button>
                      </div>
                    </div>

                    {activeCard.needsAddress && (
                      <label className="col-span-2 space-y-1">
                        <span className="text-[11px] text-slate-400">
                          端点地址 / 已保存 MCP Profile
                        </span>
                        <input
                          value={sourceCfg.address}
                          onChange={(e) => setSourceCfg({ ...sourceCfg, address: e.target.value })}
                          placeholder="https://... (官方 MCP 可留空使用默认端点)"
                          className="w-full rounded border border-slate-700 bg-[#111620] px-2.5 py-1.5"
                        />
                      </label>
                    )}

                    <div className="col-span-2 space-y-1.5">
                      <div className="flex items-center justify-between">
                        <span className="text-[11px] text-slate-400">
                          股票拉取范围 (留空默认拉取全市场所有 A 股)
                        </span>
                        <div className="flex gap-1 text-[10px]">
                          <button
                            type="button"
                            onClick={() => setSymbolsText("")}
                            className={`rounded px-2 py-0.5 ${
                              symbolsText.trim() === ""
                                ? "bg-amber-500/20 text-amber-300 ring-1 ring-amber-500/50"
                                : "bg-slate-800 text-slate-400 hover:text-slate-200"
                            }`}
                          >
                            全市场所有股票 (默认)
                          </button>
                          <button
                            type="button"
                            onClick={() => {
                              if (!symbolsText.trim()) setSymbolsText("000001.SZ, 600519.SH");
                            }}
                            className={`rounded px-2 py-0.5 ${
                              symbolsText.trim() !== ""
                                ? "bg-amber-500/20 text-amber-300 ring-1 ring-amber-500/50"
                                : "bg-slate-800 text-slate-400 hover:text-slate-200"
                            }`}
                          >
                            指定股票代码池
                          </button>
                        </div>
                      </div>
                      <input
                        value={symbolsText}
                        onChange={(e) => setSymbolsText(e.target.value)}
                        placeholder="全市场模式（拉取沪深京全部 A 股 ~5000+ 只）；或输入逗号分隔代码如 000001.SZ, 600519.SH"
                        className="w-full rounded border border-slate-700 bg-[#111620] px-2.5 py-1.5 placeholder:text-slate-500"
                      />
                    </div>

                    {activeCard.needsKey && (
                      <label className="col-span-2 space-y-1">
                        <span className="text-[11px] text-slate-400">
                          Token / API Key (写入系统 Keychain)
                        </span>
                        <input
                          type="password"
                          value={sourceKey}
                          onChange={(e) => setSourceKey(e.target.value)}
                          placeholder="留空则保留现有凭证"
                          className="w-full rounded border border-slate-700 bg-[#111620] px-2.5 py-1.5"
                        />
                      </label>
                    )}
                  </div>

                  {mcpProfiles.length > 0 && (
                    <div className="text-[11px] text-slate-400">
                      已导入 MCP 配置：{mcpProfiles.map((m) => m.name).join("、")}
                    </div>
                  )}

                  <div className="flex flex-wrap gap-2">
                    <button
                      type="button"
                      disabled={busy || enabledKinds.length === 0}
                      onClick={() => void saveMarketSource(false)}
                      className="rounded bg-amber-500 px-4 py-1.5 font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-40"
                    >
                      保存行情配置
                    </button>
                    <button
                      type="button"
                      disabled={busy || enabledKinds.length === 0}
                      onClick={() => void saveMarketSource(true)}
                      className="flex items-center gap-1 rounded border border-slate-700 px-3 py-1.5 text-slate-200 hover:bg-slate-800 disabled:opacity-40"
                    >
                      <RefreshCw className="h-3.5 w-3.5" />
                      连通性探活 & 同步全市场
                    </button>
                  </div>

                  {testLog && (
                    <pre className="max-h-40 overflow-auto rounded bg-[#111620] p-2 font-mono text-[11px] text-slate-300">
                      {testLog}
                    </pre>
                  )}
                </div>
              );
            })()}
          </div>

          <div className="col-span-12 space-y-2.5 rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-5">
            <h3 className="font-semibold text-slate-100">跨市场规则框架 (MarketProfile)</h3>
            <p className="text-[11px] text-slate-400">
              内置 A 股 T+1 / 100 股手数 / 涨跌幅模板，并预留港股、美股及加密货币结算周期抽象。
            </p>
            <div className="space-y-2 tabular-nums">
              {profiles.map((p) => (
                <div
                  key={p.market_id}
                  className="flex items-center justify-between rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5"
                >
                  <div>
                    <div className="font-semibold text-slate-100">
                      {p.name}{" "}
                      <span className="font-mono text-[10px] text-amber-300">({p.market_id})</span>
                    </div>
                    <div className="text-[11px] text-slate-400">
                      时区 {p.timezone} · 币种 {p.currency}
                    </div>
                  </div>
                  <div className="text-right text-[11px] text-slate-300">
                    <div>
                      T+{p.settlement_days} · 最小手数 {p.lot_size}
                    </div>
                    <div className="text-slate-500">
                      涨跌幅限制 {p.price_limit_pct ? `${(p.price_limit_pct * 100).toFixed(0)}%` : "无"}
                    </div>
                  </div>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}

      {tab === "llm" && (
        <div className="grid grid-cols-12 gap-3">
          <div className="col-span-12 space-y-3 rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-6">
            <div className="flex items-center justify-between">
              <h3 className="font-semibold text-slate-100">AI LLM 网关与分层模型路由</h3>
              <span className="rounded bg-slate-800 px-2 py-0.5 text-[11px] text-slate-300 tabular-nums">
                {llm.budget_month || "本月"} 已用：{llm.used_tokens.toLocaleString()} /{" "}
                {llm.monthly_budget_tokens.toLocaleString()} Tokens
              </span>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <label className="space-y-1">
                <span className="block text-[11px] text-slate-400">模型提供商 (Provider)</span>
                <select
                  value={llm.provider}
                  onChange={(e) => {
                    const p = e.target.value;
                    const presets: Record<
                      string,
                      { base_url: string; strong: string; fast: string }
                    > = {
                      deepseek: {
                        base_url: "https://api.deepseek.com/v1",
                        strong: "deepseek-reasoner",
                        fast: "deepseek-chat",
                      },
                      openai: {
                        base_url: "https://api.openai.com/v1",
                        strong: "gpt-5",
                        fast: "gpt-5-mini",
                      },
                      qwen: {
                        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
                        strong: "qwen3-max",
                        fast: "qwen3-flash",
                      },
                      anthropic: {
                        base_url: "https://api.anthropic.com/v1",
                        strong: "claude-sonnet-4-5",
                        fast: "claude-haiku-4-5",
                      },
                      ollama: {
                        base_url: "http://localhost:11434/v1",
                        strong: "qwen3:32b",
                        fast: "qwen3:8b",
                      },
                    };
                    const next = presets[p];
                    setFetchedModels([]);
                    setLlmTestLog("");
                    setLlm({
                      ...llm,
                      provider: p,
                      ...(next
                        ? {
                            base_url: next.base_url,
                            model_strong: next.strong,
                            model_fast: next.fast,
                          }
                        : {}),
                    });
                  }}
                  className="h-8 w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 text-xs"
                >
                  <option value="deepseek">DeepSeek (OpenAI 兼容)</option>
                  <option value="openai">OpenAI / GPT</option>
                  <option value="qwen">通义千问 DashScope</option>
                  <option value="anthropic">Anthropic Claude</option>
                  <option value="ollama">Ollama 本地零费用推理</option>
                </select>
              </label>

              <label className="space-y-1">
                <span className="block text-[11px] text-slate-400">API Base URL</span>
                <input
                  value={llm.base_url}
                  onChange={(e) => setLlm({ ...llm, base_url: e.target.value })}
                  className="h-8 w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 text-xs"
                />
              </label>

              <label className="space-y-1">
                <div className="flex items-center justify-between">
                  <span className="text-[11px] text-slate-400">强模型 (Harness / Planner / Reviewer)</span>
                  {fetchedModels.length > 0 && (
                    <button
                      type="button"
                      onClick={() => setCustomModelInput((v) => !v)}
                      className="text-[10px] text-sky-300 hover:underline"
                    >
                      {customModelInput ? "从列表选" : "手动输入"}
                    </button>
                  )}
                </div>
                {fetchedModels.length > 0 && !customModelInput ? (
                  <select
                    value={llm.model_strong}
                    onChange={(e) => setLlm({ ...llm, model_strong: e.target.value })}
                    className="h-8 w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 text-xs"
                  >
                    {!fetchedModels.includes(llm.model_strong) && llm.model_strong && (
                      <option value={llm.model_strong}>{llm.model_strong}</option>
                    )}
                    {fetchedModels.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                ) : (
                  <input
                    value={llm.model_strong}
                    onChange={(e) => setLlm({ ...llm, model_strong: e.target.value })}
                    className="h-8 w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 text-xs"
                  />
                )}
              </label>

              <label className="space-y-1">
                <span className="block text-[11px] text-slate-400">快模型 (Watcher 盯盘归因 / 意图路由)</span>
                {fetchedModels.length > 0 && !customModelInput ? (
                  <select
                    value={llm.model_fast}
                    onChange={(e) => setLlm({ ...llm, model_fast: e.target.value })}
                    className="h-8 w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 text-xs"
                  >
                    {!fetchedModels.includes(llm.model_fast) && llm.model_fast && (
                      <option value={llm.model_fast}>{llm.model_fast}</option>
                    )}
                    {fetchedModels.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                ) : (
                  <input
                    value={llm.model_fast}
                    onChange={(e) => setLlm({ ...llm, model_fast: e.target.value })}
                    className="h-8 w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 text-xs"
                  />
                )}
              </label>

              <label className="space-y-1">
                <span className="block text-[11px] text-slate-400">月度 Token 熔断配额</span>
                <input
                  type="number"
                  step="100000"
                  value={llm.monthly_budget_tokens}
                  onChange={(e) => setLlm({ ...llm, monthly_budget_tokens: Number(e.target.value) })}
                  className="h-8 w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 text-xs tabular-nums"
                />
              </label>

              <label className="space-y-1">
                <span className="block text-[11px] text-slate-400">
                  API Key ({llm.has_key_configured ? "Keychain 已存在" : "未配置时自动离线降级"})
                </span>
                <input
                  type="password"
                  value={llmKey}
                  onChange={(e) => setLlmKey(e.target.value)}
                  placeholder="输入新 Key 以更新 macOS Keychain"
                  className="h-8 w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 text-xs"
                />
              </label>
            </div>

            <div className="flex flex-wrap gap-2 pt-1">
              <button
                type="button"
                disabled={busy}
                onClick={() => void saveLlm()}
                className="rounded bg-amber-500 px-4 py-1.5 font-semibold text-slate-950 hover:bg-amber-400"
              >
                保存 AI 网关配置
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => void testLlm()}
                className="flex items-center gap-1 rounded border border-slate-700 px-3 py-1.5 text-slate-200 hover:bg-slate-800"
              >
                <RefreshCw className="h-3.5 w-3.5" />
                连接测试 & 拉取模型
              </button>
            </div>

            {llmTestLog && (
              <pre className="max-h-32 overflow-auto rounded bg-[#0b0e14] p-2 font-mono text-[11px] text-slate-300">
                {llmTestLog}
              </pre>
            )}
          </div>

          <div className="col-span-12 space-y-3 rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-6">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h3 className="font-semibold text-slate-100">
                  JEV 系统一决策模型 (TypeSafe AI · Choice / Noul / Score)
                </h3>
                <p className="mt-0.5 text-[11px] text-slate-400">
                  配置并启用后，将在特定决策场景优先使用毫秒级 JEV 判别模型；低置信度或未配置时自动回退至左侧普通大模型。
                </p>
              </div>
              <label className="flex cursor-pointer items-center gap-2 rounded-full border border-amber-500/30 bg-amber-500/10 px-2.5 py-1 text-[11px] font-medium text-amber-300">
                <input
                  type="checkbox"
                  checked={jevCfg.enabled}
                  onChange={(e) => updateJev({ enabled: e.target.checked })}
                />
                <span>启用 JEV 决策路由</span>
              </label>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <label className="space-y-1">
                <span className="text-[11px] text-slate-400">JEV API Base URL</span>
                <input
                  value={jevCfg.base_url}
                  onChange={(e) => updateJev({ base_url: e.target.value })}
                  placeholder="https://api.typesafe.ai"
                  className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5"
                />
              </label>

              <label className="space-y-1">
                <span className="text-[11px] text-slate-400">JEV 模型名称</span>
                <input
                  value={jevCfg.model}
                  onChange={(e) => updateJev({ model: e.target.value })}
                  placeholder="jev-latest"
                  className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5"
                />
              </label>

              <label className="space-y-1">
                <span className="text-[11px] text-slate-400">
                  置信度升级阈值 (0~1，低于此值转交普通大模型)
                </span>
                <input
                  type="number"
                  min="0"
                  max="1"
                  step="0.05"
                  value={jevCfg.confidence_threshold}
                  onChange={(e) =>
                    updateJev({ confidence_threshold: Number(e.target.value) })
                  }
                  className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5 tabular-nums"
                />
              </label>

              <label className="space-y-1">
                <span className="text-[11px] text-slate-400">
                  JEV API Key ({jevCfg.has_key_configured ? "Keychain 已存在" : "未配置时自动用普通大模型"})
                </span>
                <input
                  type="password"
                  value={jevKey}
                  onChange={(e) => setJevKey(e.target.value)}
                  placeholder="输入 TypeSafe JEV Key 更新 Keychain"
                  className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5"
                />
              </label>
            </div>

            <div className="flex flex-wrap gap-4 text-[11px] text-slate-300">
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={jevCfg.use_in_watcher}
                  onChange={(e) => updateJev({ use_in_watcher: e.target.checked })}
                />
                <span>盘中 Watcher 异动分级</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={jevCfg.use_in_routing}
                  onChange={(e) => updateJev({ use_in_routing: e.target.checked })}
                />
                <span>Harness / Cmd+K 意图路由</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={jevCfg.use_in_planner_review}
                  onChange={(e) => updateJev({ use_in_planner_review: e.target.checked })}
                />
                <span>Planner 形态体检 & Reviewer 复盘评分</span>
              </label>
            </div>

            <div className="flex flex-wrap gap-2 pt-1">
              <button
                type="button"
                disabled={busy}
                onClick={() => void saveLlm()}
                className="rounded bg-amber-500 px-4 py-1.5 font-semibold text-slate-950 hover:bg-amber-400"
              >
                保存 JEV 配置
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => void testJev()}
                className="flex items-center gap-1 rounded border border-slate-700 px-3 py-1.5 text-slate-200 hover:bg-slate-800"
              >
                <RefreshCw className="h-3.5 w-3.5" />
                测试 JEV 连通性
              </button>
            </div>

            {jevTestLog && (
              <pre className="max-h-48 overflow-auto rounded bg-[#0b0e14] p-2 font-mono text-[11px] text-slate-300">
                {jevTestLog}
              </pre>
            )}
          </div>
        </div>
      )}

      {tab === "risk" && (
        <div className="grid grid-cols-12 gap-3">
          <div className="col-span-12 space-y-3 rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-7">
          <h3 className="font-semibold text-slate-100">确定性风控红线参数 (RiskEngine)</h3>
          <div className="grid grid-cols-2 gap-3 tabular-nums">
            <label className="space-y-1">
              <span className="text-[11px] text-slate-400">单只标的仓位硬上限 (0~1)</span>
              <input
                type="number"
                step="0.05"
                value={risk.max_single_stock_ratio}
                onChange={(e) =>
                  setRisk({ ...risk, max_single_stock_ratio: Number(e.target.value) })
                }
                className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5"
              />
            </label>
            <label className="space-y-1">
              <span className="text-[11px] text-slate-400">账户总仓位硬上限 (0~1)</span>
              <input
                type="number"
                step="0.05"
                value={risk.max_total_position_ratio}
                onChange={(e) =>
                  setRisk({ ...risk, max_total_position_ratio: Number(e.target.value) })
                }
                className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5"
              />
            </label>
            <label className="space-y-1">
              <span className="text-[11px] text-slate-400">最低可用现金比例</span>
              <input
                type="number"
                step="0.02"
                value={risk.min_cash_reserve_ratio}
                onChange={(e) =>
                  setRisk({ ...risk, min_cash_reserve_ratio: Number(e.target.value) })
                }
                className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5"
              />
            </label>
            <label className="space-y-1">
              <span className="text-[11px] text-slate-400">最大净值回撤警戒线</span>
              <input
                type="number"
                step="0.02"
                value={risk.max_drawdown_limit}
                onChange={(e) => setRisk({ ...risk, max_drawdown_limit: Number(e.target.value) })}
                className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5"
              />
            </label>
          </div>
          <label className="flex items-center gap-2 text-slate-300">
            <input
              type="checkbox"
              checked={risk.block_st_stocks}
              onChange={(e) => setRisk({ ...risk, block_st_stocks: e.target.checked })}
            />
            <span>强行拦截 ST / *ST 退市风险警示股票买入委托</span>
          </label>
          <button
            type="button"
            disabled={busy}
            onClick={() => void saveRisk()}
            className="rounded bg-amber-500 px-4 py-1.5 font-semibold text-slate-950 hover:bg-amber-400"
          >
            保存全局风控红线
          </button>
          </div>

          <div className="col-span-12 space-y-2.5 rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-5">
            <h3 className="font-semibold text-slate-100">硬风控执行边界 (RiskGate)</h3>
            <p className="text-[11px] leading-relaxed text-slate-400">
              所有交易计划、AI 辅助定仓及模拟委托在落单前，均须通过本地确定性 Rust 风控引擎实时校验。
            </p>
            <div className="space-y-2 text-[11px] text-slate-300">
              <div className="rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5">
                <div className="font-medium text-amber-300">1. 仓位与现金红线</div>
                <div className="mt-0.5 text-slate-400">
                  单票仓位、总仓位及最低现金比例触发任一超限时直接阻断下单。
                </div>
              </div>
              <div className="rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5">
                <div className="font-medium text-amber-300">2. ST / 退市风险过滤</div>
                <div className="mt-0.5 text-slate-400">
                  开启后自动拦截名称含 ST / *ST 的标的买入指令。
                </div>
              </div>
              <div className="rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5">
                <div className="font-medium text-amber-300">3. 与复盘规则联动</div>
                <div className="mt-0.5 text-slate-400">
                  「复盘与记忆」中激活的 Procedural Risk Rules 会叠加参与盘前与盘中校验。
                </div>
              </div>
            </div>
          </div>
        </div>
      )}

      {tab === "storage" && (
        <div className="grid grid-cols-12 gap-3">
          <div className="col-span-12 space-y-3 rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-6">
            <h3 className="font-semibold text-slate-100">双 SQLite 库物理隔离状态</h3>
            {dbStats && (
              <div className="space-y-1.5 rounded bg-[#0b0e14] p-3 text-[11px] tabular-nums">
                <div className="text-slate-400">
                  数据目录：<span className="font-mono text-slate-200">{dbStats.home_dir}</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-slate-400">workbench.sqlite (交易/账本/记忆/Skills)：</span>
                  <span className="text-amber-300">{(dbStats.workbench_bytes / 1024).toFixed(1)} KB</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-slate-400">market.sqlite (历史日线/分时行情缓存)：</span>
                  <span className="text-sky-300">{(dbStats.market_bytes / 1024).toFixed(1)} KB</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-slate-400">日线 / 分时 Bar 行数：</span>
                  <span>
                    {dbStats.bars_1d_count} / {dbStats.bars_intraday_count}
                  </span>
                </div>
                <div className="flex justify-between">
                  <span className="text-slate-400">已安装 Skill / 纪律规则数：</span>
                  <span>
                    {dbStats.skills_count} / {dbStats.memory_rules_count}
                  </span>
                </div>
              </div>
            )}
            <button
              type="button"
              disabled={busy}
              onClick={() => void purgeCache()}
              className="flex items-center gap-1.5 rounded border border-red-500/40 bg-red-500/10 px-3 py-1.5 text-red-300 hover:bg-red-500/20"
            >
              <Trash2 className="h-3.5 w-3.5" />
              清理过期分时行情缓存（保留账本与记忆）
            </button>
          </div>

          <div className="col-span-12 space-y-3 rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-6">
            <div className="flex items-center gap-1.5 font-semibold text-slate-100">
              <KeyRound className="h-4 w-4 text-amber-400" />
              <span>PBKDF2 + AES-256-GCM 离线加密备份与恢复</span>
            </div>
            <p className="text-[11px] text-slate-400">
              导出包严格只包含核心 `workbench.sqlite` 与自建 Skills（不含大模型量价行情缓存），零明文私钥写入。
            </p>
            <input
              type="password"
              value={backupPwd}
              onChange={(e) => setBackupPwd(e.target.value)}
              placeholder="输入备份加密 / 解密口令"
              className="w-full rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1.5"
            />
            <div className="flex flex-wrap gap-2">
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleExportBackup()}
                className="flex items-center gap-1.5 rounded bg-amber-500 px-3 py-1.5 font-semibold text-slate-950 hover:bg-amber-400"
              >
                <Download className="h-3.5 w-3.5" />
                导出加密备份 (.afbak)
              </button>
              <label className="flex cursor-pointer items-center gap-1.5 rounded border border-sky-500/40 bg-sky-500/10 px-3 py-1.5 text-sky-300 hover:bg-sky-500/20">
                <Upload className="h-3.5 w-3.5" />
                从 .afbak 恢复覆盖
                <input
                  type="file"
                  accept=".afbak,.bin"
                  className="hidden"
                  onChange={(e) => void handleRestoreBackup(e.target.files?.[0] ?? null)}
                />
              </label>
            </div>
          </div>

          <div className="col-span-12 space-y-3 rounded-xl border border-slate-800 bg-[#111620] p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h3 className="font-semibold text-slate-100">诊断日志导出、离线演示模式与引导配置</h3>
                <p className="mt-0.5 text-[11px] text-slate-400">
                  滚动日志自动脱敏 API Key 与 Bearer 凭据；离线演示模式仅在无真实资讯源时提供预览样例。
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void exportDiagnostics()}
                  className="flex items-center gap-1.5 rounded border border-emerald-500/40 bg-emerald-500/10 px-3 py-1.5 text-emerald-300 hover:bg-emerald-500/20"
                >
                  <Download className="h-3.5 w-3.5" />
                  一键导出脱敏诊断日志
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => window.dispatchEvent(new CustomEvent("af:open-onboarding"))}
                  className="rounded border border-slate-700 px-3 py-1.5 text-slate-300 hover:bg-slate-800"
                >
                  重新打开 30 秒新手引导
                </button>
              </div>
            </div>

            <label className="flex cursor-pointer items-center justify-between rounded-lg border border-slate-800 bg-[#0b0e14] p-3 text-slate-300">
              <div>
                <div className="font-medium text-slate-200">开启离线演示模式（板块动量与市场传闻样例）</div>
                <div className="text-[10px] text-slate-500">
                  关闭时「今日盯盘」抽屉仅展示真实数据源或“未配置资讯源”空态；开启后将带「演示数据」水印显示。
                </div>
              </div>
              <input
                type="checkbox"
                checked={Boolean(preferences.offline_demo_mode)}
                disabled={busy}
                onChange={(e) => void toggleDemoMode(e.target.checked)}
              />
            </label>
          </div>
        </div>
      )}
    </div>
  );
}
