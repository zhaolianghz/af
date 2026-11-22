---
name: af-stock-review
description: 解释一只股票在选定交易日的入选或落选原因，追溯到当时的日线。
---

# 个股复盘

通过 AF 桌面二进制的 `--lab` 接口执行。读取 `data.state` 确认项目、股票池和策略版本；调用 `skill.run`，将 `skill` 设为 `af-stock-review`，传入项目 ID 与 end 和 symbol（带交易所后缀的股票池成员）。日期取自项目数据集的交易日历，可选 `coverage` 为 `strict` 或 `partial`。

用返回的运行 ID 查询 `engine.get`。成功或部分覆盖时，使用 `engine.artifact` 读取节点 `explain`。从 rows 读取判定、条件和 evidence。遇到停牌或数据缺口，保留具体原因；给出数据版本、交易日和证券代码。
