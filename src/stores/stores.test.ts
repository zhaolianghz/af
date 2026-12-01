import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { subscribeStream } from "../ipc/client";
import { useHarnessStore } from "./harnessStore";
import { useMarketStore } from "./marketStore";
import { useTradeStore } from "./tradeStore";

const mockInvoke = vi.fn();

vi.mock("@tauri-apps/api/core", () => {
  class MockChannel<T = unknown> {
    onmessage: ((msg: T) => void) | null = null;
  }
  return {
    Channel: MockChannel,
    invoke: (...args: unknown[]) => mockInvoke(...args),
  };
});

describe("Frontend Zustand Workbench Stores", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
    useMarketStore.setState({
      quotes: {},
      activeSymbol: "603728.SH",
      chart: null,
      offlineDemoMode: false,
      sectorSnapshot: null,
      sectorLoading: false,
      sectorError: "",
    });
    useTradeStore.setState({
      alerts: [],
      watcherCards: [],
      activeAccountId: 1,
      riskBinding: null,
      activeRiskRules: [],
    });
    useHarnessStore.setState({
      threads: [],
      activeThreadId: "thr_default",
      steps: [],
      liveTraces: [],
      runningHarness: false,
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("keeps a dated sector snapshot on failure and coalesces concurrent refreshes", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    const snapshot = { as_of: "2026-12-01T15:02:27+08:00", covered: 48, total: 48, rows: [] };
    mockInvoke.mockResolvedValueOnce({ snapshot });
    const market = useMarketStore.getState();
    await Promise.all([market.refreshSectorMomentum(), market.refreshSectorMomentum()]);
    expect(mockInvoke).toHaveBeenCalledTimes(1);
    expect(mockInvoke).toHaveBeenCalledWith("desk_sector_momentum", undefined);
    mockInvoke.mockRejectedValueOnce(new Error("连接中断"));
    await market.refreshSectorMomentum();
    expect(useMarketStore.getState().sectorError).toContain("连接中断");
    expect(useMarketStore.getState().sectorLoading).toBe(false);
    market.setBootstrapMarket({ sector_snapshot: { ...snapshot, as_of: "2026-11-30T15:00:00+08:00" } });
    expect(useMarketStore.getState().sectorSnapshot).toEqual(snapshot);
  });

  it("applies streamed quote ticks to both quotes map and active chart header", () => {
    useMarketStore.getState().setBootstrapMarket({
      session: { name: "Morning", description: "盘中交易", is_active: true },
      quotes: [
        {
          symbol: "603728.SH",
          name: "鸣志电器",
          last: 61.5,
          open: 60.0,
          high: 62.0,
          low: 59.8,
          close_prev: 60.0,
          volume: 12000,
          turnover: 738000,
          pct_chg: 2.5,
          source: "provider",
          time: "2026-11-25 10:00",
        },
      ],
      chart: {
        symbol: "603728.SH",
        name: "鸣志电器",
        period: "1d",
        candles: [],
        price_as_of: "2026-11-25",
        latest_price: 61.5,
        prev_close: 60.0,
        pct_chg: 2.5,
        atr14: 2.1,
        high_20d: 64.0,
        low_20d: 54.0,
      },
    });

    useMarketStore.getState().applyQuoteTick({
      symbol: "603728.SH",
      name: "鸣志电器",
      last: 63.6,
      open: 60.0,
      high: 63.6,
      low: 59.8,
      close_prev: 60.0,
      volume: 25000,
      turnover: 1550000,
      pct_chg: 6.0,
      source: "provider",
      time: "2026-11-25 10:15",
    });

    const state = useMarketStore.getState();
    expect(state.quotes["603728.SH"].last).toBe(63.6);
    expect(state.chart?.latest_price).toBe(63.6);
    expect(state.chart?.pct_chg).toBe(6.0);
  });

  it("prepends live alerts and watcher cards with bounded history", () => {
    const store = useTradeStore.getState();
    store.pushAlertEvent({
      id: 1,
      rule_id: 2,
      symbol: "603728.SH",
      triggered_at: "2026-11-25T10:16:00+08:00",
      message: "上穿 63.00 触发线",
      snapshot: {},
    });
    store.pushWatcherCard({
      mode: "watcher",
      model_used: "deterministic-fast",
      symbol: "603728.SH",
      rule_type: "PRICE_ABOVE",
      trigger_price: 63.6,
      attribution: "放量上冲突破前日压力位",
      evidence_ids: ["ev_1"],
    });

    expect(useTradeStore.getState().alerts).toHaveLength(1);
    expect(useTradeStore.getState().watcherCards[0].trigger_price).toBe(63.6);
  });

  it("filters live harness tool traces by activeThreadId", () => {
    const hs = useHarnessStore.getState();
    hs.pushLiveTrace("thr_other", {
      evidence_id: "ev_ignore",
      tool_name: "eval_skill",
      timestamp: "10:00",
      data: {},
      summary: "ignored",
    });
    hs.pushLiveTrace("thr_default", {
      evidence_id: "ev_keep",
      tool_name: "eval_skill",
      timestamp: "10:01",
      data: {},
      summary: "matched 3 stocks",
    });

    const traces = useHarnessStore.getState().liveTraces;
    expect(traces).toHaveLength(1);
    expect(traces[0].evidence_id).toBe("ev_keep");
  });

  it("updates live cognitive phases in-place by phase id for the active thread", () => {
    const hs = useHarnessStore.getState();
    hs.pushLivePhase("thr_default", {
      id: "ph_intent",
      kind: "intent",
      title: "意图识别",
      detail: "解析中…",
      status: "running",
      timestamp: "10:00:00",
    });
    hs.pushLivePhase("thr_default", {
      id: "ph_intent",
      kind: "intent",
      title: "意图识别完成",
      detail: "已识别为追问精选",
      status: "done",
      timestamp: "10:00:01",
    });
    hs.pushLivePhase("thr_other", {
      id: "ph_ignore",
      kind: "intent",
      title: "ignore",
      detail: "",
      status: "done",
      timestamp: "10:00:02",
    });

    const phases = useHarnessStore.getState().livePhases;
    expect(phases).toHaveLength(1);
    expect(phases[0].status).toBe("done");
    expect(phases[0].title).toBe("意图识别完成");
  });

  it("manages multi-stock compare symbols and syncs streamed ticks", () => {
    useMarketStore.setState({
      activeSymbol: "600839.SH",
      compareSymbols: ["002916.SZ"],
      compareCharts: {
        "002916.SZ": {
          symbol: "002916.SZ",
          name: "深南电路",
          period: "5m",
          candles: [],
          price_as_of: "2026-11-25",
          latest_price: 224.92,
          prev_close: 204.47,
          pct_chg: 10.0,
          atr14: null,
          high_20d: null,
          low_20d: null,
        },
      },
    });

    useMarketStore.getState().applyQuoteTick({
      symbol: "002916.SZ",
      name: "深南电路",
      last: 225.5,
      open: 205.0,
      high: 225.5,
      low: 204.0,
      close_prev: 204.47,
      volume: 100000,
      turnover: 5.0,
      pct_chg: 10.29,
      source: "provider",
      time: "2026-11-27 13:30",
    });
    expect(useMarketStore.getState().compareCharts["002916.SZ"].latest_price).toBe(225.5);

    useMarketStore.getState().removeCompareSymbol("002916.SZ");
    expect(useMarketStore.getState().compareSymbols).toEqual([]);

    useMarketStore.getState().clearActiveChart();
    expect(useMarketStore.getState().activeSymbol).toBe("");
    expect(useMarketStore.getState().chart).toBeNull();
  });

  it("live-patches tail candle and applies streamed macro & session ticks", () => {
    useMarketStore.getState().setBootstrapMarket({
      session: { name: "Closed", description: "已收盘", is_active: false },
      chart: {
        symbol: "600519.SH",
        name: "贵州茅台",
        period: "5m",
        candles: [
          {
            time: "2026-11-27 10:00",
            open: 1500,
            high: 1505,
            low: 1498,
            close: 1502,
            volume: 1000,
            turnover: 1.5,
            ma5: null,
            ma20: null,
          },
        ],
        price_as_of: "2026-11-25",
        latest_price: 1502,
        prev_close: 1495,
        pct_chg: 0.47,
        atr14: null,
        high_20d: null,
        low_20d: null,
      },
    });

    useMarketStore.getState().applyQuoteTick({
      symbol: "600519.SH",
      name: "贵州茅台",
      last: 1512,
      open: 1500,
      high: 1512,
      low: 1498,
      close_prev: 1495,
      volume: 2000,
      turnover: 2.0,
      pct_chg: 1.14,
      source: "provider",
      time: "2026-11-27 10:03",
    });

    const st = useMarketStore.getState();
    expect(st.chart?.candles[0].close).toBe(1512);
    expect(st.chart?.candles[0].high).toBe(1512);
    expect(st.chart?.price_as_of).toBe("2026-11-27 10:03");

    st.applySessionStatus({ name: "Morning", description: "早盘连续竞价", is_active: true });
    st.applyMacroIndices([
      {
        symbol: "000001.SH",
        name: "上证指数",
        market_id: "CN_A",
        category: "CN_A",
        price: 3320.5,
        change: 18.2,
        pct_chg: 0.55,
        currency: "CNY",
        currency_symbol: "¥",
        session_desc: "盘中交易",
        is_active: true,
        is_crypto: false,
        high: 3330,
        low: 3300,
        volume_desc: "3800亿",
        source: "腾讯行情",
        fetched_at: "2026-11-27T02:03:00Z",
      },
    ]);
    expect(useMarketStore.getState().sessionActive).toBe(true);
    expect(useMarketStore.getState().macroIndices[0].price).toBe(3320.5);
  });

  it("defaults offlineDemoMode to false and updates preferences cleanly", () => {
    expect(useMarketStore.getState().offlineDemoMode).toBe(false);
    useMarketStore.getState().setBootstrapMarket({
      sectors: [],
      rumors: [],
      offline_demo_mode: false,
      preferences: {
        default_market: "CN_A",
        offline_demo_mode: false,
        disclaimer_accepted_at: "2026-11-27T10:00:00Z",
        onboarding_completed: true,
      },
    });
    expect(useMarketStore.getState().sectors).toEqual([]);
    expect(useMarketStore.getState().preferences.onboarding_completed).toBe(true);

    useMarketStore.getState().setPreferences({
      default_market: "CN_A",
      offline_demo_mode: true,
      disclaimer_accepted_at: "2026-11-27T10:00:00Z",
      onboarding_completed: true,
    });
    expect(useMarketStore.getState().offlineDemoMode).toBe(true);
  });

  it("handles tradeStore risk binding, rule toggling, and CSV import over Tauri IPC", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    let ruleActive = true;
    mockInvoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "portfolio_set_risk_binding") {
        return {
          risk_binding: {
            redline_skill_id: "af/redline-conservative",
            redline_enabled: true,
            disabled_discipline_ids: ["af/discipline-max-loss-per-trade"],
          },
          risk_config: {
            max_single_stock_ratio: 0.15,
            max_total_position_ratio: 0.7,
            min_cash_reserve_ratio: 0.3,
            max_drawdown_limit: 0.1,
            block_st_stocks: true,
            enabled: true,
          },
        };
      }
      if (cmd === "memory_rule_toggle") {
        ruleActive = Boolean(args?.isActive);
        return { id: 9, is_active: ruleActive };
      }
      if (cmd === "portfolio_import_csv") {
        return { imported_count: 3 };
      }
      if (cmd === "portfolio_overview") {
        return {
          accounts: [{ id: 1, name: "模拟主账户", mode: "paper", initial_cash: 1000000, cash: 900000 }],
          summary: {
            account: { id: 1, name: "模拟主账户", mode: "paper", initial_cash: 1000000, cash: 900000 },
            total_asset: 1000000,
            market_val: 100000,
            total_pnl: 0,
            total_pnl_ratio: 0,
            position_ratio: 0.1,
            positions: [],
          },
          fills: [],
          plans: [],
          risk_config: null,
          risk_binding: null,
          active_risk_rules: [
            {
              id: 9,
              rule_code: "RULE_RISK_001",
              title: "单笔风险上限",
              content: "<= 2%",
              category: "risk",
              is_active: ruleActive,
              is_system: false,
              created_at: "",
              updated_at: "",
            },
          ],
        };
      }
      return {};
    });

    useTradeStore.setState({
      activeRiskRules: [
        {
          id: 9,
          rule_code: "RULE_RISK_001",
          title: "单笔风险上限",
          content: "<= 2%",
          category: "risk",
          is_active: true,
          is_system: false,
          created_at: "",
          updated_at: "",
        },
      ],
    });

    await useTradeStore.getState().setRiskBinding({
      redline_skill_id: "af/redline-conservative",
      redline_enabled: true,
      disabled_discipline_ids: ["af/discipline-max-loss-per-trade"],
    });
    expect(useTradeStore.getState().riskBinding?.redline_skill_id).toBe("af/redline-conservative");
    expect(useTradeStore.getState().riskConfig?.max_total_position_ratio).toBe(0.7);

    await useTradeStore.getState().toggleMemoryRule(9, false);
    expect(useTradeStore.getState().activeRiskRules[0].is_active).toBe(false);

    const imported = await useTradeStore.getState().importBrokerCsv("日期,代码\n");
    expect(imported).toBe(3);
  });

  it("resets harnessStore running state on error and deletes threads cleanly", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    useHarnessStore.setState({
      activeThreadId: "thr_1",
      threads: [
        { id: "thr_1", title: "Thread 1", pool_scope: "watchlist", created_at: "", updated_at: "" },
        { id: "thr_2", title: "Thread 2", pool_scope: "watchlist", created_at: "", updated_at: "" },
      ],
    });

    mockInvoke.mockRejectedValueOnce(new Error("LLM 超时"));
    await expect(useHarnessStore.getState().runHarnessPrompt({ prompt: "筛选" })).rejects.toThrow(
      "LLM 超时",
    );
    expect(useHarnessStore.getState().runningHarness).toBe(false);

    mockInvoke.mockResolvedValue({ steps: [] });
    await useHarnessStore.getState().deleteThread("thr_1");
    expect(useHarnessStore.getState().threads.map((t) => t.id)).toEqual(["thr_2"]);
    expect(useHarnessStore.getState().activeThreadId).toBe("thr_2");
  });

  it("deduplicates subscribeStream registration across StrictMode remounts", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    mockInvoke.mockResolvedValue(undefined);
    const dispose1 = await subscribeStream(() => {});
    const dispose2 = await subscribeStream(() => {});
    const streamCalls = mockInvoke.mock.calls.filter((c) => c[0] === "subscribe_stream");
    expect(streamCalls).toHaveLength(1);
    dispose1();
    dispose2();
  });
});
