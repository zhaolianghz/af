import { useEffect, useState } from "react";
import { ipcInvoke } from "../../ipc/client";

type Flow = {
  id: number;
  name: string;
  project: number;
  version?: number;
  trial?: number;
  at: string;
};
type Run = {
  id: number;
  project: number;
  status: string;
  created_at: string;
  workflow_version: number | null;
  error?: string;
  plan: unknown;
  context: { start: string; end: string; dataset: number; pool: number };
  steps: {
    id: string;
    tool: string;
    status: string;
    error?: string;
    artifact?: string;
    input_summary: unknown;
    output_summary: unknown;
  }[];
};
type History = { runs: Run[]; more: boolean };
type Catalog = { drafts: Flow[]; versions: Flow[]; history: History };
type Selection =
  { kind: "version" | "draft"; flow: Flow } | { kind: "run"; id: number };
type Definition = {
  plan: { context: unknown; nodes: { id: string; tool: string }[] };
  layout: unknown;
};

function research<T>(action: string, args: Record<string, unknown> = {}) {
  return ipcInvoke<T>("harness_legacy_research", {
    request: { action, ...args },
  });
}

const button =
  "rounded border border-slate-700 bg-[#111620] px-3 py-1.5 text-left text-slate-200 hover:border-amber-500/60 disabled:opacity-50";
const stateNames: Record<string, string> = {
  queued: "排队中",
  running: "运行中",
  success: "成功",
  partial: "部分完成",
  waiting: "等待数据",
  failed: "失败",
  interrupted: "中断",
  skipped: "跳过",
  cancelled: "已取消",
};

function JsonData({ value }: { value: unknown }) {
  return (
    <pre className="max-h-96 overflow-auto whitespace-pre-wrap break-all rounded bg-[#0b0e14] p-2 font-mono text-[11px] text-slate-300">
      {JSON.stringify(value, null, 2)}
    </pre>
  );
}

function Evidence({ id, node }: { id: number; node: string }) {
  const [result, setResult] = useState<unknown>();
  const [error, setError] = useState("");
  useEffect(() => {
    let current = true;
    research("artifact", { id, node })
      .then((v) => {
        if (current) setResult(v);
      })
      .catch((e) => {
        if (current) setError(String(e));
      });
    return () => {
      current = false;
    };
  }, [id, node]);
  if (error)
    return (
      <p role="alert" className="text-red-300">
        {error}
      </p>
    );
  return result === undefined ? (
    <p>读取证据中…</p>
  ) : (
    <JsonData value={result} />
  );
}

function RunDetails({ run, initialNode }: { run: Run; initialNode?: string }) {
  const [node, setNode] = useState(initialNode ?? "");
  return (
    <div className="space-y-2">
      <h3 className="text-sm font-semibold text-slate-100">
        运行 #{run.id} · {stateNames[run.status] ?? run.status}
      </h3>
      <p className="text-slate-400">
        项目 #{run.project} · 数据集 #{run.context.dataset} · 股票池 #
        {run.context.pool} · {run.context.start} 至 {run.context.end}
      </p>
      {run.error && <p className="text-amber-300">{run.error}</p>}
      {run.steps.map((step) => (
        <div
          key={step.id}
          className="space-y-2 rounded border border-slate-800 p-2"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span>
              {step.id} · {step.tool} · {stateNames[step.status] ?? step.status}
            </span>
            {step.artifact && (
              <button
                type="button"
                className={button}
                onClick={() => setNode(node === step.id ? "" : step.id)}
              >
                {node === step.id ? "收起产物" : "查看节点产物"}
              </button>
            )}
          </div>
          {step.error && <p className="text-amber-300">{step.error}</p>}
          <details>
            <summary className="cursor-pointer text-slate-400">
              输入与输出摘要
            </summary>
            <JsonData
              value={{ input: step.input_summary, output: step.output_summary }}
            />
          </details>
          {node === step.id && step.artifact && (
            <Evidence key={step.id} id={run.id} node={step.id} />
          )}
        </div>
      ))}
      <details>
        <summary className="cursor-pointer text-slate-400">
          完整运行计划
        </summary>
        <JsonData value={run.plan} />
      </details>
    </div>
  );
}

export function LegacyRun({
  id,
  initialNode,
}: {
  id: number;
  initialNode?: string;
}) {
  const [run, setRun] = useState<Run>();
  const [error, setError] = useState("");
  useEffect(() => {
    let current = true;
    research<Run>("run", { id })
      .then((v) => {
        if (current) setRun(v);
      })
      .catch((e) => {
        if (current) setError(String(e));
      });
    return () => {
      current = false;
    };
  }, [id]);
  if (error)
    return (
      <p role="alert" className="text-red-300">
        {error}
      </p>
    );
  return run ? (
    <RunDetails run={run} initialNode={initialNode} />
  ) : (
    <p>读取运行记录中…</p>
  );
}

function FlowDetails({
  selected,
  onRun,
}: {
  selected: Extract<Selection, { flow: Flow }>;
  onRun: (id: number) => void;
}) {
  const { kind, flow } = selected;
  const [item, setItem] = useState<Definition>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let current = true;
    research<Definition>(kind, { id: flow.id })
      .then((v) => {
        if (current) setItem(v);
      })
      .catch((e) => {
        if (current) setError(String(e));
      });
    return () => {
      current = false;
    };
  }, [kind, flow.id]);
  async function execute() {
    setError("");
    setBusy(true);
    try {
      const run = await research<Run>("run_version", { id: flow.id });
      onRun(run.id);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="space-y-3">
      <h3 className="text-sm font-semibold text-slate-100">
        {flow.name}
        {kind === "version" ? ` · v${flow.version}` : " · 草稿"}
      </h3>
      <p className="text-slate-400">
        项目 #{flow.project} · {flow.at}
      </p>
      {kind === "version" && (
        <div className="flex flex-wrap gap-2">
          <button
            className={button}
            disabled={busy || !item}
            onClick={() => void execute()}
          >
            {busy ? "正在执行原工作流…" : "按原始快照运行"}
          </button>
          {flow.trial && (
            <button className={button} onClick={() => onRun(flow.trial!)}>
              查看发布试跑 #{flow.trial}
            </button>
          )}
        </div>
      )}
      {error && (
        <p role="alert" className="text-red-300">
          {error}
        </p>
      )}
      {item && (
        <>
          <p>
            {Array.isArray(item.plan?.nodes)
              ? item.plan.nodes.map((n) => n?.id).join(" · ")
              : "草稿尚无有效节点"}
          </p>
          <details open>
            <summary className="cursor-pointer text-slate-400">
              原始计划
            </summary>
            <JsonData value={item.plan} />
          </details>
          <details>
            <summary className="cursor-pointer text-slate-400">
              画布布局
            </summary>
            <JsonData value={item.layout} />
          </details>
        </>
      )}
    </div>
  );
}

export function LegacyResearch({ onClose }: { onClose: () => void }) {
  const [catalog, setCatalog] = useState<Catalog>();
  const [view, setView] = useState<"versions" | "drafts" | "history">(
    "versions",
  );
  const [selected, setSelected] = useState<Selection>();
  const [error, setError] = useState("");
  const [paging, setPaging] = useState(false);
  useEffect(() => {
    let current = true;
    research<Catalog>("catalog")
      .then((v) => {
        if (current) setCatalog(v);
      })
      .catch((e) => {
        if (current) setError(String(e));
      });
    return () => {
      current = false;
    };
  }, []);
  async function showRun(id: number) {
    setSelected({ kind: "run", id });
    setView("history");
    try {
      const refreshed = await research<History>("runs");
      setCatalog((c) => c && { ...c, history: refreshed });
    } catch (e) {
      setError(String(e));
    }
  }
  async function more() {
    if (!catalog || paging) return;
    setPaging(true);
    try {
      const p = await research<History>("runs", {
        before: catalog.history.runs.at(-1)?.id,
      });
      setCatalog(
        (c) =>
          c && {
            ...c,
            history: { runs: [...c.history.runs, ...p.runs], more: p.more },
          },
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setPaging(false);
    }
  }
  const flows = catalog && view !== "history" ? catalog[view] : [];
  return (
    <section className="flex h-full flex-col gap-3 overflow-hidden p-3 text-xs text-slate-200">
      <header className="flex items-center gap-3">
        <button type="button" className={button} onClick={onClose}>
          返回技能市场
        </button>
        <h2 className="text-base font-semibold">旧版研究工作流</h2>
      </header>
      <div className="flex gap-1.5">
        {(
          [
            ["versions", "已发布版本"],
            ["drafts", "草稿"],
            ["history", "运行历史"],
          ] as const
        ).map(([k, label]) => (
          <button
            key={k}
            type="button"
            aria-pressed={view === k}
            className={`${button} ${view === k ? "border-amber-500 text-amber-300" : ""}`}
            onClick={() => {
              setView(k);
              setSelected(undefined);
            }}
          >
            {label}
          </button>
        ))}
      </div>
      {error && (
        <p role="alert" className="text-red-300">
          {error}
        </p>
      )}
      <div className="grid min-h-0 flex-1 gap-3 md:grid-cols-[minmax(14rem,1fr)_2fr]">
        <div className="space-y-1 overflow-y-auto rounded border border-slate-800 bg-[#111620] p-2">
          {!catalog ? (
            <p>读取研究记录中…</p>
          ) : view === "history" ? (
            <>
              {catalog.history.runs.map((r) => (
                <button
                  key={r.id}
                  className={`${button} block w-full`}
                  onClick={() => setSelected({ kind: "run", id: r.id })}
                >
                  #{r.id} · {stateNames[r.status] ?? r.status} · 项目 #
                  {r.project}
                  <br />
                  <small>{r.created_at}</small>
                </button>
              ))}
              {!catalog.history.runs.length && <p>暂无旧版运行记录</p>}
              {catalog.history.more && (
                <button
                  disabled={paging}
                  className={button}
                  onClick={() => void more()}
                >
                  加载更多运行
                </button>
              )}
            </>
          ) : (
            <>
              {flows.map((f) => (
                <button
                  key={f.id}
                  className={`${button} block w-full`}
                  onClick={() =>
                    setSelected({
                      kind: view === "versions" ? "version" : "draft",
                      flow: f,
                    })
                  }
                >
                  {f.name}
                  {f.version ? ` · v${f.version}` : ""}
                  <br />
                  <small>
                    项目 #{f.project} · 编号 #{f.id}
                  </small>
                </button>
              ))}
              {!flows.length && (
                <p>暂无旧版{view === "versions" ? "已发布工作流" : "草稿"}</p>
              )}
            </>
          )}
        </div>
        <div className="overflow-y-auto rounded border border-slate-800 bg-[#111620] p-3">
          {!selected ? (
            <p className="text-slate-400">从左侧选择要查看的记录</p>
          ) : selected.kind === "run" ? (
            <LegacyRun key={selected.id} id={selected.id} />
          ) : (
            <FlowDetails
              key={`${selected.kind}-${selected.flow.id}`}
              selected={selected}
              onRun={(id) => void showRun(id)}
            />
          )}
        </div>
      </div>
    </section>
  );
}
