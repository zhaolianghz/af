import { useCallback, useEffect, useState } from "react";
import {
  BookOpenCheck,
  Brain,
  Check,
  Plus,
  Search,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type { MemoryProposal, PageId, ProceduralRule, SemanticEntity } from "../../ipc/types";
import { useHarnessStore } from "../../stores/harnessStore";
import { useTradeStore } from "../../stores/tradeStore";

interface DayExecution {
  day: string;
  fills: Array<{ symbol: string; side: string; qty: number; price: number }>;
  plans: Array<{ symbol: string; status: string }>;
  linked_count: number;
}

interface ReviewDraftResp {
  mode: string;
  model_used?: string;
  day: string;
  adherence_pct: number;
  fill_count: number;
  linked_count: number;
  bias_tags: string[];
  summary: string;
  jev_assessment?: {
    model: string;
    discipline_grade: number;
    primary_bias_label: string;
    confidence: number;
    escalated_to_llm: boolean;
    latency_ms: number;
  } | null;
  evidence_ids: string[];
}

interface ReviewViewProps {
  onNavigate?: (page: PageId) => void;
}

export function ReviewView({ onNavigate }: ReviewViewProps = {}) {
  const { activeAccountId } = useTradeStore();
  const { loadSkills, selectSkill } = useHarnessStore();
  const [skillHint, setSkillHint] = useState("");

  const [day, setDay] = useState("");
  const [content, setContent] = useState("");
  const [previousContent, setPreviousContent] = useState("");
  const [execution, setExecution] = useState<DayExecution | null>(null);
  const [draft, setDraft] = useState<ReviewDraftResp | null>(null);

  const [rules, setRules] = useState<ProceduralRule[]>([]);
  const [entities, setEntities] = useState<SemanticEntity[]>([]);
  const [episodes, setEpisodes] = useState<Array<{ day: string; content: string }>>([]);
  const [proposals, setProposals] = useState<MemoryProposal[]>([]);

  const [searchQuery, setSearchQuery] = useState("");
  const [searchHits, setSearchHits] = useState<{
    matched_rules: ProceduralRule[];
    matched_entities: SemanticEntity[];
    matched_episodes: Array<{ day: string; content: string }>;
  } | null>(null);

  const [newRuleCode, setNewRuleCode] = useState("");
  const [newRuleTitle, setNewRuleTitle] = useState("");
  const [newRuleContent, setNewRuleContent] = useState("");
  const [newRuleCat, setNewRuleCat] = useState<ProceduralRule["category"]>("risk");

  const [entitySymbol, setEntitySymbol] = useState("603728.SH");
  const [entityName, setEntityName] = useState("鸣志电器");
  const [entitySector, setEntitySector] = useState("人形机器人");
  const [entityLogic, setEntityLogic] = useState("");
  const [entityCatalysts, setEntityCatalysts] = useState("");

  const [busy, setBusy] = useState(false);
  const [statusMsg, setStatusMsg] = useState("");

  const refreshAll = useCallback(
    async (targetDay?: string) => {
      const [rev, mem] = await Promise.all([
        ipcInvoke<{ day: string; execution: DayExecution; content: string }>("review_get_day", {
          accountId: activeAccountId,
          day: targetDay ?? (day || null),
        }),
        ipcInvoke<{
          rules: ProceduralRule[];
          entities: SemanticEntity[];
          episodes: Array<{ day: string; content: string }>;
          proposals: MemoryProposal[];
        }>("memory_overview"),
      ]);
      setDay(rev.day);
      setExecution(rev.execution);
      setContent(rev.content);
      setPreviousContent(rev.content);
      setRules(mem.rules);
      setEntities(mem.entities);
      setEpisodes(mem.episodes ?? []);
      setProposals(mem.proposals);
    },
    [activeAccountId, day],
  );

  useEffect(() => {
    void refreshAll("");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeAccountId]);

  async function handleSaveReview() {
    setBusy(true);
    setStatusMsg("");
    try {
      await ipcInvoke("review_save_day", {
        accountId: activeAccountId,
        day,
        content,
        previous: previousContent,
      });
      setPreviousContent(content);
      await refreshAll(day);
      setStatusMsg("盘后复盘已保存，FTS5 全文索引已同步更新");
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleAiDraft() {
    setBusy(true);
    setStatusMsg("");
    try {
      const res = await ipcInvoke<ReviewDraftResp>("review_ai_draft", {
        accountId: activeAccountId,
        day: day || null,
      });
      setDraft(res);
      setStatusMsg(`AI 盘后复盘分析完成（计划遵从度 ${res.adherence_pct.toFixed(0)}%）`);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleSearch() {
    const q = searchQuery.trim();
    if (!q) {
      setSearchHits(null);
      return;
    }
    const res = await ipcInvoke<{
      matched_rules: ProceduralRule[];
      matched_entities: SemanticEntity[];
      matched_episodes: Array<{ day: string; content: string }>;
    }>("memory_search", { query: q });
    setSearchHits(res);
  }

  async function handleAddRule() {
    if (!newRuleCode.trim() || !newRuleTitle.trim() || !newRuleContent.trim()) return;
    await ipcInvoke("memory_rule_create", {
      ruleCode: newRuleCode.trim().toUpperCase(),
      title: newRuleTitle.trim(),
      content: newRuleContent.trim(),
      category: newRuleCat,
    });
    setNewRuleCode("");
    setNewRuleTitle("");
    setNewRuleContent("");
    await refreshAll(day);
  }

  async function handleSaveEntity() {
    if (!entitySymbol.trim() || !entityName.trim()) return;
    await ipcInvoke("memory_entity_save", {
      entity: {
        id: 0,
        symbol: entitySymbol.trim().toUpperCase(),
        name: entityName.trim(),
        sector: entitySector.trim() || null,
        business_logic: entityLogic.trim() || null,
        catalysts: entityCatalysts.trim() || null,
        historical_lessons: [],
        win_rate_stats: null,
        updated_at: "",
      },
    });
    await refreshAll(day);
    setStatusMsg(`标的记忆档案 ${entitySymbol} 已保存并建立 FTS 索引`);
  }

  return (
    <div className="grid h-full grid-cols-12 gap-3 overflow-hidden p-3 text-xs">
      {/* Left: Daily review + AI cognitive reflection */}
      <section className="col-span-12 flex min-h-0 flex-col gap-3 overflow-y-auto rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-6">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800 pb-2.5">
          <div className="flex items-center gap-2">
            <BookOpenCheck className="h-4 w-4 text-amber-400" />
            <h2 className="text-sm font-semibold text-slate-100">盘后复盘与执行审计</h2>
          </div>
          <div className="flex items-center gap-2">
            <input
              type="date"
              value={day}
              onChange={(e) => void refreshAll(e.target.value)}
              className="rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100 tabular-nums"
            />
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleAiDraft()}
              className="flex items-center gap-1 rounded border border-amber-500/40 bg-amber-500/15 px-2.5 py-1 text-amber-300 hover:bg-amber-500/25"
            >
              <Sparkles className="h-3.5 w-3.5" />
              AI 复盘草稿
            </button>
          </div>
        </div>

        {execution && (
          <div className="grid grid-cols-3 gap-2 rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5 text-center tabular-nums">
            <div>
              <div className="text-[10px] text-slate-500">当日成交流水</div>
              <div className="mt-0.5 font-semibold text-slate-100">{execution.fills.length} 笔</div>
            </div>
            <div>
              <div className="text-[10px] text-slate-500">计划外/激活计划</div>
              <div className="mt-0.5 font-semibold text-amber-300">{execution.plans.length} 份</div>
            </div>
            <div>
              <div className="text-[10px] text-slate-500">严格按计划执行</div>
              <div className="mt-0.5 font-semibold text-emerald-300">
                {execution.linked_count} 笔
              </div>
            </div>
          </div>
        )}

        {draft && (
          <div className="rounded-lg border border-sky-500/40 bg-sky-950/20 p-3 space-y-2">
            <div className="flex items-center justify-between">
              <span className="font-semibold text-sky-300">
                Reviewer 认知审计 · 遵从度 {draft.adherence_pct.toFixed(0)}%
              </span>
              <button
                type="button"
                onClick={() =>
                  setContent((prev) => (prev ? `${prev}\n\n${draft.summary}` : draft.summary))
                }
                className="rounded bg-sky-500/20 px-2 py-0.5 text-[11px] text-sky-300 hover:bg-sky-500/30"
              >
                插入正文编辑器
              </button>
            </div>
            {draft.bias_tags.length > 0 && (
              <div className="flex flex-wrap gap-1">
                {draft.bias_tags.map((tag) => (
                  <span
                    key={tag}
                    className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-300"
                  >
                    #{tag}
                  </span>
                ))}
              </div>
            )}
            <p className="whitespace-pre-wrap text-[11px] leading-relaxed text-slate-300">
              {draft.summary}
            </p>
            {(draft.model_used || draft.jev_assessment) && (
              <div className="flex flex-wrap items-center gap-2 text-[10px] text-slate-400">
                {draft.model_used && <span>model: {draft.model_used}</span>}
                {draft.jev_assessment && (
                  <span className="rounded bg-sky-500/15 px-1.5 py-0.5 text-sky-300 tabular-nums">
                    JEV 纪律评分 {draft.jev_assessment.discipline_grade.toFixed(2)}/3.0 · 置信度{" "}
                    {(draft.jev_assessment.confidence * 100).toFixed(0)}%
                  </span>
                )}
              </div>
            )}
          </div>
        )}

        <textarea
          rows={12}
          value={content}
          onChange={(e) => setContent(e.target.value)}
          placeholder="记录今日市场节奏、计划偏离原因、止损纪律检查与明日准备…"
          className="flex-1 resize-none rounded-lg border border-slate-800 bg-[#0b0e14] p-3 font-mono text-xs leading-relaxed text-slate-200 focus:border-amber-500 focus:outline-none"
        />

        <div className="flex items-center justify-between">
          <span className="text-[11px] text-sky-300">{statusMsg}</span>
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleSaveReview()}
            className="rounded bg-amber-500 px-4 py-1.5 font-semibold text-slate-950 hover:bg-amber-400"
          >
            {busy ? "保存中…" : "保存复盘与重建索引"}
          </button>
        </div>
      </section>

      {/* Right: 3-tier Memory Engine + FTS5 search */}
      <section className="col-span-12 flex min-h-0 flex-col gap-3 overflow-y-auto rounded-xl border border-slate-800 bg-[#111620] p-4 lg:col-span-6">
        <div className="flex items-center justify-between border-b border-slate-800 pb-2.5">
          <div className="flex items-center gap-2">
            <Brain className="h-4 w-4 text-amber-400" />
            <h2 className="text-sm font-semibold text-slate-100">三层结构化交易记忆 (FTS5)</h2>
          </div>
          <div className="flex gap-1.5">
            <input
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && void handleSearch()}
              placeholder="全文检索规则/个股/日记…"
              className="w-44 rounded border border-slate-700 bg-[#0b0e14] px-2 py-1 text-slate-100"
            />
            <button
              type="button"
              onClick={() => void handleSearch()}
              className="rounded border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800"
            >
              <Search className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>

        {searchHits && (
          <div className="rounded-lg border border-amber-500/40 bg-[#0b0e14] p-2.5 space-y-1.5">
            <div className="flex items-center justify-between text-[11px] font-semibold text-amber-300">
              <span>
                FTS5 检索命中：规则 {searchHits.matched_rules.length} · 个股{" "}
                {searchHits.matched_entities.length} · 复盘 {searchHits.matched_episodes.length}
              </span>
              <button
                type="button"
                onClick={() => setSearchHits(null)}
                className="text-slate-500 hover:text-slate-200"
              >
                清除
              </button>
            </div>
            {searchHits.matched_rules.map((r) => (
              <div key={r.id} className="text-[11px] text-slate-300">
                [规则] {r.rule_code} · {r.title}
              </div>
            ))}
            {searchHits.matched_entities.map((e) => (
              <div key={e.id} className="text-[11px] text-slate-300">
                [个股] {e.symbol} · {e.name} — {e.business_logic}
              </div>
            ))}
            {searchHits.matched_episodes.map((ep) => (
              <div key={ep.day} className="text-[11px] text-slate-300">
                [复盘 {ep.day}] {ep.content.slice(0, 80)}…
              </div>
            ))}
          </div>
        )}

        {/* Pending Proposals */}
        {proposals.filter((p) => p.status === "pending").length > 0 && (
          <div className="space-y-2 rounded-lg border border-amber-500/40 bg-amber-950/15 p-3">
            <div className="font-semibold text-amber-300">待审阅 AI 记忆提案（需人工确认入库）</div>
            {proposals
              .filter((p) => p.status === "pending")
              .map((p) => (
                <div
                  key={p.id}
                  className="flex items-center justify-between gap-2 rounded bg-[#0b0e14] p-2"
                >
                  <div>
                    <div className="font-medium text-slate-100">{p.title}</div>
                    <div className="text-[10px] text-slate-400">{p.reasoning}</div>
                  </div>
                  <div className="flex gap-1">
                    <button
                      type="button"
                      onClick={async () => {
                        await ipcInvoke("memory_proposal_resolve", { id: p.id, action: "accept" });
                        await refreshAll(day);
                      }}
                      className="rounded bg-emerald-600/80 p-1 text-white hover:bg-emerald-500"
                    >
                      <Check className="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={async () => {
                        await ipcInvoke("memory_proposal_resolve", { id: p.id, action: "reject" });
                        await refreshAll(day);
                      }}
                      className="rounded bg-slate-700 p-1 text-slate-300 hover:bg-red-600"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              ))}
          </div>
        )}

        {/* Layer 3: Procedural Rules */}
        <div className="space-y-2">
          <div className="flex items-center justify-between gap-2">
            <div className="font-semibold text-slate-200">
              Layer 3 · 程序化纪律规则 ({rules.length})
            </div>
            {onNavigate && (
              <button
                type="button"
                onClick={() => onNavigate("skills")}
                className="text-[11px] text-amber-300 hover:underline"
              >
                去技能市场管理「市场纪律 Skills」→
              </button>
            )}
          </div>
          {skillHint && (
            <div className="rounded border border-emerald-500/40 bg-emerald-950/30 px-2.5 py-1.5 text-[11px] text-emerald-300">
              {skillHint}
            </div>
          )}
          <div className="space-y-1.5">
            {rules.map((r) => (
              <div
                key={r.id}
                className="flex items-start justify-between gap-2 rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5">
                    <span className="font-mono text-[10px] text-amber-300">{r.rule_code}</span>
                    <span className="font-semibold text-slate-100">{r.title}</span>
                    <span className="rounded bg-slate-800 px-1.5 py-0.2 text-[10px] text-slate-400">
                      {r.category}
                    </span>
                  </div>
                  <p className="mt-1 text-[11px] text-slate-400">{r.content}</p>
                </div>
                <div className="flex items-center gap-2 shrink-0">
                  <button
                    type="button"
                    title="将该条纪律固化为可参数化/定时巡检的纪律 Skill"
                    onClick={async () => {
                      const slug = `discipline-${r.rule_code.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`;
                      const detail = await ipcInvoke<{ record: { id: string; name: string } }>(
                        "harness_crystallize_skill",
                        {
                          slug,
                          name: `纪律 · ${r.title}`,
                          category: "risk_discipline",
                          logicMd: `${r.content}\n\n来源纪律编码：${r.rule_code} (${r.category})`,
                          baseSkillId: "af/discipline-ma20-trend",
                        },
                      );
                      await loadSkills();
                      await selectSkill(detail.record.id);
                      setSkillHint(`已沉淀为市场纪律 Skill：${detail.record.name} (${detail.record.id})`);
                    }}
                    className="rounded border border-rose-500/40 bg-rose-500/10 px-2 py-0.5 text-[10px] text-rose-300 hover:bg-rose-500/20"
                  >
                    转为 Skill
                  </button>
                  <input
                    type="checkbox"
                    checked={r.is_active}
                    onChange={async (e) => {
                      await ipcInvoke("memory_rule_toggle", {
                        id: r.id,
                        isActive: e.target.checked,
                      });
                      await refreshAll(day);
                    }}
                  />
                  {!r.is_system && (
                    <button
                      type="button"
                      onClick={async () => {
                        await ipcInvoke("memory_rule_delete", { id: r.id });
                        await refreshAll(day);
                      }}
                      className="text-slate-500 hover:text-red-400"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  )}
                </div>
              </div>
            ))}
          </div>

          <div className="rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5 space-y-2">
            <div className="text-[11px] font-medium text-slate-300">新增自定义纪律规则</div>
            <div className="grid grid-cols-3 gap-1.5">
              <input
                value={newRuleCode}
                onChange={(e) => setNewRuleCode(e.target.value)}
                placeholder="编号如 R09"
                className="rounded border border-slate-700 bg-[#111620] px-2 py-1"
              />
              <input
                value={newRuleTitle}
                onChange={(e) => setNewRuleTitle(e.target.value)}
                placeholder="规则标题"
                className="rounded border border-slate-700 bg-[#111620] px-2 py-1"
              />
              <select
                value={newRuleCat}
                onChange={(e) => setNewRuleCat(e.target.value as ProceduralRule["category"])}
                className="rounded border border-slate-700 bg-[#111620] px-2 py-1"
              >
                <option value="risk">risk</option>
                <option value="entry">entry</option>
                <option value="exit">exit</option>
                <option value="timing">timing</option>
                <option value="custom">custom</option>
              </select>
            </div>
            <div className="flex gap-1.5">
              <input
                value={newRuleContent}
                onChange={(e) => setNewRuleContent(e.target.value)}
                placeholder="规则具体约束内容（每次 Planner/RiskEngine 自动读取）"
                className="flex-1 rounded border border-slate-700 bg-[#111620] px-2 py-1"
              />
              <button
                type="button"
                onClick={() => void handleAddRule()}
                className="flex items-center gap-1 rounded bg-amber-500 px-3 py-1 font-medium text-slate-950"
              >
                <Plus className="h-3 w-3" />
                新增
              </button>
            </div>
          </div>
        </div>

        {/* Layer 2: Semantic Entities */}
        <div className="space-y-2 border-t border-slate-800 pt-2">
          <div className="font-semibold text-slate-200">Layer 2 · 个股语义档案 ({entities.length})</div>
          <div className="grid grid-cols-1 gap-1.5 md:grid-cols-2">
            {entities.map((ent) => (
              <div key={ent.id} className="rounded border border-slate-800 bg-[#0b0e14] p-2">
                <div className="font-semibold text-sky-300">
                  {ent.symbol} · {ent.name}
                </div>
                <div className="mt-0.5 text-[10px] text-slate-400">
                  {ent.business_logic || "暂无逻辑描述"}
                </div>
              </div>
            ))}
          </div>

          <div className="grid grid-cols-3 gap-1.5 rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5">
            <input
              value={entitySymbol}
              onChange={(e) => setEntitySymbol(e.target.value)}
              placeholder="代码"
              className="rounded border border-slate-700 bg-[#111620] px-2 py-1"
            />
            <input
              value={entityName}
              onChange={(e) => setEntityName(e.target.value)}
              placeholder="名称"
              className="rounded border border-slate-700 bg-[#111620] px-2 py-1"
            />
            <input
              value={entitySector}
              onChange={(e) => setEntitySector(e.target.value)}
              placeholder="行业主题"
              className="rounded border border-slate-700 bg-[#111620] px-2 py-1"
            />
            <input
              value={entityLogic}
              onChange={(e) => setEntityLogic(e.target.value)}
              placeholder="核心商业逻辑"
              className="col-span-2 rounded border border-slate-700 bg-[#111620] px-2 py-1"
            />
            <input
              value={entityCatalysts}
              onChange={(e) => setEntityCatalysts(e.target.value)}
              placeholder="近期催化剂"
              className="rounded border border-slate-700 bg-[#111620] px-2 py-1"
            />
            <button
              type="button"
              onClick={() => void handleSaveEntity()}
              className="col-span-3 rounded border border-slate-700 bg-slate-800 py-1 text-slate-200 hover:border-amber-500"
            >
              写入个股语义档案
            </button>
          </div>
        </div>

        {/* Layer 1: Recent Episodes */}
        {episodes.length > 0 && (
          <div className="space-y-1 border-t border-slate-800 pt-2">
            <div className="font-semibold text-slate-300">Layer 1 · 近期复盘档案</div>
            {episodes.slice(0, 4).map((ep) => (
              <button
                key={ep.day}
                type="button"
                onClick={() => void refreshAll(ep.day)}
                className="flex w-full items-center justify-between rounded bg-[#0b0e14] px-2.5 py-1 text-left text-[11px] hover:bg-slate-800"
              >
                <span className="font-mono text-amber-300">{ep.day}</span>
                <span className="truncate pl-2 text-slate-400">{ep.content}</span>
              </button>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
