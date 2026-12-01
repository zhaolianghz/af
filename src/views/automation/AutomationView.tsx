import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Bot,
  CalendarClock,
  CheckCircle2,
  Clock,
  Edit3,
  History,
  LineChart,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Sparkles,
  Star,
  Trash2,
  XCircle,
} from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type {
  AutomationOverview,
  PageId,
  ScheduledPoolScope,
  ScheduledTaskKind,
  ScheduledTaskRecord,
  ScheduledTaskRunRecord,
} from "../../ipc/types";
import { useHarnessStore } from "../../stores/harnessStore";
import { useMarketStore } from "../../stores/marketStore";
import { useTradeStore } from "../../stores/tradeStore";

interface AutomationViewProps {
  onNavigate: (page: PageId) => void;
}

interface TaskFormState {
  id?: string;
  name: string;
  description: string;
  task_kind: ScheduledTaskKind;
  enabled: boolean;
  run_time: string;
  weekdays_only: boolean;
  pool_scope: ScheduledPoolScope;
  skill_id: string;
  prompt: string;
}

const TASK_KIND_META: Record<
  ScheduledTaskKind,
  { label: string; badgeClass: string; defaultPrompt: string }
> = {
  premarket_recommend: {
    label: "盘前荐股",
    badgeClass: "bg-amber-500/15 text-amber-300 border-amber-500/30",
    defaultPrompt:
      "执行今日盘前股票精选推荐：请结合最近交易日全市场筛选与活跃观察池量价形态，精选出 3-5 只最值得重点关注的 A 股核心标的，给出推荐理由、重点观察买点区间及参考止损止盈位。",
  },
  harness_prompt: {
    label: "AI 选股分析",
    badgeClass: "bg-sky-500/15 text-sky-300 border-sky-500/30",
    defaultPrompt:
      "扫描当前自选池与活跃观察池的强势启动或回踩承接标的，按强度排序并标注关键风控位。",
  },
  whole_market_screen: {
    label: "全市场扫盘",
    badgeClass: "bg-purple-500/15 text-purple-300 border-purple-500/30",
    defaultPrompt:
      "全市场执行涨停梯队、放量突破与高标分歧回踩筛查，提炼今日主线方向及次日观察候选。",
  },
  skill_eval: {
    label: "Skill 策略扫盘",
    badgeClass: "bg-emerald-500/15 text-emerald-300 border-emerald-500/30",
    defaultPrompt: "",
  },
  market_sync: {
    label: "数据预热同步",
    badgeClass: "bg-slate-700/60 text-slate-300 border-slate-600/50",
    defaultPrompt: "",
  },
};

const POOL_SCOPE_LABELS: Record<ScheduledPoolScope, string> = {
  core: "自选观察池",
  active: "全活跃池",
  market: "全市场预筛",
};

const QUICK_TIMES = [
  { label: "08:45 盘前", value: "08:45" },
  { label: "09:26 竞价", value: "09:26" },
  { label: "13:05 午盘", value: "13:05" },
  { label: "15:15 盘后", value: "15:15" },
  { label: "16:10 同步", value: "16:10" },
];

function emptyForm(defaultSkillId: string): TaskFormState {
  return {
    name: "",
    description: "",
    task_kind: "premarket_recommend",
    enabled: true,
    run_time: "08:45",
    weekdays_only: true,
    pool_scope: "market",
    skill_id: defaultSkillId,
    prompt: TASK_KIND_META.premarket_recommend.defaultPrompt,
  };
}

function formatLocalTime(iso?: string | null): string {
  if (!iso) return "尚未执行";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

function formatEvidenceBadge(key: string, val: number): string {
  const map: Record<string, string> = {
    close: "收盘",
    pct_chg: "涨跌幅",
    volume_ratio: "量比",
    vol_ratio: "量比",
    turnover: "换手率",
    rsi: "RSI",
    ma5: "MA5",
    ma10: "MA10",
    ma20: "MA20",
    amplitude: "振幅",
  };
  const label = map[key] ?? key;
  return `${label}: ${Number.isFinite(val) ? val.toFixed(2) : String(val)}`;
}

export function AutomationView({ onNavigate }: AutomationViewProps) {
  const { skills, loadSkills, selectThread } = useHarnessStore();
  const { selectSymbol } = useMarketStore();
  const { watchlistItems, addWatchlistSymbol } = useTradeStore();

  const [overview, setOverview] = useState<AutomationOverview>({
    tasks: [],
    runs: [],
    skill_schedules: [],
  });
  const [loading, setLoading] = useState(true);
  const [selectedTaskId, setSelectedTaskId] = useState<string>("task_premarket_recommend");
  const [selectedRunId, setSelectedRunId] = useState<string>("");
  const [runningTaskId, setRunningTaskId] = useState<string>("");
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [statusMsg, setStatusMsg] = useState("");
  const [addedWatchSymbols, setAddedWatchSymbols] = useState<Record<string, boolean>>({});
  const [form, setForm] = useState<TaskFormState>(() => emptyForm("af/volume-breakout"));

  const watchlistSet = useMemo(
    () => new Set(watchlistItems.map((w) => w.symbol)),
    [watchlistItems],
  );

  const loadOverview = useCallback(async (preferredTaskId?: string, preferredRunId?: string) => {
    try {
      const res = await ipcInvoke<AutomationOverview>("automation_overview", { runLimit: 40 });
      setOverview(res);
      setSelectedTaskId((prev) => {
        if (preferredTaskId && res.tasks.some((t) => t.id === preferredTaskId)) {
          return preferredTaskId;
        }
        if (prev && res.tasks.some((t) => t.id === prev)) {
          return prev;
        }
        return res.tasks[0]?.id ?? "";
      });
      setSelectedRunId((prev) => {
        if (preferredRunId && res.runs.some((r) => r.id === preferredRunId)) {
          return preferredRunId;
        }
        if (prev && res.runs.some((r) => r.id === prev)) {
          return prev;
        }
        return res.runs[0]?.id ?? "";
      });
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadOverview();
    if (skills.length === 0) {
      void loadSkills();
    }
  }, [loadOverview, loadSkills, skills.length]);

  useEffect(() => {
    const onUpdated = () => {
      void loadOverview();
    };
    window.addEventListener("af:automation-updated", onUpdated);
    return () => window.removeEventListener("af:automation-updated", onUpdated);
  }, [loadOverview]);

  const selectedTask = useMemo(
    () => overview.tasks.find((t) => t.id === selectedTaskId) ?? overview.tasks[0] ?? null,
    [overview.tasks, selectedTaskId],
  );

  const selectedRun: ScheduledTaskRunRecord | null = useMemo(() => {
    const exact = overview.runs.find((r) => r.id === selectedRunId);
    if (exact) return exact;
    if (selectedTask) {
      const taskLatest = overview.runs.find((r) => r.task_id === selectedTask.id);
      if (taskLatest) return taskLatest;
    }
    return overview.runs[0] ?? null;
  }, [overview.runs, selectedRunId, selectedTask]);

  const taskRuns = useMemo(() => {
    if (!selectedTask) return overview.runs;
    const filtered = overview.runs.filter((r) => r.task_id === selectedTask.id);
    return filtered.length > 0 ? filtered : overview.runs;
  }, [overview.runs, selectedTask]);

  const handleStartCreate = () => {
    const defaultSkill = skills[0]?.id ?? "af/volume-breakout";
    setForm(emptyForm(defaultSkill));
    setEditing(true);
    setStatusMsg("");
  };

  const handleStartEdit = (task: ScheduledTaskRecord) => {
    setForm({
      id: task.id,
      name: task.name,
      description: task.description,
      task_kind: task.task_kind,
      enabled: task.enabled,
      run_time: task.run_time,
      weekdays_only: task.weekdays_only,
      pool_scope: task.pool_scope,
      skill_id: task.skill_id ?? "",
      prompt: task.prompt,
    });
    setSelectedTaskId(task.id);
    setEditing(true);
    setStatusMsg("");
  };

  const handleSaveTask = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setStatusMsg("");
    try {
      const saved = await ipcInvoke<ScheduledTaskRecord>("automation_upsert_task", {
        input: {
          id: form.id || null,
          name: form.name,
          description: form.description,
          task_kind: form.task_kind,
          enabled: form.enabled,
          run_time: form.run_time,
          weekdays_only: form.weekdays_only,
          pool_scope: form.pool_scope,
          skill_id: form.skill_id || null,
          prompt: form.prompt,
        },
      });
      setEditing(false);
      await loadOverview(saved.id);
      setStatusMsg(`已保存定时任务「${saved.name}」（每日 ${saved.run_time}）`);
    } catch (err) {
      setStatusMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleToggleTask = async (task: ScheduledTaskRecord) => {
    try {
      const updated = await ipcInvoke<ScheduledTaskRecord>("automation_toggle_task", {
        taskId: task.id,
        enabled: !task.enabled,
      });
      await loadOverview(updated.id);
      setStatusMsg(`${updated.name} 已${updated.enabled ? "启用" : "暂停"}`);
    } catch (err) {
      setStatusMsg(err instanceof Error ? err.message : String(err));
    }
  };

  const handleDeleteTask = async (task: ScheduledTaskRecord) => {
    try {
      await ipcInvoke("automation_delete_task", { taskId: task.id });
      await loadOverview();
      setStatusMsg(`已删除定时任务「${task.name}」`);
    } catch (err) {
      setStatusMsg(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRestoreBuiltins = async () => {
    try {
      const res = await ipcInvoke<AutomationOverview>("automation_restore_builtins");
      setOverview(res);
      setStatusMsg("已恢复全部内置盘前推荐与盘后复盘任务预设");
    } catch (err) {
      setStatusMsg(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRunNow = async (task: ScheduledTaskRecord) => {
    setRunningTaskId(task.id);
    setSelectedTaskId(task.id);
    setEditing(false);
    setStatusMsg(`正在后台执行「${task.name}」…`);
    try {
      const run = await ipcInvoke<ScheduledTaskRunRecord>("automation_run_now", {
        taskId: task.id,
      });
      await loadOverview(task.id, run.id);
      setStatusMsg(
        run.status === "success"
          ? `「${task.name}」执行完成：命中 ${run.hit_count} 只标的（耗时 ${((run.duration_ms ?? 0) / 1000).toFixed(1)}s）`
          : `「${task.name}」执行失败：${run.error_message ?? run.summary}`,
      );
    } catch (err) {
      setStatusMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setRunningTaskId("");
    }
  };

  const handleOpenInDesk = (symbol: string) => {
    void selectSymbol(symbol, "5m");
    onNavigate("desk");
  };

  const handleAddWatchlist = async (symbol: string, taskName: string) => {
    try {
      const resolved = await addWatchlistSymbol(symbol, `来自定时任务：${taskName}`);
      setAddedWatchSymbols((prev) => ({ ...prev, [symbol]: true, [resolved]: true }));
    } catch (err) {
      setStatusMsg(err instanceof Error ? err.message : String(err));
    }
  };

  const handleContinueInHarness = async (threadId: string) => {
    await selectThread(threadId);
    onNavigate("harness");
  };

  return (
    <div className="flex h-full overflow-hidden">
      {/* Left pane: Scheduled tasks list & skill schedule overview */}
      <aside className="flex w-[410px] shrink-0 flex-col border-r border-slate-800 bg-[#0d121b]">
        <div className="border-b border-slate-800 p-4">
          <div className="flex items-start justify-between gap-2">
            <div>
              <div className="flex items-center gap-2 text-sm font-semibold text-slate-100">
                <CalendarClock className="h-4 w-4 text-amber-400" />
                <span>定时任务与盘前推荐</span>
              </div>
              <p className="mt-1 text-[11px] text-slate-400">
                北京时间 (UTC+8) 自动触发，应用晚启支持 3 小时窗口补跑
              </p>
            </div>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={handleRestoreBuiltins}
                title="恢复内置任务预设"
                className="rounded-lg border border-slate-700 bg-[#111620] p-1.5 text-slate-400 hover:border-slate-600 hover:text-slate-200"
              >
                <RotateCcw className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={handleStartCreate}
                className="flex items-center gap-1 rounded-lg bg-amber-500 px-2.5 py-1.5 text-xs font-semibold text-slate-950 hover:bg-amber-400"
              >
                <Plus className="h-3.5 w-3.5" />
                <span>新建任务</span>
              </button>
            </div>
          </div>

          {statusMsg && (
            <div className="mt-2.5 rounded-lg border border-slate-700/80 bg-[#111620] px-2.5 py-1.5 text-[11px] text-amber-200">
              {statusMsg}
            </div>
          )}
        </div>

        <div className="flex-1 space-y-2 overflow-y-auto p-3">
          {loading && overview.tasks.length === 0 ? (
            <div className="rounded-xl border border-slate-800 bg-[#111620] p-4 text-center text-xs text-slate-400">
              正在加载定时任务列表…
            </div>
          ) : (
            overview.tasks.map((task) => {
              const kindMeta = TASK_KIND_META[task.task_kind] ?? TASK_KIND_META.harness_prompt;
              const isSelected = selectedTask?.id === task.id;
              const isRunning = runningTaskId === task.id;
              return (
                <div
                  key={task.id}
                  onClick={() => {
                    setSelectedTaskId(task.id);
                    const matchingRun = overview.runs.find((r) => r.task_id === task.id);
                    if (matchingRun) {
                      setSelectedRunId(matchingRun.id);
                    }
                    setEditing(false);
                  }}
                  className={`cursor-pointer rounded-xl border p-3 transition ${
                    isSelected
                      ? "border-amber-500/50 bg-amber-500/5"
                      : "border-slate-800 bg-[#111620] hover:border-slate-700"
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="truncate text-xs font-semibold text-slate-100">
                          {task.name}
                        </span>
                        <span
                          className={`rounded border px-1.5 py-0.5 text-[10px] font-medium ${kindMeta.badgeClass}`}
                        >
                          {kindMeta.label}
                        </span>
                      </div>
                      <div className="mt-1 flex flex-wrap items-center gap-2 text-[11px] text-slate-400">
                        <span className="flex items-center gap-1 font-mono text-amber-300">
                          <Clock className="h-3 w-3" />
                          {task.run_time}
                        </span>
                        <span>· {task.weekdays_only ? "交易日(周一~五)" : "每日"}</span>
                        <span>· {POOL_SCOPE_LABELS[task.pool_scope] ?? task.pool_scope}</span>
                      </div>
                    </div>

                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        void handleToggleTask(task);
                      }}
                      className={`shrink-0 rounded-full border px-2 py-0.5 text-[10px] font-semibold transition ${
                        task.enabled
                          ? "border-emerald-500/40 bg-emerald-500/15 text-emerald-300"
                          : "border-slate-700 bg-slate-800 text-slate-400"
                      }`}
                    >
                      {task.enabled ? "已开启" : "已暂停"}
                    </button>
                  </div>

                  {task.description && (
                    <p className="mt-1.5 line-clamp-2 text-[11px] leading-relaxed text-slate-400">
                      {task.description}
                    </p>
                  )}

                  <div className="mt-2.5 flex items-center justify-between gap-2 border-t border-slate-800/80 pt-2">
                    <div className="flex items-center gap-1.5 text-[10px] text-slate-400">
                      {task.last_status === "success" && (
                        <CheckCircle2 className="h-3 w-3 text-emerald-400" />
                      )}
                      {task.last_status === "failed" && (
                        <XCircle className="h-3 w-3 text-red-400" />
                      )}
                      <span>
                        上次: {formatLocalTime(task.last_run_at)}
                        {typeof task.last_hit_count === "number"
                          ? ` · 命中 ${task.last_hit_count} 只`
                          : ""}
                      </span>
                    </div>

                    <div
                      className="flex items-center gap-1"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <button
                        type="button"
                        disabled={Boolean(runningTaskId)}
                        onClick={() => void handleRunNow(task)}
                        className="flex items-center gap-1 rounded-md border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-[10px] font-semibold text-amber-300 hover:bg-amber-500/20 disabled:opacity-50"
                      >
                        {isRunning ? (
                          <RefreshCw className="h-3 w-3 animate-spin" />
                        ) : (
                          <Play className="h-3 w-3" />
                        )}
                        <span>{isRunning ? "执行中" : "立即执行"}</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => handleStartEdit(task)}
                        title="编辑任务"
                        className="rounded-md border border-slate-700 p-1 text-slate-400 hover:border-slate-600 hover:text-slate-200"
                      >
                        <Edit3 className="h-3 w-3" />
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleDeleteTask(task)}
                        title="删除任务"
                        className="rounded-md border border-slate-700 p-1 text-slate-400 hover:border-red-500/50 hover:text-red-300"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    </div>
                  </div>
                </div>
              );
            })
          )}

          {overview.skill_schedules.length > 0 && (
            <div className="mt-3 rounded-xl border border-slate-800 bg-[#111620] p-3">
              <div className="flex items-center justify-between text-[11px] font-semibold text-slate-300">
                <span>技能市场已绑定定时 ({overview.skill_schedules.length})</span>
                <button
                  type="button"
                  onClick={() => onNavigate("skills")}
                  className="text-[10px] text-amber-300 hover:underline"
                >
                  去技能市场管理 →
                </button>
              </div>
              <div className="mt-2 space-y-1.5">
                {overview.skill_schedules.map((s) => (
                  <div
                    key={s.skill_id}
                    className="flex items-center justify-between rounded-lg border border-slate-800/80 bg-[#0b0e14] px-2.5 py-1.5 text-[11px]"
                  >
                    <span className="truncate text-slate-300">{s.skill_name}</span>
                    <div className="flex items-center gap-2 shrink-0">
                      <span className="font-mono text-amber-300">{s.run_time}</span>
                      <span
                        className={s.enabled ? "text-emerald-400" : "text-slate-500"}
                      >
                        {s.enabled ? "开启" : "暂停"}
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      </aside>

      {/* Right pane: Task Editor OR Recommendation Output & Run History */}
      <section className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[#0b0e14]">
        {editing ? (
          <div className="flex-1 overflow-y-auto p-6">
            <form
              onSubmit={(e) => void handleSaveTask(e)}
              className="mx-auto max-w-2xl space-y-4 rounded-2xl border border-slate-800 bg-[#111620] p-5"
            >
              <div className="flex items-center justify-between border-b border-slate-800 pb-3">
                <div className="flex items-center gap-2 text-sm font-semibold text-slate-100">
                  <Sparkles className="h-4 w-4 text-amber-400" />
                  <span>{form.id ? "编辑定时任务" : "新建定时任务"}</span>
                </div>
                <button
                  type="button"
                  onClick={() => setEditing(false)}
                  className="text-xs text-slate-400 hover:text-slate-200"
                >
                  取消
                </button>
              </div>

              <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                <div>
                  <label className="mb-1 block text-xs text-slate-400">任务名称</label>
                  <input
                    required
                    value={form.name}
                    onChange={(e) => setForm((f) => ({ ...f, name: e.target.value }))}
                    placeholder="如：盘前热门主线精选"
                    className="w-full rounded-lg border border-slate-700 bg-[#0b0e14] px-3 py-2 text-xs text-slate-100 focus:border-amber-500 focus:outline-none"
                  />
                </div>

                <div>
                  <label className="mb-1 block text-xs text-slate-400">执行时间（北京时间）</label>
                  <div className="flex items-center gap-2">
                    <input
                      type="time"
                      required
                      value={form.run_time}
                      onChange={(e) => setForm((f) => ({ ...f, run_time: e.target.value }))}
                      className="rounded-lg border border-slate-700 bg-[#0b0e14] px-3 py-1.5 font-mono text-xs text-slate-100 focus:border-amber-500 focus:outline-none"
                    />
                    <div className="flex flex-wrap gap-1">
                      {QUICK_TIMES.map((qt) => (
                        <button
                          key={qt.value}
                          type="button"
                          onClick={() => setForm((f) => ({ ...f, run_time: qt.value }))}
                          className={`rounded border px-1.5 py-1 text-[10px] ${
                            form.run_time === qt.value
                              ? "border-amber-500/60 bg-amber-500/15 text-amber-300"
                              : "border-slate-700 bg-[#0b0e14] text-slate-400 hover:text-slate-200"
                          }`}
                        >
                          {qt.label}
                        </button>
                      ))}
                    </div>
                  </div>
                </div>

                <div>
                  <label className="mb-1 block text-xs text-slate-400">任务类型</label>
                  <select
                    value={form.task_kind}
                    onChange={(e) => {
                      const nextKind = e.target.value as ScheduledTaskKind;
                      setForm((f) => ({
                        ...f,
                        task_kind: nextKind,
                        prompt: f.prompt.trim()
                          ? f.prompt
                          : TASK_KIND_META[nextKind].defaultPrompt,
                      }));
                    }}
                    className="w-full rounded-lg border border-slate-700 bg-[#0b0e14] px-3 py-2 text-xs text-slate-100 focus:border-amber-500 focus:outline-none"
                  >
                    <option value="premarket_recommend">盘前股票精选推荐 (AI + 量化选股)</option>
                    <option value="harness_prompt">AI 选股研究指令 (Harness)</option>
                    <option value="whole_market_screen">全市场量化扫盘 + AI 解读</option>
                    <option value="skill_eval">纯 Skill 策略定时评估</option>
                    <option value="market_sync">活跃观察池 K 线与行情预热</option>
                  </select>
                </div>

                <div>
                  <label className="mb-1 block text-xs text-slate-400">股票池范围</label>
                  <select
                    value={form.pool_scope}
                    onChange={(e) =>
                      setForm((f) => ({
                        ...f,
                        pool_scope: e.target.value as ScheduledPoolScope,
                      }))
                    }
                    className="w-full rounded-lg border border-slate-700 bg-[#0b0e14] px-3 py-2 text-xs text-slate-100 focus:border-amber-500 focus:outline-none"
                  >
                    <option value="market">全市场预筛 + 活跃观察池</option>
                    <option value="active">仅本地全活跃池</option>
                    <option value="core">仅我的自选观察池</option>
                  </select>
                </div>
              </div>

              {form.task_kind !== "market_sync" && (
                <div>
                  <label className="mb-1 block text-xs text-slate-400">
                    绑定选股 Skill {form.task_kind === "skill_eval" ? "（必选）" : "（可选底座策略）"}
                  </label>
                  <select
                    value={form.skill_id}
                    onChange={(e) => setForm((f) => ({ ...f, skill_id: e.target.value }))}
                    className="w-full rounded-lg border border-slate-700 bg-[#0b0e14] px-3 py-2 text-xs text-slate-100 focus:border-amber-500 focus:outline-none"
                  >
                    {form.task_kind !== "skill_eval" && <option value="">不强制绑定，由 AI 自动择优调度</option>}
                    {skills.map((sk) => (
                      <option key={sk.id} value={sk.id}>
                        {sk.name} ({sk.id})
                      </option>
                    ))}
                  </select>
                </div>
              )}

              <div>
                <label className="mb-1 block text-xs text-slate-400">任务说明</label>
                <input
                  value={form.description}
                  onChange={(e) => setForm((f) => ({ ...f, description: e.target.value }))}
                  placeholder="一句话描述此任务的用途，例如：每日 08:45 生成今日 3-5 只盘前重点股"
                  className="w-full rounded-lg border border-slate-700 bg-[#0b0e14] px-3 py-2 text-xs text-slate-100 focus:border-amber-500 focus:outline-none"
                />
              </div>

              {(form.task_kind === "premarket_recommend" ||
                form.task_kind === "harness_prompt" ||
                form.task_kind === "whole_market_screen") && (
                <div>
                  <label className="mb-1 block text-xs text-slate-400">AI 选股指令 / Prompt</label>
                  <textarea
                    rows={5}
                    value={form.prompt}
                    onChange={(e) => setForm((f) => ({ ...f, prompt: e.target.value }))}
                    placeholder="输入交给 Agent 执行的盘前荐股或盘后复盘提示词…"
                    className="w-full rounded-lg border border-slate-700 bg-[#0b0e14] px-3 py-2 text-xs leading-relaxed text-slate-100 focus:border-amber-500 focus:outline-none"
                  />
                </div>
              )}

              <div className="flex flex-wrap items-center gap-6 pt-1 text-xs text-slate-300">
                <label className="flex cursor-pointer items-center gap-2">
                  <input
                    type="checkbox"
                    checked={form.weekdays_only}
                    onChange={(e) => setForm((f) => ({ ...f, weekdays_only: e.target.checked }))}
                    className="accent-amber-500"
                  />
                  <span>仅交易日执行（周一至周五，自动跳过周末）</span>
                </label>

                <label className="flex cursor-pointer items-center gap-2">
                  <input
                    type="checkbox"
                    checked={form.enabled}
                    onChange={(e) => setForm((f) => ({ ...f, enabled: e.target.checked }))}
                    className="accent-amber-500"
                  />
                  <span>保存后立即启用调度</span>
                </label>
              </div>

              <div className="flex justify-end gap-2 border-t border-slate-800 pt-3">
                <button
                  type="button"
                  onClick={() => setEditing(false)}
                  className="rounded-lg border border-slate-700 px-4 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
                >
                  取消
                </button>
                <button
                  type="submit"
                  disabled={saving}
                  className="rounded-lg bg-amber-500 px-4 py-1.5 text-xs font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-50"
                >
                  {saving ? "保存中…" : "保存定时任务"}
                </button>
              </div>
            </form>
          </div>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
            {/* Top summary & quick-run strip for selected task */}
            {selectedTask && (
              <div className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-800 bg-[#0d121b]/70 px-5 py-3.5">
                <div className="min-w-0">
                  <div className="flex items-center gap-2">
                    <h2 className="truncate text-base font-semibold text-slate-100">
                      {selectedTask.name}
                    </h2>
                    <span className="rounded border border-slate-700 bg-[#111620] px-2 py-0.5 font-mono text-[11px] text-amber-300">
                      {selectedTask.run_time}
                    </span>
                  </div>
                  <p className="mt-0.5 text-xs text-slate-400">{selectedTask.description}</p>
                </div>

                <div className="flex items-center gap-2">
                  {selectedTask.last_thread_id && (
                    <button
                      type="button"
                      onClick={() => void handleContinueInHarness(selectedTask.last_thread_id!)}
                      className="flex items-center gap-1.5 rounded-lg border border-slate-700 bg-[#111620] px-3 py-1.5 text-xs text-slate-200 hover:border-amber-500/50 hover:text-amber-300"
                    >
                      <Bot className="h-3.5 w-3.5 text-amber-400" />
                      <span>在 Harness 中继续追问</span>
                    </button>
                  )}
                  <button
                    type="button"
                    disabled={Boolean(runningTaskId)}
                    onClick={() => void handleRunNow(selectedTask)}
                    className="flex items-center gap-1.5 rounded-lg bg-amber-500 px-3.5 py-1.5 text-xs font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-50"
                  >
                    {runningTaskId === selectedTask.id ? (
                      <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Play className="h-3.5 w-3.5" />
                    )}
                    <span>
                      {runningTaskId === selectedTask.id ? "正在生成推荐…" : "立即执行一次"}
                    </span>
                  </button>
                </div>
              </div>
            )}

            <div className="grid min-h-0 flex-1 grid-cols-1 overflow-hidden lg:grid-cols-[1fr_300px]">
              {/* Report & candidate stocks panel */}
              <div className="overflow-y-auto p-5 space-y-5">
                {!selectedRun ? (
                  <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-slate-800 bg-[#111620]/60 px-6 py-16 text-center">
                    <Sparkles className="h-8 w-8 text-amber-400/70" />
                    <div className="mt-3 text-sm font-semibold text-slate-200">
                      暂无执行报告与推荐记录
                    </div>
                    <p className="mt-1 max-w-md text-xs text-slate-400">
                      定时任务将在设定时间自动运行并沉淀选股结果。你也可以点击右上角「立即执行一次」马上生成今日盘前推荐。
                    </p>
                    {selectedTask && (
                      <button
                        type="button"
                        disabled={Boolean(runningTaskId)}
                        onClick={() => void handleRunNow(selectedTask)}
                        className="mt-4 flex items-center gap-1.5 rounded-lg bg-amber-500 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-amber-400"
                      >
                        <Play className="h-3.5 w-3.5" />
                        <span>立即生成「{selectedTask.name}」</span>
                      </button>
                    )}
                  </div>
                ) : (
                  <>
                    {/* Run metadata card */}
                    <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-800 bg-[#111620] px-4 py-3 text-xs">
                      <div className="flex flex-wrap items-center gap-3">
                        <span
                          className={`flex items-center gap-1 font-semibold ${
                            selectedRun.status === "success"
                              ? "text-emerald-400"
                              : "text-red-400"
                          }`}
                        >
                          {selectedRun.status === "success" ? (
                            <CheckCircle2 className="h-4 w-4" />
                          ) : (
                            <XCircle className="h-4 w-4" />
                          )}
                          <span>{selectedRun.task_name}</span>
                        </span>
                        <span className="text-slate-400">
                          执行时间：{formatLocalTime(selectedRun.started_at)}
                        </span>
                        <span className="rounded bg-slate-800 px-2 py-0.5 font-mono text-[11px] text-slate-300">
                          引擎：{selectedRun.model_used}
                        </span>
                        {typeof selectedRun.duration_ms === "number" && (
                          <span className="text-slate-500">
                            耗时 {(selectedRun.duration_ms / 1000).toFixed(1)}s
                          </span>
                        )}
                      </div>

                      {selectedRun.thread_id && (
                        <button
                          type="button"
                          onClick={() => void handleContinueInHarness(selectedRun.thread_id!)}
                          className="text-[11px] font-medium text-amber-300 hover:underline"
                        >
                          查看完整 Agent 推理过程 →
                        </button>
                      )}
                    </div>

                    {/* Recommended / Screened Stock Cards */}
                    {selectedRun.hits.length > 0 && (
                      <div>
                        <div className="mb-2.5 flex items-center justify-between">
                          <h3 className="text-xs font-semibold uppercase tracking-wider text-slate-300">
                            精选推荐 / 命中标的 ({selectedRun.hits.length})
                          </h3>
                          <span className="text-[11px] text-slate-500">
                            红涨绿跌 · 点击直接跳转盯盘 5 分钟 K 线
                          </span>
                        </div>

                        <div className="grid grid-cols-1 gap-2.5 xl:grid-cols-2">
                          {selectedRun.hits.map((h) => {
                            const pct = Number(h.pct_chg ?? 0);
                            const close = Number(h.close ?? 0);
                            const inWatchlist =
                              watchlistSet.has(h.symbol) || addedWatchSymbols[h.symbol];
                            const evidenceEntries = Object.entries(h.evidence ?? {}).slice(0, 4);

                            return (
                              <div
                                key={`${selectedRun.id}-${h.symbol}`}
                                className="rounded-xl border border-slate-800 bg-[#111620] p-3 transition hover:border-slate-700"
                              >
                                <div className="flex items-start justify-between gap-2">
                                  <div>
                                    <div className="flex items-center gap-2">
                                      <span className="text-sm font-semibold text-slate-100">
                                        {h.name || h.symbol}
                                      </span>
                                      <span className="font-mono text-xs text-slate-400">
                                        {h.symbol}
                                      </span>
                                      {h.sector && (
                                        <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
                                          {h.sector}
                                        </span>
                                      )}
                                    </div>
                                    {evidenceEntries.length > 0 && (
                                      <div className="mt-1.5 flex flex-wrap gap-1.5">
                                        {evidenceEntries.map(([k, v]) => (
                                          <span
                                            key={k}
                                            className="rounded border border-slate-800 bg-[#0b0e14] px-1.5 py-0.5 text-[10px] text-slate-400"
                                          >
                                            {formatEvidenceBadge(k, Number(v))}
                                          </span>
                                        ))}
                                      </div>
                                    )}
                                  </div>

                                  <div className="text-right tabular-nums">
                                    <div className="text-sm font-semibold text-slate-100">
                                      ¥{close > 0 ? close.toFixed(2) : "--"}
                                    </div>
                                    <div
                                      className={`text-xs font-semibold ${
                                        pct >= 0 ? "text-red-400" : "text-emerald-400"
                                      }`}
                                    >
                                      {pct >= 0 ? "+" : ""}
                                      {pct.toFixed(2)}%
                                    </div>
                                  </div>
                                </div>

                                <div className="mt-2.5 flex items-center justify-end gap-2 border-t border-slate-800/70 pt-2">
                                  <button
                                    type="button"
                                    disabled={inWatchlist}
                                    onClick={() =>
                                      void handleAddWatchlist(h.symbol, selectedRun.task_name)
                                    }
                                    className={`flex items-center gap-1 rounded-md border px-2 py-1 text-[11px] ${
                                      inWatchlist
                                        ? "border-emerald-600/40 bg-emerald-500/10 text-emerald-300"
                                        : "border-slate-700 bg-[#0b0e14] text-slate-300 hover:border-amber-500/50 hover:text-amber-300"
                                    }`}
                                  >
                                    <Star className="h-3 w-3" />
                                    <span>{inWatchlist ? "已在自选" : "加入自选"}</span>
                                  </button>
                                  <button
                                    type="button"
                                    onClick={() => handleOpenInDesk(h.symbol)}
                                    className="flex items-center gap-1 rounded-md border border-amber-500/40 bg-amber-500/10 px-2.5 py-1 text-[11px] font-medium text-amber-300 hover:bg-amber-500/20"
                                  >
                                    <LineChart className="h-3 w-3" />
                                    <span>看 5m K线</span>
                                  </button>
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      </div>
                    )}

                    {/* Detailed Report Markdown/Prose */}
                    <div className="rounded-xl border border-slate-800 bg-[#111620] p-4">
                      <div className="mb-2 flex items-center gap-1.5 text-xs font-semibold text-slate-200">
                        <Sparkles className="h-3.5 w-3.5 text-amber-400" />
                        <span>推荐结论与风控报告</span>
                      </div>
                      <div className="whitespace-pre-wrap text-xs leading-relaxed text-slate-300">
                        {selectedRun.summary || "本次任务执行已完成。"}
                      </div>
                    </div>
                  </>
                )}
              </div>

              {/* Right sidebar: Run History */}
              <div className="flex flex-col border-t border-slate-800 bg-[#0d121b]/60 lg:border-l lg:border-t-0">
                <div className="flex items-center justify-between border-b border-slate-800 px-4 py-3 text-xs font-semibold text-slate-200">
                  <span className="flex items-center gap-1.5">
                    <History className="h-3.5 w-3.5 text-amber-400" />
                    <span>最近执行记录</span>
                  </span>
                  <span className="text-[11px] font-normal text-slate-500">
                    共 {taskRuns.length} 条
                  </span>
                </div>

                <div className="flex-1 space-y-2 overflow-y-auto p-3">
                  {taskRuns.length === 0 ? (
                    <div className="p-4 text-center text-xs text-slate-500">暂无运行历史</div>
                  ) : (
                    taskRuns.map((run) => {
                      const active = selectedRun?.id === run.id;
                      return (
                        <button
                          key={run.id}
                          type="button"
                          onClick={() => {
                            setSelectedTaskId(run.task_id);
                            setSelectedRunId(run.id);
                          }}
                          className={`w-full rounded-xl border p-2.5 text-left transition ${
                            active
                              ? "border-amber-500/50 bg-amber-500/10"
                              : "border-slate-800 bg-[#111620] hover:border-slate-700"
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2 text-xs">
                            <span className="truncate font-semibold text-slate-200">
                              {run.task_name}
                            </span>
                            <span
                              className={
                                run.status === "success" ? "text-emerald-400" : "text-red-400"
                              }
                            >
                              {run.status === "success" ? "成功" : "失败"}
                            </span>
                          </div>
                          <div className="mt-1 flex items-center justify-between text-[10px] text-slate-400">
                            <span>{formatLocalTime(run.started_at)}</span>
                            <span>命中 {run.hit_count} 只</span>
                          </div>
                        </button>
                      );
                    })
                  )}
                </div>
              </div>
            </div>
          </div>
        )}
      </section>
    </div>
  );
}
