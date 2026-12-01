---
id: "af/post-attribution"
name: "盘后逐日归因摘要"
version: "2.0.0"
category: "review_tool"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
---

# 盘后逐日归因摘要

## 核心逻辑
盘后统计样本股票池中强势站上短期均线的结构分布与动量表现，辅助每日盘后复盘与信号后续表现追踪。

## 适用市况与边界
- **优势市况**：日常收盘复盘、评估市场整体强弱广度与策略适应度。
- **失效提醒**：仅反映历史样本分布，不构成次日直接买入推荐。
