---
id: "af/first-yin-rebound"
name: "强势股首阴反包"
version: "2.0.0"
category: "pullback"
origin: "builtin"
markets: ["CN_A"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
default_schedule: "16:30"
---

# 强势股首阴反包

## 核心逻辑
统计近 5 日累计涨幅显著走强的活跃标的，昨日首次出现实体回调收阴线分歧洗盘，今日收盘强力反包站上昨日收盘价并延续多头趋势。

## 适用市况与边界
- **优势市况**：主线题材高潮期分歧转一致、情绪龙头承接换手。
- **失效提醒**：高标退潮期“首阴”常伴随核按钮A杀，务必严守跌破昨日低点止损纪律。
