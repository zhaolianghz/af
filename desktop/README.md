# AF Selector 桌面版

独立 macOS 应用，Rust 负责取数、规则计算、定时检查和 SQLite 存储，系统 WebView 显示本地界面。构建需要 macOS、Xcode Command Line Tools 和 Rust 1.94 或更新版本。

```sh
cd desktop
./bundle.sh
open "target/release/AF Selector.app"
```

将应用移到准备长期使用的位置，再启用后台任务。开发时也可运行 `cargo run --locked`。

## 研究工作台

首次打开会显示明确标记的示例复盘。示例使用合成日线，只在界面内演示。点击「配置行情源」即可接入自己的数据。

真实运行完成后，选择股票池中的任意一只股票，可以联动查看收盘价、成交量、突破阈值和两项规则的实际值。图表支持 5、10、21 日视窗与逐日悬停。运行档案可以重开当次股票池和指标快照。升级前的历史记录保留当时的入选指标。

## 第一次筛选

1. 打开「行情与调度」，选择内置同花顺，输入有 A 股日线和交易日历权限的 API Key。点击「保存并筛选」可立即跑一次，或者先保存设置、测试连接。桌面应用和后台任务共用 macOS 钥匙串，终端运行也支持 `HITHINK_FINANCE_API_KEY`。
2. 填写要筛选的股票代码和复权口径，设置上海时区的盘后时间。默认时间为 16:30，初始股票池中的两只股票仅用于配置示例。
3. 保存后点击「运行筛选」。首次拉取所需的 21 个交易日日线。当前收盘价须严格超过前 20 个交易日的最高价，且当前成交量至少为前 5 个交易日均量的两倍，均量须大于零。每条入选记录都保存这两项对比的实际值。
4. 启用「后台筛选」后，用户登录会话中的 LaunchAgent 每 5 分钟检查到期任务，退出窗口后仍然有效。在应用里可停用。若移动了已启用的应用，重新停用、启用以更新路径。

## 补跑和缓存

每次使用行情源交易日历选择最近到期的交易日。休眠、周末或重新登录后只补算最近到期的一次。不复权日线按缺口增量获取，前复权和后复权每次重新获取策略窗口，以保持价格口径一致。股票池按批次取数，同花顺每批最多 10 个代码。

任务要求股票池内每只股票都有完整的 21 日窗口，或由自定义源明确标记为目标日停牌。数据缺失会显示股票和日期，在下一次检查时重试。例如上市未满 21 个交易日或历史停牌造成日线缺口时，可调整股票池。同花顺返回空组时按缺数据处理。日线缓存、当次入选指标和运行记录在同一事务中保存。相同数据源、复权口径、股票池、规则版本和交易日只生成一份结果。

数据目录为 `~/Library/Application Support/AF Selector`。用 `AF_DESKTOP_HOME` 可指定测试目录。`af-desktop --tick` 执行同一后台入口，`af-desktop --state` 查看设置和最近 90 次记录。所有完成记录保留在 SQLite 中。后台注册需要用户主动启用。

## 自定义 HTTP 或 CLI 行情源

HTTP 对配置地址发送 JSON POST，已配置的密钥通过 `X-api-key` 传递。CLI 直接执行所选文件，从标准输入读取一个 JSON 对象，在标准输出返回一个 JSON 对象后退出。可用一个适配脚本封装已有 CLI。两个入口共用以下协议。

查询交易日历时，请求包含当前上海自然日。响应返回截至该日的交易日序列，至少覆盖本次所需的 21 个已到期交易日。休市日也要准确返回 `as_of`。

```json
{"op":"calendar","as_of":"2026-11-21"}
```

响应示意（省略更早日期）：

```json
{"as_of":"2026-11-21","days":["2026-11-19","2026-11-20"]}
```

日线请求的区间包含两端。每个响应须覆盖该批所请求的股票，成交量单位为股，价格单位为元。价格口径使用 `none`、`forward` 或 `backward`。只有数据确已就绪时才将 `through` 设为请求结束日。下例仅演示协议字段。

```json
{"op":"bars","symbols":["600519.SH"],"start":"2026-11-20","end":"2026-11-20","adjust":"none"}
```

```json
{"through":"2026-11-20","adjust":"none","bars":[{"symbol":"600519.SH","date":"2026-11-20","high":12,"close":11,"volume":10000}],"suspended":[]}
```

`suspended` 仅用于有依据地确认某只股票在目标日停牌。该股票将列在报告的停牌项中。

## 验证

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

测试使用隔离的 SQLite、临时 CLI 和本地 HTTP 服务。CLI 测试需要 Python 3。官方端点契约见[同花顺交易日历](https://github.com/Hithink-Tech-Org/Financial-API/blob/main/docs/api/a-share/calendar-trading-days.md)和[批量日线](https://github.com/Hithink-Tech-Org/Financial-API/blob/main/docs/api/a-share/prices.md#prices-historical-batch)。
