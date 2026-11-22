---
name: af-screen
description: 按指定交易日和当前策略筛选股票池，列出入选、落选和不可计算的标的。
---

# 盘后选股

通过 AF 桌面二进制的 `--lab` 接口执行。读取 `data.state` 确认项目、股票池和策略版本；调用 `skill.run`，将 `skill` 设为 `af-screen`，传入项目 ID 与 end。日期取自项目数据集的交易日历，可选 `coverage` 为 `strict` 或 `partial`。

用返回的运行 ID 查询 `engine.get`。成功或部分覆盖时，使用 `engine.artifact` 读取节点 `replay`。在结果中检查目标日的有效分母、入选名单和实际量价门槛。筛选窗口使用目标日之前的历史行情。
