---
name: af-review-report
description: 汇总区间内的逐日信号和覆盖情况，生成 Markdown 摘要及逐股 CSV。
---

# 区间复盘报告

通过 AF 桌面二进制的 `--lab` 接口执行。读取 `data.state` 确认项目、股票池和策略版本；调用 `skill.run`，将 `skill` 设为 `af-review-report`，传入项目 ID 与 start 和 end。日期取自项目数据集的交易日历，可选 `coverage` 为 `strict` 或 `partial`。

用返回的运行 ID 查询 `engine.get`。成功或部分覆盖时，使用 `engine.artifact` 读取节点 `report`。完整或部分覆盖的任务完成后，从 files 读取已保存的 Markdown 和 CSV 路径。摘要和明细必须引用同一次运行。
