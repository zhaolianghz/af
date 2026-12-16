import { create } from "zustand";
import { ipcInvoke } from "../ipc/client";
import type {
  HarnessArtifact,
  HarnessPhaseEvent,
  HarnessStep,
  MemoryProposal,
  ProceduralRule,
  SemanticEntity,
  SkillDetail,
  SkillEvalResult,
  SkillRecord,
  ToolTrace,
} from "../ipc/types";

export interface HarnessThread {
  id: string;
  title: string;
  pool_scope: string;
  created_at: string;
  updated_at: string;
}

interface HarnessState {
  threads: HarnessThread[];
  activeThreadId: string;
  steps: HarnessStep[];
  liveTraces: ToolTrace[];
  livePhases: HarnessPhaseEvent[];
  stepPhases: Record<string, HarnessPhaseEvent[]>;
  selectedArtifact: HarnessArtifact | null;
  runningHarness: boolean;

  skills: SkillRecord[];
  activeSkillDetail: SkillDetail | null;
  lastSkillEval: SkillEvalResult | null;

  reviewDay: string;
  reviewContent: string;
  reviewDraft: Record<string, unknown> | null;
  rules: ProceduralRule[];
  entities: SemanticEntity[];
  proposals: MemoryProposal[];

  loadThreads: () => Promise<void>;
  selectThread: (threadId: string) => Promise<void>;
  deleteThread: (threadId: string) => Promise<void>;
  runHarnessPrompt: (opts: {
    prompt: string;
    skillId?: string;
    poolSymbols?: string[];
    wholeMarket?: boolean;
  }) => Promise<void>;
  pushLiveTrace: (threadId: string, trace: ToolTrace) => void;
  pushLivePhase: (threadId: string, phase: HarnessPhaseEvent) => void;
  setSelectedArtifact: (art: HarnessArtifact | null) => void;

  loadSkills: () => Promise<void>;
  selectSkill: (skillId: string) => Promise<void>;
  runSkill: (skillId: string, params?: Record<string, unknown>) => Promise<SkillEvalResult>;

  loadReviewAndMemory: (accountId?: number, day?: string) => Promise<void>;
}

export const useHarnessStore = create<HarnessState>((set, get) => ({
  threads: [],
  activeThreadId: "thr_default",
  steps: [],
  liveTraces: [],
  livePhases: [],
  stepPhases: {},
  selectedArtifact: null,
  runningHarness: false,

  skills: [],
  activeSkillDetail: null,
  lastSkillEval: null,

  reviewDay: "",
  reviewContent: "",
  reviewDraft: null,
  rules: [],
  entities: [],
  proposals: [],

  loadThreads: async () => {
    const res = await ipcInvoke<{ threads: HarnessThread[] }>("harness_list_threads");
    const active =
      res.threads.find((t) => t.id === get().activeThreadId)?.id ??
      res.threads[0]?.id ??
      "thr_default";
    set({ threads: res.threads, activeThreadId: active });
    await get().selectThread(active);
  },

  selectThread: async (threadId) => {
    const res = await ipcInvoke<{ steps: HarnessStep[] }>("harness_get_thread", { threadId });
    const latestArt =
      [...res.steps]
        .reverse()
        .flatMap((s) => s.artifacts ?? [])
        .find(Boolean) ?? null;
    set({
      activeThreadId: threadId,
      steps: res.steps,
      selectedArtifact: latestArt,
      liveTraces: [],
      livePhases: [],
    });
  },

  deleteThread: async (threadId) => {
    await ipcInvoke("harness_delete_thread", { threadId });
    const remaining = get().threads.filter((t) => t.id !== threadId);
    set({ threads: remaining });
    if (get().activeThreadId === threadId) {
      const nextId = remaining[0]?.id;
      if (nextId) {
        await get().selectThread(nextId);
      } else {
        set({
          activeThreadId: `thr_${Date.now()}`,
          steps: [],
          selectedArtifact: null,
          liveTraces: [],
          livePhases: [],
        });
      }
    }
  },

  runHarnessPrompt: async ({ prompt, skillId, poolSymbols, wholeMarket }) => {
    const threadId = get().activeThreadId || "thr_default";
    const nowIso = new Date().toISOString();
    const optimisticUserStep: HarnessStep = {
      id: `opt_u_${Date.now()}`,
      role: "user",
      mode: "harness",
      content: prompt,
      artifacts: [],
      evidence_ids: [],
      created_at: nowIso,
    };
    const initialPhase: HarnessPhaseEvent = {
      id: "ph_init",
      kind: "intent",
      title: "接收研究指令",
      detail: "正在启动意图识别与上下文加载…",
      status: "running",
      timestamp: nowIso,
    };
    set((s) => ({
      steps: [...s.steps, optimisticUserStep],
      runningHarness: true,
      liveTraces: [],
      livePhases: [initialPhase],
    }));
    try {
      const reply = await ipcInvoke<{
        thread_id: string;
        step_id: string;
        summary: string;
        tool_traces: ToolTrace[];
        evidence_ids: string[];
        artifacts: HarnessArtifact[];
        phases?: HarnessPhaseEvent[];
      }>("harness_run", {
        threadId,
        prompt,
        skillId: skillId ?? null,
        poolSymbols: poolSymbols ?? null,
        wholeMarket: Boolean(wholeMarket),
      });
      await get().loadThreads();
      const recordedPhases =
        reply.phases && reply.phases.length > 0 ? reply.phases : get().livePhases;
      set((s) => ({
        selectedArtifact: s.activeThreadId === threadId ? reply.artifacts[0] ?? s.selectedArtifact : s.selectedArtifact,
        runningHarness: false,
        stepPhases: reply.step_id
          ? { ...s.stepPhases, [reply.step_id]: recordedPhases }
          : s.stepPhases,
      }));
    } catch (e) {
      set({ runningHarness: false });
      throw e;
    }
  },

  pushLiveTrace: (threadId, trace) => {
    if (threadId !== get().activeThreadId) return;
    set((s) => ({ liveTraces: [...s.liveTraces, trace] }));
  },

  pushLivePhase: (threadId, phase) => {
    if (threadId !== get().activeThreadId) return;
    set((s) => {
      const cleaned = s.livePhases.filter((p) => p.id !== "ph_init");
      const idx = cleaned.findIndex((p) => p.id === phase.id);
      if (idx >= 0) {
        const next = [...cleaned];
        next[idx] = phase;
        return { livePhases: next };
      }
      return { livePhases: [...cleaned, phase] };
    });
  },

  setSelectedArtifact: (art) => set({ selectedArtifact: art }),

  loadSkills: async () => {
    const res = await ipcInvoke<{ skills: SkillRecord[] }>("skills_list");
    set({ skills: res.skills });
    if (!get().activeSkillDetail && res.skills.length > 0) {
      await get().selectSkill(res.skills[0].id);
    }
  },

  selectSkill: async (skillId) => {
    const detail = await ipcInvoke<SkillDetail>("skills_get", { skillId });
    set({ activeSkillDetail: detail });
  },

  runSkill: async (skillId, params) => {
    const res = await ipcInvoke<SkillEvalResult>("skills_run", {
      skillId,
      paramOverrides: params ?? null,
      targetDate: null,
      symbols: null,
    });
    set({ lastSkillEval: res });
    return res;
  },

  loadReviewAndMemory: async (accountId = 1, day) => {
    const [rev, mem] = await Promise.all([
      ipcInvoke<{ day: string; content: string; execution: Record<string, unknown> }>(
        "review_get_day",
        { accountId, day: day ?? null },
      ),
      ipcInvoke<{
        rules: ProceduralRule[];
        entities: SemanticEntity[];
        proposals: MemoryProposal[];
      }>("memory_overview"),
    ]);
    set({
      reviewDay: rev.day,
      reviewContent: rev.content,
      rules: mem.rules,
      entities: mem.entities,
      proposals: mem.proposals,
    });
  },
}));
