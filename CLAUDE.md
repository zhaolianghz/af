# CLAUDE.md

AF Selector (v2.0) 是基于 **Tauri 2 + React 19 + TypeScript + Rust + 双 SQLite** 构建的 macOS AI 原生股票研究与交易工作台。
前端入口位于 `src/`，Rust 核心引擎与 Tauri IPC 命令位于 `src-tauri/`；日常开发与验证可从根目录运行 `make dev`、`make check`、`make test` 与 `make build`。

核心架构与规范文档：
- 系统架构 v2.0：`docs/plans/2026-11-22-ai-native-trading-workbench-architecture.md`
- 选股 Skill 体系规范 v1.0：`docs/plans/2026-11-25-stock-selection-skill-spec.md`

## 开发与测试命令
- `make dev`（或 `npm run tauri dev`）：启动 Vite 研发服务器与原生 macOS Tauri 窗口
- `make build`（或 `npm run tauri build`）：构建正式桌面应用包
- `make test`：运行 Rust 引擎全量单测与前端 Vitest 状态测试
- `make check`：校验 Rust 格式、Clippy 严格 lint 与 TypeScript + Vite 生产编译
