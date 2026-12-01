export type PageId =
  | "desk"
  | "harness"
  | "skills"
  | "automation"
  | "portfolio"
  | "review"
  | "settings";

export interface AppPreferences {
  default_market: string;
  offline_demo_mode: boolean;
  disclaimer_accepted_at?: string | null;
  onboarding_completed: boolean;
}

export interface StreamEvent {
  topic: string;
  data: unknown;
  timestamp: string;
}

export interface MacroIndexQuote {
  symbol: string;
  name: string;
  market_id: string;
  category: string;
  price: number | null;
  change: number | null;
  pct_chg: number | null;
  currency: string;
  currency_symbol: string;
  session_desc: string;
  is_active: boolean;
  is_crypto: boolean;
  high: number | null;
  low: number | null;
  volume_desc: string;
  source: string | null;
  fetched_at: string | null;
}

export interface SectorStockRef {
  symbol: string;
  name: string;
  price: number;
  pct_chg: number;
  role_tag: string;
  reason: string;
}

export interface SectorMomentumItem {
  id: string;
  name: string;
  direction: "gain" | "loss";
  chg_5d: number;
  chg_today: number;
  heat_score: number;
  key_stock: SectorStockRef;
  logic_summary: string;
}

export interface SectorSnapshot {
  as_of: string;
  covered: number;
  total: number;
  rows: Array<{
    code: string;
    name: string;
    change_pct: number;
    five_day_pct: number | null;
    members: {
      listed: number;
      traded: number;
      advancers: number;
      decliners: number;
      leader: { name: string; symbol: string; change_pct: number } | null;
    } | null;
  }>;
}

export interface MarketRumorItem {
  id: string;
  time: string;
  title: string;
  sector: string;
  related_symbols: string[];
  content: string;
  reliability: string;
  impact_type: string;
  ai_risk_alert: string;
}

export interface WatchlistQuote {
  symbol: string;
  name?: string | null;
  last: number;
  open: number;
  high: number;
  low: number;
  close_prev: number;
  volume: number;
  turnover: number;
  pct_chg: number;
  volume_ratio?: number | null;
  source: "provider" | "cache" | "demo";
  time: string;
}

export interface ChartCandle {
  time: string;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
  turnover: number;
  ma5: number | null;
  ma20: number | null;
}

export interface ChartSeriesResponse {
  symbol: string;
  name: string;
  period: string;
  candles: ChartCandle[];
  latest_price: number;
  price_as_of: string | null;
  price_source?: "provider" | "cache";
  prev_close: number;
  pct_chg: number;
  atr14: number | null;
  high_20d: number | null;
  low_20d: number | null;
}

export interface TakeProfitTarget {
  target_price: number;
  close_ratio: number;
}

export interface TradePlan {
  id: number;
  account_id: number;
  symbol: string;
  side: "BUY" | "SELL";
  entry_low: number;
  entry_high: number;
  stop_loss: number;
  take_profits: TakeProfitTarget[];
  max_risk_amt: number;
  planned_qty: number;
  status: "draft" | "active" | "executed" | "invalidated";
  thesis?: string | null;
  created_at?: string;
  updated_at?: string;
}

export interface AlertEvent {
  id: number;
  rule_id: number | null;
  symbol: string;
  triggered_at: string;
  message: string;
  snapshot: Record<string, unknown>;
}

export interface JevDecision {
  model: string;
  action_bias: string;
  action_bias_label: string;
  risk_severity: number;
  risk_severity_label: string;
  impacts_active_plan: number;
  confidence: number;
  escalated_to_llm: boolean;
  latency_ms: number;
}

export interface WatcherCard {
  mode: string;
  model_used: string;
  symbol: string;
  rule_type: string;
  trigger_price: number;
  attribution: string;
  jev_decision?: JevDecision | null;
  evidence_ids: string[];
}

export interface Position {
  symbol: string;
  name?: string | null;
  total_qty: number;
  sellable_qty: number;
  avg_cost: number;
  close_price: number;
  market_val: number;
  unrealized_pnl: number;
  pnl_ratio: number;
}

export interface AccountInfo {
  id: number;
  name: string;
  mode: "paper" | "live_manual" | "live_broker";
  initial_cash: number;
  cash: number;
}

export interface AccountSummary {
  account: AccountInfo;
  total_asset: number;
  market_val: number;
  total_pnl: number;
  total_pnl_ratio: number;
  position_ratio: number;
  positions: Position[];
}

export interface TradeFill {
  id: number;
  account_id: number;
  symbol: string;
  side: "BUY" | "SELL";
  qty: number;
  price: number;
  fee_commission: number;
  fee_stamp: number;
  fee_transfer: number;
  trade_time: string;
  broker_ref?: string | null;
  plan_id?: number | null;
}

export interface SkillScheduleRecord {
  id: number;
  skill_id: string;
  enabled: boolean;
  run_time: string;
  last_run_at?: string | null;
  last_hit_count?: number | null;
}

export interface SkillRecord {
  id: string;
  name: string;
  version: string;
  category: string;
  origin: "builtin" | "user" | "community";
  status: "installed" | "unverified";
  markets: string[];
  offline_capable: boolean;
  permissions: string[];
  default_schedule?: string | null;
  summary_text: string;
  warmup_bars: number;
  schedule?: SkillScheduleRecord | null;
  updated_at: string;
}

export interface ParamSpec {
  label: string;
  type: "integer" | "number" | "boolean";
  default: number | boolean;
  min?: number;
  max?: number;
  step?: number;
}

export interface GateResult {
  gate: string;
  passed: boolean;
  detail: string;
}

export interface SkillDetail {
  record: SkillRecord;
  skill_md: string;
  body_md: string;
  rule_dsl: Record<string, unknown>;
  params_schema: {
    schema_version: string;
    params: Record<string, ParamSpec>;
  };
  benchmark?: Record<string, unknown> | null;
  validation: {
    passed: boolean;
    warmup_bars: number;
    max_depth: number;
    node_count: number;
    gates: GateResult[];
  };
  versions: Array<{ version: string; created_at: string; note: string }>;
}

export interface SkillHit {
  symbol: string;
  name: string;
  date: string;
  close: number;
  pct_chg: number;
  rank_score?: number | null;
  evidence: Record<string, number>;
  sector?: string | null;
  concepts?: string[] | null;
  board_tag?: string | null;
}

export interface ThemeGroup {
  name: string;
  count: number;
  stocks: string[];
}

export interface SkillEvalResult {
  skill_id: string;
  skill_version: string;
  target_date: string;
  warmup_bars: number;
  total_universe: number;
  evaluated_count: number;
  hits: SkillHit[];
  sector_groups?: ThemeGroup[];
  concept_groups?: ThemeGroup[];
  skipped: Array<{ symbol: string; reason: string }>;
}

export interface BacktestResult {
  total_return_pct: number;
  annualized_return_pct: number;
  max_drawdown_pct: number;
  sharpe_ratio: number;
  win_rate_pct: number;
  profit_loss_ratio: number;
  total_trades: number;
  daily_nav: Array<{
    date: string;
    total_asset: number;
    cash: number;
    market_val: number;
    nav: number;
    drawdown_pct: number;
    holding_count: number;
  }>;
  trades: Array<{
    symbol: string;
    entry_date: string;
    entry_price: number;
    exit_date: string;
    exit_price: number;
    qty: number;
    pnl: number;
    return_pct: number;
    holding_days: number;
    exit_reason: string;
  }>;
  skipped_logs: string[];
}

export interface HarnessPhaseEvent {
  id: string;
  kind: string;
  title: string;
  detail: string;
  status: "running" | "done" | string;
  timestamp: string;
}

export interface ToolTrace {
  evidence_id: string;
  tool_name: string;
  timestamp: string;
  data: unknown;
  summary: string;
}

export interface HarnessArtifact {
  kind: string;
  title: string;
  payload: Record<string, unknown>;
  skill_draft?: Record<string, unknown> | null;
}

export interface HarnessStep {
  id: string;
  role: "user" | "assistant" | "tool";
  mode: string;
  content: string;
  artifact_kind?: string | null;
  artifacts: HarnessArtifact[];
  evidence_ids: string[];
  created_at: string;
}

export interface ProceduralRule {
  id: number;
  rule_code: string;
  title: string;
  content: string;
  category: "risk" | "entry" | "exit" | "timing" | "custom";
  is_active: boolean;
  is_system: boolean;
  created_at: string;
  updated_at: string;
}

export interface SemanticEntity {
  id: number;
  symbol: string;
  name: string;
  sector?: string | null;
  business_logic?: string | null;
  catalysts?: string | null;
  historical_lessons: string[];
  win_rate_stats?: Record<string, unknown> | null;
  updated_at: string;
}

export interface MemoryProposal {
  id: number;
  proposal_type: string;
  target_key?: string | null;
  title: string;
  reasoning: string;
  proposed_content: Record<string, unknown>;
  status: string;
  created_at: string;
}

export interface JevConfig {
  enabled: boolean;
  base_url: string;
  model: string;
  confidence_threshold: number;
  use_in_watcher: boolean;
  use_in_routing: boolean;
  use_in_planner_review: boolean;
  has_key_configured?: boolean;
}

export interface LlmConfig {
  provider: string;
  base_url: string;
  model_strong: string;
  model_fast: string;
  timeout_sec: number;
  monthly_budget_tokens: number;
  used_tokens: number;
  budget_month: string;
  has_key_configured?: boolean;
  jev?: JevConfig;
}

export interface RiskConfig {
  max_single_stock_ratio: number;
  max_total_position_ratio: number;
  min_cash_reserve_ratio: number;
  max_drawdown_limit: number;
  block_st_stocks: boolean;
  enabled?: boolean;
}

export interface RiskSkillBinding {
  redline_skill_id: string;
  redline_enabled: boolean;
  disabled_discipline_ids: string[];
}

export interface DbStats {
  home_dir: string;
  workbench_bytes: number;
  market_bytes: number;
  bars_1d_count: number;
  bars_intraday_count: number;
  skills_count: number;
  memory_rules_count: number;
}

export type ScheduledTaskKind =
  | "premarket_recommend"
  | "harness_prompt"
  | "skill_eval"
  | "whole_market_screen"
  | "market_sync";

export type ScheduledPoolScope = "core" | "active" | "market";

export interface ScheduledTaskRecord {
  id: string;
  name: string;
  description: string;
  task_kind: ScheduledTaskKind;
  enabled: boolean;
  run_time: string;
  weekdays_only: boolean;
  pool_scope: ScheduledPoolScope;
  skill_id?: string | null;
  prompt: string;
  is_builtin: boolean;
  last_run_at?: string | null;
  last_status?: "success" | "failed" | string | null;
  last_hit_count?: number | null;
  last_thread_id?: string | null;
  last_summary?: string | null;
  created_at: string;
  updated_at: string;
}

export interface ScheduledTaskRunRecord {
  id: string;
  task_id: string;
  task_name: string;
  task_kind: ScheduledTaskKind;
  status: "success" | "failed" | string;
  started_at: string;
  finished_at?: string | null;
  duration_ms?: number | null;
  model_used: string;
  hit_count: number;
  thread_id?: string | null;
  summary: string;
  hits: Array<{
    symbol: string;
    name: string;
    date?: string;
    close?: number;
    pct_chg?: number;
    rank_score?: number | null;
    sector?: string | null;
    concepts?: string[] | null;
    board_tag?: string | null;
    evidence?: Record<string, number>;
  }>;
  error_message?: string | null;
}

export interface BoundSkillSchedule {
  skill_id: string;
  skill_name: string;
  enabled: boolean;
  run_time: string;
  last_run_at?: string | null;
  last_hit_count?: number | null;
}

export interface AutomationOverview {
  tasks: ScheduledTaskRecord[];
  runs: ScheduledTaskRunRecord[];
  skill_schedules: BoundSkillSchedule[];
}
