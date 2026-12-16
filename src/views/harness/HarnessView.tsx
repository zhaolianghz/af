import { useEffect, useRef, useState } from "react";
import {
  Bot,
  Brain,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Globe,
  Layers,
  Loader2,
  MessageSquarePlus,
  PanelRightClose,
  PanelRightOpen,
  Sparkles,
  Terminal,
  Trash2,
} from "lucide-react";
import type { HarnessPhaseEvent, PageId } from "../../ipc/types";
import { useHarnessStore } from "../../stores/harnessStore";
import { useMarketStore } from "../../stores/marketStore";
import { useTradeStore } from "../../stores/tradeStore";
import { ContextComposer } from "../../components/harness/ContextComposer";
import { HarnessAnswer } from "../../components/harness/HarnessAnswer";
import { LiveArtifactPane } from "../../components/harness/LiveArtifactPane";
import { ReportForm, ResearchReport } from "../../components/harness/ResearchReport";

const PHASE_BADGE_MAP: Record<string, string> = {
  intent: "意图识别",
  context: "上下文",
  decision: "执行决策",
  tool_start: "工具调用",
  tool_done: "工具完成",
  thinking: "深度思考",
};

function PhaseTimeline({
  phases,
  compact = false,
}: {
  phases: HarnessPhaseEvent[];
  compact?: boolean;
}) {
  return (
    <div className="space-y-1.5">
      {phases.map((p) => {
        const running = p.status === "running";
        return (
          <div key={p.id} className="flex items-start gap-2 text-[11px]">
            {running ? (
              <Loader2 className="mt-0.5 h-3.5 w-3.5 shrink-0 animate-spin text-amber-400" />
            ) : (
              <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-400" />
            )}
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                {!compact && (
                  <span className="rounded bg-slate-800/90 px-1.5 py-0.2 text-[10px] text-slate-400">
                    {PHASE_BADGE_MAP[p.kind] ?? p.kind}
                  </span>
                )}
                <span className={running ? "font-medium text-amber-200" : "text-slate-200"}>
                  {p.title}
                </span>
              </div>
              {!compact && p.detail && (
                <div className="mt-0.5 text-[11px] leading-snug text-slate-400">{p.detail}</div>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}

interface HarnessViewProps {
  onNavigate: (page: PageId) => void;
}

export function HarnessView({ onNavigate }: HarnessViewProps) {
  const {
    threads,
    activeThreadId,
    steps,
    liveTraces,
    livePhases,
    stepPhases,
    selectedArtifact,
    runningHarness,
    skills,
    loadThreads,
    selectThread,
    deleteThread,
    runHarnessPrompt,
    setSelectedArtifact,
  } = useHarnessStore();
  const { selectSymbol, activeSymbol } = useMarketStore();
  const { watchlistItems } = useTradeStore();

  const [selectedSkillId, setSelectedSkillId] = useState("");
  const [useCorePoolOnly, setUseCorePoolOnly] = useState(false);
  const [wholeMarket, setWholeMarket] = useState(false);
  const [errorMsg, setErrorMsg] = useState("");
  const [elapsedSec, setElapsedSec] = useState(0);
  const [expandedStepPhases, setExpandedStepPhases] = useState<Record<string, boolean>>({});
  const [expandedStepEvidence, setExpandedStepEvidence] = useState<Record<string, boolean>>({});
  const [showLiveTraces, setShowLiveTraces] = useState(false);
  const [artifactOpen, setArtifactOpen] = useState(false);
  const [reportFormOpen, setReportFormOpen] = useState(false);
  const showingReport = artifactOpen && selectedArtifact?.kind === "research_report";
  const scrollAnchorRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!runningHarness) {
      setElapsedSec(0);
      return;
    }
    const started = Date.now();
    const timer = window.setInterval(() => {
      setElapsedSec((Date.now() - started) / 1000);
    }, 100);
    return () => window.clearInterval(timer);
  }, [runningHarness]);

  useEffect(() => {
    scrollAnchorRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [steps.length, livePhases.length, liveTraces.length, runningHarness]);

  useEffect(() => {
    if (threads.length === 0) {
      void loadThreads();
    }
  }, [threads.length, loadThreads]);

  async function handleRun(prompt: string, overrideSkillId?: string, forceWholeMarket?: boolean) {
    if (runningHarness) return;
    setErrorMsg("");
    setShowLiveTraces(false);
    const corePool = useCorePoolOnly
      ? watchlistItems.map((i) => i.symbol).filter(Boolean)
      : undefined;
    try {
      await runHarnessPrompt({
        prompt,
        skillId: overrideSkillId ?? (selectedSkillId || undefined),
        poolSymbols: corePool,
        wholeMarket: forceWholeMarket ?? wholeMarket,
      });
      const state = useHarnessStore.getState();
      if (state.activeThreadId === activeThreadId) {
        setReportFormOpen(false);
        if (state.steps.at(-1)?.artifact_kind === "research_report") {
          setArtifactOpen(true);
        } else if (showingReport) {
          setArtifactOpen(false);
        }
      }
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : String(e));
    }
  }

  function runReport(prompt: string) {
    void handleRun(prompt, "", false);
  }

  async function createNewThread() {
    const id = `thr_${Date.now()}`;
    await selectThread(id);
    setSelectedArtifact(null);
  }

  return (
    <div className="flex h-full flex-col gap-3 overflow-hidden p-3 text-xs lg:flex-row">
      {/* Left rail: research threads */}
      <aside className="flex w-full shrink-0 flex-col gap-3 rounded-xl border border-slate-800 bg-[#111620] p-3 lg:w-52 xl:w-56">
        <div className="flex items-center justify-between">
          <span className="font-semibold text-slate-200">研究线程</span>
          <button
            type="button"
            onClick={() => void createNewThread()}
            className="flex items-center gap-1 rounded border border-slate-700 px-2 py-0.5 text-[11px] text-amber-300 hover:bg-slate-800"
          >
            <MessageSquarePlus className="h-3 w-3" />
            新建
          </button>
        </div>

        <div className="flex-1 space-y-1 overflow-y-auto pr-0.5">
          {threads.map((t) => {
            const isActive = t.id === activeThreadId;
            return (
              <div
                key={t.id}
                role="button"
                tabIndex={0}
                onClick={() => void selectThread(t.id)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    void selectThread(t.id);
                  }
                }}
                className={`group flex w-full cursor-pointer items-center justify-between gap-1.5 rounded-lg border px-2.5 py-2 text-left transition ${
                  isActive
                    ? "border-amber-500/50 bg-amber-500/10 text-amber-200"
                    : "border-transparent bg-[#0b0e14] text-slate-300 hover:border-slate-700"
                }`}
              >
                <div className="min-w-0 flex-1">
                  <div className="truncate font-medium">{t.title}</div>
                  <div className="mt-0.5 truncate text-[10px] text-slate-500">{t.id}</div>
                </div>
                <button
                  type="button"
                  title="删除该研究线程"
                  disabled={runningHarness && isActive}
                  onClick={(e) => {
                    e.stopPropagation();
                    void deleteThread(t.id);
                  }}
                  className="shrink-0 rounded p-1 text-slate-500 opacity-70 transition hover:bg-red-500/15 hover:text-red-400 group-hover:opacity-100 disabled:opacity-30"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            );
          })}
        </div>

        <div className="border-t border-slate-800 pt-2.5">
          <button
            type="button"
            onClick={() => onNavigate("skills")}
            className="flex w-full items-center justify-between rounded-lg border border-slate-800 bg-[#0b0e14] px-2.5 py-2 text-left text-slate-300 transition hover:border-amber-500/40 hover:text-amber-200"
          >
            <span className="flex items-center gap-1.5 font-medium">
              <Layers className="h-3.5 w-3.5 text-sky-400" />
              技能市场 ({skills.length})
            </span>
            <ChevronRight className="h-3.5 w-3.5 text-slate-500" />
          </button>
        </div>
      </aside>

      {/* Center: Agent timeline & context composer */}
      <section className={showingReport ? "hidden" : "flex min-h-0 min-w-0 flex-1 flex-col gap-2.5"}>
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-[#111620] px-3 py-2">
          <div className="flex items-center gap-2">
            <Bot className="h-4 w-4 text-amber-400" />
            <span className="font-semibold text-slate-100">选股 Harness · 统一研究工作台</span>
          </div>
          <div className="flex flex-wrap gap-1.5 text-[11px]">
            <button
              type="button"
              disabled={runningHarness}
              onClick={() => setReportFormOpen((v) => !v)}
              className="rounded border border-amber-400/40 bg-amber-400/10 px-2 py-0.5 text-amber-300 hover:bg-amber-400/20"
            >
              个股研究报告
            </button>
            <button
              type="button"
              disabled={runningHarness}
              onClick={() => void handleRun("对比 20日放量突破 与 缩量回踩 策略 A/B 回测表现", undefined, false)}
              className="rounded border border-slate-700 bg-slate-800/70 px-2 py-0.5 text-sky-300 hover:border-sky-500"
            >
              <Sparkles className="mr-1 inline h-3 w-3" />
              A/B 回测对比
            </button>
            <button
              type="button"
              disabled={runningHarness}
              onClick={() => {
                setWholeMarket(true);
                void handleRun("找出股价低于 25 元的 A 股，按涨跌幅从高到低排前 10 只", undefined, true);
              }}
              className="rounded border border-emerald-600/50 bg-emerald-500/10 px-2 py-0.5 text-emerald-300 hover:bg-emerald-500/20"
            >
              <Globe className="mr-1 inline h-3 w-3" />
              全市场 AI 选股
            </button>
            <button
              type="button"
              onClick={() => setArtifactOpen((v) => !v)}
              className={`rounded border px-2 py-0.5 transition ${
                artifactOpen
                  ? "border-amber-500/60 bg-amber-500/15 text-amber-300"
                  : "border-slate-700 bg-slate-800/70 text-slate-300 hover:border-amber-500/50 hover:text-amber-300"
              }`}
            >
              {artifactOpen ? (
                <PanelRightClose className="mr-1 inline h-3 w-3" />
              ) : (
                <PanelRightOpen className="mr-1 inline h-3 w-3" />
              )}
              {artifactOpen ? "收起产物面板" : selectedArtifact ? "展开产物" : "产物面板"}
            </button>
          </div>
        </div>

        {reportFormOpen && (
          <ReportForm
            initial={{ symbol: activeSymbol, financial: true, dca: true, periods: 4, years: 3, monthly: false, amount: 1000 }}
            busy={runningHarness}
            onRun={runReport}
            onClose={() => setReportFormOpen(false)}
          />
        )}

        {/* Conversation steps */}
        <div className="flex-1 space-y-2.5 overflow-y-auto rounded-xl border border-slate-800 bg-[#0d121b] p-3">
          {steps.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center text-center text-slate-500">
              <Sparkles className="mb-2 h-8 w-8 text-slate-700" />
              <p className="text-sm text-slate-300">开始量化与基本面协同研究</p>
              <p className="mt-1 max-w-md text-xs">
                所有回测净值与选股候选均由本地确定性 Rust DSL 与回测引擎真实计算，附带可追溯证据 ID。
              </p>
            </div>
          ) : (
            steps.map((step) => {
              const recorded = stepPhases[step.id];
              const isExpanded = Boolean(expandedStepPhases[step.id]);
              return (
                <div
                  key={step.id}
                  className={`rounded-lg border p-3 ${
                    step.role === "user"
                      ? "ml-8 border-amber-500/30 bg-amber-950/15"
                      : "mr-4 border-slate-800 bg-[#111620]"
                  }`}
                >
                  <div className="mb-1 flex items-center justify-between text-[10px] text-slate-500">
                    <span>{step.role === "user" ? "研究员" : step.role === "tool" ? `工具（${step.mode}）` : `Harness Agent (${step.mode})`}</span>
                    <span>{step.created_at.slice(11, 19)}</span>
                  </div>

                  {step.role === "assistant" && recorded && recorded.length > 0 && (
                    <div className="mb-2 rounded-md border border-slate-800/80 bg-[#0b0e14] px-2.5 py-1.5">
                      <button
                        type="button"
                        onClick={() =>
                          setExpandedStepPhases((prev) => ({
                            ...prev,
                            [step.id]: !prev[step.id],
                          }))
                        }
                        className="flex w-full items-center justify-between text-[11px] text-slate-400 hover:text-slate-200"
                      >
                        <span className="flex items-center gap-1.5">
                          <Brain className="h-3 w-3 text-sky-400" />
                          <span>思考、意图识别与工具调用过程 ({recorded.length} 步)</span>
                        </span>
                        {isExpanded ? (
                          <ChevronDown className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronRight className="h-3.5 w-3.5" />
                        )}
                      </button>
                      {isExpanded && (
                        <div className="mt-2 border-t border-slate-800 pt-2">
                          <PhaseTimeline phases={recorded} />
                        </div>
                      )}
                    </div>
                  )}

                  {step.role === "assistant" ? (
                    <HarnessAnswer content={step.content} />
                  ) : (
                    <div className="whitespace-pre-wrap leading-relaxed text-slate-200">{step.content}</div>
                  )}
                  {(step.evidence_ids.length > 0 || step.artifacts.length > 0) && (
                    <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
                      {step.artifacts.map((art, i) => (
                        <button
                          key={`${art.kind}-${i}`}
                          type="button"
                          onClick={() => {
                            setSelectedArtifact(art);
                            setArtifactOpen(true);
                          }}
                          className="rounded border border-amber-500/40 bg-amber-500/10 px-2 py-0.5 text-[11px] text-amber-300 hover:bg-amber-500/20"
                        >
                          {art.kind === "research_report" ? "查看报告" : "在右侧打开"} · {art.title}
                        </button>
                      ))}
                      {step.evidence_ids.length > 0 && (
                        <button
                          type="button"
                          onClick={() =>
                            setExpandedStepEvidence((prev) => ({
                              ...prev,
                              [step.id]: !prev[step.id],
                            }))
                          }
                          className="flex items-center gap-1 rounded border border-slate-700/80 bg-[#0b0e14] px-2 py-0.5 text-[11px] text-slate-400 hover:text-slate-200"
                        >
                          <Terminal className="h-3 w-3 text-slate-500" />
                          <span>数据溯源 ({step.evidence_ids.length})</span>
                          {expandedStepEvidence[step.id] ? (
                            <ChevronDown className="h-3 w-3" />
                          ) : (
                            <ChevronRight className="h-3 w-3" />
                          )}
                        </button>
                      )}
                    </div>
                  )}
                  {step.evidence_ids.length > 0 && expandedStepEvidence[step.id] && (
                    <div className="mt-2 flex flex-wrap items-center gap-1.5 rounded border border-slate-800 bg-[#0b0e14] p-2">
                      {step.evidence_ids.map((eid) => (
                        <span
                          key={eid}
                          className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-sky-300"
                        >
                          {eid}
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              );
            })
          )}

          {runningHarness && (
            <div className="mr-4 space-y-2 rounded-xl border border-slate-800 bg-[#111620] p-3">
              {livePhases.length > 0 && (
                <div className="rounded-lg border border-slate-800/80 bg-[#0b0e14] px-3 py-2.5">
                  <PhaseTimeline phases={livePhases} compact />
                </div>
              )}

              <div className="rounded-lg border border-slate-800/80 bg-[#0b0e14]">
                <button
                  type="button"
                  onClick={() => setShowLiveTraces((v) => !v)}
                  className="flex w-full items-center justify-between px-3 py-1.5 text-[11px] text-slate-400 hover:text-slate-200"
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <Loader2 className="h-3 w-3 shrink-0 animate-spin text-amber-400" />
                    <span className="truncate">
                      {livePhases[livePhases.length - 1]?.detail ||
                        "正在理解研究意图并协调定量工具…"}
                    </span>
                  </span>
                  <span className="ml-2 flex shrink-0 items-center gap-1 font-mono text-[11px] text-slate-500 tabular-nums">
                    {elapsedSec.toFixed(0)}s
                    {showLiveTraces ? (
                      <ChevronDown className="h-3.5 w-3.5" />
                    ) : (
                      <ChevronRight className="h-3.5 w-3.5" />
                    )}
                  </span>
                </button>
                {showLiveTraces && (
                  <div className="space-y-2 border-t border-slate-800 p-2.5 text-[11px]">
                    {livePhases.length > 0 && <PhaseTimeline phases={livePhases} />}
                    {liveTraces.length > 0 && (
                      <div className="space-y-1 border-t border-slate-800/80 pt-2 font-mono text-[10px] text-slate-400">
                        {liveTraces.map((tr) => (
                          <div key={tr.evidence_id}>
                            [{tr.evidence_id}] {tr.tool_name} → {tr.summary}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            </div>
          )}

          {errorMsg && (
            <div className="rounded border border-red-800 bg-red-950/30 p-2 text-red-300">
              {errorMsg}
            </div>
          )}
          <div ref={scrollAnchorRef} />
        </div>

        <ContextComposer
          skills={skills}
          selectedSkillId={selectedSkillId}
          onSelectSkill={setSelectedSkillId}
          useCorePoolOnly={useCorePoolOnly}
          onToggleCorePool={() => setUseCorePoolOnly((v) => !v)}
          wholeMarket={wholeMarket}
          onToggleWholeMarket={() => setWholeMarket((v) => !v)}
          busy={runningHarness}
          onSubmit={(p) => void handleRun(p)}
        />
      </section>

      {/* Right: Live Artifact Canvas (collapsed by default) */}
      {showingReport ? (
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          {errorMsg && <p role="alert" className="p-2 text-red-300">{errorMsg}</p>}
          <ResearchReport
            key={String(selectedArtifact.payload.generated_at)}
            artifact={selectedArtifact}
            busy={runningHarness}
            onRun={runReport}
            onClose={() => setArtifactOpen(false)}
          />
        </div>
      ) : artifactOpen ? (
        <section className="flex min-h-0 w-full shrink-0 flex-col lg:w-[390px] xl:w-[440px]">
          <LiveArtifactPane
            artifact={selectedArtifact}
            onDraftPlanForSymbol={(sym) => {
              void selectSymbol(sym, "5m");
              onNavigate("desk");
            }}
            onCrystallized={() => {
              onNavigate("skills");
            }}
            onCollapse={() => setArtifactOpen(false)}
          />
        </section>
      ) : (
        <button
          type="button"
          onClick={() => setArtifactOpen(true)}
          title="展开 Live Artifact 产物面板"
          className="hidden w-10 shrink-0 flex-col items-center justify-between rounded-xl border border-slate-800 bg-[#111620] py-3 text-slate-400 transition hover:border-amber-500/40 hover:text-amber-300 lg:flex"
        >
          <PanelRightOpen className="h-4 w-4 text-amber-400" />
          <span className="text-[11px] font-medium tracking-widest [writing-mode:vertical-rl]">
            产物面板
          </span>
          <span
            className={`h-2 w-2 rounded-full ${
              selectedArtifact ? "bg-amber-400" : "bg-slate-700"
            }`}
          />
        </button>
      )}
    </div>
  );
}
