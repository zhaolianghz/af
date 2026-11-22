---
name: af-volume-breakout
description: 找出收盘突破前20日最高价且放量的股票，回看突破后价格能否守住原来的前高。
---

# 放量突破

## 触发条件

目标日收盘严格高于此前 20 个交易日的最高价，且当日成交量至少为此前 5 日均量的 2 倍，均量须大于零。两个历史窗口都截止到昨天。盘中越过前高后收回的股票落选。

## 复盘方法

逐股对照实际收盘与前高、成交量与门槛。入选后，以信号日收盘为基准计算第 1、5 个后续交易日的收盘涨跌幅，同时检查观察日收盘是否仍高于信号日冻结的前高。观察日等于或低于前高，标记为回到参考价或以下。

## 执行

向 AF 桌面程序的 `--lab` 传入以下 JSON。项目、日期取自 `data.state`。单日可省略 start，区间运行使用交易日历预热。用返回编号读取 `engine.get` 及 `engine.artifact` 的 `volume-breakout` 节点。

```json
{"op":"skill.run","skill":"af-volume-breakout","project":1,"start":"2026-10-26","end":"2026-11-20","coverage":"partial"}
```

结果的 days 包含每日覆盖、信号和逐项 checks。t1、t5 只使用截至本次 end 的冻结收盘；未到期、停牌和缺失分别记录。涨跌幅不计成交约束与成本。

## 来源

StockCharts 使用价格突破及相对历史均量确认。AF v1 沿用项目的 20 日前高、5 日均量和 2 倍门槛；观察期限和参考价判定由 AF 定义。[StockCharts 突破扫描](https://help.stockcharts.com/scanning-and-alerts/scan-writing-resource-center/scanning-case-studies/scanning-for-consolidation-and-breakouts)
