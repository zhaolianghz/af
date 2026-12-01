# AF Selector

AF Selector 是一款在 Mac 上运行的 A 股研究桌面应用。你可以用它了解市场和板块资金流向、比较个股、制定带价格预警的交易计划，再用模拟盘和成交账本复盘。行情和研究记录保存在本机 SQLite 中。桌面界面使用 React，行情查询、策略执行和存储由 Tauri 2 内的 Rust 程序负责。

## 可以用它做什么

| 我想做什么 | 在哪里操作 |
| --- | --- |
| 看自选股 K 线，设置买入、止损和止盈预警 | 在「今日盯盘」选股，在右侧激活交易计划。价格触发后，在 K 线下方的「盯盘事件」查看记录。 |
| 查资金流向，找出板块里涨幅或净流入居前的股票 | 在「选股 Harness」提问，例如“有色金属板块哪几只领涨？”。还可以追问“这几只各主动买入了多少手？”，核对日期、来源和样本覆盖。 |
| 重复执行一套选股条件 | 在「技能市场」试跑策略，在「定时任务」配置执行时间。 |
| 跟踪一笔交易从计划到成交的结果 | 在「账本与风控」查看模拟交易或导入券商交割单，再到「复盘与记忆」对照计划和实际成交。 |

## 从源码启动

在 macOS 上准备 Git、Xcode Command Line Tools、Node.js 22（22.12 或更高的 22.x 版本，含 npm）和 Rust 1.94 或更高版本（含 Cargo）。首次安装 Apple 命令行工具可运行 `xcode-select --install`。 [Tauri 环境准备](https://v2.tauri.app/start/prerequisites/)

```sh
git clone https://github.com/zhaolianghz/af.git
cd af
npm ci
make dev
```

看到 **AF Selector** 桌面窗口即已启动。`make dev` 会同时启动前端开发服务和 Rust 客户端，默认开发端口为 `1420`。后续启动时在仓库根目录运行 `make dev` 即可。在终端按 `Ctrl+C` 结束开发进程。

### 第一次使用

1. 打开「系统设置中心 → 行情源 & 跨市场框架」，选择要使用的行情服务并测试连接。可以同时启用多个来源。部分数据取决于供应商权限和交易日。
2. 打开「今日盯盘」添加自选股，或进入「选股 Harness」查询板块和个股。要使用在线模型对话，在「系统设置中心 → AI LLM 网关 & 预算」配置服务地址、模型和所需的 API Key。

## 安装和部署

日常使用时，把桌面应用安装到 Mac 即可。SQLite 随应用运行，无需另行部署数据库服务。以下打包命令都在完成 `npm ci` 后，从仓库根目录执行。

### 本机安装

```sh
make build
open "src-tauri/target/release/bundle/macos/AF Selector.app"
```

`make build` 生成使用临时签名（ad-hoc）的应用和本机测试用的 DMG。第二行直接打开构建好的应用。要安装到“应用程序”，打开 `src-tauri/target/release/bundle/dmg/` 下的 DMG，将 **AF Selector.app** 拖入“应用程序”，以后可从访达启动。

### 分发给其他 Mac 用户

在构建机的钥匙串中安装 **Developer ID Application** 证书及私钥，并配置同一 Apple 团队的公证凭据。可用 `security find-identity -v -p codesigning` 查看证书全名，用 `xcrun notarytool store-credentials af-notary` 创建公证配置。

```sh
export APPLE_SIGNING_IDENTITY='Developer ID Application: Your Organization (TEAMID)'
export APPLE_NOTARY_PROFILE='af-notary'
make release-macos
```

将示例身份替换为证书全名。脚本会签名、公证并校验应用和 DMG，通过后把可分发的安装包写入 `src-tauri/target/release/bundle/distribution/`。收件人只需打开 DMG 并将应用拖入“应用程序”。

构建机也可以使用 App Store Connect 团队 API 密钥。在这种情况下，取消设置 `APPLE_NOTARY_PROFILE`，改为提供 `APPLE_API_KEY`、`APPLE_API_ISSUER` 和指向仓库外私钥文件的 `APPLE_API_KEY_PATH`。 [打包脚本](./scripts/package-macos.sh) · [Apple 公证文档](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)

## 本地数据、备份和升级

默认数据目录为 `~/Library/Application Support/AF Selector/`，可用环境变量 `AF_DESKTOP_HOME` 指定其他目录。「系统设置中心 → 双 SQLite & 加密备份」生成的 `.afbak` 只备份工作台数据库 `workbench.sqlite`。迁机时先退出应用，再复制整个数据目录，以保留行情库、旧版研究库 `research.sqlite` 和 `reports/`。

从旧版 `dev` 升级时，首次启动会将旧会话导入「选股 Harness」。已发布的工作流、历史运行和节点证据可在「技能市场 → 旧版工作流」查看。

## 开发验证

```sh
rustup component add rustfmt clippy
make check
make test
```

`make check` 检查 Rust 格式、运行 Clippy，并做 TypeScript 检查和前端构建。`make test` 运行 Rust 和前端测试。 [Makefile](./Makefile)

## 开源协议

项目从首次提交起就声明采用 **`Apache-2.0 OR AGPL-3.0-or-later`**。使用者可以任选其一。仓库中的 `LICENSE-AGPL-3.0` 对应第二种选择，两种授权覆盖同一份项目代码。这包括桌面界面、Rust 后端、Harness 和仓库内的策略实现。 [项目授权声明](./LICENSE) · [最初的许可证说明](https://github.com/zhaolianghz/af/blob/e2b9041f085112f5913beedc008dc33c8094d25a/README.md#13-license)

| 按标准条款选择 | 对二次开发意味着什么 |
| --- | --- |
| Apache-2.0 | 允许商用和闭源分发修改版。再分发时应随附许可证，保留适用的版权和署名通知，并标明改动过的文件。 [Apache 官方条款](https://www.apache.org/licenses/LICENSE-2.0) · [项目 NOTICE](./NOTICE) |
| AGPL-3.0-or-later | 仅在自己电脑上修改并使用，可以保留修改。分发二进制时须按协议向接收者提供对应源码或有效的获取途径。修改后通过网络让用户交互时，第 13 条要求向这些用户显著提供免费获取该版本对应源码的方式。 [AGPL 标准条款](https://opensource.org/license/agpl-3.0) |

用户的持仓、交割单、聊天记录、API 密钥和签名私钥属于使用数据或凭据，无须随源码公开。第三方行情数据、在线模型服务以及各项依赖分别适用其提供方的授权。

**许可证副本说明。** 仓库所附文本与发布方标准原文存在措辞差异，其中包括 Apache 第 6、9 条和 AGPL 第 13 条。上表概述的是标准条款。 [仓库所附 Apache 文本](./LICENSE) · [仓库所附 AGPL 文本](./LICENSE-AGPL-3.0)
