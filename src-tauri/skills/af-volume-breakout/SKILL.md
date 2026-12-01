---
id: "af/volume-breakout"
name: "放量突破（20日）"
version: "3.0.0"
category: "trend_breakout"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "16:30"
---

# 放量突破（20日）

## 核心逻辑
筛选在上升趋势或平台整理末端、收盘价明确站上前 N 日最高价，且当日成交量显著放大（达到前 M 日均量的 K 倍以上）的标的，同时剔除一字涨停、ST、停牌及换手异常过高的标的。

## 适用市况与边界
- **优势市况**：主升浪初期、板块启动或震荡箱体向上突破阶段。
- **失效提醒**：弱势阴跌或窄幅无量震荡市假突破较多，建议搭配大盘趋势过滤与严格止损（如跌破突破日低点止损）。
