---
id: "af/ab-compare"
name: "策略 A/B 对照"
version: "2.0.0"
category: "review_tool"
origin: "builtin"
markets: ["CN_A", "HK", "US"]
offline_capable: true
permissions:
  - "market:bars_1d"
  - "market:instruments"
---

# 策略 A/B 对照

## 核心逻辑
用于 Harness 研究和技能市场中对两组策略或同一策略的不同参数进行同样本、同风控约束组合回测对比，定位净值曲线与胜率差异。

## 适用市况与边界
- **优势市况**：参数寻优与过拟合排查，在固化私有 Skill 前进行显著性检验。
- **失效提醒**：避免仅在单一高波动牛市区间调参，需结合多市况窗口对照。
