---
id: "af/ma-bullish-start"
name: "均线多头启动"
version: "2.0.0"
category: "trend_breakout"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "16:30"
---

# 均线多头启动

## 核心逻辑
筛选 5 日、10 日、20 日均线刚形成多头排列（MA5 > MA10 > MA20），且收盘价配合温和放量上穿 20 日均线启动的早期趋势标的。

## 适用市况与边界
- **优势市况**：震荡筑底结束、底部温和放量转强拐点阶段。
- **失效提醒**：无明确板块催化下的单纯均线粘合发散易出现假突破，需注意成交量是否同步放大。
