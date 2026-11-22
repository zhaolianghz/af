---
name: af-compare
description: 逐日比较两个策略版本，定位新增、退出和共同入选的股票。
---

# 策略对照

通过 AF 桌面二进制的 `--lab` 接口执行。读取 `data.state` 确认项目、股票池和策略版本；调用 `skill.run`，将 `skill` 设为 `af-compare`，传入项目 ID 与 start、end 和 baseline（基准策略版本 ID）。日期取自项目数据集的交易日历，可选 `coverage` 为 `strict` 或 `partial`。

用返回的运行 ID 查询 `engine.get`。成功或部分覆盖时，使用 `engine.artifact` 读取节点 `compare`。从 data.state 的 strategies 选取另一版本作为 A，项目当前策略为 B。只在两版共同有效的证券日比较，结合两侧原始阈值解释差异。
