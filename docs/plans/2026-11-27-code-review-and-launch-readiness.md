# AF Selector v2.0 代码审查报告与公测上线就绪评估

**日期**：2026-11-27 · **审查范围**：根目录 Tauri 2 + Rust (`src-tauri/`) + React 19/TypeScript (`src/`) 全量代码与构建/测试健康度

**关联文档**：[AI 原生本地炒股工作台技术架构方案 v2.0](./2026-11-22-ai-native-trading-workbench-architecture.md) · [选股策略 Skill 标准规格说明书](./2026-11-25-stock-selection-skill-spec.md)

---

## 1. 总体结论：能否上线给外部用户使用？

**当前评级：个人内测 / 演示原型（Alpha / Dogfooding），暂不具备直接公开上线给外部用户使用的条件。**

### 1.1 已有亮点与验证通过项
- **构建与基础测试健康**：前端 `tsc && vite build` 零报错通过；`vitest run` 全部通过（`src/stores/stores.test.ts` 6/6）。
- **Skill 只读沙箱实现扎实**：`src-tauri/src/skills/archive.rs` 与 `validator.rs` 完整落地了 5 道门禁（防路径穿越、禁符号链接、禁可执行脚本扩展名、权限白名单、AST 深度/节点/窗口上限、防未来函数 `offset >= 0` 检查与预热期自动推导）。
- **加密备份设计规范**：`src-tauri/src/storage/backup.rs` 使用 SQLite `VACUUM INTO` 生成一致性快照，采用 PBKDF2-HMAC-SHA256（100,000 次迭代）+ AES-256-GCM 加密，并在恢复前执行 SQLite Header 与 `PRAGMA integrity_check` 校验。
- **高频行情推送批合并清晰**：`src-tauri/src/ipc/bus.rs` 在 150ms 窗口内对 `quote.tick` 按标的去重合并，避免高频跳价压垮 WebView。

### 1.2 核心阻断结论
在**数据真实性、回测引擎正确性、主线程阻塞、数据库热恢复并发安全、交割单导入正确性、以及对外分发基建**上存在 6 项 P0 级硬伤。按本报告第 5 节的顺序修复 P0 + P1 并补齐发布基建后，即可达到“面向第一批种子用户公测”的标准。

---

## 2. P0 阻断项（必须修复后才可对外提供）

### P0-1：首页直接下发硬编码假行情与虚构“市场小作文”
- **位置**：`src-tauri/src/market/sector.rs:36-225`、`src-tauri/src/ipc/commands.rs:105-106`
- **问题**：`generate_sector_momentum()` 与 `generate_market_rumors()` 硬编码了 8 个领涨/领跌板块、具体个股价格与涨跌幅（如鸣志电器 `62.50 / +9.84%`、中微公司 `168.00 / +6.52%`）以及 4 条带具体时间戳的市场传闻，并在 `desk_bootstrap` 中直接下发给首页「今日盯盘」。
- **风险**：金融工具展示伪造涨跌幅与虚构“推荐龙头/小作文”会瞬间摧毁用户信任，并触碰合规红线。
- **修复方案**：移除默认硬编码假数据；未接入真实板块/快讯数据源时返回空列表并在 UI 显示“未配置资讯源”的清晰空态，仅在显式开启“离线演示模式”时展示带“演示数据”水印的样例。

### P0-2：组合回测引擎存在 2 处致命逻辑 Bug（回测结果失真）
- **位置**：`src-tauri/src/backtest/engine.rs:240-310`
- **问题**：
  1. **日期下标错位**：`entry_signals` 按每只标的自身 `bars` 长度生成，但 `run_with_signals` 第 240 行与第 288 行直接使用全局交易日历下标 `sigs.get(prev_day_idx)` 读取信号。只要个股停牌或上市晚于日历起点，信号就会全部错位甚至错读日期。
  2. **一字涨跌停判断失效**：
     - 第 303–308 行先判定 `(bar.high - bar.low).abs() < 1e-4`（即 `open == high == low == close`），下一行却判断 `if is_limit_up && bar.open >= bar.low * 1.095`。当 `open == low` 时该条件**数学上恒为 `false`**，一字涨停板永远不会被拦截。
     - 第 249–251 行判断一字跌停时用 `bar.close` 对比 `pos.entry_price` 而非**上一交易日收盘价**，逻辑错误。
- **修复方案**：
  - 将 `entry_signals` / `exit_signals` 改为按 `(symbol, date)` 哈希表索引，彻底消除停牌/晚上市导致的下标漂移。
  - 在日线结构或映射中记录每只标的的前收盘价 `prev_close`，严格按 `(bar.open - prev_close) / prev_close >= limit_threshold`（主板 9.8%、双创 19.8%）和 `<= -limit_threshold` 判断一字涨跌停，并补充单元测试覆盖停牌、一字涨停买不进、一字跌停卖不出场景。

### P0-3：大量耗时/网络 Tauri Command 为同步函数，阻塞桌面主线程
- **位置**：`src-tauri/src/ipc/commands.rs`（`desk_bootstrap`、`desk_chart`、`desk_watchlist_refresh`、`desk_plan_draft_ai`、`portfolio_overview`、`portfolio_backtest_run`、`review_ai_draft`、`settings_test_llm`、`settings_test_market_source`、`ai_command_palette` 等）
- **问题**：目前仅 `harness_run` 与 `automation_run_now` 使用了 `pub async fn` + `tokio::task::spawn_blocking`，其余带 `ureq` 同步网络请求、MCP 交互、LLM 调用或全量回测的 Command 均为同步 `pub fn`。
- **风险**：在 Tauri 2 中同步 Command 会阻塞窗口主线程/通信线程；外部行情或大模型响应慢（10–35s）时整个桌面端直接假死无响应。
- **修复方案**：将所有涉及网络请求、LLM 调用、全市场同步或重计算的 Command 统一改为 `pub async fn` 并在内部通过 `tokio::task::spawn_blocking` 执行；长耗时操作推送进度事件并支持取消。

### P0-4：热恢复备份直接覆盖正在被后台任务读写的 SQLite WAL 文件
- **位置**：`src-tauri/src/storage/backup.rs:119-123`、`src-tauri/src/lib.rs:106-148`
- **问题**：`restore_encrypted_backup` 直接删除 `workbench.sqlite-wal` / `-shm` 并 `fs::rename` 覆盖 `workbench.sqlite`，而后台 3 秒行情轮询和 30 秒定时任务随时在打开该库。
- **风险**：在 WAL 模式下替换已打开的 SQLite 文件极易导致数据库损坏，或后台线程继续写入已被 unlink 的旧 inode 造成数据静默丢失。
- **修复方案**：在 `AppState` 增加全局数据库维护互斥锁（`RwLock`）或恢复停机标志；恢复前先暂停所有后台任务并确保无活跃写连接，恢复完成后自动触发前端重新 `bootstrap` 或提示用户一键重启应用。

### P0-5：券商交割单 CSV 导入存在静默丢单、漏市场与倒序报错
- **位置**：`src-tauri/src/trade/ledger.rs:413-485`
- **问题**：
  1. 去重键 `csv_{date}_{symbol}_{side}_{qty}` 未包含成交价格与成交编号，同一天同股同数量分两笔成交时第二笔会被静默丢弃。
  2. 代码后缀补全仅判断 `starts_with('6') -> .SH` 其余全归 `.SZ`，漏了北交所（`4/8/9` 开头应归 `.BJ`）。
  3. 未对 CSV 记录按成交时间升序排序就直接 `insert_fill`，而国内券商导出的交割单默认**时间倒序**，先读到卖出记录会直接触发“T+1 可卖数量不足”导致整批回滚失败。
- **修复方案**：解析全部 CSV 行后先按成交时间升序排序；去重键优先读取券商“成交编号/合同编号”，无编号时至少包含 `(date, symbol, side, qty, price, row_index_in_day)`；补全北交所 `.BJ` 代码识别，并为交割单导入增加单元测试。

### P0-6：跨平台编译矛盾与默认模型名风险
- **位置**：`src-tauri/Cargo.toml:27`、`src-tauri/src/ai/gateway.rs:34-43`、`src-tauri/tauri.conf.json:27`
- **问题**：
  1. `tauri.conf.json` 配置了 `"targets": "all"`，但 `Cargo.toml` 无条件依赖 macOS 专属的 `security-framework` 与 `plist`，在 Windows/Linux 上无法编译。
  2. `LlmConfig::default()` 默认强/快模型写为 `deepseek-v4-pro` / `deepseek-flash`，新用户填入 DeepSeek API Key 直接运行时易报模型不存在错误。
- **修复方案**：若首期仅发 macOS，将 `tauri.conf.json` 的 `targets` 收敛为 `["dmg", "app"]` 并明确说明；若需跨平台，将密钥托管切换为跨平台 `keyring` crate 并用 `#[cfg(target_os = "macos")]` 隔离 macOS 专属依赖。同时将 DeepSeek 默认模型改为官方通用稳定模型名（如 `deepseek-reasoner` / `deepseek-chat`）并支持测试连接后一键从 `/models` 列表选择。

---

## 3. P1 稳定性与体验缺陷（公测前强烈建议修复）

1. **消除潜在 Panic 与静默吞错**
   - `src-tauri/src/trade/ledger.rs:326`：`b.market_val.partial_cmp(&a.market_val).unwrap()` 遇 `NaN` 直接 panic，改为 `b.market_val.total_cmp(&a.market_val)`。
   - `src-tauri/src/lib.rs:43`：`let _ = storage::init_databases(&dir);` 吞掉了数据库初始化错误，应显式记录日志并在 UI 顶部展示可恢复的错误提示。
   - `src/App.tsx`：外层与每个页面视图缺少 React `ErrorBoundary`，单页渲染报错会导致整屏崩溃，需补齐降级错误边界与“重载当前页”按钮。
2. **修复 `subscribeStream` 通道泄漏与重复推送**
   - `src/App.tsx:73` 在 React 19 `StrictMode` 或依赖变化时会多次调用 `subscribeStream`，`src-tauri/src/ipc/commands.rs:85` 每次直接 `push` 新 `Channel` 且无退订/替换机制。建议单窗口维护唯一活跃 `Channel`（新订阅替换旧通道或返回 `subscription_id` 支持卸载清理）。
3. **清理全局告警屏蔽与遗留双存储**
   - 逐步移除 `src-tauri/src/lib.rs:1-10` 顶部的 `#![allow(dead_code, unused_imports, unused_variables)]`，清理旧 `src-tauri/src/store.rs` 与新 `storage/` 的历史重叠逻辑。
   - 扩充前端测试覆盖（当前仅 `stores.test.ts` 6 个用例），至少覆盖下单/风控校验、交割单导入预览与 Harness 状态流转。

---

## 4. P2 工程可维护性与对外发布基础设施

### 4.1 工程瘦身与性能优化
- **拆分巨型单文件**：后端 `ai/runtime.rs`（100 KB）、`ipc/commands.rs`（55 KB）、`ai/tools.rs`（54 KB），前端 `SettingsView.tsx`（53 KB）、`DeskView.tsx`（47 KB）、`AutomationView.tsx`（46 KB）建议按子域拆分模块。
- **前端路由懒加载**：当前打包产物 `dist/assets/index-*.js` 达 **1,052 KB**（Vite 已报 chunk > 500 KB 警告），对 7 个一级页面采用 `React.lazy` + `Suspense` 分包，同时配置 `manualChunks` 拆分 `lightweight-charts` 与 `dockview`。

### 4.2 对外给别人用必备的 4 项发布基建
- **应用签名与公证（Notarization）**：macOS 分发 `.dmg` 必须配置 Apple Developer 签名与公证，否则用户双击会被系统拦截提示“已损坏无法打开”。
- **自动更新与崩溃诊断**：集成 `tauri-plugin-updater`，并增加本地滚动日志落盘与设置页“一键导出脱敏诊断日志”（严禁含 Keychain 密钥）。
- **首次启动引导（Onboarding）**：新用户打开后 30 秒内引导完成“选择市场 → 配置/跳过行情源 → 配置/跳过 AI 模型 Key”。
- **合规免责声明**：首次启动显式确认“本工具仅用于个人数据整理、策略研究与模拟/手工记账，不构成任何投资建议，不提供实盘自动交易”。

---

## 5. 上线前修复 Checklist（建议执行顺序）

### 阶段 A：P0 修复（约 2–3 天）
- [ ] **P0-1**：下线 `market/sector.rs` 硬编码假板块与假小作文，前端补齐未配置资讯源的空态提示
- [ ] **P0-2**：重构 `backtest/engine.rs` 信号按 `(symbol, date)` 对齐，修复一字涨停/跌停判定并补齐边界单测
- [ ] **P0-3**：将 `ipc/commands.rs` 中所有含网络/LLM/回测的同步 Command 改造为 `async fn + spawn_blocking`
- [ ] **P0-4**：为 `storage/backup.rs` 热恢复增加后台任务暂停与互斥锁保护，恢复后强制刷新应用状态
- [ ] **P0-5**：修复 `trade/ledger.rs` CSV 导入的时间升序排序、去重键与北交所 `.BJ` 代码识别
- [ ] **P0-6**：收敛平台打包目标（或切跨平台 `keyring`）并修正 `ai/gateway.rs` 默认模型名称

### 阶段 B：P1 稳定性加固（约 1–2 天）
- [ ] 替换 `ledger.rs` 等处的浮点 `partial_cmp().unwrap()` 为 `total_cmp()`
- [ ] 在 `src/App.tsx` 补齐 React `ErrorBoundary` 并修复 `subscribeStream` 重复注册问题
- [ ] 处理 `lib.rs` 数据库初始化错误提示，清理冗余 `store.rs` 遗留逻辑

### 阶段 C：公测发布准备（约 1–2 天）
- [ ] 前端 7 个页面接入 `React.lazy` 代码分割，消除 > 500 KB 单体包告警
- [ ] 补齐首次启动免责声明、Onboarding 引导与脱敏诊断日志导出
- [ ] 完成 macOS 应用签名、公证与安装包实机冷启动验证
