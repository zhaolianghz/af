---
id: "af/earnings-surprise"
name: "业绩预增/财报超预期"
version: "1.0.0"
category: "event_driven"
origin: "builtin"
markets: ["CN_A"]
offline_capable: false
permissions:
  - "market:bars_1d"
  - "market:instruments"
  - "mcp:filings_readonly"
---

# 业绩预增/财报超预期

## 核心逻辑
接通财报/公告 MCP 后自动解锁：筛出近期披露业绩预增或增速超预期的标的，并叠加量价突破过滤避免“利好兑现见光死”。

## 适用市况与边界
- **优势市况**：季报、年报预告窗口期的业绩线主升行情。
- **失效提醒**：须确认股价未在公告前提前透支翻倍，避免高位兑现回落。
