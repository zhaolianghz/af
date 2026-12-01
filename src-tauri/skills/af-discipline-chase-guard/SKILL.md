---
id: "af/discipline-chase-guard"
name: "纪律 · 防追高乖离与过热预警"
version: "2.0.0"
category: "risk_discipline"
origin: "builtin"
markets: ["CN_A"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "14:30"
---

# 纪律 · 防追高乖离与过热预警

## 市场纪律铁律
**禁止在短期乖离过大或单日加速过热时情绪化追高接盘**，防范次日一致性高开砸盘或冲高回落。

## 巡检机制
- 当最新价格相对 10 日均线乖离倍率达到设定阈值（默认 `>= 1.12`），或单日涨幅过高（默认 `>= 7.5%`）时触发风险提示。
- 命中标的仅适合持有者分批止盈或观察回踩分歧低吸，严禁盘中无护城河追买。
