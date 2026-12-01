import { Suspense, lazy, useCallback, useEffect, useState } from "react";
import {
  Activity,
  BookOpenCheck,
  Bot,
  Briefcase,
  CalendarClock,
  Command,
  PackageCheck,
  Settings,
  TrendingUp,
} from "lucide-react";
import { ipcInvoke, isTauriRuntime, subscribeStream } from "./ipc/client";
import type {
  AccountSummary,
  AlertEvent,
  AppPreferences,
  ChartSeriesResponse,
  HarnessPhaseEvent,
  MacroIndexQuote,
  MarketRumorItem,
  PageId,
  SectorMomentumItem,
  SectorSnapshot,
  SemanticEntity,
  ToolTrace,
  TradePlan,
  WatcherCard,
  WatchlistQuote,
} from "./ipc/types";
import { useHarnessStore } from "./stores/harnessStore";
import { formatPct, quoteReadout, useMarketStore } from "./stores/marketStore";
import { useTradeStore, type WatchlistItem } from "./stores/tradeStore";
import { CommandPalette } from "./components/CommandPalette";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { OnboardingModal } from "./components/OnboardingModal";

const DeskView = lazy(() =>
  import("./views/desk/DeskView").then((m) => ({ default: m.DeskView })),
);
const HarnessView = lazy(() =>
  import("./views/harness/HarnessView").then((m) => ({ default: m.HarnessView })),
);
const SkillsView = lazy(() =>
  import("./views/skills/SkillsView").then((m) => ({ default: m.SkillsView })),
);
const AutomationView = lazy(() =>
  import("./views/automation/AutomationView").then((m) => ({ default: m.AutomationView })),
);
const PortfolioView = lazy(() =>
  import("./views/portfolio/PortfolioView").then((m) => ({ default: m.PortfolioView })),
);
const ReviewView = lazy(() =>
  import("./views/review/ReviewView").then((m) => ({ default: m.ReviewView })),
);
const SettingsView = lazy(() =>
  import("./views/settings/SettingsView").then((m) => ({ default: m.SettingsView })),
);

function ViewFallback() {
  return (
    <div className="flex h-full items-center justify-center bg-[#0b0e14] text-xs text-slate-400">
      正在加载工作台模块…
    </div>
  );
}

const NAV_ITEMS: Array<{
  id: PageId;
  label: string;
  icon: typeof Activity;
}> = [
  { id: "desk", label: "今日盯盘", icon: Activity },
  { id: "harness", label: "选股 Harness", icon: Bot },
  { id: "skills", label: "技能市场", icon: PackageCheck },
  { id: "automation", label: "定时任务", icon: CalendarClock },
  { id: "portfolio", label: "账本与风控", icon: Briefcase },
  { id: "review", label: "复盘与记忆", icon: BookOpenCheck },
];

export default function App() {
  const [page, setPage] = useState<PageId>("desk");
  const [pageNonce, setPageNonce] = useState(0);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [bootError, setBootError] = useState("");
  const [bootstrapped, setBootstrapped] = useState(false);
  const [forceOnboarding, setForceOnboarding] = useState(false);
  const [autoNotice, setAutoNotice] = useState<{ taskName: string; hitCount: number } | null>(null);
  const tauriReady = isTauriRuntime();

  const {
    sessionDesc,
    sessionActive,
    activeSymbol,
    quotes,
    chart,
    preferences,
    setBootstrapMarket,
    setPreferences,
    applyQuoteTick,
    applyMacroIndices,
    applySessionStatus,
  } = useMarketStore();
  const { setBootstrapTrade, pushAlertEvent, pushWatcherCard, loadPortfolio } = useTradeStore();
  const { loadSkills, loadThreads, pushLiveTrace, pushLivePhase } = useHarnessStore();

  const reloadWorkbench = useCallback(async () => {
    const [boot] = await Promise.all([
      ipcInvoke<{
        session?: { name: string; description: string; is_active: boolean };
        macro_indices?: MacroIndexQuote[];
        sectors?: SectorMomentumItem[];
        sector_snapshot?: SectorSnapshot | null;
        rumors?: MarketRumorItem[];
        offline_demo_mode?: boolean;
        preferences?: AppPreferences;
        init_error?: string | null;
        watchlists?: Array<{ id: number; name: string }>;
        watchlist_items?: WatchlistItem[];
        quotes?: WatchlistQuote[];
        chart?: ChartSeriesResponse;
        plans?: TradePlan[];
        alerts?: AlertEvent[];
        account?: AccountSummary;
        entity?: SemanticEntity | null;
      }>("desk_bootstrap"),
      loadSkills(),
      loadPortfolio(),
    ]);
    setBootstrapMarket(boot);
    setBootstrapTrade(boot);
    if (boot.init_error) {
      setBootError(`数据库初始化警告：${boot.init_error}`);
    } else {
      setBootError("");
    }
    setBootstrapped(true);
  }, [loadPortfolio, loadSkills, setBootstrapMarket, setBootstrapTrade]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k" && !paletteOpen) {
        e.preventDefault();
        setPaletteOpen(true);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [paletteOpen]);

  useEffect(() => {
    if (!tauriReady) return;
    let active = true;
    let disposeStream: (() => void) | undefined;

    void subscribeStream((events) => {
      if (!active) return;
      for (const ev of events) {
        if (ev.topic === "quote.tick" && ev.data) {
          applyQuoteTick(ev.data as WatchlistQuote);
        } else if (ev.topic === "macro.tick" && ev.data) {
          const payload = ev.data as { macro_indices?: MacroIndexQuote[] };
          if (payload.macro_indices) {
            applyMacroIndices(payload.macro_indices);
          }
        } else if (ev.topic === "session.status" && ev.data) {
          const payload = ev.data as {
            name?: string;
            description?: string;
            is_active?: boolean;
          };
          if (payload.description) {
            applySessionStatus({
              name: payload.name ?? "Closed",
              description: payload.description,
              is_active: Boolean(payload.is_active),
            });
          }
        } else if (ev.topic === "alert.triggered" && ev.data) {
          pushAlertEvent(ev.data as AlertEvent);
        } else if (ev.topic === "watcher.card" && ev.data) {
          pushWatcherCard(ev.data as WatcherCard);
        } else if (ev.topic === "harness.step" && ev.data) {
          const payload = ev.data as { thread_id?: string; trace?: ToolTrace };
          if (payload.thread_id && payload.trace) {
            pushLiveTrace(payload.thread_id, payload.trace);
          }
        } else if (ev.topic === "harness.phase" && ev.data) {
          const payload = ev.data as { thread_id?: string; phase?: HarnessPhaseEvent };
          if (payload.thread_id && payload.phase) {
            pushLivePhase(payload.thread_id, payload.phase);
          }
        } else if (ev.topic === "automation.task_done" && ev.data) {
          const payload = ev.data as { task_name?: string; hit_count?: number };
          window.dispatchEvent(
            new CustomEvent("af:automation-updated", { detail: ev.data }),
          );
          if (payload.task_name) {
            setAutoNotice({
              taskName: payload.task_name,
              hitCount: Number(payload.hit_count ?? 0),
            });
          }
        } else if (ev.topic === "task.progress" && ev.data) {
          window.dispatchEvent(new CustomEvent("af:task-progress", { detail: ev.data }));
        } else if (ev.topic === "app.restored") {
          void reloadWorkbench().then(() => loadThreads());
        }
      }
    })
      .then((unsub) => {
        if (active) {
          disposeStream = unsub;
        } else {
          unsub();
        }
      })
      .catch(() => {});

    const onAppRestored = () => {
      void reloadWorkbench().then(() => loadThreads());
    };
    const onOpenOnboarding = () => {
      setForceOnboarding(true);
    };
    window.addEventListener("af:app-restored", onAppRestored);
    window.addEventListener("af:open-onboarding", onOpenOnboarding);

    void reloadWorkbench().catch((e) => {
      if (active) {
        setBootError(e instanceof Error ? e.message : String(e));
        setBootstrapped(true);
      }
    });

    return () => {
      active = false;
      disposeStream?.();
      window.removeEventListener("af:app-restored", onAppRestored);
      window.removeEventListener("af:open-onboarding", onOpenOnboarding);
    };
  }, [
    tauriReady,
    applyQuoteTick,
    applyMacroIndices,
    applySessionStatus,
    pushAlertEvent,
    pushWatcherCard,
    pushLiveTrace,
    pushLivePhase,
    reloadWorkbench,
    loadThreads,
  ]);

  const activeQuote = quoteReadout(activeSymbol, quotes[activeSymbol], chart);

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[#0b0e14] text-slate-200">
      {/* Top command strip */}
      <header className="flex h-11 shrink-0 items-center justify-between border-b border-slate-800 bg-[#0d121b] px-3">
        <div className="flex items-center gap-3">
          <div className="flex items-center gap-1.5 font-bold text-slate-100">
            <TrendingUp className="h-4 w-4 text-amber-400" />
            <span className="tracking-tight">AF Selector</span>
            <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-medium text-amber-300">
              v2.0
            </span>
          </div>

          <div className="flex items-center gap-1.5 rounded-full border border-slate-800 bg-[#111620] px-2.5 py-0.5 text-[11px]">
            <span
              className={`h-2 w-2 rounded-full ${
                sessionActive ? "animate-pulse bg-emerald-400" : "bg-amber-400"
              }`}
            />
            <span className="text-slate-300">{sessionDesc}</span>
          </div>

          {activeSymbol && (
            <div className="hidden items-center gap-2 text-xs tabular-nums md:flex">
              <span className="font-mono text-slate-400">{activeSymbol}</span>
              {activeQuote && <>
                <span className="font-semibold text-slate-100">¥{activeQuote.price.toFixed(2)}</span>
                <span>{formatPct(activeQuote.pct)}</span>
              </>}
              <span className="text-[10px] text-slate-400">{activeQuote?.label ?? "暂无行情"}</span>
            </div>
          )}
        </div>

        <div className="flex items-center gap-2">
          {autoNotice && page !== "automation" && (
            <button
              type="button"
              onClick={() => {
                setPage("automation");
                setAutoNotice(null);
              }}
              className="flex items-center gap-1.5 rounded-full border border-amber-500/40 bg-amber-500/15 px-2.5 py-0.5 text-[11px] text-amber-200 hover:bg-amber-500/25"
            >
              <CalendarClock className="h-3 w-3 text-amber-300" />
              <span>
                {autoNotice.taskName} 已完成（命中 {autoNotice.hitCount} 只）· 查看推荐
              </span>
            </button>
          )}
          {!tauriReady && (
            <span className="rounded border border-amber-600/40 bg-amber-950/30 px-2 py-0.5 text-[11px] text-amber-300">
              浏览器预览模式（完整本地引擎请使用 npm run tauri dev）
            </span>
          )}
          {bootError && (
            <span className="rounded border border-red-600/40 bg-red-950/30 px-2 py-0.5 text-[11px] text-red-300">
              {bootError}
            </span>
          )}
          <button
            type="button"
            onClick={() => setPaletteOpen(true)}
            className="flex items-center gap-2 rounded-lg border border-slate-700 bg-[#111620] px-3 py-1 text-xs text-slate-300 hover:border-amber-500/60 hover:text-amber-300"
          >
            <Command className="h-3.5 w-3.5 text-amber-400" />
            <span>AI 指挥中心</span>
            <kbd className="rounded bg-slate-800 px-1.5 py-0.2 font-mono text-[10px] text-slate-400">
              ⌘K
            </kbd>
          </button>
        </div>
      </header>

      {/* Main layout: 6-page slim icon/label rail + active page */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <nav className="flex w-20 shrink-0 flex-col justify-between border-r border-slate-800 bg-[#0d121b] py-3">
          <div className="flex flex-col gap-1.5 px-2">
            {NAV_ITEMS.map((item) => {
              const Icon = item.icon;
              const active = page === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setPage(item.id)}
                  className={`flex flex-col items-center gap-1 rounded-xl px-1 py-2.5 text-[11px] transition ${
                    active
                      ? "bg-amber-500/15 font-semibold text-amber-300 ring-1 ring-amber-500/40"
                      : "text-slate-400 hover:bg-slate-800/60 hover:text-slate-200"
                  }`}
                >
                  <Icon className="h-4 w-4" />
                  <span className="leading-tight">{item.label}</span>
                </button>
              );
            })}
          </div>

          <div className="px-2">
            <button
              type="button"
              onClick={() => setPage("settings")}
              className={`flex w-full flex-col items-center gap-1 rounded-xl px-1 py-2.5 text-[11px] transition ${
                page === "settings"
                  ? "bg-amber-500/15 font-semibold text-amber-300 ring-1 ring-amber-500/40"
                  : "text-slate-400 hover:bg-slate-800/60 hover:text-slate-200"
              }`}
            >
              <Settings className="h-4 w-4" />
              <span>系统设置</span>
            </button>
          </div>
        </nav>

        <main className="min-w-0 flex-1 overflow-hidden bg-[#0b0e14]">
          <ErrorBoundary
            key={`${page}-${pageNonce}`}
            label={NAV_ITEMS.find((i) => i.id === page)?.label ?? "系统设置"}
            onReset={() => setPageNonce((n) => n + 1)}
          >
            <Suspense fallback={<ViewFallback />}>
              {page === "desk" && <DeskView onNavigate={setPage} />}
              {page === "harness" && <HarnessView onNavigate={setPage} />}
              {page === "skills" && <SkillsView onNavigate={setPage} />}
              {page === "automation" && <AutomationView onNavigate={setPage} />}
              {page === "portfolio" && <PortfolioView onNavigate={setPage} />}
              {page === "review" && <ReviewView onNavigate={setPage} />}
              {page === "settings" && <SettingsView />}
            </Suspense>
          </ErrorBoundary>
        </main>
      </div>

      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        onNavigate={(next) => {
          setPage(next);
          setPaletteOpen(false);
        }}
      />

      {tauriReady && bootstrapped && (
        <OnboardingModal
          preferences={preferences}
          forceOpenOnboarding={forceOnboarding}
          onSavePreferences={async (next) => {
            await ipcInvoke("settings_save_preferences", { preferences: next });
            setPreferences(next);
          }}
          onCloseOnboarding={() => setForceOnboarding(false)}
          onRefreshAfterSetup={reloadWorkbench}
        />
      )}
    </div>
  );
}
