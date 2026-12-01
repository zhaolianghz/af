---
id: "af/redline-conservative"
name: "红线 · 稳健防守低回撤红线"
version: "2.0.0"
category: "risk_redline"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
---

# 红线 · 稳健防守低回撤红线

## 核心风控边界
适用于震荡市、弱势退潮期或回撤控制期：
- **单票持仓上限**：`15%`
- **账户总仓位上限**：`70%`
- **最低现金缓冲**：`30%`
- **最大净值回撤警戒**：`10%`
- **ST / *ST 防护**：严格拦截。
