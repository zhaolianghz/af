---
id: "af/discipline-ma20-trend"
name: "纪律 · 均线顺势禁止弱势抄底"
version: "2.0.0"
category: "risk_discipline"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "14:45"
---

# 纪律 · 均线顺势禁止弱势抄底

## 市场纪律铁律
对应交易纪律规则 `RULE_TREND_002`：**严禁参与股价运行在中期趋势生命线（默认 20 日均线）之下的弱势抄底标的**。

## 巡检机制
- 每日盘中/尾盘扫描自选池与持仓标的，将收盘仍处于 `MA(N)` 下方的标的标红提示为 **「弱势禁止盲目抄底/需检查止盈止损」**。
- 命中标的说明当前未收复中期趋势线，禁止左侧凭感觉重仓摊薄成本。
