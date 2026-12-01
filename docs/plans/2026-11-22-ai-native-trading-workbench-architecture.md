# AI 原生本地炒股工作台技术架构方案

**版本**：v2.0 · **日期**：2026-11-25 · **形态**：纯本地桌面端（Tauri 2 + Rust + React/TypeScript）

---

## 1. 定位与核心设计决策

本方案从第一性原理出发，不继承任何历史代码包袱，面向个人交易者设计一套**纯本地、AI 原生、以「Harness 探索 + Skill 沉淀 + 交易与复盘闭环」为核心**的炒股工作台。

| 决策维度 | 最终选型 | 架构含义 |
|---|---|---|
| **市场与交易风格** | **通用实战定位**（市场无关抽象，首发默认 A 股） | 通过 `MarketProfile` 参数化交易时段、涨跌停、T+1/T+0、每手股数与税费模板，平滑扩展港股/美股/ETF |
| **交易执行深度** | **决策 + 交易计划 + 模拟/手工账本**（不碰实盘下单） | 零合规与误下单风险；聚焦“盘前筛选 → 计划制定 → 盘中异动 → 模拟/手工入账 → 复盘归因”闭环 |
| **AI 与策略范式** | **Harness + Skill 驱动 + 轻量事件路由**（砍掉可视化 DAG 与重型编排） | 用统一 Agent Runtime（4 种场景模式）+ 标准化 `Skill` 包替代重型画布与复杂网状编排，更轻、更稳、更易版本化 |
| **技术栈与部署** | **Tauri 2 + Rust 核心 + React/TS 前端** | 单机本地运行，轻量低内存、跨平台（macOS/Windows/Linux），行情/账本/记忆与凭据完全留在用户本机 |

---

## 2. 顶层架构原则

1. **双平面严格隔离（确定性数据面 vs 认知交互面）**
   - **Rust 确定性平面**：负责行情采集、多周期 K 线合成、技术指标、规则触发、Skill 确定性执行、持仓成本、税费清算、仓位风控与组合回测。毫秒级响应、结果 100% 可复现、断网可用。
   - **Agent 认知平面**：负责意图拆解、工具取证、逻辑总结、交易计划起草与盘后行为归因。严禁模型估算或编造任何数值，凡涉及价格、指标、盈亏和回测结果，必须通过 Rust 工具获取并附带 `evidence_id`。
2. **去重型编排：以 Skill 替代可视化 DAG**
   - 砍掉前端拖拽节点/连线的可视化 DAG 编辑器与复杂 Multi-Agent 网状通信。
   - 探索阶段在 **选股 Harness** 中通过 ReAct 对话与工具调用自由试错；验证有效后一键沉淀为标准 **`Skill`**（`SKILL.md` + 声明式 DSL JSON + 参数 + 基准成绩单）；定时任务由 Rust **确定性 Skill 运行器**直接执行，零 Token、零漂移。
3. **事件驱动唤醒，严禁 LLM 轮询盯盘**
   - 盘中高频行情扫描与价位/量能触发完全由 Rust 规则引擎执行；仅在命中异动或触及交易计划关键价位时，经轻量事件路由（含冷却期与预算校验）单跳唤醒盘中快模型做归因。
4. **人在回路（Human-in-the-Loop）与透明记忆**
   - AI 产出的交易计划、纪律更新与复盘标签均先进入结构化待确认卡片，由用户一键采纳或修改。所有沉淀的本地交易记忆透明可见、可随时编辑、开关或删除。

---

## 3. 总体分层架构

```mermaid
flowchart TB
    subgraph UI["Tauri 前端工作台（React 19 · TS · Lightweight Charts · Dockview）"]
        U1["1. 今日盯盘\n(盘前/盘中/盘后自适应)"]
        U2["2. 选股 Harness\n(三栏线程+Live产物画布)"]
        U3["3. 技能市场\n(内置/沉淀/社区 Skill)"]
        U4["4. 账本与风控\n(模拟/手工/交割单)"]
        U5["5. 复盘与记忆\n(偏差对照/三层记忆)"]
        U6["6. 系统设置\n(Profile/MCP/模型/备份)"]
    end

    subgraph IPC["Tauri 2 IPC 与异步事件总线（Tokio）"]
        CMD["Command RPC（强类型命令）"]
        EVT["Stream Channel（150ms 批合并推送）"]
    end

    subgraph AI["轻量 AI 运行时（Rust Native · 无重型编排）"]
        RT["Unified Agent Runtime\n(选股 / 计划 / 异动 / 复盘 4 模式)"]
        ROUTER["轻量事件路由器\n(冷却防抖 · 并发取消 · 预算熔断)"]
        GW["LLM Gateway\n(强推理 / 快模型 / 本地 Ollama)"]
    end

    subgraph DOMAIN["Rust 确定性业务核心"]
        MKT["QuoteHub 与规则触发引擎\n(MarketProfile · 多周期 · 指标)"]
        SKL["Skill 引擎与组合回测\n(声明式 DSL · 确定性执行 · 沙箱校验)"]
        TRD["交易与账本核心\n(Watchlist · TradePlan · Ledger · RiskEngine)"]
        TOOL["统一 Tool Registry\n(内部 Rust 工具 + 外部 MCP 插件)"]
    end

    subgraph STORAGE["纯本地分层存储与外部源"]
        DB1[("workbench.sqlite\n业务/账本/Skill/Harness/记忆 + FTS5/Vec")]
        DB2[("market.sqlite\n多周期 K 线/日历/复权缓存")]
        KC["系统钥匙串（Keychain / Credential Manager）"]
        EXT["外部数据源与资讯源（MCP Server / REST / WS / CSV）"]
    end

    UI <-->|"RPC"| CMD
    EVT -->|"Tick / 预警 / AI 流式"| UI
    CMD --> RT & SKL & TRD & MKT
    MKT -->|"AlertTriggered"| ROUTER
    ROUTER -->|"单跳唤醒快模型"| RT
    RT --> GW
    RT -->|"Tool Calling"| TOOL
    TOOL --> MKT & SKL & TRD & EXT
    MKT & TRD & RT --> EVT
    SKL & TRD & RT --> DB1
    MKT & SKL --> DB2
    GW & MKT --> KC
    MKT <--> EXT
```

---

## 4. Harness、Skill 体系与轻量 AI 运行时

### 4.1 统一 Agent Runtime（4 种场景模式替代重型 Multi-Agent 编排）

底层仅维护一套统一的 `AgentRuntime`（ReAct 工具调用循环 + 流式输出 + 证据绑定 + 取消控制），按业务入口切换不同的系统指令、可用工具子集与默认模型档位：

| 场景模式 | 触发方式 | 允许调用的确定性工具 | 结构化产出 | 默认模型档位 |
|---|---|---|---|---|
| **选股研究模式**（`harness`） | 在「选股 Harness」中自然语言对话或 `/skill` 唤起 | `skill.run`、`backtest.run`、`market.screen`、`mcp.news/filings`、`memory.query_entity` | 候选标的清单、A/B 回测对比、多空逻辑卡、Skill 沉淀草稿 | 强推理模型 |
| **计划起草模式**（`planner`） | 对候选股/自选股点击“起草计划”或 `Cmd+K` | `market.levels`（支撑/压力/ATR）、`ledger.summary`、`risk.evaluate_plan`、`memory.get_rules` | `TradePlanDraft`（入场区间、止损、分批止盈、建议股数、R 倍数、风控体检结果） | 强推理模型 |
| **盘中异动模式**（`watcher`） | **仅由 Rust 规则引擎命中后经事件路由单跳唤醒** | `market.snapshot`、`plan.get_active`、`ledger.position`、`mcp.flash_news` | 异动归因通知卡（触发事实 + `evidence_id` + 关联计划影响 + 快捷操作） | 快速模型 / 本地小模型 |
| **复盘归因模式**（`reviewer`） | 每日收盘后 / 周末定时或手动触发 | `ledger.fills_by_range`、`plan.vs_execution`、`market.post_performance`、`memory.propose_update` | 每日/每周复盘报告（计划执行率、盈亏归因、行为偏差标签）+ 待确认记忆提案 | 强推理模型 |

### 4.2 盘中“异动 → 归因 → 更新计划”端到端链路

```mermaid
sequenceDiagram
    participant Rule as Rust 规则引擎
    participant Router as 轻量事件路由
    participant Watcher as 盘中异动模式(快模型)
    participant Core as 工具 / 记忆 / 风控
    participant UI as 工作台 UI (人工)

    Rule->>Router: ① 价位/量比命中，发出 AlertTriggered
    Router->>Watcher: ② 校验冷却期与预算，单跳唤醒快模型
    Watcher->>Core: ③ 并行只读取证(盘口/计划/记忆/MCP快讯)
    Core-->>Watcher: ④ 返回结构化事实与 evidence_id
    Watcher->>UI: ⑤ Channel 推送异动归因卡 + 系统通知
    UI->>Core: ⑥ 人工核对后微调止损 / 采纳计划 (RPC)
    Core->>Rule: ⑦ RiskEngine 体检并落盘，热更新预警价位
    Core-->>UI: ⑧ 返回新 TradePlan，即时重绘 K 线线位
```

### 4.3 策略即 Skill：三层技能体系与生命周期

每一条可复用的选股心法、组合筛选逻辑或复盘模板都封装为标准化 `Skill`（`SKILL.md` 说明 + 声明式 DSL JSON + 默认参数 + 工具依赖声明 + 历史基准卡片）：

1. **官方内置心法（开箱即用，断网可跑）**
   - 趋势突破：`放量突破（20日/55日）`、`均线多头启动`、`阶段新高回踩确认`
   - 回踩低吸：`缩量回踩 MA5/MA20`、`强势股首阴反包`
   - 事件驱动（接通对应 MCP 自动解锁）：`业绩预增/财报超预期`、`公告催化+量价共振`
   - 研究工具：`策略 A/B 对照`、`盘后逐日归因摘要`
2. **我的沉淀（从 Harness 一键固化）**
   - 在「选股 Harness」完成探索、调参与回测后，一键打包为私有 Skill（支持版本号演进、Fork 魔改、绑定每日盘后 16:30 确定性定时执行，或在 Harness 中输入 `/skill-name` 直接唤起）。
3. **社区 / 外部市场（导入导出与安全试跑）**
   - 支持 `.skill` 包导入导出与未来社区市场订阅；安装前强制通过**只读安全沙箱校验**（禁止任意代码执行与写账本越权），并支持先用**本地真实行情一键试跑复现**后再决定安装。

### 4.4 分层本地交易记忆（Trading Memory）

记忆体系全部存储在本地 `workbench.sqlite`，结合 SQLite `FTS5` 全文检索与 `sqlite-vec` 轻量向量检索，分为三层且全部在「复盘与记忆库」透明可编辑：

1. **纪律与风格记忆（Procedural · `memory_rules`）**：用户确认的硬规则与偏好（如“单笔最大亏损 ≤ 总资金 1.5%”、“不追当日涨幅超 7% 的票”），自动注入计划与异动上下文，可量化条款同步给 `RiskEngine`。
2. **标的与板块档案（Semantic · `memory_entities`）**：每只关注过的股票沉淀长期档案（核心逻辑、催化剂、历史操作胜率与踩坑教训），再次研究或盯盘时自动召回。
3. **情景与决策快照（Episodic · `memory_episodes`）**：记录每次计划起草、盘中决策与复盘结论的结构化时间线，支持按相似行情/形态检索历史教训。

### 4.5 统一 LLM Gateway（`src-tauri/src/ai/gateway.rs`）

- 原生 Rust 实现，兼容 OpenAI 协议（OpenAI / DeepSeek / 通义千问 / OpenRouter / 本地 Ollama / vLLM）及 Anthropic Claude API。
- 支持按场景模式绑定强/快模型、Token 月度预算上限与熔断、流式透传；断网或无 Key 时自动降级为纯确定性工作台模式，行情、图表、Skill 选股、计划、账本与回测全部正常可用。

---

## 5. 核心业务域（Rust Core）

### 5.1 市场无关抽象（`MarketProfile`）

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

- **MCP-First 插件架构**：统一 `MarketProvider` Trait；内置高性能原生 Provider（REST / WS / CSV），同时通过内置 MCP Client 接入外部行情、公告、财报与快讯服务。
- **盘中分级控频（`QuoteHub`）**：按 **当前主图（2–3s） > 持仓与预警标的（5–10s） > 普通自选（15–30s）** 分级调度；遇限流（429/额度不足）自动指数退避并提示；本地合成 5m/15m/60m/日/周 K 线并计算 MA/EMA/MACD/BOLL/ATR/量比。
- **毫秒级规则引擎（`AlertEngine`）**：支持价位（自动联动计划买点/止损/止盈）、涨速、量比、指标交叉四类规则；内置 `Armed → Triggered → Cooldown → Armed` 防抖状态机。

### 5.3 交易计划、风控与双轨账本（`src-tauri/src/trade/`）

- **交易计划（`TradePlan`）**：结构化入场区间、止损价、分批止盈目标、最大亏损预算 `max_risk_amt`、逻辑与失效条件；自动按 `lot_size` 计算建议股数与盈亏比 `R`，激活后自动在 K 线图上绘制可拖拽价位线并同步预警规则。
- **双轨账本（`Ledger`）**：严格隔离 `paper`（模拟盘，支持一键模拟成交）与 `manual`（实盘手工记账 + 券商交割单 CSV 幂等导入），内置 A 股 T+1 可卖数量冻结/解冻、佣金/印花税/过户费、分红送转除权与移动加权成本核算。
- **事前风控网关（`RiskEngine`）**：在计划激活或模拟成交前强检单票仓位上限、总仓位上限、单笔风险比例、单日/单月回撤熔断以及停牌/ST/涨跌停临近拦截。

### 5.4 Skill 声明式 DSL 与组合回测引擎（`src-tauri/src/skills/` & `backtest/`）

- **声明式 DSL**：JSON 条件树（`AND / OR / NOT` + 常用量价/均线/波动率/换手原语），由 Rust 静态校验并确定性执行，无任意代码注入风险。
- **组合级回测引擎**：输入 Skill 信号集 + 资金与风控参数，严格遵循市场约束（无未来函数、一字涨跌停不可成交、停牌顺延、T+1、每手取整、滑点税费），输出净值曲线、基准超额、年化收益、最大回撤、胜率、盈亏比与逐笔成交明细。

---

## 6. 本地双库存储与安全设计

按**冷热写入特性**物理拆分为两张 SQLite（均开启 `WAL`、`foreign_keys=ON`、`busy_timeout=8000`）：

### 6.1 `workbench.sqlite`（核心资产、Skill、Harness 与记忆库）

| 模块域 | 核心数据表 | 关键职责 |
|---|---|---|
| **配置与市场** | `app_settings`, `market_profiles`, `mcp_servers` | 市场规则模板、风控红线、AI 模型路由、外部 MCP 服务 |
| **自选与计划** | `watchlists`, `watchlist_items`, `trade_plans` | 自选分组、个股备注、结构化交易计划与版本状态 |
| **预警系统** | `alert_rules`, `alert_events` | 盘中触发规则、防抖状态与触发快照 |
| **双轨账本** | `accounts`, `trades_fills`, `corporate_actions`, `position_snapshots` | 模拟/手工多账户、不可变成交流水、除权记录、每日净值快照 |
| **技能与回测** | `skills`, `skill_versions`, `skill_schedules`, `backtest_runs`, `backtest_trades` | 内置/自沉淀/导入 Skill、不可变版本、定时调度、组合回测结果 |
| **Harness 与记忆** | `harness_threads`, `harness_steps`, `memory_rules`, `memory_entities`, `memory_episodes`, `memory_fts`, `memory_vec` | 研究对话线程、工具执行证据、三层本地交易记忆与全文/向量索引 |

### 6.2 `market.sqlite`（高频行情缓存库，可随时清理重建）
- `instruments`、`trading_calendars`、`bars_1d`、`bars_intraday`（1m/5m 滚动窗口自动清理）。

### 6.3 隐私与凭据安全
- 所有行情源 API Key、MCP Token 与 LLM API Key 统一托管于系统钥匙串（macOS Keychain / Windows Credential Manager），SQLite 与日志中严禁明文出现。
- `workbench.sqlite` 支持一键加密导出备份包与恢复。

---

## 7. 桌面端工程栈与 6 页面信息架构

### 7.1 技术栈选型
- **桌面壳与通信**：**Tauri 2 + Tokio**；常规操作走强类型 `invoke` Command，高频行情/预警/AI 流式走 `tauri::ipc::Channel`（Rust 侧 **150ms 批合并**）。
- **前端工程**：**React 19 + TypeScript + Vite + Tailwind CSS + Zustand**（高频行情 Store 与低频业务 Store 隔离）+ **TradingView Lightweight Charts** + **Dockview**（可拖拽分屏与布局预设）。

### 7.2 最终确认的 6 页面工作台架构

左侧主导航收束为 **5 个核心工作区 + 底部设置**，配合全局 `Cmd/Ctrl+K` 指挥条：

| 一级页面 | 核心布局与交互范式 | 解决的核心实战问题 |
|---|---|---|
| **1. 今日盯盘** | 盘前/盘中/盘后三时段自适应主屏：左（持仓/自选实时表与总仓位）；中（Lightweight Charts 分时/K 线直接叠加可拖拽买点/止损/止盈线 + 底部计划/成交/记忆抽屉）；右（Rust 规则事件唤醒的 AI 异动归因与历史记忆副驾） | 盘中一眼看清持仓盈亏、谁触发了计划价位、为什么异动，并一键模拟或手工记账 |
| **2. 选股 Harness** | 主流 Agent 桌面端三栏布局：左（研究 Threads 列表 + 已发布 Skills 快捷入口 + 股票池上下文）；中（结构化工具执行轨迹 + 阶段结论卡 + 底部带 `@股票池/@技能/@MCP` 胶囊的多行 Composer）；右（Live Artifact 实时画布，点击任意步骤联动切换 A/B 回测曲线、候选股表与证据 K 线） | 把选股研究变成可追溯、可对比、可随时停止与复现的 AI 研究工作台，探索完一键固化为 Skill 或派给计划 Agent |
| **3. 技能市场（Skills Hub）** | 三标签页（`内置心法` / `我的沉淀` / `发现市场`）+ 风格过滤 + 卡片网格 + 右侧详情检视抽屉（`SKILL.md` 规则摘要、依赖与只读沙箱检查、适用市况提示、在 Harness 运行 / Fork 魔改 / 绑定 16:30 定时 / 本地数据试跑） | 开箱即用内置策略、统一沉淀与版本管理自己的策略资产、安全试跑并复用外部 `.skill` 包 |
| **4. 账本与风控** | 顶部模拟盘/实盘手工切换 + 4 项核心 KPI；中左（含 A 股 T+1 可卖股数与距止损距离的持仓明细表）；中右（30 日资金净值曲线 + 事前风控体检清单）；底部（不可变成交流水与交割单 CSV 幂等导入） | 精确掌握真实仓位、T+1 可卖数、税费成本与风控红线 |
| **5. 复盘与记忆** | 左（日/周复盘时间轴，标注盈亏与计划执行率）；中（计划 vs 实际执行偏差对照 + 复盘归因报告）；右（透明可编辑的三层本地记忆库：待确认提案卡片 + 已生效纪律/标的档案/情景列表） | 把每一笔交易的盈亏拆解为策略收益与执行偏差，让系统越用越懂用户且防止脏记忆污染 |
| **6. 系统设置** | 左侧子导航 + 右侧 2×2 配置总览：市场 Profile 与行情/MCP 连接测试、AI 快慢模型分级路由与月度预算、全局事前风控红线、本地双库大小监控与一键加密备份/缓存清理 | 集中管理外部连接、凭据安全（钥匙串）与风控底线，不打扰日常交易屏 |

---

## 8. 推荐工程目录结构

```text
stock-workbench/
├── package.json
├── vite.config.ts
├── src/                              # React 19 + TypeScript 前端
│   ├── app/                          # 6 页面主导航、Dockview 布局预设、全局 Cmd+K
│   ├── views/
│   │   ├── desk/                     # 1. 今日盯盘（盘前/盘中/盘后自适应）
│   │   ├── harness/                  # 2. 选股研究 Harness（三栏线程+Live Artifact画布）
│   │   ├── skills/                   # 3. 技能与策略市场（内置/我的沉淀/发现市场）
│   │   ├── portfolio/                # 4. 账本与风控中心（模拟/手工/交割单）
│   │   ├── review/                   # 5. 复盘与三层本地记忆库
│   │   └── settings/                 # 6. 系统、MCP、模型与备份设置
│   ├── components/
│   │   ├── chart/                    # Lightweight Charts 封装（K线/分时/计划价位线）
│   │   ├── harness/                  # 工具轨迹卡片、多行 @Context Composer、证据抽屉
│   │   └── trade/                    # 交易计划卡片、快捷记账与交割单导入向导
│   ├── stores/                       # marketStore（高频） / tradeStore / harnessStore
│   └── ipc/                          # Tauri invoke 与 Channel 强类型封装
└── src-tauri/                        # Rust 核心后端
    ├── Cargo.toml
    └── src/
        ├── main.rs                   # Tauri 2 入口、托盘、通知、IPC 注册
        ├── ipc/                      # Command 路由与 150ms 批合并事件推送器
        ├── market/                   # MarketProfile / QuoteHub / 多周期聚合 / AlertEngine
        ├── providers/                # MCP Client + 原生行情/CSV 适配器
        ├── skills/                   # 内置心法 / .skill 包解析 / DSL 校验与确定性执行器 / 定时调度
        ├── backtest/                 # 组合级回测引擎（含涨跌停/停牌/T+1 约束）
        ├── trade/                    # Watchlist / TradePlan / Ledger / RiskEngine / CSV 交割单
        ├── ai/                       # LLM Gateway / Unified Agent Runtime (4 模式) / 轻量事件路由 / Tool Registry
        ├── memory/                   # 三层交易记忆读写 + FTS5/向量检索
        └── storage/                  # workbench.sqlite + market.sqlite + 迁移与加密备份
```

---

## 9. 分阶段实施路线图

| 里程碑 | 周期建议 | 核心交付 | 验收标准 |
|---|---|---|---|
| **M1：骨架、行情底座与内置 Skill** | 2 周 | 初始化 Tauri 2 + React/TS 工程；落地 `workbench.sqlite` + `market.sqlite`、`MarketProfile`（A 股）、MCP/CSV 行情接入、Lightweight Charts 多周期 K 线，以及首批内置选股 Skill（确定性运行） | 冷启动 < 2 秒；100 只标的切换与 K 线渲染 < 80ms；无模型 Key 时行情、图与内置 Skill 选股完全离线可用 |
| **M2：今日盯盘、计划与双轨账本** | 2–3 周 | 落地自选分组、结构化 `TradePlan`（图上画线与仓位计算）、`RiskEngine`、模拟盘与手工/交割单账本（T+1/税费/除权）、Rust `AlertEngine` + 系统通知 | 计划价位可在 K 线图上联动预警；模拟盘与实盘交割单导入后持仓成本、T+1 可卖数与盈亏逐笔对账零误差 |
| **M3：选股 Harness、技能市场与 AI 记忆** | 2–3 周 | 落地 Rust LLM Gateway、统一 Agent Runtime（4 种场景模式）、三栏选股 Harness、一键沉淀 Skill 与 Skills Hub 页面、轻量事件路由（盘中异动归因）及三层本地记忆库 | 盘中异动 3 秒内推送带 `evidence_id` 的归因卡；Harness 探索成果可一键打包为 Skill 并绑定定时运行；纪律记忆修改后即时生效 |
| **M4：组合回测与多市场扩展** | 2 周 | 落地组合级回测引擎（A/B 对比、涨跌停/停牌/T+1 约束）、`.skill` 包导入导出与本地试跑复现、港美股 `MarketProfile` 配置与 Dockview 自定义分屏 | 100 只 × 250 日组合回测 < 5 秒；支持 A 股与港/美股账户并存并按各自规则独立统计 |

---

## 10. 关键技术风险与缓解措施

| 风险 | 潜在影响 | 缓解策略 |
|---|---|---|
| **AI 幻觉或胡编交易数字** | 误导买卖价位与止损判断 | 强制“数据面与认知面分离”：所有数值由 Rust 工具计算并以结构化 JSON 注入 UI 卡片，LLM 仅输出文字解释与推理草稿 |
| **盘中 Token 消耗失控或延迟过高** | 盯盘响应慢、API 账单暴涨 | 盘中扫描全由 Rust 规则引擎执行，仅命中事件时经冷却路由单跳唤醒快模型，并设置月度预算上限 |
| **高频行情推送阻塞前端渲染或 SQLite** | 图表掉帧、记账卡顿 | Rust 侧 150ms 批合并推送 + 前端高频/低频 Store 隔离；行情缓存独立存放于 `market.sqlite`，盘中先写内存环形缓冲再按分钟批量落盘 |
| **外部导入 Skill 安全风险或记忆污染** | 越权操作、引用过期错误逻辑 | Skill 仅允许声明式 DSL 与只读工具（沙箱校验），导入前支持本地数据试跑；所有交易记忆写入均需用户一键确认，记忆库透明可编辑 |
