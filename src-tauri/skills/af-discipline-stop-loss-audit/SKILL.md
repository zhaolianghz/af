---
id: "af/discipline-stop-loss-audit"
name: "纪律 · 跌破短线生命线铁律止损"
version: "2.0.0"
category: "risk_discipline"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "14:50"
---

# 纪律 · 跌破短线生命线铁律止损

## 市场纪律铁律
对应交易纪律规则 `RULE_EXIT_004`：**一旦收盘有效跌破短线止损均线且出现明显走弱放跌，必须坚决按计划减仓或止损，严禁幻想补仓摊低成本**。

## 巡检机制
- 监测收盘跌破 `MA(stop_ma_window)` 且当日跌幅达到设定阈值（默认 `<= -2.0%`）的标的。
- 若持仓命中该纪律信号，应第一时间核查账本计划止损位并执行风控减仓。
