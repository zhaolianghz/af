---
id: "af/quiet-pullback"
name: "缩量回踩 MA5/MA20"
version: "2.0.0"
category: "pullback"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "16:30"
---

# 缩量回踩 MA5/MA20

## 核心逻辑
寻找处于中期上升通道（20 日均线持续上移）中、前一日出现温和缩量洗盘回踩均线，今日收盘止跌转强重新站上短期 5 日均线的低吸买点标的。

## 适用市况与边界
- **优势市况**：趋势主升中继、热点题材分歧转一致的低吸窗口。
- **失效提醒**：大盘系统性退潮或均线由平转拐向下时，缩量回踩可能演变为阴跌破位。
