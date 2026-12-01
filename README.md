# AF Selector v2.0

AF Selector 是基于 **Tauri 2 + React 19 + Lightweight Charts v5 + Dockview v8 + Rust + SQLite** 的本地优先、AI 原生 A 股研究与交易工作台。

## 核心特性

1. **今日盯盘 (Desk)**：多面板可拖拽布局（`Dockview`）+ 金融级 K 线（`Lightweight Charts v5`），支持 `1m/5m/15m/60m/1d/1w` 周期切换、自选池、盘前/盘中/盘后自适应模式、多策略共振叠加、交易计划风险定仓卡片、模拟盘快速下单及 `AlertEngine → EventRouter → Watcher` 去抖盯盘异动归因。
2. **选股 Harness**：统一研究工作台，`@股票池` / `@技能` / `全市场 AI 选股` 三栖研究上下文，150ms 节流实时工具轨迹，右侧 `Live Artifact` 实时预览候选明细、证据 K 线、A/B 回测净值对比，并支持一键将研究沉淀固化为零 Token 定时运行的标准 `.skill` 策略包。
3. **技能市场 (Skills)**：兼容 `SKILL.md` + 声明式 `rule.dsl.json` + `params.schema.json`，内置 9 个离线可直接试跑的心法 Skill，具备 5 关静态安全沙箱验证、外部分享包 `.skill` ZIP 导入（`unverified` 本地试跑晋升门禁）与导出、衍生 Fork 及每日 16:30 零 Token 定时调度。
4. **账本与风控 (Portfolio)**：模拟盘 / 实盘手工记账双账户模式，严格遵循 A 股 `T+1` 冻结、100 股整手、过户费与印花税核算、券商交割单 CSV 幂等导入、`RiskEngine` 红线拦截与组合级策略回测。
5. **复盘与记忆 (Review & Memory)**：每日盘后复盘（对比计划与成交遵从度）、AI Reviewer 认知反思草稿，以及基于 SQLite FTS5 全文检索的三层结构化交易记忆（Episodic 复盘 / Semantic 个股档案 / Procedural 纪律规则 + 提案确认）。
6. **系统设置 (Settings)**：跨市场框架（CN_A / HK / US / JP / KR / CRYPTO）、多行情数据源与问财/问小达 MCP 适配器（私钥安全存入 macOS Keychain）、分层 LLM 网关（强/快模型路由、月度 Token 熔断与离线降级）以及双 SQLite 隔离与 AES-256-GCM 加密备份恢复。

## 从旧版 dev 升级

首次启动会将旧会话导入「选股 Harness」。在「技能市场 → 旧版工作流」可查看已发布版本、历史运行和节点证据，并按原始快照重跑。迁机时请复制整个应用数据目录，保留 `research.sqlite` 和 `reports/`。设置中的 `.afbak` 备份只包含 `workbench.sqlite`。

## 快速开始

在 macOS 上安装好 Node.js 22.12+ 与 Rust 1.94+ 工具链后，从仓库根目录运行：

```sh
npm ci
make dev
```

常用验证与打包命令：

```sh
make check   # Rust fmt + clippy (-D warnings) + TypeScript + Vite build
make test    # cargo test --locked + Vitest
make build   # 构建本机测试用的 macOS .app 和 .dmg，验证应用的 ad-hoc 签名
```

## macOS 打包与分发

`make build` 对整个应用包做 ad-hoc 签名，随后只读挂载 DMG，分别校验独立应用和映像内应用的资源签名，并比对可执行文件。默认产物位于 `src-tauri/target/release/bundle/macos/` 和 `src-tauri/target/release/bundle/dmg/`。这些产物用于本机测试。通过浏览器下载到其他 Mac 时，Gatekeeper 会按未经公证的软件处理。

面向其他用户分发时，先在构建机的已解锁钥匙串中安装 **Developer ID Application** 证书及私钥，用 `security find-identity -v -p codesigning` 查看证书全名。公证可使用同一团队已有的 `notarytool` 钥匙串配置。如果用 Apple ID 建立配置，可运行 `xcrun notarytool store-credentials af-notary`，按提示输入账号、团队 ID 和应用专用密码。参见 [Tauri macOS 签名说明](https://v2.tauri.app/distribute/sign/macos/)。

```sh
export APPLE_SIGNING_IDENTITY='Developer ID Application: Your Organization (TEAMID)'
export APPLE_NOTARY_PROFILE='af-notary'
make release-macos
```

使用 App Store Connect 团队 API 密钥的构建机也可以取消设置 `APPLE_NOTARY_PROFILE`，提供 `APPLE_API_KEY`（Key ID）、`APPLE_API_ISSUER`（Issuer ID）和 `APPLE_API_KEY_PATH`（仓库外的私钥 `.p8` 文件路径）。

`make release-macos` 在编译前检查签名身份并向 Apple 验证公证凭据。Tauri 启用 Hardened Runtime 并对应用签名。脚本提交应用公证，将 Apple 的票据装订到应用，再把它复制进 DMG。DMG 也使用 Developer ID 签名，提交公证并装订票据。只有独立应用、映像内应用和 DMG 均通过签名、票据及 Gatekeeper 验证后，脚本才将 DMG 放入 `src-tauri/target/release/bundle/distribution/` 供分发。参见 [Apple 的 macOS 公证文档](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)。
