# AI 原生本地炒股工作台技术架构方案

**版本**：v1.0 · **日期**：2026-11-22 · **形态**：纯本地桌面端（Tauri 2 + Rust + React/TypeScript）

---

## 1. 定位与核心设计决策

本方案从第一性原理出发，不继承任何历史代码包袱，面向个人交易者设计一套**纯本地、AI 原生、以交易决策与复盘闭环为核心**的炒股工作台。

| 决策维度 | 最终选型 | 架构含义 |
|---|---|---|
| **市场与交易风格** | **通用实战定位**（市场无关抽象，首发默认 A 股） | 通过 `MarketProfile` 参数化交易时段、涨跌停、T+1/T+0、每手股数与税费模板，无缝扩展港股/美股/ETF |
| **交易执行深度** | **决策 + 交易计划 + 模拟/手工账本**（不碰实盘下单） | 零合规与误下单风险；聚焦“盘前筛选 → 计划制定 → 盘中异动 → 模拟/手工入账 → 复盘归因”闭环 |
| **AI 角色定位** | **AI 原生核心（Multi-Agent）** | 4 个专职 Agent 贯穿盘前选股、计划起草、盘中异动归因与盘后复盘，配合本地分层持续记忆越用越懂用户 |
| **技术栈与部署** | **Tauri 2 + Rust 核心 + React/TS 前端** | 单机本地运行，轻量低内存、跨平台（macOS/Windows/Linux），行情/账本/记忆与凭据完全留在用户本机 |

---

## 2. 顶层架构原则

1. **双平面严格隔离（确定性数据面 vs 认知编排面）**
   - **Rust 确定性平面**：负责行情采集、多周期 K 线合成、技术指标、规则触发、持仓成本、税费清算、仓位风控与组合回测。毫秒级响应、结果 100% 可复现、断网可用。
   - **Multi-Agent 认知平面**：负责意图拆解、跨源信息综合、逻辑卡片生成、交易计划起草与交易行为归因。Agent 不允许估算或编造任何数值，凡涉及价格、指标、盈亏和回测结果，必须通过 Rust 工具获取并附带 `evidence_id`。
2. **事件驱动唤醒，严禁 LLM 轮询盯盘**
   - 盘中高频行情扫描与价位/量能触发完全由 Rust 规则引擎执行；仅在命中异动或触及交易计划关键价位时，才携带最小上下文唤醒盘中异动 Agent，兼顾低延迟与 Token 成本。
3. **人在回路（Human-in-the-Loop）与透明记忆**
   - Agent 产出的交易计划、纪律更新与复盘标签均先进入结构化待确认卡片，由用户一键采纳或修改。所有沉淀的 AI 交易记忆在界面上透明可见、可随时编辑或删除。

---

## 3. 总体分层架构

```mermaid
flowchart TB
    subgraph UI["Tauri 前端工作台（React 19 · TS · Lightweight Charts · Dockview）"]
        U1["今日工作台\n(盘前/盘中/盘后自适应)"]
        U2["策略与选股实验室\n(DSL/回测)"]
        U3["账本与风控中心\n(模拟/手工/交割单)"]
        U4["复盘与记忆库\n(时间轴/纪律/标的档案)"]
    end

    subgraph IPC["Tauri 2 IPC 与异步事件总线（Tokio）"]
        CMD["Command RPC（强类型命令）"]
        EVT["Stream Channel（150ms 批合并推送）"]
    end

    subgraph AGENT["Multi-Agent 编排内核（Rust Native）"]
        ORCH["Orchestrator 事件编排器"]
        A1["选股与研报 Agent"]
        A2["计划与风控 Agent"]
        A3["盘中异动 Agent"]
        A4["复盘与记忆 Agent"]
        GW["LLM Gateway\n(快慢模型分级路由)"]
    end

    subgraph DOMAIN["Rust 确定性业务核心"]
        MKT["QuoteHub 与规则触发引擎\n(MarketProfile · 多周期 · 指标)"]
        TRD["交易与账本核心\n(Watchlist · TradePlan · Ledger · RiskEngine)"]
        BT["策略 DSL 与组合回测引擎"]
        TOOL["统一 Tool Registry\n(内部 Rust 工具 + MCP 外部插件)"]
    end

    subgraph STORAGE["纯本地分层存储与外部源"]
        DB1[("workbench.sqlite\n业务/账本/Agent/记忆 + FTS5/Vec")]
        DB2[("market.sqlite\n多周期 K 线/日历/复权缓存")]
        KC["系统钥匙串（Keychain / Credential Manager）"]
        EXT["外部数据源与资讯源（MCP Server / REST / WS / CSV）"]
    end

    UI <-->|"RPC"| CMD
    EVT -->|"Tick / 预警 / AI 流式"| UI
    CMD --> ORCH & TRD & MKT & BT
    ORCH --> A1 & A2 & A3 & A4
    A1 & A2 & A3 & A4 --> GW
    A1 & A2 & A3 & A4 -->|"Tool Calling"| TOOL
    TOOL --> MKT & TRD & BT & EXT
    MKT -->|"异动/价位事件"| ORCH
    MKT & TRD & ORCH --> EVT
    TRD & BT & ORCH --> DB1
    MKT & BT --> DB2
    GW & MKT --> KC
    MKT <--> EXT
```

---

## 4. AI-Native Multi-Agent 内核与记忆架构

### 4.1 交易决策与记忆闭环

```mermaid
flowchart LR
    S1["1. 选股与研报 Agent\n(盘前筛选 + 资讯逻辑)"] --> S2["2. 计划与风控 Agent\n(买点/止损 + Rust 风控校验)"]
    S2 --> S3["3. 盘中异动 Agent\n(Rust 规则触发 → AI 归因)"]
    S3 --> S4["4. 模拟 / 手工账本\n(一键模拟成交 / 交割单入账)"]
    S4 -->|"收盘触发"| S5["5. 复盘与记忆 Agent\n(计划偏差 + 盈亏归因)"]
    S5 -->|"沉淀纪律与标的档案"| S1
```

### 4.2 四个专职 Agent 的职责与契约

| Agent | 触发方式 | 允许调用的确定性工具 | 结构化产出 | 默认模型档位 |
|---|---|---|---|---|
| **选股与研报 Agent**（`scanner`） | 盘前/盘后定时或用户指令 | `market.screen`、`backtest.quick`、`mcp.news/filings`、`memory.query_entity` | 候选标的清单、多空逻辑卡片、历史股性回顾 | 强推理模型 |
| **计划与风控 Agent**（`planner`） | 对候选股/自选股点击“起草计划”或对话指令 | `market.levels`（支撑/压力/ATR）、`ledger.account_summary`、`risk.evaluate_plan`、`memory.get_rules` | `TradePlanDraft`（入场区间、止损价、分批止盈、建议股数、R 倍数、失效条件、风控体检结果） | 强推理模型 |
| **盘中异动 Agent**（`watcher`） | **仅由 Rust 规则引擎事件唤醒**（触及计划价位、放量异动、跌破止损、板块共振） | `market.snapshot`、`plan.get_active`、`ledger.position`、`mcp.flash_news` | 异动归因通知卡（触发事实 + 关联计划/持仓影响 + 建议核对动作） | 快速模型 / 本地小模型 |
| **复盘与记忆 Agent**（`reviewer`） | 每日收盘后 / 周末定时或手动触发 | `ledger.fills_by_range`、`plan.vs_execution`、`market.post_performance`、`memory.propose_update` | 每日/每周复盘报告（计划执行率、盈亏归因、行为偏差标签）+ 待确认记忆更新提案 | 强推理模型 |

### 4.3 分层本地交易记忆（Trading Memory）

记忆体系全部存储在本地 `workbench.sqlite`，结合 SQLite `FTS5` 全文检索与 `sqlite-vec` 轻量向量检索（支持本地 Embedding 模型或外部 Embedding API），分为三层：

1. **纪律与风格记忆（Procedural Memory · `memory_rules`）**
   - 存放用户明确确认的交易原则与偏好，例如：“单笔最大亏损不超过总资金 1.5%”、“不参与跌破 20 日均线的标的”、“突破买入需量比 ≥ 1.8”。
   - 每次 `planner` 起草计划与 `watcher` 生成建议前强制注入系统提示词，并在 `RiskEngine` 中将可量化规则自动同步为硬性检查项。
2. **标的与板块档案（Semantic Memory · `memory_entities`）**
   - 按标的/板块维护长期知识卡：核心商业逻辑、历史催化剂、历次操作胜率与踩坑记录。
   - 再次筛选或查看同一标的时，Agent 自动召回历史档案，避免重复犯错。
3. **情景与决策快照（Episodic Memory · `memory_episodes`）**
   - 记录每次交易计划、盘中关键决策与盘后复盘的结构化快照（包含当时大盘环境、个股形态与最终结果），支持按语义检索“历史上类似行情下我做对了什么/做错了什么”。

### 4.4 统一 LLM Gateway（`src-tauri/src/ai/gateway.rs`）

- 原生 Rust 实现，兼容 OpenAI API 协议（覆盖 OpenAI / DeepSeek / 通义千问 / OpenRouter / 本地 Ollama / vLLM）及 Anthropic Claude API。
- 支持**按 Agent 角色绑定不同模型**、Token 用量与月度预算统计、请求超时熔断与流式（SSE）透传至前端。
- 当未配置任何模型 Key 或处于断网状态时，系统自动降级为纯确定性工作台模式，行情、图表、计划、账本、预警与回测全部正常可用。

---

## 5. 核心业务域与数据架构（Rust Core）

### 5.1 市场无关抽象（`MarketProfile`）

通过配置化的市场档案解耦规则差异，默认内置 A 股配置（主板 / 创业板 / 科创板 / 北交所），并预留港股、美股、ETF 配置：

```rust
pub struct MarketProfile {
    pub market_id: String,            // "CN_A" | "HK" | "US"
    pub timezone: String,             // "Asia/Shanghai" | "America/New_York"
    pub currency: String,             // "CNY" | "HKD" | "USD"
    pub lot_size: u32,                // 100 (A股) | 1 (美股)
    pub settlement_days: u8,          // 1 (T+1) | 0 (T+0)
    pub price_limit_pct: Option<f64>, // 0.10 / 0.20 / 0.30 / None
    pub sessions: Vec<SessionRange>,  // 竞价与连续交易时段
    pub fee_template: FeeTemplate,    // 佣金、最低收费、印花税、过户费
}
```

### 5.2 行情总线与规则引擎（`src-tauri/src/market/`）

- **MCP-First 插件架构**：统一定义 `MarketProvider` Trait；内置高性能原生 Provider（支持 REST / WebSocket / 本地 CSV 导入），同时通过内置 MCP Client 接入外部行情、公告、财报与新闻服务。
- **盘中分级控频（`QuoteHub`）**：
  - 内存维护活跃标的环形缓冲（Ring Buffer）与最新盘口快照。
  - 按优先级分级调度：**当前主图打开标的（高频 2–3s） > 持仓股与激活预警标的（中频 5–10s） > 普通自选列表（低频 15–30s）**。
  - 遇数据源限流（HTTP 429 / 额度不足）自动指数退避并在界面状态栏提示，不阻塞 UI。
- **本地多周期聚合与指标计算**：基于 1m/日线缓存由 Rust 本地合成 5m/15m/60m/日/周 K 线，并统一计算 MA/EMA/MACD/BOLL/ATR/量比，确保前端图表数值、预警判断与策略回测 100% 一致。
- **毫秒级规则触发引擎（`AlertEngine`）**：
  - 支持价位条件（计划买点/止损/止盈）、涨速异动、量比异动、指标交叉四类规则。
  - 每条规则维护 `Armed → Triggered → Cooldown → Armed` 防抖状态机；命中后同步完成三件事：① 写入 `alert_events`；② 发送原生系统通知；③ 异步唤醒 `watcher` Agent 补充归因建议。

### 5.3 交易计划、风控与双轨账本（`src-tauri/src/trade/`）

1. **交易计划（`TradePlan`）**
   - 核心字段：账户、标的、方向、入场区间 `[entry_low, entry_high]`、止损价 `stop_loss`、分批止盈目标 `take_profits[]`、最大可承受亏损额 `max_risk_amt`、逻辑摘要、失效条件、状态（`draft / active / partial / completed / invalidated`）。
   - **自动仓位计算**：`planned_qty = floor(max_risk_amt / (entry_price - stop_loss) / lot_size) * lot_size`，同步输出预期盈亏比 `R` 与预计占用仓位比例。
   - **图上联动**：激活的交易计划自动在 K 线图上绘制入场带、止损线、止盈线，并可拖拽微调后自动更新对应预警规则。
2. **双轨账本（`Ledger`）**
   - **模拟盘账户（`paper`）**：支持在盯盘或预警卡片上一键按现价/指定价模拟成交，用于零成本演练交易系统。
   - **实盘手工账户（`manual`）**：支持快捷手工记账与券商交割单 CSV 批量导入（提供字段映射、前 20 行预览与行级校验，按 `(account_id, trade_date, broker_ref)` 幂等去重）。
   - **精确清算**：严格执行 `MarketProfile` 规则（A 股当日买入锁定 `sellable_qty` 次日解冻、买入/卖出差异化税费、分红送转除权调整、移动加权平均成本与已实现/浮动盈亏逐日快照）。
3. **事前风控引擎（`RiskEngine`）**
   - 在交易计划激活或模拟入账前强制体检，返回 `Pass / Warn / Block` 分级提示：
     - 单票仓位占比超限、总仓位超限、单笔风险额超 `max_risk_pct`。
     - 当日/当月账户回撤触及预设熔断线。
     - 标的停牌、ST 风险警示或距涨跌停板不足阈值。

### 5.4 策略 DSL 与组合回测引擎（`src-tauri/src/strategy/`）

- **声明式策略规则（DSL）**：采用 JSON 条件树（支持 `AND / OR / NOT` 嵌套及常用量价/均线/波动率指标原语），既可通过可视化表单编辑，也可由用户用自然语言让 Agent 生成后交由 Rust 校验执行。
- **组合级回测引擎**：输入信号集 + 资金与风控参数（初始资金、最大持仓数、按等权或 R 风险定仓、撮合价如次日开盘/VWAP、滑点与费率），严格模拟市场约束（无未来函数、一字涨跌停不可成交、停牌顺延、T+1 限制、每手取整），输出净值曲线、最大回撤、年化收益、胜率、盈亏比、换手率与逐笔成交账本。

---

## 6. 本地双库存储与安全设计

所有数据存储在本地应用数据目录，按**冷热写入特性**物理拆分为两张 SQLite（均开启 `WAL` 模式、`foreign_keys=ON`、`busy_timeout=8000`）：

### 6.1 `workbench.sqlite`（核心资产、交易与 AI 记忆库）

| 模块域 | 核心数据表 | 关键职责 |
|---|---|---|
| **配置与市场** | `app_settings`, `market_profiles`, `mcp_servers` | 市场规则模板、风控全局阈值、AI 模型路由、外部 MCP 服务注册 |
| **自选与计划** | `watchlists`, `watchlist_items`, `trade_plans` | 自选分组、个股跟踪备注、结构化交易计划与版本状态 |
| **预警系统** | `alert_rules`, `alert_events` | 盘中触发规则、防抖状态与触发快照 |
| **双轨账本** | `accounts`, `trades_fills`, `corporate_actions`, `position_snapshots` | 模拟/手工多账户、不可变成交流水、除权记录、每日持仓与净值快照 |
| **策略与回测** | `strategies`, `backtest_runs`, `backtest_trades` | 不可变策略版本、组合回测摘要与逐笔明细 |
| **Agent 与记忆** | `agent_sessions`, `agent_runs`, `agent_steps`, `memory_rules`, `memory_entities`, `memory_episodes`, `memory_fts`, `memory_vec` | 多智能体执行轨迹、工具证据引用、三层本地交易记忆与全文/向量索引 |

### 6.2 `market.sqlite`（高频行情缓存库，可随时重建）
- `instruments`（代码、名称、交易所、所属行业、状态标记）
- `trading_calendars`（各市场交易日历）
- `bars_1d`（日线与复权因子）
- `bars_intraday`（1m/5m 盘中 K 线，按滚动窗口自动清理过期分片）

### 6.3 隐私与凭据安全
- 所有行情源 API Key、MCP Token 与 LLM API Key 统一存入操作系统钥匙串（macOS Keychain / Windows Credential Manager），SQLite、导出报告与诊断日志中严禁出现明文凭据。
- `workbench.sqlite` 支持一键导出加密备份包，方便本地归档或跨设备迁移。

---

## 7. 桌面端工程栈与界面范式

### 7.1 技术栈选型
- **桌面框架**：**Tauri 2**（原生系统通知、菜单栏/托盘常驻、全局快捷键 `Cmd/Ctrl+K`、原生文件选择器、`tauri-plugin-store` / `keyring`）。
- **IPC 通信**：常规操作走强类型 Tauri `invoke` Command；高频行情、预警、回测进度与 AI 流式文本走 `tauri::ipc::Channel`，并在 Rust 侧做 **150ms 节流合并**。
- **前端工程**：**React 19 + TypeScript + Vite + Tailwind CSS**
  - **状态管理**：`Zustand`（严格分离 `useMarketStore` 高频快照与 `useWorkbenchStore` 低频业务态，避免盘中跳价触发全局重渲染）。
  - **金融图表**：**TradingView Lightweight Charts**（原生高性能 Canvas 渲染，支持分时图、多周期蜡烛图、成交量副图、历史买卖点 Marker、可拖拽的计划入场/止损/止盈水平线）。
  - **多窗格布局**：**Dockview**（支持用户拖拽分屏、保存“盯盘模式 / 研报模式 / 复盘模式”布局预设）。

### 7.2 时段自适应界面范式
顶层收束为 **4 个主工作区 + 1 个全局 AI 指挥条（`Cmd+K`）**：

| 工作区 | 核心定位与视图 |
|---|---|
| **1. 今日工作台** | 随交易时段自动切换焦点：盘前展示“候选选股 + 今日待执行计划”；盘中展示“左：自选/持仓实时表 + 中：分时/多周期 K 线（叠加计划价位线） + 右：异动事件流与快捷模拟/记账”；盘后展示“当日盈亏概览 + 一键启动收盘复盘” |
| **2. 策略与选股实验室** | 可视化/自然语言策略构造、历史区间筛选、组合级回测（净值曲线、回撤、胜率、逐笔交易），命中标的右键直接派发给“计划 Agent” |
| **3. 账本与风控中心** | 模拟盘与实盘手工账本切换、总资产/仓位/最大回撤指标卡、持仓列表（含 T+1 可卖数与距止损位距离）、交割单 CSV 导入向导、资金曲线与月度收益热力图 |
| **4. 复盘与记忆库** | 每日/每周复盘时间轴、计划与实际执行的偏差对照、可透明编辑的“我的交易纪律（Procedural）”与“个股档案（Semantic）” |

---

## 8. 推荐工程目录结构

```text
stock-workbench/
├── package.json
├── vite.config.ts
├── src/                              # React 19 + TypeScript 前端
│   ├── app/                          # 路由、Dockview 布局预设、全局 Cmd+K 指挥条
│   ├── views/
│   │   ├── desk/                     # 今日工作台（盘前/盘中/盘后自适应）
│   │   ├── strategy/                 # 策略构造、选股与组合回测
│   │   ├── portfolio/                # 模拟/手工账本、交割单导入、风控看板
│   │   └── review/                   # 复盘时间轴与 AI 交易记忆管理
│   ├── components/
│   │   ├── chart/                    # Lightweight Charts 封装（K线/分时/计划线叠加）
│   │   ├── agent/                    # Agent 卡片、证据引用抽屉、待确认计划卡片
│   │   └── trade/                    # 交易计划编辑器、快捷记账弹窗
│   ├── stores/                       # marketStore（高频） / tradeStore / agentStore
│   └── ipc/                          # Tauri invoke 与 Channel 强类型封装
└── src-tauri/                        # Rust 核心后端
    ├── Cargo.toml
    └── src/
        ├── main.rs                   # Tauri 2 入口、托盘、通知、IPC 注册
        ├── ipc/                      # Command 路由与 150ms 批合并事件推送器
        ├── market/                   # MarketProfile / QuoteHub / 多周期聚合 / AlertEngine
        ├── providers/                # MCP Client + 原生行情/CSV 适配器
        ├── trade/                    # Watchlist / TradePlan / Ledger / RiskEngine / CSV 交割单
        ├── strategy/                 # 声明式规则 DSL / 筛选器 / 组合回测引擎
        ├── ai/                       # LLM Gateway / Orchestrator / 4 个专职 Agent / Tool Registry
        ├── memory/                   # 三层交易记忆读写 + FTS5/向量检索
        └── storage/                  # workbench.sqlite + market.sqlite + 迁移与备份
```

---

## 9. 分阶段实施路线图

| 里程碑 | 周期建议 | 核心交付 | 验收标准 |
|---|---|---|---|
| **M1：骨架与行情底座** | 2 周 | 初始化 Tauri 2 + React/TS 工程；落地 `workbench.sqlite` + `market.sqlite`、`MarketProfile`（A 股）、MCP/CSV 行情接入、Lightweight Charts 多周期 K 线 | 冷启动 < 2 秒；100 只标的切换与 K 线渲染 < 80ms；无模型 Key 时完全离线可用 |
| **M2：计划、账本与盘中预警** | 2–3 周 | 落地自选分组、结构化 `TradePlan`（图上画线与仓位计算）、`RiskEngine`、模拟盘与手工/交割单账本（T+1/税费/除权）、Rust `AlertEngine` + 系统通知 | 计划价位可在图上联动预警；模拟盘与实盘交割单导入后持仓成本、T+1 可卖数与盈亏逐笔对账零误差 |
| **M3：Multi-Agent 与持续记忆** | 2–3 周 | 落地 Rust LLM Gateway、Tool Registry、4 个专职 Agent 编排（盘前选股、计划起草、Rust 触发式盘中异动、盘后复盘）及三层本地交易记忆库 | 盘中异动 3 秒内推送带事实依据的归因卡片；所有 Agent 数值均带可追溯证据；纪律记忆修改后立即生效于下次计划起草 |
| **M4：组合回测与多市场扩展** | 2 周 | 落地声明式策略 DSL、组合级回测引擎（含涨跌停/停牌/T+1 约束）、港美股 `MarketProfile` 配置与 Dockview 自定义分屏布局 | 100 只 × 250 日组合回测 < 5 秒；支持 A 股与港/美股账户并存且按各自清算与币种规则独立统计 |

---

## 10. 关键技术风险与缓解措施

| 风险 | 潜在影响 | 缓解策略 |
|---|---|---|
| **AI 幻觉或胡编交易数字** | 误导买卖价位与止损判断 | 强制“数据面与认知面分离”：所有数值由 Rust 工具计算并以结构化 JSON 注入 UI 卡片，LLM 仅输出文字解释与推理草稿 |
| **盘中 Token 消耗失控或延迟过高** | 盯盘响应慢、API 账单暴涨 | 盘中扫描全由 Rust 规则引擎执行，仅命中事件时唤醒 `watcher`；默认绑定快模型/本地小模型，设置单日冷却窗口与月度预算上限 |
| **高频行情推送阻塞前端渲染或 SQLite** | 图表掉帧、记账卡顿 | Rust 侧 150ms 批合并推送 + 前端高频/低频 Store 隔离；行情缓存独立存放于 `market.sqlite`，盘中先写内存环形缓冲再按分钟批量落盘 |
| **交易记忆污染或过时** | Agent 引用错误的旧逻辑或旧纪律 | 所有记忆写入均需用户一键确认（或标记为待审核）；记忆库完全透明可视化，支持按条编辑、停用、删除与时间衰减排序 |
