import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { reportPrompt, ResearchReport } from "./ResearchReport";

const request = {
  symbol: "601012.SH", financial: true, dca: true, periods: 6,
  years: 2, monthly: true, amount: 1500, ai: true,
};

it("preserves selected sections and parameters when refreshing", () => {
  expect(reportPrompt(request)).toBe("601012.SH 最近 6 期财报 近 2 年每月定投 1500 元，对比智能定投和普通定投 附 AI 解读");
  expect(reportPrompt({ ...request, dca: false, ai: false })).toBe("601012.SH 最近 6 期财报");
  expect(reportPrompt({ ...request, financial: false, monthly: false })).toContain("近 2 年每周定投 1500 元");
});

it("renders saved data, missing metrics and an independent failure in one report", () => {
  const payload = {
    version: 1, generated_at: "2026-12-16T10:30:00+08:00", request,
    sections: [
      { title: "财报", evidence_id: "f", source: "F10", blocks: [{
        kind: "table", columns: [
          { label: "报告期", format: "text" }, { label: "营收同比", format: "change" },
          { label: "现金流", format: "amount" }, { label: "毛利率", format: "percent" },
        ], rows: [["三季报", -13.85, 0, null]],
      }] },
      { title: "回测", evidence_id: "d", blocks: [{kind: "error", message: "缺少行情"}] },
      { title: "AI 解读", evidence_id: "i", blocks: [{kind: "text", content: "<script>bad()</script>"}] },
    ],
  };
  const html = renderToStaticMarkup(<ResearchReport busy={false} onClose={() => {}} onRun={() => {}}
    artifact={{kind: "research_report", title: "研究报告", payload}} />);
  expect(html).toContain("-13.85%");
  expect(html).toContain(">0.00</td>");
  expect(html).toContain(">—</td>");
  expect(html).toContain("缺少行情");
  expect(html).not.toContain("<script>");
});
