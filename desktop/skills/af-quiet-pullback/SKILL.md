---
name: af-quiet-pullback
description: 找出上涨趋势中昨日缩量回落、今日收盘重新站上短期均线的股票，复核反弹能否延续。
---

# 缩量回踩

## 触发条件

先看趋势：昨天的 20 日收盘均线高于五个交易日前的同一均线。再看回踩：昨天收盘低于前天，且不高于昨天的 5 日均线；昨日成交量大于零且低于昨日之前的 5 日均量。最后看确认：今日收盘同时高于今日 5 日均线和昨日收盘。信号记在确认日，最少需要 25 个此前交易日和目标日日线。

## 复盘方法

按趋势、回落、缩量、重新站上均线的顺序核对各项实测值。以回踩日（昨日）收盘为固定参考价，记录确认后第 1、5 个交易日收盘相对确认日的涨跌幅，以及收盘是否仍高于回踩日收盘。回到该价或以下时单列，避免把短暂反弹记作持续走强。

## 执行

向 AF 桌面程序的 `--lab` 传入以下 JSON。用项目实际交易日替换日期。省略 start 可单日筛选；查看历史信号及后续表现时选择一段区间。成功或部分覆盖时，从 `engine.artifact` 读取 `quiet-pullback` 节点。

```json
{"op":"skill.run","skill":"af-quiet-pullback","project":1,"start":"2026-10-26","end":"2026-11-20","coverage":"partial"}
```

复盘只读取截至 end 的日线，停牌、未知缺口、预热不足和未到期各自保留。价格均线使用同一数据版本与复权方式。涨跌幅以收盘价观察，不计交易费用。

## 来源

Donchian 准则讨论上升趋势中的低量回调和向上确认；StockCharts 的均线案例分开考察趋势、回踩和反弹。AF 把这些描述映射成 20/5 日均线、相对均量和收盘确认。数值窗口及复盘参考价是本地研究定义。[Donchian 回踩准则](https://chartschool.stockcharts.com/table-of-contents/overview/donchian-trading-guidelines) · [StockCharts 均线支撑案例](https://chartschool.stockcharts.com/table-of-contents/trading-strategies-and-models/trading-strategies/moving-average-trading-strategies/finding-support-and-resistance-in-moving-averages)
