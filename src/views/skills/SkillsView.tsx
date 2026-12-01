import { LegacyResearch } from "./LegacyResearch";
import { useEffect, useMemo, useState } from "react";
import {
  CheckCircle2,
  Clock,
  Download,
  GitFork,
  Play,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Upload,
} from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type { PageId, SkillEvalResult, SkillRecord, SkillScheduleRecord } from "../../ipc/types";
import { useHarnessStore } from "../../stores/harnessStore";
import { useMarketStore } from "../../stores/marketStore";

interface SkillsViewProps {
  onNavigate: (page: PageId) => void;
}

const CATEGORIES = [
  { id: "all", label: "全部" },
  { id: "risk_redline", label: "铁律红线" },
  { id: "risk_discipline", label: "市场纪律" },
  { id: "trend_breakout", label: "趋势突破" },
  { id: "pullback", label: "回踩低吸" },
  { id: "event_driven", label: "事件催化" },
  { id: "fundamental", label: "基本面" },
  { id: "review_tool", label: "复盘对比工具" },
];

export function SkillsView({ onNavigate }: SkillsViewProps) {
  const { skills, activeSkillDetail, loadSkills, selectSkill, runSkill } = useHarnessStore();
  const { selectSymbol } = useMarketStore();

  const [legacyOpen, setLegacyOpen] = useState(false);
  const [originTab, setOriginTab] = useState<"builtin" | "user" | "community">("builtin");
  const [catFilter, setCatFilter] = useState("all");
  const [searchText, setSearchText] = useState("");
  const [inspectorTab, setInspectorTab] = useState<"params" | "security" | "versions">("params");

  const [paramValues, setParamValues] = useState<Record<string, unknown>>({});
  const [evalResult, setEvalResult] = useState<SkillEvalResult | null>(null);
  const [schedEnabled, setSchedEnabled] = useState(false);
  const [schedTime, setSchedTime] = useState("16:30");

  const [forkSlug, setForkSlug] = useState("");
  const [forkName, setForkName] = useState("");
  const [showFork, setShowFork] = useState(false);

  const [busy, setBusy] = useState(false);
  const [statusMsg, setStatusMsg] = useState("");

  useEffect(() => {
    if (skills.length === 0) {
      void loadSkills();
    }
  }, [skills.length, loadSkills]);

  useEffect(() => {
    if (!activeSkillDetail) return;
    const defaults: Record<string, unknown> = {};
    for (const [k, spec] of Object.entries(activeSkillDetail.params_schema?.params ?? {})) {
      defaults[k] = spec.default;
    }
    setParamValues(defaults);
    setSchedEnabled(Boolean(activeSkillDetail.record.schedule?.enabled));
    setSchedTime(
      activeSkillDetail.record.schedule?.run_time ??
        activeSkillDetail.record.default_schedule ??
        "16:30",
    );
    setEvalResult(null);
    setShowFork(false);
    setStatusMsg("");
  }, [activeSkillDetail]);

  const filteredSkills = useMemo(() => {
    return skills.filter((s: SkillRecord) => {
      if (originTab === "builtin" && s.origin !== "builtin") return false;
      if (originTab === "user" && s.origin !== "user") return false;
      if (originTab === "community" && s.origin !== "community" && s.status !== "unverified")
        return false;
      if (catFilter !== "all" && s.category !== catFilter) return false;
      if (searchText.trim()) {
        const q = searchText.trim().toLowerCase();
        return (
          s.name.toLowerCase().includes(q) ||
          s.id.toLowerCase().includes(q) ||
          s.summary_text.toLowerCase().includes(q)
        );
      }
      return true;
    });
  }, [skills, originTab, catFilter, searchText]);

  async function handleRunSkill() {
    if (!activeSkillDetail) return;
    setBusy(true);
    setStatusMsg("");
    try {
      const res = await runSkill(activeSkillDetail.record.id, paramValues);
      setEvalResult(res);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleTrialAndInstall() {
    if (!activeSkillDetail) return;
    setBusy(true);
    setStatusMsg("");
    try {
      const res = await ipcInvoke<{ new_status: string; eval: SkillEvalResult }>(
        "skills_trial_and_install",
        {
          skillId: activeSkillDetail.record.id,
          paramOverrides: paramValues,
        },
      );
      setEvalResult(res.eval);
      await loadSkills();
      await selectSkill(activeSkillDetail.record.id);
      setStatusMsg(`安全试跑通过！状态已晋升为：${res.new_status}`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleSaveParams() {
    if (!activeSkillDetail) return;
    setBusy(true);
    try {
      await ipcInvoke("skills_save_params", {
        skillId: activeSkillDetail.record.id,
        paramOverrides: paramValues,
      });
      await loadSkills();
      await selectSkill(activeSkillDetail.record.id);
      setStatusMsg(
        activeSkillDetail.record.category === "risk_redline"
          ? "铁律红线参数已保存并同步至 RiskGate 生效"
          : "策略参数配置已保存",
      );
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleSaveSchedule() {
    if (!activeSkillDetail) return;
    setBusy(true);
    try {
      const res = await ipcInvoke<SkillScheduleRecord>("skills_save_schedule", {
        skillId: activeSkillDetail.record.id,
        enabled: schedEnabled,
        runTime: schedTime,
      });
      await loadSkills();
      await selectSkill(activeSkillDetail.record.id);
      setStatusMsg(`定时调度已保存：${res.enabled ? `每日 ${res.run_time} 自动执行` : "已暂停"}`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleFork() {
    if (!activeSkillDetail || !forkSlug.trim() || !forkName.trim()) return;
    setBusy(true);
    try {
      const detail = await ipcInvoke<{ record: { id: string } }>("skills_fork", {
        sourceId: activeSkillDetail.record.id,
        newSlug: forkSlug.trim(),
        newName: forkName.trim(),
        paramOverrides: paramValues,
      });
      await loadSkills();
      setOriginTab("user");
      await selectSkill(detail.record.id);
      setShowFork(false);
      setStatusMsg(`已衍生创建我的 Skill：${detail.record.id}`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleImportZip(file: File | null) {
    if (!file) return;
    setBusy(true);
    setStatusMsg("");
    try {
      const buf = await file.arrayBuffer();
      const bytes = new Uint8Array(buf);
      let bin = "";
      for (let i = 0; i < bytes.length; i += 1) {
        bin += String.fromCharCode(bytes[i]);
      }
      const bytesBase64 = btoa(bin);
      const detail = await ipcInvoke<{ record: { id: string } }>("skills_import_zip", {
        bytesBase64,
      });
      await loadSkills();
      setOriginTab("community");
      await selectSkill(detail.record.id);
      setStatusMsg(`已导入 ${detail.record.id}（当前状态 unverified，请点击本地试跑激活）`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleExportZip() {
    if (!activeSkillDetail) return;
    setBusy(true);
    try {
      const res = await ipcInvoke<{ filename: string; bytes_base64: string }>(
        "skills_export_zip",
        { skillId: activeSkillDetail.record.id },
      );
      const bin = atob(res.bytes_base64);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i += 1) {
        bytes[i] = bin.charCodeAt(i);
      }
      const blob = new Blob([bytes], { type: "application/zip" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = res.filename;
      a.click();
      URL.revokeObjectURL(url);
      setStatusMsg(`已打包导出 ${res.filename}`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  if (legacyOpen) return <LegacyResearch onClose={() => setLegacyOpen(false)} />;

  return (
    <div className="grid h-full grid-cols-12 gap-3 overflow-hidden p-3 text-xs">
      {/* Left/Center catalog */}
      <div className="col-span-12 flex min-h-0 flex-col gap-2.5 lg:col-span-7">
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-[#111620] p-3">
          <div className="flex items-center gap-1.5">
            {(
              [
                { id: "builtin", label: "内置心法" },
                { id: "user", label: "我的沉淀" },
                { id: "community", label: "发现市场" },
              ] as const
            ).map((t) => (
              <button
                key={t.id}
                type="button"
                onClick={() => setOriginTab(t.id)}
                className={`rounded-lg px-3 py-1 font-medium ${
                  originTab === t.id
                    ? "bg-amber-500 text-slate-950"
                    : "bg-[#0b0e14] text-slate-300 hover:bg-slate-800"
                }`}
              >
                {t.label}
              </button>
            ))}
            <button type="button" onClick={() => setLegacyOpen(true)} className="rounded-lg bg-[#0b0e14] px-3 py-1 text-slate-300 hover:bg-slate-800">
              旧版工作流
            </button>
          </div>

          <div className="flex items-center gap-2">
            <input
              value={searchText}
              onChange={(e) => setSearchText(e.target.value)}
              placeholder="搜索 Skill 名称或 ID…"
              className="w-44 rounded border border-slate-700 bg-[#0b0e14] px-2.5 py-1 text-slate-100"
            />
            <label className="flex cursor-pointer items-center gap-1 rounded border border-sky-500/40 bg-sky-500/10 px-2.5 py-1 text-sky-300 hover:bg-sky-500/20">
              <Upload className="h-3.5 w-3.5" />
              导入 .skill 包
              <input
                type="file"
                accept=".skill,.zip"
                className="hidden"
                onChange={(e) => void handleImportZip(e.target.files?.[0] ?? null)}
              />
            </label>
          </div>
        </div>

        <div className="flex flex-wrap gap-1.5 px-1">
          {CATEGORIES.map((c) => (
            <button
              key={c.id}
              type="button"
              onClick={() => setCatFilter(c.id)}
              className={`rounded-full border px-2.5 py-0.5 text-[11px] ${
                catFilter === c.id
                  ? "border-amber-500/60 bg-amber-500/15 text-amber-300"
                  : "border-slate-800 bg-[#111620] text-slate-400 hover:text-slate-200"
              }`}
            >
              {c.label}
            </button>
          ))}
        </div>

        <div className="grid flex-1 grid-cols-1 gap-2.5 overflow-y-auto pr-1 md:grid-cols-2">
          {filteredSkills.length === 0 ? (
            <div className="col-span-2 flex flex-col items-center justify-center rounded-xl border border-dashed border-slate-800 p-8 text-slate-500">
              <Sparkles className="mb-2 h-7 w-7 text-slate-700" />
              <p>当前分类下暂无 Skill，可通过选股 Harness「一键固化」或导入外部 `.skill` ZIP 包。</p>
            </div>
          ) : (
            filteredSkills.map((s) => {
              const selected = activeSkillDetail?.record.id === s.id;
              return (
                <button
                  key={s.id}
                  type="button"
                  onClick={() => void selectSkill(s.id)}
                  className={`flex flex-col justify-between rounded-xl border p-3.5 text-left transition ${
                    selected
                      ? "border-amber-500 bg-amber-500/10"
                      : "border-slate-800 bg-[#111620] hover:border-slate-700"
                  }`}
                >
                  <div>
                    <div className="flex items-start justify-between gap-2">
                      <div>
                        <div className="flex flex-wrap items-center gap-1.5">
                          <h3 className="text-sm font-semibold text-slate-100">{s.name}</h3>
                          {s.category === "risk_redline" && (
                            <span className="rounded border border-emerald-500/40 bg-emerald-500/15 px-1.5 py-0.2 text-[10px] font-medium text-emerald-300">
                              铁律红线
                            </span>
                          )}
                          {s.category === "risk_discipline" && (
                            <span className="rounded border border-rose-500/40 bg-rose-500/15 px-1.5 py-0.2 text-[10px] font-medium text-rose-300">
                              市场纪律
                            </span>
                          )}
                        </div>
                        <span className="font-mono text-[10px] text-slate-500">
                          {s.id} · v{s.version}
                        </span>
                      </div>
                      <span
                        className={`rounded px-2 py-0.5 text-[10px] font-medium ${
                          s.status === "installed"
                            ? "bg-emerald-500/15 text-emerald-300"
                            : "bg-amber-500/20 text-amber-300"
                        }`}
                      >
                        {s.status === "installed" ? "已启用" : "待沙箱试跑"}
                      </span>
                    </div>
                    <p className="mt-2 line-clamp-2 text-[11px] leading-relaxed text-slate-400">
                      {s.summary_text}
                    </p>
                  </div>

                  <div className="mt-3 flex flex-wrap items-center justify-between gap-1 text-[10px] text-slate-500">
                    <span>
                      市场：{s.markets.join("/")} · 预热 {s.warmup_bars} Bar
                    </span>
                    {s.schedule?.enabled && (
                      <span className="flex items-center gap-0.5 text-amber-300">
                        <Clock className="h-3 w-3" />
                        每日 {s.schedule.run_time}
                      </span>
                    )}
                  </div>
                </button>
              );
            })
          )}
        </div>
      </div>

      {/* Right inspector drawer */}
      <div className="col-span-12 flex min-h-0 flex-col overflow-hidden rounded-xl border border-slate-800 bg-[#111620] lg:col-span-5">
        {!activeSkillDetail ? (
          <div className="flex h-full items-center justify-center text-slate-500">
            选择左侧任意 Skill 查看心法详情、调节参数或安全试跑
          </div>
        ) : (
          <div className="flex h-full flex-col overflow-y-auto p-4">
            <div className="flex items-start justify-between gap-2 border-b border-slate-800 pb-3">
              <div>
                <h2 className="text-base font-bold text-slate-100">
                  {activeSkillDetail.record.name}
                </h2>
                <div className="mt-0.5 font-mono text-[11px] text-slate-400">
                  {activeSkillDetail.record.id} · v{activeSkillDetail.record.version} ·{" "}
                  {activeSkillDetail.record.origin}
                </div>
              </div>
              <div className="flex gap-1.5">
                <button
                  type="button"
                  onClick={() => setShowFork((v) => !v)}
                  className="flex items-center gap-1 rounded border border-slate-700 px-2 py-1 text-[11px] text-slate-300 hover:bg-slate-800"
                >
                  <GitFork className="h-3 w-3" />
                  Fork
                </button>
                <button
                  type="button"
                  onClick={() => void handleExportZip()}
                  className="flex items-center gap-1 rounded border border-slate-700 px-2 py-1 text-[11px] text-slate-300 hover:bg-slate-800"
                >
                  <Download className="h-3 w-3" />
                  导出 .skill
                </button>
              </div>
            </div>

            {activeSkillDetail.record.status === "unverified" && (
              <div className="mt-3 rounded-lg border border-amber-500/40 bg-amber-950/20 p-3">
                <div className="flex items-center gap-1.5 font-semibold text-amber-300">
                  <ShieldAlert className="h-4 w-4" />
                  外部导入隔离门禁（unverified）
                </div>
                <p className="mt-1 text-[11px] text-slate-300">
                  需先基于本地离线行情库完成确定性试跑并确认无异常，方能激活为正式策略。
                </p>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleTrialAndInstall()}
                  className="mt-2 rounded bg-amber-500 px-3 py-1 font-medium text-slate-950 hover:bg-amber-400"
                >
                  本地行情试跑并正式安装
                </button>
              </div>
            )}

            {showFork && (
              <div className="mt-3 rounded-lg border border-slate-700 bg-[#0b0e14] p-3 space-y-2">
                <div className="font-semibold text-slate-200">衍生我的私有 Skill</div>
                <div className="grid grid-cols-2 gap-2">
                  <input
                    value={forkSlug}
                    onChange={(e) => setForkSlug(e.target.value)}
                    placeholder="slug (如 my-breakout)"
                    className="rounded border border-slate-700 bg-[#111620] px-2 py-1 text-slate-100"
                  />
                  <input
                    value={forkName}
                    onChange={(e) => setForkName(e.target.value)}
                    placeholder="中文策略名称"
                    className="rounded border border-slate-700 bg-[#111620] px-2 py-1 text-slate-100"
                  />
                </div>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleFork()}
                  className="rounded bg-amber-500 px-3 py-1 font-medium text-slate-950"
                >
                  保存衍生策略
                </button>
              </div>
            )}

            <div className="mt-3 flex gap-2 border-b border-slate-800 pb-2 text-[11px]">
              {[
                { id: "params" as const, label: "心法与参数调节" },
                { id: "security" as const, label: "5 关沙箱与 JSON DSL" },
                { id: "versions" as const, label: `版本 (${activeSkillDetail.versions.length})` },
              ].map((t) => (
                <button
                  key={t.id}
                  type="button"
                  onClick={() => setInspectorTab(t.id)}
                  className={`rounded px-2.5 py-1 ${
                    inspectorTab === t.id ? "bg-slate-800 text-amber-300" : "text-slate-400"
                  }`}
                >
                  {t.label}
                </button>
              ))}
            </div>

            {inspectorTab === "params" && (
              <div className="mt-3 space-y-3">
                <div className="rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5 whitespace-pre-wrap text-[11px] leading-relaxed text-slate-300">
                  {activeSkillDetail.body_md || activeSkillDetail.record.summary_text}
                </div>

                <div className="space-y-2 rounded-lg border border-slate-800 bg-[#0b0e14] p-3">
                  <div className="font-semibold text-slate-200">Schema 声明参数（零 LLM 解析）</div>
                  <div className="grid grid-cols-2 gap-2.5">
                    {Object.entries(activeSkillDetail.params_schema?.params ?? {}).map(
                      ([key, spec]) => (
                        <label key={key} className="space-y-1">
                          <span className="block text-[11px] text-slate-400">{spec.label}</span>
                          {spec.type === "boolean" ? (
                            <input
                              type="checkbox"
                              checked={Boolean(paramValues[key])}
                              onChange={(e) =>
                                setParamValues((prev) => ({ ...prev, [key]: e.target.checked }))
                              }
                            />
                          ) : (
                            <input
                              type="number"
                              min={spec.min}
                              max={spec.max}
                              step={spec.step ?? (spec.type === "integer" ? 1 : 0.05)}
                              value={Number(paramValues[key] ?? spec.default)}
                              onChange={(e) =>
                                setParamValues((prev) => ({
                                  ...prev,
                                  [key]:
                                    spec.type === "integer"
                                      ? Math.round(Number(e.target.value))
                                      : Number(e.target.value),
                                }))
                              }
                              className="w-full rounded border border-slate-700 bg-[#111620] px-2 py-1 text-slate-100 tabular-nums"
                            />
                          )}
                        </label>
                      ),
                    )}
                  </div>

                  <div className="mt-2 flex items-center gap-2">
                    {Object.keys(activeSkillDetail.params_schema?.params ?? {}).length > 0 && (
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => void handleSaveParams()}
                        className="flex flex-1 items-center justify-center rounded border border-emerald-500/40 bg-emerald-500/15 py-1.5 font-semibold text-emerald-300 hover:bg-emerald-500/25 disabled:opacity-50"
                      >
                        保存参数配置
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleRunSkill()}
                      className="flex flex-1 items-center justify-center gap-1.5 rounded bg-amber-500 py-1.5 font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-50"
                    >
                      <Play className="h-3.5 w-3.5" />
                      {busy ? "正在离线评估…" : "立即用本地行情运行选股"}
                    </button>
                  </div>
                </div>

                {/* Schedule */}
                <div className="flex items-center justify-between gap-2 rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5">
                  <label className="flex items-center gap-2 text-slate-300">
                    <input
                      type="checkbox"
                      checked={schedEnabled}
                      onChange={(e) => setSchedEnabled(e.target.checked)}
                    />
                    <span>盘后零 Token 自动调度</span>
                  </label>
                  <div className="flex items-center gap-1.5">
                    <input
                      value={schedTime}
                      onChange={(e) => setSchedTime(e.target.value)}
                      className="w-16 rounded border border-slate-700 bg-[#111620] px-2 py-0.5 text-center tabular-nums"
                    />
                    <button
                      type="button"
                      onClick={() => void handleSaveSchedule()}
                      className="rounded border border-slate-700 px-2 py-0.5 text-[11px] text-sky-300 hover:bg-slate-800"
                    >
                      保存调度
                    </button>
                  </div>
                </div>

                {evalResult && (
                  <div className="rounded-lg border border-slate-800 bg-[#0b0e14] p-3">
                    <div className="mb-2 flex items-center justify-between font-semibold text-amber-300">
                      <span>
                        运行结果：{evalResult.target_date} · 命中 {evalResult.hits.length} /{" "}
                        {evalResult.evaluated_count}
                      </span>
                      <span className="text-[10px] text-slate-400">
                        预热窗口 {evalResult.warmup_bars} Bar
                      </span>
                    </div>
                    {evalResult.hits.length === 0 ? (
                      <p className="text-slate-500">当前参数下无满足所有约束的标的。</p>
                    ) : (
                      <div className="space-y-1.5 tabular-nums">
                        {evalResult.hits.map((h) => (
                          <div
                            key={h.symbol}
                            className="flex items-center justify-between rounded bg-[#111620] px-2.5 py-1.5"
                          >
                            <div>
                              <span className="font-semibold text-slate-100">{h.symbol}</span>{" "}
                              <span className="text-slate-400">{h.name}</span>
                            </div>
                            <div className="flex items-center gap-2">
                              <span className={h.pct_chg >= 0 ? "text-red-400" : "text-emerald-400"}>
                                {h.pct_chg >= 0 ? "+" : ""}
                                {h.pct_chg.toFixed(2)}%
                              </span>
                              <button
                                type="button"
                                onClick={() => {
                                  void selectSymbol(h.symbol, "5m");
                                  onNavigate("desk");
                                }}
                                className="rounded bg-amber-500/20 px-2 py-0.5 text-[10px] text-amber-300"
                              >
                                看 K 线
                              </button>
                            </div>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}

            {inspectorTab === "security" && (
              <div className="mt-3 space-y-3">
                <div className="space-y-1.5 rounded-lg border border-slate-800 bg-[#0b0e14] p-3">
                  <div className="mb-1 flex items-center gap-1.5 font-semibold text-emerald-300">
                    <ShieldCheck className="h-4 w-4" />
                    静态 5 关安全审计（零可执行代码沙箱）
                  </div>
                  {activeSkillDetail.validation.gates.map((g) => (
                    <div
                      key={g.gate}
                      className="flex items-center justify-between rounded bg-[#111620] px-2 py-1 text-[11px]"
                    >
                      <span className="flex items-center gap-1 text-slate-200">
                        <CheckCircle2
                          className={`h-3 w-3 ${g.passed ? "text-emerald-400" : "text-red-400"}`}
                        />
                        {g.gate}
                      </span>
                      <span className="text-slate-400">{g.detail}</span>
                    </div>
                  ))}
                  <div className="pt-1 text-[10px] text-slate-500">
                    权限白名单：{activeSkillDetail.record.permissions.join(", ") || "无"} · 节点数：
                    {activeSkillDetail.validation.node_count} · 深度：
                    {activeSkillDetail.validation.max_depth}
                  </div>
                </div>

                <pre className="max-h-72 overflow-auto rounded-lg border border-slate-800 bg-[#0b0e14] p-3 font-mono text-[11px] text-slate-300">
                  {JSON.stringify(activeSkillDetail.rule_dsl, null, 2)}
                </pre>
              </div>
            )}

            {inspectorTab === "versions" && (
              <div className="mt-3 space-y-2">
                {activeSkillDetail.versions.map((v) => (
                  <div
                    key={`${v.version}-${v.created_at}`}
                    className="rounded border border-slate-800 bg-[#0b0e14] p-2.5"
                  >
                    <div className="flex items-center justify-between font-semibold text-slate-200">
                      <span>v{v.version}</span>
                      <span className="text-[10px] text-slate-500">{v.created_at}</span>
                    </div>
                    <p className="mt-1 text-[11px] text-slate-400">{v.note}</p>
                  </div>
                ))}
              </div>
            )}

            {statusMsg && <p className="mt-3 text-[11px] text-sky-300">{statusMsg}</p>}
          </div>
        )}
      </div>
    </div>
  );
}
