# AF Selector 桌面版

独立 macOS 应用，Rust 负责取数、规则计算、定时检查和 SQLite 存储，系统 WebView 显示本地界面。构建需要 macOS、Xcode Command Line Tools 和 Rust 1.94 或更新版本。

```sh
cd desktop
./bundle.sh
open "target/release/AF Selector.app"
```

将应用移到准备长期使用的位置，再启用后台任务。开发时也可运行 `cargo run --locked`。如已有在线配置，可用 `open -n "target/release/AF Selector.app" --args --offline` 启动纯离线窗口，沿用自己的研究档案并停用该窗口的在线检查。

## AI 选股

在首页点击「AI 选股」，输入「选出最新价低于 20 元且涨幅大于 3% 的股票」，再点「开始选股」。工作台直接遍历沪深北 A 股行情目录。页面显示模型解析的条件、全市场数量、有效覆盖和候选名单。每只股票列出参与判断的实际值、阈值和快照批次时间。缺少行情或排序字段时，结果会显示缺口以及排名可核验的范围。

东财和腾讯财经是内置行情源，打开即可查询。「模型与行情设置」默认选择东方财富，读取失败时用腾讯财经重新扫描。也可以固定使用其中一个源。每次结果标明实际来源和行情时间。模型只接收选股条件，逐股判断与证据保存在本机。可筛价格、涨跌幅、成交量额、服务提供的估值指标和 ST 状态，也可按指定字段排名。缺少指定口径的字段计入数据不足。

Apple Silicon 上用下列命令打包内置千问模型，首次构建会下载并校验模型权重及 llama.cpp。打开应用后可直接在本机解析中文。轻量包可在连接设置填写本机或云端兼容 Chat Completions 的服务地址（含 `/v1`）和实际模型名称。同花顺 MCP 的可用字段和分页方式见其工具文档。[A 股行情快照](https://github.com/Hithink-Tech-Org/Financial-API/blob/main/docs/mcp/a-share/get_a_share_prices_snapshot.md) · [A 股估值快照](https://github.com/Hithink-Tech-Org/Financial-API/blob/main/docs/mcp/a-share/get_a_share_valuations_snapshot.md)

```sh
cd desktop
./bundle.sh --with-local-model
open "target/release/AF Selector.app"
```

在断开外网的环境下，下面的验收会用随包模型解读中文，并通过本机 MCP 遍历合成行情，验证沪深北覆盖、入选依据和数据缺口。真实行情查询使用连接设置中指定的服务和权限。

```sh
AF_PICK_LOCAL_MODEL_DIR="$PWD/target/release/AF Selector.app/Contents/Resources/AIModel" \
  cargo test --locked --offline packaged_qwen_interprets_chinese -- --ignored
```

## 第一次离线研究

首次启动自动建立离线项目，并用 Rust 对内置的合成日线跑一次筛选。每次运行都固定数据、股票池和策略版本。首页可切换交易日，按股票查看前高、实际成交量、均量和原始日线。「数据与股票池」可以导入自己的 UTF-8 CSV，预览字段、单位和错误行后确认入库。「策略研究」可以调整 N、M、K，试跑后发布策略版本。

1. 在「研究助手」输入「用这个股票池回放最近 20 个交易日，解释最后一天的入选结果」，点击「执行计划」。完成后打开引用证据，可检查当天的两项判定。
2. 追问「上一个交易日它为什么没入选」，或输入「把量比门槛从 2 改成 1.5，和上一版比一下」。执行比较后可以追问「哪些股票新增？」并打开逐日差异。
3. 在已执行的计划上点击「保存为工作流」。编辑器中可以拖动节点，从输出端口连到输入端口，调整节点参数，或添加「生成复盘摘要」并连接比较结果。点击「试跑草稿」，打开节点产物检查两支回放，然后命名并「发布版本」。
4. 回到助手输入「运行」加上发布名称，或从工作流库打开该版本并运行。「任务与档案」保存逐步轨迹、重试记录和历史版本，可导出 Markdown 摘要与逐股 CSV。选择「绑定定时任务」可在上海时间的测试时钟下演练补跑。

研究工具、本地指令解析、会话和工作流都在本机执行。筛选策略按交易日排除当日预热，区分停牌、历史不足和未知缺口。严格覆盖遇到未知缺口时进入「等待行情」，部分覆盖会给出可计算分母。导入包含完整开高低收数据时，可在工作台打开蜡烛图。

研究数据库为数据目录中的 `research.sqlite`。使用 `AF_DESKTOP_HOME` 可另开一个独立工作区；每个目录分别保存会话、运行和导出文件。构建后的 `af-desktop --lab` 从标准输入读取一条 JSON 研究指令，与桌面使用同一套 Rust 处理逻辑。下例读取项目和版本。

```sh
printf '%s\n' '{"op":"data.state"}' | target/release/af-desktop --lab
```

## 在线行情连接

1. 打开「行情与调度」。首次设置的盘后日线源为「腾讯财经」，也可选「东方财富」。内置源直接读取该服务的基准指数交易日期和个股日线。也可以在这里选用已配置的行情 MCP。点击「保存并筛选」立即执行，或先保存设置并测试行情源。
2. 填写要筛选的股票代码和复权口径，设置上海时区的盘后时间。默认时间为 16:30，初始股票池中的两只股票仅用于配置示例。
3. 保存后点击「运行筛选」。首次拉取所需的 21 个交易日日线。当前收盘价须严格超过前 20 个交易日的最高价，且当前成交量至少为前 5 个交易日均量的两倍，均量须大于零。每条入选记录都保存这两项对比的实际值。
4. 启用「后台筛选」后，用户登录会话中的 LaunchAgent 每 5 分钟检查到期任务，退出窗口后仍然有效。在应用里可停用。若移动了已启用的应用，重新停用、启用以更新路径。

### 接入同花顺、通达信或其他行情 MCP

在「AI 选股 → 模型与行情设置」或「行情与调度」选择对应 MCP，点击「管理 MCP 配置」。可以粘贴或选择服务商提供的 JSON 文件，导入后点击「发现服务工具」「使用此连接」，再保存选择。工作台支持 Streamable HTTP 和 stdio，会读取配置中的请求头、命令参数和环境变量。需要认证的服务使用导入配置里的凭据。工作台只展示连接名称与传输方式。

同花顺预设指向官方 A 股服务。可先浏览公开目录，再使用已授权的 MCP 配置访问行情。通达信官方问小达公布的工具支持单只证券问答，在工具发现后可以直接输入证券问题。可访问已登录通达信 TQ 终端的本地 MCP 服务可另行导入，工作台按服务公布的目录、交易日历和日线能力取数。[同花顺官方接入说明](https://github.com/Hithink-Tech-Org/Financial-API/blob/main/docs/mcp.md) · [通达信问小达](https://vip.tdx.com.cn/site/app/pc-mall/main.html#/page_product_mcp) · [通达信本地 MCP 适配项目](https://github.com/adambbhe/TDX-local-MCP)

例如，下面的配置可以连接问小达。

```json
{"mcpServers":{"tdx":{"type":"http","url":"https://mcp.tdx.com.cn:3001/mcp"}}}
```

在 MCP 面板选择新建研究项目，可保存最近最多 60 个已到期交易日的日历和日线。项目保留数据来源、工具名、原始字段和复权口径，使用已保存的股票池和默认放量突破策略。打开「研究助手」询问“解释最后一天的入选结果”，或在「工作流」运行回放。两个入口都读取该项目冻结的数据版本，断开行情服务后仍可复核同一次判定。

「其他行情 MCP」可导入自定义连接。在工具目录中选择已公布的工具，按其输入结构填写 JSON 对象并执行即可查看返回值。工作台对同花顺兼容服务识别以下工具。

| 功能 | 工具 |
| --- | --- |
| 交易日历 | `get_a_share_calendar_trading_days` |
| 历史日线 | `get_a_share_prices_historical_batch` 或 `get_a_share_prices_historical` |
| 最新行情快照 | `get_a_share_prices_snapshot` |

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

M1、M2 的可复跑用例覆盖禁网双入口、故障恢复、CSV 原始证据与 100 只 × 250 日回放。[离线验收记录与命令](../docs/plans/2026-11-22-quant-workbench-m1-m2-acceptance.md)

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

测试使用隔离的 SQLite、临时 CLI 和本地 HTTP 服务。CLI 测试需要 Python 3。官方端点契约见[同花顺交易日历](https://github.com/Hithink-Tech-Org/Financial-API/blob/main/docs/api/a-share/calendar-trading-days.md)和[批量日线](https://github.com/Hithink-Tech-Org/Financial-API/blob/main/docs/api/a-share/prices.md#prices-historical-batch)。
