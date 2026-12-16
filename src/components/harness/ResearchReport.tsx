import { useMemo, useState } from "react";
import { ArrowLeft, RefreshCw, SlidersHorizontal } from "lucide-react";
import type { HarnessArtifact } from "../../ipc/types";
import { NavCurveChart } from "../chart/NavCurveChart";
import "./ResearchReport.css";

interface Parameters {
  symbol: string;
  financial: boolean;
  dca: boolean;
  periods: number;
  years: number;
  monthly: boolean;
  amount: number;
  ai?: boolean;
}

type Format = "text" | "amount" | "change" | "percent" | "number";
type Cell = number | string | null;
type Table = { kind: "table"; columns: { label: string; format: Format }[]; rows: Cell[][] };
type Comparison = { kind: "comparison"; labels: [string, string]; points: [string, number, number][] };
type Block = Table | Comparison | { kind: "error"; message: string } | { kind: "text"; content: string };
interface Section {
  title: string;
  source: string;
  summary: string;
  evidence_id: string;
  note: string;
  blocks: Block[];
}

interface Payload {
  version: number;
  generated_at: string;
  request: Parameters;
  sections: Section[];
}

export function reportPrompt(params: Parameters) {
  const parts = [params.symbol.trim()];
  if (params.financial) parts.push(`最近 ${params.periods} 期财报`);
  if (params.dca) {
    parts.push(`近 ${params.years} 年${params.monthly ? "每月" : "每周"}定投 ${params.amount} 元，对比智能定投和普通定投`);
  }
  if (params.ai) parts.push("附 AI 解读");
  return parts.join(" ");
}

const decimal = new Intl.NumberFormat("zh-CN", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
function format(value: Cell, type: Format) {
  if (typeof value === "string") return value;
  if (value == null || !Number.isFinite(value)) return "—";
  const sign = type === "change" && value > 0 ? "+" : "";
  const unit = type === "change" || type === "percent" ? "%" : "";
  return sign + decimal.format(value) + unit;
}

function ComparisonChart({ block }: { block: Comparison }) {
  const [index, setIndex] = useState<number | null>(null);
  const [a, b] = useMemo(() => [
    block.points.map(([date, nav]) => ({ date, nav })),
    block.points.map(([date, , nav]) => ({ date, nav })),
  ], [block]);
  if (!a.length) return <p>暂无收益数据</p>;
  const current = index != null && a[index] ? index : a.length - 1;
  return (
    <div>
      <div className="mb-3 flex flex-wrap gap-x-6 gap-y-1 tabular-nums">
        {[a, b].map((series, i) => (
          <span key={block.labels[i]} className={i ? "text-sky-400" : "text-amber-400"}>
            <span className="mr-2 inline-block h-0.5 w-4 align-middle bg-current" />
            {block.labels[i]} <strong>{format(series[current].nav, "change")}</strong>
          </span>
        ))}
        <span className="ml-auto text-slate-400">{a[current].date}</span>
      </div>
      <NavCurveChart primaryLabel={block.labels[0]} secondaryLabel={block.labels[1]}
        primarySeries={a} secondarySeries={b} percentage height={260} onPoint={setIndex} />
    </div>
  );
}

function ReportBlock({ block }: { block: Block }) {
  switch (block.kind) {
    case "text":
      return <p className="whitespace-pre-wrap leading-6 text-slate-200">{block.content}</p>;
    case "error":
      return <p role="alert" className="break-words text-amber-300">{block.message}</p>;
    case "comparison":
      return <ComparisonChart block={block} />;
    case "table":
      return (
        <div className="overflow-x-auto">
          <table className="report-table">
            <thead>
              <tr>{block.columns.map((column) => {
                const [label, unit] = column.label.split("（");
                return (
                  <th scope="col" key={column.label}>
                    {label}
                    {unit && <span className="block text-[10px] text-slate-400">（{unit}</span>}
                  </th>
                );
              })}</tr>
            </thead>
            <tbody>
              {block.rows.map((row, i) => (
                <tr key={i}>{row.map((value, j) => {
                  const type = block.columns[j].format;
                  const change = type === "change" && typeof value === "number" ? value : 0;
                  return <td key={j} className={change > 0 ? "text-rose-400" : change < 0 ? "text-emerald-400" : ""}>
                    {format(value, type)}
                  </td>;
                })}</tr>
              ))}
            </tbody>
          </table>
        </div>
      );
  }
}

interface Actions {
  busy: boolean;
  onRun: (prompt: string) => void;
  onClose: () => void;
}

export function ReportForm({ initial, busy, onRun, onClose }: Actions & { initial: Parameters }) {
  const [mode, setMode] = useState(initial.financial ? (initial.dca ? "both" : "finance") : "dca");
  return (
    <form className="report-form flex flex-wrap items-end gap-3 rounded-xl border border-slate-700 bg-[#141c28] p-3"
      onSubmit={(event) => {
        event.preventDefault();
        const values = new FormData(event.currentTarget);
        onRun(reportPrompt({
          symbol: String(values.get("symbol")), financial: mode !== "dca", dca: mode !== "finance",
          periods: Number(values.get("periods")), years: Number(values.get("years")),
          monthly: values.get("frequency") === "month", amount: Number(values.get("amount")),
          ai: values.has("ai"),
        }));
      }}>
      <label>股票代码<input name="symbol" required pattern="[0-9]{6}(\.[a-zA-Z]{2})?" placeholder="601012"
        defaultValue={initial.symbol} className="w-28" /></label>
      <label>报告内容<select value={mode} onChange={(e) => setMode(e.target.value)}>
        <option value="both">财务与定投</option><option value="finance">财务分析</option><option value="dca">定投回测</option>
      </select></label>
      {mode !== "dca" && <label>财报期数<input name="periods" type="number" className="w-16" required min={1} max={12} defaultValue={initial.periods} /></label>}
      {mode !== "finance" && <>
        <label>近几年<input name="years" type="number" className="w-16" required min={1} max={10} defaultValue={initial.years} /></label>
        <label>频率<select name="frequency" defaultValue={initial.monthly ? "month" : "week"}>
          <option value="week">每周</option><option value="month">每月</option>
        </select></label>
        <label>每期入金（元）<input name="amount" type="number" className="w-24" required min={1} max={1000000} defaultValue={initial.amount} /></label>
      </>}
      <label className="grid-flow-col items-center" title="使用设置中的模型解读报告表格">
        <input type="checkbox" name="ai" defaultChecked={initial.ai} />AI 解读
      </label>
      <button type="submit" disabled={busy} className="rounded-md bg-amber-400 px-3 py-2 font-semibold text-slate-950 disabled:opacity-60">
        {busy ? "生成中…" : "生成报告"}
      </button>
      <button type="button" onClick={onClose} className="p-2 text-slate-400 hover:text-white">取消</button>
    </form>
  );
}

export function ResearchReport({ artifact, busy, onRun, onClose }: Actions & { artifact: HarnessArtifact }) {
  const [editing, setEditing] = useState(false);
  const data = artifact.payload as unknown as Payload;
  if (data.version !== 1 || !Array.isArray(data.sections)) {
    return <button onClick={onClose}>暂不支持此报告版本，返回会话</button>;
  }
  return (
    <article className="research-report min-h-0 min-w-0 flex-1 space-y-3 overflow-y-auto pb-3">
      <header className="sticky top-0 z-10 flex flex-wrap items-center gap-3 border-b border-slate-800 bg-[#0b0e14] py-2">
        <button onClick={onClose} className="flex items-center gap-1 text-slate-300 hover:text-amber-300">
          <ArrowLeft size={15} />返回会话
        </button>
        <h2 className="text-base font-semibold text-slate-100">{artifact.title}</h2>
        <span className="mr-auto text-slate-400">取数于 {data.generated_at.slice(0, 16).replace("T", " ")} 上海时间</span>
        <button disabled={busy} onClick={() => setEditing(!editing)} className="flex items-center gap-1 text-slate-300 hover:text-white">
          <SlidersHorizontal size={14} />调整参数
        </button>
        <button disabled={busy} onClick={() => onRun(reportPrompt(data.request))}
          className="flex items-center gap-1 rounded-md border border-amber-400/40 px-2.5 py-1.5 text-amber-300 hover:bg-amber-400/10">
          <RefreshCw size={13} className={busy ? "animate-spin" : ""} />{busy ? "更新中…" : "刷新"}
        </button>
      </header>
      {editing && <ReportForm initial={data.request} busy={busy} onRun={onRun} onClose={() => setEditing(false)} />}
      {data.sections.map((section) => (
        <section key={section.evidence_id} className="space-y-3 rounded-xl border border-slate-800 bg-[#111620] p-4">
          <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
            <h3 className="text-sm font-semibold text-white">{section.title}</h3>
            <span className="text-slate-400">{section.source}</span>
          </div>
          {section.blocks.map((block, index) => <ReportBlock block={block} key={index} />)}
          {section.summary && <p className="leading-relaxed text-slate-200">{section.summary}</p>}
          {section.note && <p className="text-[11px] leading-relaxed text-slate-400">{section.note}</p>}
        </section>
      ))}
    </article>
  );
}
