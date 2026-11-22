# AF Selector 桌面端炒股工作台技术架构方案

**版本**：v1.0 · **日期**：2026-11-22 · **适用范围**：`desktop/`（macOS / Rust 原生桌面端）  
**关联文档**：[量化研究工作台 PRD](./2026-11-22-quant-workbench-prd.md) · [桌面端说明](../../desktop/README.md)

---

## 1. 背景与现状诊断

当前 `desktop/`（`AF Selector`）已经具备扎实的**盘后量化研究底座**：
- **原生轻量壳**：Rust（Edition 2024 / 1.94+）结合 `tao 0.35` + `wry 0.55` 驱动系统 WebView，单二进制分发，无 Electron 运行时开销。
- **确定性本地 Harness**：`src/lab/engine/` 实现了带拓扑校验、节点产物复用、取消/崩溃恢复（`job-locks/`）、幂等业务键和不可变版本快照的 DAG 执行引擎。
- **多协议行情适配**：`src/source.rs` 与 `src/mcp_client/` 已支持同花顺 MCP（Streamable HTTP/SSE）、同花顺官方 REST API、自定义 MCP、自定义 HTTP 与本机 CLI 适配器，凭据统一托管于 macOS 钥匙串（`security-framework`）。
- **离线与后台调度**：支持纯离线研究（`--offline`）、CLI 调试入口（`--lab`）以及基于 macOS `LaunchAgent` 的盘后定时补跑（`src/agent.rs`）。

但要将其演进为个人日常实战可用的**炒股工作台**，现有架构存在 4 个关键断层：

| 维度 | 现有代码现状 | 实战炒股工作台的缺口 |
|---|---|---|
| **时间维度** | 仅支持盘后日线（`1d`）与手动单次 MCP 快照 | 缺少盘中分时/多周期 K 线（1m/5m/15m/60m/日/周）、实时盘口流与盘中条件预警 |
| **交易闭环** | 止步于“选股信号 + T+1/T+5 事后统计” | 缺少“自选跟踪 → 交易计划（入场/止损/仓位） → 持仓与成交账本（A 股 T+1/税费） → 事前风控 → 复盘归因”完整闭环 |
| **进程与前端** | `main.rs` 单线程同步 `mpsc` + `evaluate_script` 串行回传；`include_str!()` 拼接 160KB+ 原生 JS（`studio.js` 已 73KB） | 无法支撑盘中高频推送、并发任务与 AI 流式响应；原生 DOM 拼接难以维护多窗格盯盘与专业金融图表 |
| **存储与策略** | `screening.sqlite`（`store.rs`）与 `research.sqlite`（`lab/`）双库并存；`lab/pattern.rs` 策略为硬编码枚举 | 存在历史双库冗余与写锁竞争；缺少用户可编排的声明式策略规则与资金级 A 股组合回测 |

---

## 2. 架构设计原则与边界

1. **计算与真相留在 Rust**：所有行情聚合、技术指标、持仓成本、A 股 T+1 冻结、税费核算、风控拦截与回测净值均由 Rust 确定性执行；前端 UI 与 AI 模型仅负责呈现、意图拆解与编排，严禁在前端或模型侧估算交易数字。
2. **盘中实时态与盘后快照态隔离**：盘中盯盘与预警走内存环形缓存与节流事件推送；盘后研究、回测、账本对账继续沿用不可变快照与事务落盘。
3. **保留离线优先与零外网依赖**：前端构建产物编译期打包进桌面端并通过本地自定义协议加载；无行情 Key 与无模型 Key 时，离线研究、手工记账、历史回测与复盘全部可用。
4. **风控前置、执行解耦**：首期闭环聚焦“交易计划 → 纸面模拟/手工账本/交割单导入 → 复盘归因”；券商实盘下单通过独立 `BrokerAdapter` Trait 预留，任何委托动作必须经过风控网关与人工二次确认，AI 永远无直接下单权限。

---

## 3. 总体分层架构

```mermaid
flowchart TB
    subgraph UI["工作台 UI 层（desktop/ui · Vite + TS + Lightweight Charts）"]
        V1["今日盯盘（分时/K线/预警）"]
        V2["选股与策略（工作流/回测）"]
        V3["持仓与账本（计划/交割单）"]
        V4["复盘与 AI 助手"]
    end

    subgraph IPC["异步通信与事件总线（Tokio + Custom Protocol af://）"]
        RPC["并发 RPC 路由（req_id）"]
        BUS["PubSub 推送总线（100-250ms 批合并）"]
    end

    subgraph CORE["Rust 核心业务域"]
        MKT["行情与预警引擎\n(market/feed · alert)"]
        TRD["交易与风控核心\n(watchlist · plan · ledger · risk · broker)"]
        LAB["研究 Harness 与回测\n(lab/engine · dsl · backtest)"]
        AI["双轨 AI 投研层\n(离线规则 + 可选 LLM Planner)"]
    end

    subgraph STORE["本地分层存储与外部源"]
        DB1[("workbench.sqlite\n核心账本/计划/研究/任务")]
        DB2[("market.sqlite\n多周期K线/日历/元数据")]
        KC["macOS Keychain\n行情与模型凭据"]
        EXT["外部行情与工具\n(同花顺 MCP/REST · 自定义 MCP/HTTP/CLI)"]
    end

    UI <-->|"RPC 请求/响应"| RPC
    BUS -->|"增量事件推送"| UI
    RPC --> MKT & TRD & LAB & AI
    MKT -->|"Tick / 预警事件"| BUS
    TRD -->|"盈亏 / 风控事件"| BUS
    LAB -->|"DAG 进度"| BUS
    AI -->|"流式 Token"| BUS
    MKT -->|"价格触发"| TRD
    AI -->|"Tool Calling"| LAB & TRD & MKT
    TRD & LAB & AI --> DB1
    MKT & LAB --> DB2
    MKT & AI --> KC
    MKT <--> EXT
```

---

## 4. 核心子系统技术设计

### 4.1 运行时、IPC 与自定义协议（升级 `main.rs`，新增 `src/ipc/`）

#### 1) Tokio 多线程运行时
- 将 `main.rs` 的单线程 `mpsc::channel` 替换为内置 `tokio::runtime::Runtime`（`Cargo.toml` 已有 `tokio 1`，补齐 `rt-multi-thread` 与 `sync` feature）。
- UI 线程仅保留 `tao` 事件循环与 `wry` WebView 句柄；所有 IO、数据库查询、行情拉取与回测计算在 Tokio 工作线程池中异步/阻塞池（`spawn_blocking`）并发执行。

#### 2) 双向通信契约
- **请求/响应通道（Command RPC）**：
  - 请求：`{ "id": 42, "op": "trade.plan.save", "payload": { ... } }`
  - 响应：`{ "id": 42, "ok": true, "data": { ... } }` 或 `{ "id": 42, "ok": false, "error": { "code": "...", "message": "..." } }`
  - 支持前端 `AbortController` 语义映射为后端 `op: "engine.cancel"` 或流式取消。
- **服务端推送通道（Event Bus）**：
  - 后端使用 `tokio::sync::broadcast::Sender<ServerEvent>`。
  - 在桥接至 `tao::event_loop::EventLoopProxy` 前增加 **100ms–250ms 节流与合并器**：同一窗口内同一标的多次 `quote.tick` 仅保留最新快照，批量封装为单次 `window.__af_dispatch_batch([...])` 调用，避免 WebView 主线程抖动。
  - 核心事件主题：`quote.tick`、`alert.triggered`、`portfolio.updated`、`job.progress`、`ai.delta`。

#### 3) 静态资源加载
- 通过 `wry::WebViewBuilder::with_custom_protocol("af", ...)` 从编译期嵌入的静态资源包提供 `af://app/index.html` 与 JS/CSS chunk，保持严格 CSP（`default-src 'self' af:; connect-src 'none'`），杜绝前端直接外联泄露密钥或产生网络依赖。

---

### 4.2 多周期行情总线与盘中预警引擎（扩展 `src/source.rs`，新增 `src/market/`）

#### 1) 行情提供者抽象（`MarketProvider`）
将现有 `source.rs` 的同步函数演进为统一能力声明接口，兼容已有 5 种协议（`HithinkMcp`、`Hithink`、`Mcp`、`Http`、`Cli`）：

```rust
pub struct ProviderCapabilities {
    pub daily_bars: bool,
    pub intraday_bars: bool,      // 1m / 5m / 15m / 60m
    pub realtime_snapshot: bool,  // 盘中快照
    pub push_stream: bool,        // 是否支持 WebSocket/SSE 主动推送
    pub batch_limit: usize,       // 如同花顺单批上限 10 只
}
```

#### 2) 交易时段状态机与按需订阅（`market/feed.rs`）
- **交易时段判断**：结合交易日历与上海时区（`UTC+8`）划分为 `PreMarket`（09:15–09:25）、`Trading`（09:30–11:30、13:00–15:00）、`LunchBreak`、`PostMarket`（15:00+）、`Closed`。
- **分级订阅池**：盘中仅拉取三类标的——**当前打开图表标的**（高频 3s）+ **当前持仓与开启预警的自选股**（中频 5s–10s）+ **普通自选列表**（低频 15s–30s），严格控频并自动退避限流错误（HTTP 429 / 业务额度错误）。
- **本地 K 线合成与指标计算（`market/indicator.rs`）**：在 Rust 侧完成 1m → 5m/15m/60m 聚合及 MA/EMA/MACD/BOLL/ATR/量比计算，保证图表显示值与策略判定值完全同源。

#### 3) 盘中预警引擎（`market/alert.rs`）
- **规则类型**：
  - 价位条件：`last >= target` / `last <= target`（自动同步交易计划的买点、止损、止盈位）。
  - 涨跌幅异动：当日涨跌幅或 5 分钟涨速超过阈值。
  - 量能异动：实时量比或换手率突破阈值。
  - 策略临近预警：当前价/量已接近某策略阈值（如距 20 日前高 < 1%）。
- **状态机与通知**：每条规则维护 `Armed → Triggered → Cooldown(N min) → Armed` 状态，避免同一价位反复刷屏；触发时写库、推送 `alert.triggered` 事件并调用 macOS 原生通知（`osascript` 或 `objc2-user-notifications`），点击可定位到标的与对应交易计划。

---

### 4.3 交易工作台核心域（新增 `src/trade/`）

#### 1) 自选与跟踪池（`trade/watchlist.rs`）
- 支持多分组（如“核心观察”、“持仓跟踪”、“放量突破候选”、“板块池”），支持与 `data_pools` 单向导出或双向同步。
- 每个自选条目可记录：来源运行（`source_run_id`）、逻辑标签、关键支撑/压力位、置顶排序与备注。

#### 2) 交易计划（`trade/plan.rs`）
- 强调“先计划、后交易”，计划对象包含：
  - 标的、方向（买/卖）、目标价格区间 `[entry_low, entry_high]`、止损价 `stop_loss`、分批止盈目标 `take_profits[]`、计划仓位上限、策略/逻辑说明、有效期。
  - **自动仓位计算器**：根据账户总资产、单笔最大风险比例（如 1%–2%）与止损距离，自动按 100 股一手向下取整计算建议股数与盈亏比 `R = (target - entry) / (entry - stop_loss)`。
  - 支持一键将 `entry / stop_loss / take_profit` 同步为盘中预警规则。

#### 3) 持仓与成交账本（`trade/ledger.rs`）
- **账户隔离**：`account_type` 明确区分 `paper`（模拟盘）、`live_manual`（实盘手工/交割单账本）、`live_broker`（未来实盘对接），所有汇总指标默认隔离统计。
- **A 股精确清算规则**：
  - **T+1 冻结**：维护 `total_qty` 与 `sellable_qty`；当日买入成交计入 `total_qty` 但不增加 `sellable_qty`，下一交易日开盘前自动解冻。
  - **交易费用模板**（可按账户配置）：买入收取佣金（默认万分之 2.5，最低 5 元）+ 过户费；卖出收取佣金 + 过户费 + 印花税（0.05%）。
  - **成本核算**：支持移动加权平均成本与摊薄成本双口径，支持分红/送股/转增除权记录调整持仓股数与成本。
- **交割单 CSV 导入**：复用现有 `lab/data/csv_import.rs` 的字段映射、前 20 行预览与行级校验机制，按 `(account_id, trade_date, broker_trade_no)` 幂等去重；修正历史成交时自动重算后续持仓快照并保留修订日志。

#### 4) 事前风控网关（`trade/risk.rs`）
所有交易计划生效检查、模拟下单或未来实盘下单均必须通过 `RiskGate::evaluate()`：
- 单只标的仓位占比上限（如 ≤ 20%）。
- 单一行业/板块集中度上限（需标的元数据具备行业字段时启用）。
- 账户总仓位上限与最低现金留存比例。
- 单日/单月最大回撤熔断（触及后禁止新建买入计划或触发强提示）。
- 标的交易状态拦截：停牌、ST 风险警示、已触及涨跌停板提醒。

#### 5) 执行适配层（`trade/broker.rs`，预留扩展）
```rust
pub trait BrokerAdapter: Send + Sync {
    fn mode(&self) -> AccountMode; // Paper | ExternalBridge
    fn preview_order(&self, req: &OrderRequest) -> Result<OrderPreview>;
    fn submit_order(&self, req: &OrderRequest, confirm_token: &str) -> Result<OrderReceipt>;
    fn cancel_order(&self, order_id: &str) -> Result<()>;
    fn sync_account(&self) -> Result<AccountSnapshot>;
}
```
- 首期仅内置 `PaperBroker`（按盘中最新价/盘口或次日开盘价模拟撮合）。
- 后续实盘对接通过本机桥接适配器（如对接 QMT / miniQMT / PTrade）实现，强制要求 UI 弹窗生成的短时 `confirm_token` 并完整落盘审计日志。

---

### 4.4 策略规则 AST 与 A 股组合回测（升级 `src/lab/`，新增 `src/backtest/`）

#### 1) 声明式策略 DSL（`lab/dsl.rs`）
- 保留 `BreakoutRules` 与 `Pattern::{VolumeBreakout, QuietPullback}` 作为内置高速模板。
- 新增 JSON 声明式条件树，支持 `AND / OR / NOT` 组合及基础指标原语（`CLOSE / HIGH / LOW / VOL / SMA / EMA / MAX / MIN / ATR / PCT_CHG / TURNOVER`），策略版本依然存入 `data_strategies` 实现不可变版本管理。

#### 2) A 股组合回测引擎（`backtest/engine.rs`）
作为新工具节点 `portfolio_backtest` 注册到现有 `lab/engine/` DAG 中，天然复用任务队列、取消、缓存与导出能力：
- **输入**：信号产物（来自 `replay` 或心法节点）+ 资金参数（初始资金、最大持仓只数、等权/按风险定仓、调仓频率、撮合价类型如 `next_open / vwap / close`、滑点、费率、基准指数）。
- **A 股撮合约束**：
  - 信号发生在 T 日收盘后，最早于 T+1 日撮合，严禁未来函数。
  - T+1 一字涨停（`open == high == low == close` 且涨幅达板）禁止买入；一字跌停禁止卖出并顺延。
  - 停牌标的顺延；资金不足 100 股一手跳过并记录未成交原因；严格执行 T+1 卖出冻结。
- **输出产物**：日度净值与现金/持仓对账表、基准超额曲线、年化收益、最大回撤、夏普比率、胜率、盈亏比、换手率、逐笔成交明细与未成交日志。

---

### 4.5 双轨 AI 投研助手（升级 `src/lab/chat.rs`，新增 `src/ai/`）

- **轨道 A：本地确定性引擎（保留现状）**  
  断网或未配置模型 Key 时，继续通过 `lab/chat.rs` 完成回放、参数比较、个股证据解释和工作流调用。
- **轨道 B：可选 LLM Planner（`ai/planner.rs`）**  
  - 支持配置 OpenAI 兼容 API、Anthropic Claude 或本机 Ollama（密钥统一存入 macOS Keychain）。
  - 将内部 Rust 工具（`market.snapshot`、`lab.replay`、`lab.compare`、`lab.explain`、`backtest.run`、`trade.ledger.summary`、`trade.plan.draft`）与已连接的外部 MCP 工具（公告、财报、新闻）封装为统一 Tool Schema。
  - **严格安全边界**：
    1. **证据绑定**：模型回答中凡涉及行情、指标、盈亏与回测结果，必须通过 Tool Calling 获取并在 UI 中渲染可点击的 `run_id / ledger_id` 证据卡片。
    2. **只读与草稿原则**：LLM 仅可生成“交易计划草稿”或“策略/工作流草稿”，禁止调用正式下单、修改定时调度或删除账本数据。

---

### 4.6 数据存储收敛设计（整合 `src/store.rs` 与 `src/lab/data/`）

将历史遗留的 `screening.sqlite` 迁移并下线，收敛为**冷热分离的双库架构**（均位于 `~/Library/Application Support/AF Selector/`，启用 `WAL` + `foreign_keys=ON`）：

#### 1) `workbench.sqlite`（核心业务与资产库，支持一键备份）
在现有 `research.sqlite` 的 `data_*` 与 `lab_*` 表基础上，新增以下业务域表：

| 表名 | 核心字段 | 说明 |
|---|---|---|
| `app_settings` | `key PRIMARY KEY`, `value_json`, `updated_at` | 替代原 `screening.sqlite.settings`，存行情源、风控阈值、AI 模型配置 |
| `watchlists` / `watchlist_items` | `id`, `name`, `symbol`, `source_run_id`, `tags_json`, `note`, `sort_order` | 自选分组与标的跟踪上下文 |
| `trade_plans` | `id`, `account_id`, `symbol`, `side`, `entry_low`, `entry_high`, `stop_loss`, `take_profits_json`, `max_risk_amt`, `planned_qty`, `status`, `thesis` | 盘前/盘中交易计划，状态含 `draft / active / executed / invalidated` |
| `alert_rules` / `alert_events` | `id`, `symbol`, `rule_type`, `params_json`, `state`, `cooldown_sec`, `plan_id`, `triggered_at`, `snapshot_json` | 盘中预警规则与触发历史 |
| `accounts` | `id`, `name`, `mode(paper/live_manual/live_broker)`, `initial_cash`, `fee_config_json` | 多账户隔离 |
| `trades_fills` | `id`, `account_id`, `symbol`, `side`, `qty`, `price`, `fee_commission`, `fee_stamp`, `fee_transfer`, `trade_time`, `broker_ref`, `plan_id`, `source_run_id` | 不可变成交流水（交割单/模拟/手工），支持幂等去重 |
| `position_snapshots` | `account_id`, `day`, `symbol`, `total_qty`, `sellable_qty`, `avg_cost`, `close_price`, `unrealized_pnl` | 每日收盘持仓与净值快照，支撑资金曲线与月度归因 |
| `trade_journals` | `id`, `day`, `symbol`, `plan_id`, `fill_id`, `content_md`, `tags_json`, `ai_summary_md` | 盘后复盘日志与计划执行偏差记录 |

#### 2) `market.sqlite`（可重建的高频行情缓存库）
- 存放 `market_calendars`、`instruments`（代码、名称、交易所、行业、ST/上市日期）、`bars_1d`、`bars_intraday`（1m/5m 滚动保留近 30–60 交易日）、`adjust_factors`。
- 与 `workbench.sqlite` 物理隔离，彻底消除盘中行情写入对账本/研究事务的写锁竞争，且支持用户随时清理重建而不影响个人资产与研究记录。

#### 3) 兼容迁移策略
- 首次升级启动时检测 `screening.sqlite` 与 `research.sqlite`，在只读备份旧库后通过一次性事务迁移至 `workbench.sqlite` 与 `market.sqlite`（使用 `PRAGMA user_version` 管控版本演进）。

---

### 4.7 前端工程化与图表层（新增 `desktop/ui/`）

当前 4 个无构建 JS 文件（`workbench.js` / `research.js` / `skills.js` / `studio.js`）合计超 160KB，继续堆叠盘中多窗格将失去可维护性。建议升级为轻量化前端工程：
- **技术栈**：`Vite` + `TypeScript` + `Preact`（或 `Vue 3`，包体积小、响应式性能好）+ `TradingView Lightweight Charts`（开源金融图表，原生支持蜡烛图、分时面积图、成交量副图、买卖点 Marker、可拖拽止损/止盈水平线）。
- **状态架构**：按领域拆分为 `marketStore`（高频 Tick 独立订阅，避免触发全页重渲染）、`tradeStore`（自选/计划/持仓）、`labStore`（项目/策略/DAG 运行）、`aiStore`（会话与流式消息）。
- **构建集成**：根目录 `Makefile` 与 `desktop/bundle.sh` 增加 `npm --prefix desktop/ui run build`，Rust 编译期嵌入 `desktop/ui/dist/`，开发态支持通过环境变量指向 Vite Dev Server 实现热更新。

---

## 5. 工作台信息架构（盘前 / 盘中 / 盘后一体化）

| 一级导航 | 适用时段 | 核心视图与交互 | 解决的实战痛点 |
|---|---|---|---|
| **今日盯盘** | 盘前 / 盘中 | 左：自选与持仓实时列表（现价、涨跌、量比、距计划价偏离）；中：分时 / 多周期 K 线（叠加买卖点、支撑压力、止损止盈线、策略信号）；右：交易计划面板 + 盘口与预警流 + 快捷模拟/记账 | 盘中一眼掌握“持仓盈亏、谁触发了买点/止损位、为什么异动” |
| **选股与策略** | 盘前 / 盘后 | 复用现有“策略中心 + 策略研究 + 工作流编辑器”，新增声明式条件构造器与**组合回测净值/回撤对比**页；命中标的右键一键加入自选或生成交易计划 | 将选股信号直接转化为可执行观察清单与可验证组合收益 |
| **持仓与账本** | 全时段 | 账户切换（模拟/实盘）、总资产/仓位/当日盈亏/最大回撤卡片、持仓表（含 T+1 可卖股数与成本）、成交流水与交割单 CSV 导入、资金净值曲线 | 精确掌握真实风险敞口与历史真实收益 |
| **复盘与日志** | 盘后 / 周末 | 自动关联当日“策略信号 vs 交易计划 vs 实际成交”，按标的/策略/时间维度做盈亏归因；AI 助手基于真实运行与账本数据生成复盘草稿 | 解决“复盘靠记忆、不知盈亏来源”的闭环断层 |
| **数据与系统** | 配置态 | 复用现有“数据与股票池 + 行情与调度（MCP/REST/CLI + LaunchAgent）”，新增全局风控规则配置、AI 模型配置、数据清理与加密备份 | 统一管理外部连接、自动化任务与风控底线 |

---

## 6. 代码目录演进规划

在现有 `desktop/` 内平滑演进，保留全部既有测试与 `--lab / --tick / --offline` CLI 契约：

```text
desktop/
├── Cargo.toml
├── bundle.sh
├── ui/                         # 新增：Vite + TypeScript + Lightweight Charts 前端工程
│   ├── src/
│   │   ├── views/              # desk / strategy / portfolio / review / settings
│   │   ├── components/         # KlineChart / OrderPlanPanel / AlertToast / DagCanvas
│   │   ├── stores/             # market / trade / lab / ai
│   │   └── ipc/                # 类型安全的 RPC Client 与 EventBus 订阅封装
│   └── dist/                   # 编译产物（由 Rust 嵌入并通过 af:// 提供）
└── src/
    ├── main.rs                 # 升级：Tokio 运行时 + tao/wry + af:// 协议 + EventBus 桥接
    ├── ipc/                    # 新增：统一 RPC 路由、错误码、批合并推送器
    ├── storage/                # 收敛原 store.rs：workbench.sqlite + market.sqlite + 迁移器
    ├── market/                 # 升级原 source.rs + mcp_client：多周期行情、盘中轮询、指标、预警
    ├── trade/                  # 新增：watchlist / plan / ledger / risk / broker
    ├── backtest/               # 新增：A 股组合回测引擎与绩效统计
    ├── ai/                     # 新增：可选 LLM Planner 与 Tool Registry 桥接
    ├── lab/                    # 保留并收敛：data / engine / dsl / pattern / chat（离线确定性）
    ├── agent.rs                # 保留：macOS LaunchAgent 盘后后台调度
    └── model.rs                # 收敛为基础领域类型
```

---

## 7. 分阶段落地路线图

| 阶段 | 周期建议 | 核心交付内容 | 验收标准 |
|---|---|---|---|
| **Phase 1：底座与前端工程化** | 1–2 周 | `main.rs` 切 Tokio + 双向 IPC；`screening.sqlite` 收敛迁移至 `workbench.sqlite` + `market.sqlite`；搭建 `desktop/ui/` 并用 Lightweight Charts 承接现有工作台与 K 线图 | 现有 `cargo test`、`desktop/tests/*.cjs` 与离线验收全通过；100 只标的切换与图渲染 < 100ms；零外网请求 |
| **Phase 2：盘中盯盘与交易闭环** | 2–3 周 | 落地 `market/feed.rs`（盘中分级轮询与分时/多周期聚合）+ `market/alert.rs`（macOS 原生通知）；落地 `trade/`（自选分组、交易计划、A 股 T+1 账本、交割单 CSV 导入、`RiskGate` 与 `PaperBroker`） | 盘中实时刷新不卡顿；交易计划价位可在 K 线可视化并触发预警；模拟盘与实盘手工账本的 T+1 冻结、税费与净值可逐笔对账 |
| **Phase 3：策略 DSL 与组合回测** | 2 周 | 实现 `lab/dsl.rs` 声明式条件树与 `backtest/engine.rs`（A 股涨跌停/停牌/T+1 撮合、净值与最大回撤）；接入现有工作流编辑器与复盘归因页 | 100 只 × 250 日组合回测 < 5 秒；存在一字涨停/停牌测试集时撮合与现金持仓逐日严密对账 |
| **Phase 4：AI 投研与实盘扩展** | 1–2 周 | 落地 `ai/planner.rs`（OpenAI/Claude/Ollama 接入现有工具目录与 MCP 资讯工具，流式输出 + 证据卡片）；按需补充外部券商 `BrokerAdapter` 桥接协议 | 无 Key 保持离线模式零降级；有 Key 时 AI 生成的复盘与计划全部带可核验 `run_id / ledger_id` 引用且无写单越权 |

---

## 8. 关键技术风险与缓解措施

| 风险 | 影响 | 缓解方案 |
|---|---|---|
| **盘中高频刷新导致 WebView 卡顿或行情源限流** | 界面掉帧、API 额度耗尽 | 后端强制 100ms–250ms 批合并推送；按“活跃图 > 持仓/预警 > 普通自选”分级控频；遇 429/额度错误自动指数退避并降级提示 |
| **SQLite 并发写锁冲突** | 盘中行情落盘阻塞记账或回测提交 | 物理拆分 `market.sqlite` 与 `workbench.sqlite`；双库启用 `WAL` + `busy_timeout(8s)`；高频 Tick 先写内存环形缓冲，按分钟批量落盘 |
| **A 股账本核算偏差（除权/T+1/税费）** | 持仓成本与真实券商对不上 | 清算逻辑全部内置单元测试覆盖常见边界（分红送转、跨日 T+1 解冻、最低 5 元佣金、部分卖出）；支持导入券商交割单覆盖校准并留存修订记录 |
| **AI 模型幻觉或误操作交易数据** | 给出错误价位或误改计划/调度 | 强制数字来源于 Rust Tool 产物并展示证据来源；AI 工具权限严格限制在只读查询与草稿生成，所有正式生效动作由用户显式点击确认 |
