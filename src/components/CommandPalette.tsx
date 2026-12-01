import { useEffect, useState } from "react";
import { Command, Sparkles, X } from "lucide-react";
import { ipcInvoke } from "../ipc/client";
import type { PageId } from "../ipc/types";

interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  onNavigate: (page: PageId) => void;
}

export function CommandPalette({ open, onClose, onNavigate }: CommandPaletteProps) {
  const [input, setInput] = useState("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState<Record<string, unknown> | null>(null);

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        if (open) onClose();
      }
      if (e.key === "Escape" && open) {
        onClose();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [open, onClose]);

  if (!open) return null;

  async function runCommand(text: string) {
    if (!text.trim()) return;
    setLoading(true);
    setError("");
    try {
      const res = await ipcInvoke<Record<string, unknown>>("ai_command_palette", { text });
      setResult(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }

  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/70 pt-20 backdrop-blur-xs">
      <div className="w-full max-w-2xl overflow-hidden rounded-xl border border-slate-700 bg-[#111620] shadow-2xl">
        <div className="flex items-center gap-3 border-b border-slate-800 px-4 py-3">
          <Command className="h-4 w-4 text-amber-400" />
          <input
            autoFocus
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                void runCommand(input);
              }
            }}
            placeholder="输入指令，如「为 603728.SH 起草买入计划」、「执行 20 日放量突破对比回测」、「今日复盘」…"
            className="w-full bg-transparent text-sm text-slate-100 placeholder:text-slate-500 focus:outline-none"
          />
          <button
            type="button"
            onClick={() => void runCommand(input)}
            disabled={loading}
            className="rounded bg-amber-500 px-3 py-1 text-xs font-medium text-slate-950 hover:bg-amber-400 disabled:opacity-50"
          >
            {loading ? "执行中…" : "执行"}
          </button>
          <button
            type="button"
            onClick={onClose}
            aria-label="关闭指挥中心"
            className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex flex-wrap gap-2 border-b border-slate-800/80 bg-[#0d121b] px-4 py-2.5 text-xs">
          {[
            "为 603728.SH 起草买入计划",
            "运行 20 日放量突破对比回测",
            "今日收盘复盘与执行偏差分析",
          ].map((preset) => (
            <button
              key={preset}
              type="button"
              onClick={() => {
                setInput(preset);
                void runCommand(preset);
              }}
              className="rounded-md border border-slate-700 bg-slate-800/70 px-2.5 py-1 text-slate-300 hover:border-amber-500/50 hover:text-amber-300"
            >
              <Sparkles className="mr-1 inline h-3 w-3 text-amber-400" />
              {preset}
            </button>
          ))}
          <button
            type="button"
            onClick={() => {
              onNavigate("harness");
              onClose();
            }}
            className="ml-auto rounded-md border border-sky-700/60 bg-sky-950/40 px-2.5 py-1 text-sky-300 hover:bg-sky-900/50"
          >
            进入选股 Harness →
          </button>
        </div>

        <div className="max-h-96 overflow-y-auto p-4 text-xs">
          {error && (
            <div className="mb-3 rounded border border-red-800 bg-red-950/40 p-2.5 text-red-300">
              {error}
            </div>
          )}
          {result ? (
            <div className="space-y-3">
              <div className="flex items-center justify-between text-slate-400">
                <span>
                  模式：<strong className="text-amber-300">{String(result.mode ?? "harness")}</strong>
                </span>
                {Array.isArray(result.evidence_ids) && (
                  <span className="font-mono text-[11px] text-slate-500">
                    证据链：{(result.evidence_ids as string[]).slice(0, 3).join(", ")}
                  </span>
                )}
              </div>
              {typeof result.summary === "string" && (
                <pre className="whitespace-pre-wrap rounded border border-slate-800 bg-[#0b0e14] p-3 font-sans leading-relaxed text-slate-200">
                  {result.summary}
                </pre>
              )}
              {result.draft != null && (
                <pre className="overflow-x-auto rounded border border-slate-800 bg-[#0b0e14] p-3 font-mono text-[11px] text-emerald-300">
                  {JSON.stringify(result.draft, null, 2)}
                </pre>
              )}
            </div>
          ) : (
            <p className="text-slate-500">
              支持通过自然语言路由到统一的 Agent Runtime（计划起草 / Harness 研究 / 收盘复盘），所有数值均附带 Rust 确定性工具 evidence_id。
            </p>
          )}
        </div>
      </div>
    </div>
  );
}
