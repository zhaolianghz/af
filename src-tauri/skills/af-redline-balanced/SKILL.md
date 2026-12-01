---
id: "af/redline-balanced"
name: "红线 · 均衡仓位与 ST 防护红线"
version: "2.0.0"
category: "risk_redline"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
---

# 红线 · 均衡仓位与 ST 防护红线

## 核心风控边界
将账户核心硬性风控红线沉淀为可参数化、可版本 Fork、可跨账户复用的标准策略 Skill：
- **单票持仓上限**：默认 `20%`，防止单一标的黑天鹅拖累账户净值。
- **账户总仓位上限**：默认 `95%`，强制保留最低现金安全垫（默认 `5%`）。
- **ST / *ST 隔离防护**：默认严格拦截名称含 `ST / *ST` 的风险警示标的买入委托。

## 使用说明
可在 **「技能 / 策略市场」** 调整各百分比参数或 Fork 出「激进型 / 防守型」专属版本，并在 **「账本与风控」** 一键检索选用及控制是否启用。
