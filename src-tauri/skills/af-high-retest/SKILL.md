---
id: "af/high-retest"
name: "阶段新高回踩确认"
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

# 阶段新高回踩确认

## 核心逻辑
捕捉创出 55 日阶段新高后出现短暂良性回撤、缩量踩稳 10 日均线并再度翻红确认支撑的二次上车买点。

## 适用市况与边界
- **优势市况**：趋势牛股二波行情或突破前箱体颈线位回踩确认。
- **失效提醒**：跌破前突破阳线启动低点应果断放弃。
