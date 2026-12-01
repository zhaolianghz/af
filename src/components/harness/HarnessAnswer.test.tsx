import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { HarnessAnswer } from "./HarnessAnswer";

it("renders a saved research answer with its heading, emphasis, table and source", () => {
  const content = [
    "# 结论", "**北方稀土**的主动买入手数较多。", "",
    "| 股票 | 主动买入 |", "| --- | ---: |", "| 北方稀土 | 567,041 手 |", "",
    "[行情来源](https://gu.qq.com/sh600111/gp)",
  ].join("\n");
  const html = renderToStaticMarkup(<HarnessAnswer content={content} />);
  expect(html).toContain("<h1>结论</h1>");
  expect(html).toContain("<strong>北方稀土</strong>");
  expect(html).toContain("<table>");
  expect(html).toContain("567,041 手</td>");
  expect(html).toContain('href="https://gu.qq.com/sh600111/gp"');
});

it("retains multiline quotes and displays untrusted markup as inert content", () => {
  const content = "北方稀土：567,041 手\n中稀有色：117,971 手\n\n[链接](javascript:alert)\n\n<script>alert(1)</script>";
  const html = renderToStaticMarkup(<HarnessAnswer content={content} />);
  expect(html).toContain("北方稀土：567,041 手\n中稀有色：117,971 手");
  expect(html).toContain("链接");
  expect(html).not.toMatch(/href=|<script/);
});
