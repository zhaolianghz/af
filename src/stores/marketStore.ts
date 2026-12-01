import { create } from "zustand";
import { ipcInvoke } from "../ipc/client";
import type {
  AppPreferences,
  ChartSeriesResponse,
  MacroIndexQuote,
  MarketRumorItem,
  SectorMomentumItem,
  SectorSnapshot,
  WatchlistQuote,
} from "../ipc/types";

interface MarketState {
  sessionName: string;
  sessionDesc: string;
  sessionActive: boolean;
  macroIndices: MacroIndexQuote[];
  sectors: SectorMomentumItem[];
  sectorSnapshot: SectorSnapshot | null;
  sectorLoading: boolean;
  sectorError: string;
  refreshSectorMomentum: () => Promise<void>;
  rumors: MarketRumorItem[];
  offlineDemoMode: boolean;
  preferences: AppPreferences;
  quotes: Record<string, WatchlistQuote>;
  activeSymbol: string;
  chartPeriod: "1m" | "5m" | "5d" | "15m" | "60m" | "1d" | "1w";
  chart: ChartSeriesResponse | null;
  chartLoading: boolean;
  compareSymbols: string[];
  compareCharts: Record<string, ChartSeriesResponse>;
  setBootstrapMarket: (data: {
    session?: { name: string; description: string; is_active: boolean };
    macro_indices?: MacroIndexQuote[];
    sectors?: SectorMomentumItem[];
    sector_snapshot?: SectorSnapshot | null;
    rumors?: MarketRumorItem[];
    offline_demo_mode?: boolean;
    preferences?: AppPreferences;
    quotes?: WatchlistQuote[];
    chart?: ChartSeriesResponse;
  }) => void;
  setPreferences: (prefs: AppPreferences) => void;
  selectSymbol: (symbol: string, period?: MarketState["chartPeriod"]) => Promise<void>;
  setPeriod: (period: MarketState["chartPeriod"]) => Promise<void>;
  refreshMacroIndices: () => Promise<void>;
  refreshWatchlistQuotes: () => Promise<void>;
  refreshActiveChartSilent: () => Promise<void>;
  addCompareSymbol: (symbol: string) => Promise<void>;
  removeCompareSymbol: (symbol: string) => void;
  clearCompareSymbols: () => void;
  clearActiveChart: () => void;
  applyQuoteTick: (tick: WatchlistQuote) => void;
  applyMacroIndices: (indices: MacroIndexQuote[]) => void;
  applySessionStatus: (session: { name: string; description: string; is_active: boolean }) => void;
}

export function quoteReadout(symbol: string, quote?: WatchlistQuote, chart?: ChartSeriesResponse | null) {
  const bar = chart?.symbol === symbol && chart.latest_price > 0 && chart.price_as_of ? chart : null;
  if (quote?.symbol === symbol && quote.source !== "demo" && quote.last > 0 && quote.time &&
      (!bar || quote.time >= bar.price_as_of!)) {
    return { price: quote.last, pct: quote.close_prev > 0 ? quote.pct_chg : null,
      label: `${quote.source === "provider" ? "腾讯快照" : "缓存"} · ${quote.time}` };
  }
  if (bar) {
    return { price: bar.latest_price, pct: bar.prev_close > 0 ? bar.pct_chg : null,
      label: `${bar.price_source === "provider" ? "腾讯快照" : "缓存"} · ${bar.price_as_of}` };
  }
  return null;
}

export function formatPct(pct: number | null) {
  return pct == null ? "—" : `${pct >= 0 ? "+" : ""}${pct.toFixed(2)}%`;
}

function latestSectorSnapshot(current: SectorSnapshot | null, incoming?: SectorSnapshot | null) {
  if (!incoming || (current && current.as_of > incoming.as_of)) return current;
  return incoming;
}

function patchChartWithTick(
  chart: ChartSeriesResponse,
  tick: WatchlistQuote,
): ChartSeriesResponse {
  if (tick.source !== "provider" || (chart.price_as_of && tick.time < chart.price_as_of)) return chart;
  let nextCandles = chart.candles;
  if (chart.candles.length > 0 && tick.last > 0) {
    const tail = chart.candles[chart.candles.length - 1];
    const tickDate = tick.time.slice(0, 10);
    const tailDate = tail.time.slice(0, 10);
    const isDailyOrWeekly = chart.period === "1d" || chart.period === "1w";
    const elapsedMs = Date.parse(tick.time.replace(" ", "T") + "+08:00") -
      Date.parse(tail.time.replace(" ", "T") + "+08:00");
    const minutes = chart.period === "5d" ? 5 : Number.parseInt(chart.period, 10);
    if (tailDate === tickDate && (isDailyOrWeekly || (elapsedMs >= 0 && elapsedMs < minutes * 60_000))) {
      nextCandles = chart.candles.slice();
      nextCandles[nextCandles.length - 1] = {
        ...tail,
        close: tick.last,
        high: Math.max(tail.high, tick.last),
        low: Math.min(tail.low, tick.last),
        volume: isDailyOrWeekly && tick.volume > 0 ? Math.max(tail.volume, tick.volume) : tail.volume,
      };
    }
  }
  return {
    ...chart,
    candles: nextCandles,
    latest_price: tick.last,
    price_as_of: tick.time,
    price_source: "provider",
    prev_close: tick.close_prev,
    pct_chg: tick.pct_chg,
  };
}

export const useMarketStore = create<MarketState>((set, get) => ({
  sessionName: "Closed",
  sessionDesc: "盘后复盘",
  sessionActive: false,
  macroIndices: [],
  sectors: [],
  sectorSnapshot: null,
  sectorLoading: false,
  sectorError: "",
  rumors: [],
  offlineDemoMode: false,
  preferences: {
    default_market: "CN_A",
    offline_demo_mode: false,
    disclaimer_accepted_at: null,
    onboarding_completed: false,
  },
  quotes: {},
  activeSymbol: "603728.SH",
  chartPeriod: "5m",
  chart: null,
  chartLoading: false,
  compareSymbols: [],
  compareCharts: {},

  setBootstrapMarket: (data) => {
    const qMap: Record<string, WatchlistQuote> = {};
    for (const q of data.quotes ?? []) {
      qMap[q.symbol] = q;
    }
    set({
      sessionName: data.session?.name ?? "Closed",
      sessionDesc: data.session?.description ?? "本地研究模式",
      sessionActive: Boolean(data.session?.is_active),
      macroIndices: data.macro_indices ?? [],
      sectors: data.sectors ?? [],
      sectorSnapshot: latestSectorSnapshot(get().sectorSnapshot, data.sector_snapshot),
      rumors: data.rumors ?? [],
      offlineDemoMode: Boolean(data.offline_demo_mode),
      preferences: data.preferences ?? get().preferences,
      quotes: qMap,
      chart: data.chart ?? null,
      activeSymbol: data.chart?.symbol ?? get().activeSymbol,
      chartPeriod: (data.chart?.period as MarketState["chartPeriod"]) ?? get().chartPeriod,

    });
  },

  setPreferences: (prefs) => {
    set({
      preferences: prefs,
      offlineDemoMode: Boolean(prefs.offline_demo_mode),
    });
  },

  selectSymbol: async (symbol, period) => {
    const p = period ?? get().chartPeriod;
    const prevCompares = get().compareSymbols.filter((s) => s !== symbol);
    set({
      activeSymbol: symbol,
      chartPeriod: p,
      chartLoading: true,
      chart: null,
      compareCharts: {},
      compareSymbols: prevCompares,
    });
    try {
      const [mainRes, ...cmpResList] = await Promise.all([
        ipcInvoke<{ chart: ChartSeriesResponse }>("desk_chart", { symbol, period: p }),
        ...prevCompares.map(async (cmpSym) => {
          try {
            const res = await ipcInvoke<{ chart: ChartSeriesResponse }>("desk_chart", {
              symbol: cmpSym,
              period: p,
            });
            return res.chart;
          } catch {
            return null;
          }
        }),
      ]);
      const nextCompares: Record<string, ChartSeriesResponse> = {};
      for (const ch of cmpResList) {
        if (ch) nextCompares[ch.symbol] = ch;
      }
      if (get().activeSymbol !== symbol || get().chartPeriod !== p) return;
      set({
        chart: mainRes.chart,
        compareCharts: nextCompares,
        chartLoading: false,
      });
    } catch {
      if (get().activeSymbol === symbol && get().chartPeriod === p) set({ chartLoading: false });
    }
  },

  setPeriod: async (period) => {
    const sym = get().activeSymbol;
    await get().selectSymbol(sym, period);
  },

  refreshSectorMomentum: async () => {
    if (get().sectorLoading) return;
    set({ sectorLoading: true });
    try {
      const { snapshot, error } = await ipcInvoke<{ snapshot: SectorSnapshot | null; error?: string }>("desk_sector_momentum");
      set((state) => ({
        sectorSnapshot: latestSectorSnapshot(state.sectorSnapshot, snapshot),
        sectorError: error ?? "",
      }));
    } catch (e) {
      set({ sectorError: String(e) });
    } finally {
      set({ sectorLoading: false });
    }
  },

  refreshMacroIndices: async () => {
    try {
      const res = await ipcInvoke<{ macro_indices?: MacroIndexQuote[] }>("desk_macro_indices");
      set({ macroIndices: res.macro_indices ?? [] });
    } catch {
      set({ macroIndices: [] });
    }
  },

  refreshWatchlistQuotes: async () => {
    try {
      const res = await ipcInvoke<{ quotes?: WatchlistQuote[] }>("desk_watchlist_refresh");
      for (const q of res.quotes ?? []) {
        get().applyQuoteTick(q);
      }
    } catch {
      set((state) => ({ quotes: Object.fromEntries(Object.entries(state.quotes).map(
        ([symbol, q]) => [symbol, { ...q, source: "cache" as const }]
      )) }));
    }
  },

  refreshActiveChartSilent: async () => {
    const reqSymbol = get().activeSymbol;
    const reqPeriod = get().chartPeriod;
    const reqCompares = get().compareSymbols;
    if (!reqSymbol) return;
    try {
      const [mainRes, ...cmpResList] = await Promise.all([
        ipcInvoke<{ chart: ChartSeriesResponse }>("desk_chart", {
          symbol: reqSymbol,
          period: reqPeriod,
        }),
        ...reqCompares.map(async (cmpSym) => {
          try {
            const res = await ipcInvoke<{ chart: ChartSeriesResponse }>("desk_chart", {
              symbol: cmpSym,
              period: reqPeriod,
            });
            return res.chart;
          } catch {
            return null;
          }
        }),
      ]);
      if (get().activeSymbol !== reqSymbol || get().chartPeriod !== reqPeriod) {
        return;
      }
      const nextCompares: Record<string, ChartSeriesResponse> = { ...get().compareCharts };
      for (const ch of cmpResList) {
        if (ch) nextCompares[ch.symbol] = ch;
      }
      set({
        chart: mainRes.chart,
        compareCharts: nextCompares,

      });
    } catch {
      // Keep existing chart on transient network error
    }
  },

  addCompareSymbol: async (symbol) => {
    const cur = get();
    if (!symbol || symbol === cur.activeSymbol || cur.compareSymbols.includes(symbol)) {
      return;
    }
    set({ chartLoading: true });
    try {
      const res = await ipcInvoke<{ chart: ChartSeriesResponse }>("desk_chart", {
        symbol,
        period: get().chartPeriod,
      });
      const resolved = res.chart.symbol;
      set((state) => {
        if (resolved === state.activeSymbol || state.compareSymbols.includes(resolved)) {
          return {
            compareCharts: { ...state.compareCharts, [resolved]: res.chart },
            chartLoading: false,
          };
        }
        return {
          compareSymbols: [...state.compareSymbols, resolved],
          compareCharts: { ...state.compareCharts, [resolved]: res.chart },
          chartLoading: false,
        };
      });
    } catch {
      set({ chartLoading: false });
    }
  },

  removeCompareSymbol: (symbol) => {
    const state = get();
    if (symbol === state.activeSymbol) {
      if (state.compareSymbols.length === 0) return;
      const [nextPrimary] = state.compareSymbols;
      void state.selectSymbol(nextPrimary);
      return;
    }
    const nextCharts = { ...state.compareCharts };
    delete nextCharts[symbol];
    set({
      compareSymbols: state.compareSymbols.filter((s) => s !== symbol),
      compareCharts: nextCharts,
    });
  },

  clearCompareSymbols: () => {
    set({ compareSymbols: [], compareCharts: {} });
  },

  clearActiveChart: () => {
    set({ activeSymbol: "", chart: null, compareSymbols: [], compareCharts: {} });
  },

  applyQuoteTick: (tick) => {
    if (tick.source === "demo" || !(tick.last > 0) || !tick.time) return;
    set((state) => {
      const previous = state.quotes[tick.symbol];
      // An offline refresh can return the daily cache after a timestamped provider quote.
      const current = previous && previous.time > tick.time
        ? { ...previous, source: "cache" as const } : tick;
      const updatedQuotes = { ...state.quotes, [tick.symbol]: current };
      const nextChart =
        state.chart && state.chart.symbol === tick.symbol
          ? patchChartWithTick(state.chart, current)
          : state.chart;
      let nextCompareCharts = state.compareCharts;
      if (state.compareCharts[tick.symbol]) {
        nextCompareCharts = {
          ...state.compareCharts,
          [tick.symbol]: patchChartWithTick(state.compareCharts[tick.symbol], current),
        };
      }
      return {
        quotes: updatedQuotes,
        chart: nextChart,
        compareCharts: nextCompareCharts,

      };
    });
  },

  applyMacroIndices: (indices) => {
    set({ macroIndices: indices });
  },

  applySessionStatus: (session) => {
    set({
      sessionName: session.name,
      sessionDesc: session.description,
      sessionActive: Boolean(session.is_active),
    });
  },
}));
