import { create } from "zustand";
import { ipcInvoke } from "../ipc/client";
import type {
  AccountInfo,
  AccountSummary,
  AlertEvent,
  BacktestResult,
  ProceduralRule,
  RiskConfig,
  RiskSkillBinding,
  SemanticEntity,
  TradeFill,
  TradePlan,
  WatcherCard,
  WatchlistQuote,
} from "../ipc/types";
import { useMarketStore } from "./marketStore";

export interface WatchlistItem {
  id: number;
  watchlist_id: number;
  symbol: string;
  tags: string[];
  note?: string | null;
}

interface TradeState {
  watchlists: Array<{ id: number; name: string }>;
  watchlistItems: WatchlistItem[];
  plans: TradePlan[];
  alerts: AlertEvent[];
  watcherCards: WatcherCard[];
  accounts: AccountInfo[];
  activeAccountId: number;
  accountSummary: AccountSummary | null;
  fills: TradeFill[];
  riskConfig: RiskConfig | null;
  riskBinding: RiskSkillBinding | null;
  activeRiskRules: ProceduralRule[];
  portfolioBacktest: BacktestResult | null;
  activeEntity: SemanticEntity | null;
  setBootstrapTrade: (data: {
    watchlists?: Array<{ id: number; name: string }>;
    watchlist_items?: WatchlistItem[];
    plans?: TradePlan[];
    alerts?: AlertEvent[];
    account?: AccountSummary;
    entity?: SemanticEntity | null;
  }) => void;
  pushAlertEvent: (ev: AlertEvent) => void;
  pushWatcherCard: (card: WatcherCard) => void;
  addWatchlistSymbol: (symbol: string, note?: string) => Promise<string>;
  removeWatchlistSymbol: (symbol: string) => Promise<void>;
  savePlan: (plan: TradePlan) => Promise<TradePlan[]>;
  loadPortfolio: (accountId?: number) => Promise<void>;
  setRiskBinding: (binding: RiskSkillBinding) => Promise<void>;
  toggleMemoryRule: (id: number, isActive: boolean) => Promise<void>;
  importBrokerCsv: (csv: string) => Promise<number>;
  recordManualFill: (input: {
    symbol: string;
    side: "BUY" | "SELL";
    qty: number;
    price: number;
  }) => Promise<TradeFill>;
  runPortfolioBacktest: (skillId: string, config?: Record<string, unknown>) => Promise<void>;
}

export const useTradeStore = create<TradeState>((set, get) => ({
  watchlists: [],
  watchlistItems: [],
  plans: [],
  alerts: [],
  watcherCards: [],
  accounts: [],
  activeAccountId: 1,
  accountSummary: null,
  fills: [],
  riskConfig: null,
  riskBinding: null,
  activeRiskRules: [],
  portfolioBacktest: null,
  activeEntity: null,

  setBootstrapTrade: (data) => {
    set({
      watchlists: data.watchlists ?? [],
      watchlistItems: data.watchlist_items ?? [],
      plans: data.plans ?? [],
      alerts: data.alerts ?? [],
      accountSummary: data.account ?? null,
      activeAccountId: data.account?.account.id ?? 1,
      activeEntity: data.entity ?? null,
    });
  },

  pushAlertEvent: (ev) => {
    set((state) => ({ alerts: [ev, ...state.alerts].slice(0, 50) }));
  },

  pushWatcherCard: (card) => {
    set((state) => ({ watcherCards: [card, ...state.watcherCards].slice(0, 30) }));
  },

  addWatchlistSymbol: async (symbol, note) => {
    const wlId = get().watchlists[0]?.id ?? 1;
    const res = await ipcInvoke<{ item: WatchlistItem; quote?: WatchlistQuote | null }>(
      "desk_watchlist_add",
      {
        watchlistId: wlId,
        symbol,
        note: note ?? null,
      },
    );
    if (res.quote) {
      useMarketStore.getState().applyQuoteTick(res.quote);
    }
    set((state) => ({
      watchlistItems: [
        ...state.watchlistItems.filter((i) => i.symbol !== res.item.symbol),
        res.item,
      ],
    }));
    return res.item.symbol;
  },

  removeWatchlistSymbol: async (symbol) => {
    const wlId = get().watchlists[0]?.id ?? 1;
    await ipcInvoke("desk_watchlist_remove", { watchlistId: wlId, symbol });
    const remaining = get().watchlistItems.filter((i) => i.symbol !== symbol);
    set({ watchlistItems: remaining });
    const market = useMarketStore.getState();
    if (market.compareSymbols.includes(symbol)) {
      market.removeCompareSymbol(symbol);
    } else if (market.activeSymbol === symbol) {
      if (market.compareSymbols.length > 0) {
        market.removeCompareSymbol(symbol);
      } else if (remaining.length > 0) {
        void market.selectSymbol(remaining[0].symbol);
      } else {
        market.clearActiveChart();
      }
    }
  },

  savePlan: async (plan) => {
    const res = await ipcInvoke<{ plans: TradePlan[] }>("desk_plan_save", { plan });
    set({ plans: res.plans });
    return res.plans;
  },

  loadPortfolio: async (accountId) => {
    const aid = accountId ?? get().activeAccountId;
    const res = await ipcInvoke<{
      accounts: AccountInfo[];
      summary: AccountSummary;
      fills: TradeFill[];
      plans: TradePlan[];
      risk_config: RiskConfig;
      risk_binding?: RiskSkillBinding;
      active_risk_rules: ProceduralRule[];
    }>("portfolio_overview", { accountId: aid });
    set({
      accounts: res.accounts,
      activeAccountId: res.summary.account.id,
      accountSummary: res.summary,
      fills: res.fills,
      plans: res.plans,
      riskConfig: res.risk_config,
      riskBinding: res.risk_binding ?? null,
      activeRiskRules: res.active_risk_rules,
    });
  },

  setRiskBinding: async (binding) => {
    const res = await ipcInvoke<{
      risk_binding: RiskSkillBinding;
      risk_config: RiskConfig;
    }>("portfolio_set_risk_binding", { binding });
    set({
      riskBinding: res.risk_binding,
      riskConfig: res.risk_config,
    });
  },

  toggleMemoryRule: async (id, isActive) => {
    await ipcInvoke("memory_rule_toggle", { id, isActive });
    await get().loadPortfolio(get().activeAccountId);
  },

  importBrokerCsv: async (csv) => {
    const aid = get().activeAccountId;
    const res = await ipcInvoke<{ imported_count: number }>("portfolio_import_csv", {
      accountId: aid,
      csv,
    });
    await get().loadPortfolio(aid);
    return res.imported_count;
  },

  recordManualFill: async (input) => {
    const aid = get().activeAccountId;
    const fill = await ipcInvoke<TradeFill>("portfolio_manual_fill", {
      accountId: aid,
      ...input,
      tradeTime: null,
    });
    await get().loadPortfolio(aid);
    return fill;
  },

  runPortfolioBacktest: async (skillId, config) => {
    const res = await ipcInvoke<BacktestResult>("portfolio_backtest_run", {
      skillId,
      symbols: null,
      config: config ?? null,
    });
    set({ portfolioBacktest: res });
  },
}));
