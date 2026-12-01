import { useState } from "react";
import { Upload, X } from "lucide-react";

interface CsvImportModalProps {
  open: boolean;
  onClose: () => void;
  onImport: (csv: string) => Promise<number>;
}

const SAMPLE_CSV = `成交日期,证券代码,买卖方向,成交数量,成交价格
2026-11-24,603728.SH,买入,500,62.50
2026-11-24,688012.SH,买入,200,165.00`;

export function CsvImportModal({ open, onClose, onImport }: CsvImportModalProps) {
  const [csv, setCsv] = useState(SAMPLE_CSV);
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);

  if (!open) return null;

  async function handleSubmit() {
    setBusy(true);
    setStatus("");
    try {
      const count = await onImport(csv);
      setStatus(`幂等导入完成：新增 ${count} 笔成交流水并重算持仓与 T+1 可卖股数`);
      setTimeout(onClose, 900);
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4">
      <div className="w-full max-w-xl rounded-xl border border-slate-700 bg-[#111620] p-5 shadow-2xl">
        <div className="mb-3 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Upload className="h-4 w-4 text-amber-400" />
            <h3 className="text-sm font-semibold text-slate-100">券商交割单 CSV 幂等导入向导</h3>
          </div>
          <button onClick={onClose} className="text-slate-400 hover:text-slate-100">
            <X className="h-4 w-4" />
          </button>
        </div>
        <p className="mb-3 text-xs text-slate-400">
          自动识别「成交日期、证券代码、买卖方向、成交数量、成交价格」列，自动按 `broker_ref` 去重并核算佣金/印花税/过户费。
        </p>
        <textarea
          rows={7}
          value={csv}
          onChange={(e) => setCsv(e.target.value)}
          className="w-full rounded border border-slate-700 bg-[#0b0e14] p-3 font-mono text-xs text-slate-200 focus:border-amber-500 focus:outline-none"
        />
        {status && <p className="mt-2 text-xs text-amber-300">{status}</p>}
        <div className="mt-4 flex justify-end gap-2">
          <button
            type="button"
            onClick={onClose}
            className="rounded border border-slate-700 px-3 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
          >
            取消
          </button>
          <button
            type="button"
            onClick={() => void handleSubmit()}
            disabled={busy}
            className="rounded bg-amber-500 px-4 py-1.5 text-xs font-medium text-slate-950 hover:bg-amber-400"
          >
            {busy ? "导入中…" : "确认幂等导入"}
          </button>
        </div>
      </div>
    </div>
  );
}
