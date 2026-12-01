# 选股策略 Skill 标准规格说明书

**版本**：v1.0 · **日期**：2026-11-25 · **关联架构**：[AI 原生本地炒股工作台技术架构方案 v2.0](./2026-11-22-ai-native-trading-workbench-architecture.md)

---

## 1. 设计目标

本规格定义 AI 原生本地炒股工作台中**选股策略 Skill** 的标准封装格式、声明式 JSON DSL 语法与只读安全校验规则，用于统一支撑：
- **官方内置心法**：随桌面端内置、断网离线可跑。
- **个人 Harness 沉淀**：用户在选股 Harness 中探索调参后一键固化、版本化管理与定时执行。
- **外部 / 社区 Skill 导入**：通过 `.skill` 压缩包导入导出，经只读沙箱校验与本地历史数据试跑后安全启用。

核心原则：**人类可读、Agent 可理解、Rust 可零幻觉确定性执行、零任意代码执行风险。**

---

## 2. 标准 Skill 文件结构（`.skill` 目录 / ZIP 包）

每个 Skill 是一个独立目录（分享或归档时打包为 `.skill` 标准 ZIP 包），仅允许包含白名单内的纯文本 Markdown 与 JSON 文件：

```text
<skill-slug>/
├── SKILL.md            # 必填：YAML Frontmatter 元数据 + 人话/Agent 策略说明书
├── rule.dsl.json       # 必填：声明式规则 AST（由 Rust 确定性执行，不走 LLM）
├── params.schema.json  # 必填：可调参数定义、默认值、类型与安全上下界
└── benchmark.json      # 可选：历史回测基准快照与数据集哈希（外部包仅作参考，需本地试跑复现）
```

### 2.1 `SKILL.md` Frontmatter 字段规范

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `id` | `string` | 是 | 全局唯一标识，格式 `<namespace>/<slug>`（如 `af/volume-breakout`、`user/lithium-resonance`） |
| `name` | `string` | 是 | 展示名称（如 `"放量突破（20日）"`） |
| `version` | `string` | 是 | 语义化版本号（SemVer，如 `"3.0.0"`） |
| `category` | `string` | 是 | 分类枚举：`trend_breakout` / `pullback` / `event_driven` / `fundamental` / `review_tool` |
| `origin` | `string` | 是 | 来源标识：`builtin` / `user` / `community` |
| `markets` | `string[]` | 是 | 适用市场：`["CN_A", "HK", "US"]` |
| `offline_capable` | `boolean` | 是 | 无网络/无外部 MCP 时是否可独立运行 |
| `permissions` | `string[]` | 是 | 声明所需的只读数据或 MCP 权限白名单 |
| `default_schedule` | `string` | 否 | 建议定时运行时间（如 `"16:30"`，需用户显式开启才生效） |

---

## 3. JSON DSL 语法规范（确定性声明式 AST）

`rule.dsl.json` 是一棵**强类型、无副作用的布尔与数值表达式树**，由 Rust 后端反序列化为 `DslRule` 结构体后进行静态校验与向量化求值。

### 3.1 顶层结构

| 字段 | 必填 | 说明 |
|---|---|---|
| `dsl_version` | 是 | 语法版本号，当前为 `"1.0"` |
| `timeframe` | 是 | 周期：`"1d"` / `"60m"` / `"15m"` |
| `universe_filters` | 否 | 标的池前置过滤，在指标计算前裁剪无效标的 |
| `entry_rule` | 是 | 根布尔条件节点（`all` / `any` / `not` 或比较节点） |
| `rank_by` | 否 | 多标的命中时的排序表达式与方向（`"desc"` / `"asc"`） |
| `evidence_fields` | 否 | 命名表达式字典，随命中记录输出给 UI 与 Agent 作为可核验 `evidence` |

### 3.2 `universe_filters` 支持项

| 字段 | 类型 | 说明 |
|---|---|---|
| `exclude_st` | `boolean` | 排除 ST / *ST 风险警示标的 |
| `exclude_suspended` | `boolean` | 排除当日停牌或成交量为 0 的标的 |
| `exclude_limit_up_one_tick` | `boolean` | 排除一字涨停（`open == high == low == close` 且触及涨停） |
| `min_listed_days` | `integer` | 最低上市交易天数（排除次新股噪声） |

### 3.3 条件与表达式算子白名单

1. **逻辑组合节点（`Condition`）**
   - `{ "all": [Condition, ...] }`（逻辑与）
   - `{ "any": [Condition, ...] }`（逻辑或）
   - `{ "not": Condition }`（逻辑非）
2. **比较节点（`Condition`）**
   - `{ "op": "gt" | "gte" | "lt" | "lte" | "eq" | "cross_above" | "cross_below", "left": Expr, "right": Expr }`
   - `{ "op": "between", "left": Expr, "right": [Expr, Expr] }`（闭区间 `[low, high]`）
3. **行情字段原语（`Expr`）**
   - `{ "field": "open" | "high" | "low" | "close" | "volume" | "amount" | "turnover_rate" | "pct_chg", "offset": 0 }`
   - `offset` 表示向前回看的 K 线根数（`0` 为当日，`1` 为前一日，**严格禁止负数**）。
4. **内置指标原语（`Expr`）**
   - `{ "indicator": "sma" | "ema" | "hhv" | "llv" | "atr" | "rsi" | "vol_ratio" | "ret_n", "field": "...", "window": IntOrParam, "exclude_current": true | false, "offset": 0 }`
   - `exclude_current: true` 明确将当前根 K 线排除在窗口之外（例如计算“前 20 日最高价”时不包含当日最高价，避免突破判定逻辑自包含）。
5. **四则运算与常量/参数引用（`Expr`）**
   - `{ "math": "add" | "sub" | "mul" | "div", "args": [Expr, Expr] }`
   - `{ "param": "<param_key>" }`（引用 `params.schema.json` 中已声明的参数）
   - `{ "const": 2.0 }`

---

## 4. 只读安全校验规则（Rust 静态沙箱门禁）

任何内置、AI 生成或外部导入的 Skill，在加载、保存或执行前必须通过 `SkillValidator::validate()` 的 **5 道强制校验**：

### 门禁 1：包结构与零脚本执行
- 目录或 `.skill` 压缩包内**仅允许** `SKILL.md`、`rule.dsl.json`、`params.schema.json`、`benchmark.json` 四个白名单文件。
- 严禁包含任何 `.py` / `.sh` / `.js` / `.ts` / `.wasm` / 二进制可执行文件。
- 解压时强制规范化路径并拒绝任何 `..` 路径穿越与符号链接。

### 门禁 2：只读权限白名单
- `permissions` 仅允许以下只读权限项：
  - `market:bars_1d`、`market:bars_intraday`、`market:instruments`
  - `mcp:announcements_readonly`、`mcp:filings_readonly`、`mcp:news_readonly`
- 凡声明 `trade:*`、`ledger:write`、`memory:write`、`network:raw`、`shell:*`、`fs:*` 等任何写操作或系统权限，直接拒载并报错。

### 门禁 3：防未来函数与预热期校验（Lookahead Guard）
- 静态递归遍历整棵 AST，强制所有 `offset >= 0`；任何未声明的 `param` 引用直接报错。
- 编译器自动计算整棵规则树所需的最大 `warmup_bars`；执行时对历史 K 线根数不足 `warmup_bars` 的标的直接跳过并记入 `skipped_reason`，严禁以残缺窗口产出脏信号。

### 门禁 4：计算资源与稳定性护栏（DoS 防护）
- 单文件体积 ≤ `256 KB`，整包解压后 ≤ `1 MB`。
- AST 最大嵌套深度 ≤ `8` 层，总节点数 ≤ `64` 个。
- 所有窗口算子 `window` 满足 `1 <= window <= 500`；所有参数值必须落在 `params.schema.json` 定义的 `[min, max]` 范围内。
- 求值阶段对除零（`div` 右侧为 `0`）或 `NaN / Inf` 安全短路为 `false`，禁止 panic。

### 门禁 5：外部导入隔离与本地复现
- 社区或外部导入的 Skill 初始状态标记为 `unverified`，禁止直接绑定定时调度。
- UI 强制展示其 `permissions` 清单并引导用户在只读沙箱中用**本地真实历史数据一键试跑**，确认复现结果后再切换为 `installed`。

---

## 5. 完整内置示例：「放量突破（20 日）」Skill

### 5.1 `SKILL.md`

```markdown
---
id: "af/volume-breakout"
name: "放量突破（20日）"
version: "3.0.0"
category: "trend_breakout"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "16:30"
---

# 放量突破（20日）

## 核心逻辑
筛选在上升趋势或平台整理末端、收盘价明确站上前 N 日最高价，且当日成交量显著放大（达到前 M 日均量的 K 倍以上）的标的，同时剔除一字涨停、ST、停牌及换手异常过高的标的。

## 适用市况与边界
- **优势市况**：主升浪初期、板块启动或震荡箱体向上突破阶段。
- **失效提醒**：弱势阴跌或窄幅无量震荡市假突破较多，建议搭配大盘趋势过滤与严格止损（如跌破突破日低点止损）。
```

### 5.2 `params.schema.json`

```json
{
  "schema_version": "1.0",
  "params": {
    "breakout_window": {
      "label": "突破回看天数 (N)",
      "type": "integer",
      "default": 20,
      "min": 5,
      "max": 120
    },
    "vol_window": {
      "label": "均量基准天数 (M)",
      "type": "integer",
      "default": 5,
      "min": 3,
      "max": 60
    },
    "vol_multiplier": {
      "label": "最小放量倍数 (K)",
      "type": "number",
      "default": 2.0,
      "min": 1.1,
      "max": 10.0,
      "step": 0.1
    },
    "turnover_min": {
      "label": "最小换手率 (%)",
      "type": "number",
      "default": 2.0,
      "min": 0.0,
      "max": 50.0
    },
    "turnover_max": {
      "label": "最大换手率 (%)",
      "type": "number",
      "default": 15.0,
      "min": 1.0,
      "max": 100.0
    }
  }
}
```

### 5.3 `rule.dsl.json`

```json
{
  "dsl_version": "1.0",
  "timeframe": "1d",
  "universe_filters": {
    "exclude_st": true,
    "exclude_suspended": true,
    "exclude_limit_up_one_tick": true,
    "min_listed_days": 60
  },
  "entry_rule": {
    "all": [
      {
        "op": "gt",
        "left": { "field": "close", "offset": 0 },
        "right": {
          "indicator": "hhv",
          "field": "high",
          "window": { "param": "breakout_window" },
          "exclude_current": true
        }
      },
      {
        "op": "gte",
        "left": { "field": "volume", "offset": 0 },
        "right": {
          "math": "mul",
          "args": [
            {
              "indicator": "sma",
              "field": "volume",
              "window": { "param": "vol_window" },
              "exclude_current": true
            },
            { "param": "vol_multiplier" }
          ]
        }
      },
      {
        "op": "between",
        "left": { "field": "turnover_rate", "offset": 0 },
        "right": [
          { "param": "turnover_min" },
          { "param": "turnover_max" }
        ]
      },
      {
        "op": "gt",
        "left": { "field": "close", "offset": 0 },
        "right": { "field": "open", "offset": 0 }
      }
    ]
  },
  "rank_by": {
    "direction": "desc",
    "expr": {
      "math": "div",
      "args": [
        { "field": "volume", "offset": 0 },
        {
          "indicator": "sma",
          "field": "volume",
          "window": { "param": "vol_window" },
          "exclude_current": true
        }
      ]
    }
  },
  "evidence_fields": {
    "prior_high": {
      "indicator": "hhv",
      "field": "high",
      "window": { "param": "breakout_window" },
      "exclude_current": true
    },
    "vol_ratio_5d": {
      "math": "div",
      "args": [
        { "field": "volume", "offset": 0 },
        {
          "indicator": "sma",
          "field": "volume",
          "window": { "param": "vol_window" },
          "exclude_current": true
        }
      ]
    },
    "breakout_pct": {
      "math": "sub",
      "args": [
        {
          "math": "div",
          "args": [
            { "field": "close", "offset": 0 },
            {
              "indicator": "hhv",
              "field": "high",
              "window": { "param": "breakout_window" },
              "exclude_current": true
            }
          ]
        },
        { "const": 1.0 }
      ]
    }
  }
}
```
