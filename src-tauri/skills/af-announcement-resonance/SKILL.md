---
id: "af/announcement-resonance"
name: "公告催化+量价共振"
version: "1.0.0"
category: "event_driven"
origin: "builtin"
markets: ["CN_A"]
offline_capable: false
permissions:
  - "market:bars_1d"
  - "market:instruments"
  - "mcp:announcements_readonly"
---

# 公告催化+量价共振

## 核心逻辑
接通公告资讯 MCP 后自动解锁：结合重大订单/回购/并购等公告事件催化，验证当日放量突破近 10 日高点形成资金共鸣。

## 适用市况与边界
- **优势市况**：产业催化与事件驱动主线活跃阶段。
- **失效提醒**：警惕“借利好出货”的高换手长上影线形态。
