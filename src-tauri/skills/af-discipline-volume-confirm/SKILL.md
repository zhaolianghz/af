---
id: "af/discipline-volume-confirm"
name: "纪律 · 无量假突破禁止追入过滤"
version: "2.0.0"
category: "risk_discipline"
origin: "builtin"
markets: ["CN_A"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "14:40"
---

# 纪律 · 无量假突破禁止追入过滤

## 市场纪律铁律
对应交易纪律规则 `RULE_VOL_003`：**真突破必须伴随放量资金确认；若价格大涨但量比未达标，警惕缩量诱多与次日一日游**。

## 巡检机制
- 筛出当日涨幅明显（默认 `>= 3.0%`）但成交量未能超过近期均量 `min_vol_ratio` 倍（默认 `1.5`）的“量价背离”标的，避免盲目当成真突破买入。
