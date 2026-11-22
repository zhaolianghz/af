---
name: af-replay
description: 在同一股票池上逐日运行策略，查看信号在哪些交易日出现。
---

# 区间回放

通过 AF 桌面二进制的 `--lab` 接口执行。读取 `data.state` 确认项目、股票池和策略版本；调用 `skill.run`，将 `skill` 设为 `af-replay`，传入项目 ID 与 start 和 end。日期取自项目数据集的交易日历，可选 `coverage` 为 `strict` 或 `partial`。

用返回的运行 ID 查询 `engine.get`。成功或部分覆盖时，使用 `engine.artifact` 读取节点 `replay`。检查每日可计算数量与入选数。停牌、缺口和历史不足分别统计；同一股票跨日出现按多个证券日计算。
