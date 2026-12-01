import { useEffect, useMemo, useRef, useState } from "react";
import { Globe, Layers, Send, Tag } from "lucide-react";
import { ipcInvoke } from "../../ipc/client";
import type { SkillRecord } from "../../ipc/types";
import { useMarketStore } from "../../stores/marketStore";

interface ContextComposerProps {
  skills: SkillRecord[];
  selectedSkillId: string;
  onSelectSkill: (id: string) => void;
  useCorePoolOnly: boolean;
  onToggleCorePool: () => void;
  wholeMarket: boolean;
  onToggleWholeMarket: () => void;
  busy: boolean;
  onSubmit: (prompt: string) => void;
}

interface SymbolHit {
  symbol: string;
  name: string;
  industry?: string;
}

interface TriggerMatch {
  kind: "slash" | "mention";
  query: string;
  start: number;
  end: number;
}

interface PaletteItem {
  key: string;
  badge: string;
  badgeTone: string;
  title: string;
  subtitle: string;
  insertText: string;
  action?: () => void;
}

const CATEGORY_ZH: Record<string, string> = {
  trend_breakout: "趋势突破",
  pullback: "回踩低吸",
  event_driven: "事件催化",
  fundamental: "基本面",
  review_tool: "复盘工具",
};

function detectTrigger(value: string, cursor: number): TriggerMatch | null {
  const before = value.slice(0, cursor);
  const slashMatch = before.match(/(?:^|[\s\n])(\/[^\s]*)$/);
  if (slashMatch) {
    const token = slashMatch[1];
    return {
      kind: "slash",
      query: token.slice(1),
      start: before.length - token.length,
      end: cursor,
    };
  }
  const atMatch = before.match(/(?:^|[\s\n])(@[^\s]*)$/);
  if (atMatch) {
    const token = atMatch[1];
    return {
      kind: "mention",
      query: token.slice(1),
      start: before.length - token.length,
      end: cursor,
    };
  }
  return null;
}

export function ContextComposer({
  skills,
  selectedSkillId,
  onSelectSkill,
  useCorePoolOnly,
  onToggleCorePool,
  wholeMarket,
  onToggleWholeMarket,
  busy,
  onSubmit,
}: ContextComposerProps) {
  const quotes = useMarketStore((s) => s.quotes);
  const [text, setText] = useState("");
  const [trigger, setTrigger] = useState<TriggerMatch | null>(null);
  const [activeIdx, setActiveIdx] = useState(0);
  const [remoteSymbols, setRemoteSymbols] = useState<SymbolHit[]>([]);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    if (!trigger || trigger.kind !== "mention") {
      setRemoteSymbols([]);
      return;
    }
    const q = trigger.query.trim();
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const res = await ipcInvoke<{ items?: SymbolHit[] }>("desk_search_symbols", {
          query: q,
        });
        if (!cancelled) {
          setRemoteSymbols(res.items ?? []);
        }
      } catch {
        if (!cancelled) {
          setRemoteSymbols([]);
        }
      }
    }, 90);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [trigger]);

  const paletteItems = useMemo<PaletteItem[]>(() => {
    if (!trigger) return [];
    const q = trigger.query.trim().toLowerCase();

    if (trigger.kind === "slash") {
      const commands: PaletteItem[] = [
        {
          key: "cmd_recommend",
          badge: "指令",
          badgeTone: "bg-amber-500/20 text-amber-300",
          title: "/recommend · 明日早盘买入观察推荐",
          subtitle: "自动汇总当前有效心法与支撑压力位，推荐 1~2 只明早关注标的",
          insertText: "请结合当前有效心法与强势主线，推荐 1~2 只明早开盘重点观察标的并附买点、止损与仓位建议 ",
        },
        {
          key: "cmd_screen",
          badge: "全市场",
          badgeTone: "bg-emerald-500/20 text-emerald-300",
          title: "/screen · 全市场涨停与强势扫描",
          subtitle: "开启全市场 AI 选股并按行业板块、概念题材与连板梯队分类",
          insertText: "/screen 全市场筛选今日涨停与强势股，按题材板块分类 ",
          action: () => {
            if (!wholeMarket) onToggleWholeMarket();
          },
        },
        {
          key: "cmd_ab",
          badge: "回测",
          badgeTone: "bg-sky-500/20 text-sky-300",
          title: "/ab · 策略 A/B 组合回测对比",
          subtitle: "在净值画布对比两条选股策略的收益与回撤表现",
          insertText: "/ab 对比 20日放量突破 与 缩量回踩 策略 A/B 回测表现 ",
        },
        {
          key: "cmd_reset",
          badge: "重置",
          badgeTone: "bg-slate-700 text-slate-300",
          title: "/reset · 恢复自动意图匹配",
          subtitle: "解除顶部 @技能 锁定，交由 Agent 自主组合多策略",
          insertText: "",
          action: () => onSelectSkill(""),
        },
      ];

      const skillItems: PaletteItem[] = [...skills]
        .sort((a, b) => {
          const aRev = a.category === "review_tool" ? 1 : 0;
          const bRev = b.category === "review_tool" ? 1 : 0;
          return aRev - bRev;
        })
        .map((s) => ({
          key: `skill_${s.id}`,
          badge: CATEGORY_ZH[s.category] ?? s.category,
          badgeTone:
            s.category === "review_tool"
              ? "bg-slate-700/80 text-slate-300"
              : "bg-sky-500/20 text-sky-300",
          title: `/${s.name}  (${s.id})`,
          subtitle: s.summary_text || `执行 ${s.name} 确定性选股研究`,
          insertText: `/${s.name} `,
        }));

      const all = [...skillItems, ...commands];
      if (!q) return all;
      return all.filter(
        (it) =>
          it.title.toLowerCase().includes(q) ||
          it.subtitle.toLowerCase().includes(q) ||
          it.badge.toLowerCase().includes(q),
      );
    }

    const scopes: PaletteItem[] = [
      {
        key: "scope_core",
        badge: "股票池",
        badgeTone: "bg-amber-500/20 text-amber-300",
        title: "@核心自选",
        subtitle: "将分析范围切换为你的核心自选股池",
        insertText: "@核心自选 ",
        action: () => {
          if (!useCorePoolOnly) onToggleCorePool();
        },
      },
      {
        key: "scope_whole",
        badge: "模式",
        badgeTone: "bg-emerald-500/20 text-emerald-300",
        title: "@全市场",
        subtitle: "开启全市场 AI 选股与实时板块题材归类",
        insertText: "@全市场 ",
        action: () => {
          if (!wholeMarket) onToggleWholeMarket();
        },
      },
      {
        key: "scope_local",
        badge: "股票池",
        badgeTone: "bg-slate-700 text-slate-300",
        title: "@本地全市场行情库",
        subtitle: "切换为本地全 A 股行情库并恢复自动意图匹配",
        insertText: "@本地全市场行情库 ",
        action: () => {
          if (useCorePoolOnly) onToggleCorePool();
          if (wholeMarket) onToggleWholeMarket();
        },
      },
    ];

    const skillMentions: PaletteItem[] = skills.map((s) => ({
      key: `mskill_${s.id}`,
      badge: CATEGORY_ZH[s.category] ?? "Skill",
      badgeTone: "bg-sky-500/20 text-sky-300",
      title: `@${s.name} (${s.id})`,
      subtitle: s.summary_text || "引用该选股心法参与本轮研判",
      insertText: `@${s.name} `,
    }));

    const localStockMap = new Map<string, SymbolHit>();
    for (const r of remoteSymbols) {
      localStockMap.set(r.symbol, r);
    }
    for (const quote of Object.values(quotes)) {
      if (!localStockMap.has(quote.symbol)) {
        localStockMap.set(quote.symbol, {
          symbol: quote.symbol,
          name: quote.name || quote.symbol,
        });
      }
    }
    const stockMentions: PaletteItem[] = Array.from(localStockMap.values())
      .filter(
        (st) =>
          !q ||
          st.symbol.toLowerCase().includes(q) ||
          st.name.toLowerCase().includes(q) ||
          (st.industry ?? "").toLowerCase().includes(q),
      )
      .slice(0, 8)
      .map((st) => ({
        key: `sym_${st.symbol}`,
        badge: "标的",
        badgeTone: "bg-rose-500/20 text-rose-300",
        title: `@${st.symbol} ${st.name}`,
        subtitle: st.industry ? `行业：${st.industry} · 精准分析支撑阻力与买点` : "引用该股票进行买点与风控分析",
        insertText: `@${st.symbol}(${st.name}) `,
      }));

    const filteredScopes = q
      ? scopes.filter(
          (it) => it.title.toLowerCase().includes(q) || it.subtitle.toLowerCase().includes(q),
        )
      : scopes;
    const filteredSkills = q
      ? skillMentions.filter(
          (it) => it.title.toLowerCase().includes(q) || it.subtitle.toLowerCase().includes(q),
        )
      : skillMentions.slice(0, 4);

    return [...stockMentions, ...filteredScopes, ...filteredSkills];
  }, [
    trigger,
    skills,
    quotes,
    remoteSymbols,
    useCorePoolOnly,
    wholeMarket,
    onToggleCorePool,
    onToggleWholeMarket,
    onSelectSkill,
  ]);

  useEffect(() => {
    setActiveIdx(0);
  }, [trigger?.kind, trigger?.query]);

  function applyPaletteItem(item: PaletteItem) {
    if (!trigger) return;
    item.action?.();
    const before = text.slice(0, trigger.start);
    const after = text.slice(trigger.end);
    const next = `${before}${item.insertText}${after}`;
    const nextCursor = before.length + item.insertText.length;
    setText(next);
    setTrigger(null);
    window.requestAnimationFrame(() => {
      const el = textareaRef.current;
      if (el) {
        el.focus();
        el.setSelectionRange(nextCursor, nextCursor);
      }
    });
  }

  function syncCursorTrigger(value: string, el: HTMLTextAreaElement) {
    const cursor = el.selectionStart ?? value.length;
    setTrigger(detectTrigger(value, cursor));
  }

  function submit() {
    if (!text.trim() || busy) return;
    setTrigger(null);
    onSubmit(text.trim());
    setText("");
  }

  return (
    <div className="rounded-xl border border-slate-800 bg-[#111620] p-3">
      <div className="mb-2 flex flex-wrap items-center gap-2 text-[11px]">
        <button
          type="button"
          onClick={onToggleCorePool}
          className={`flex items-center gap-1 rounded-full border px-2.5 py-0.5 ${
            useCorePoolOnly
              ? "border-amber-500/60 bg-amber-500/15 text-amber-300"
              : "border-slate-700 bg-slate-800/60 text-slate-400"
          }`}
        >
          <Layers className="h-3 w-3" />
          @股票池：{useCorePoolOnly ? "核心自选" : "本地全市场行情库"}
        </button>

        <div className="flex items-center gap-1 rounded-full border border-slate-700 bg-slate-800/60 px-2 py-0.5 text-slate-300">
          <Tag className="h-3 w-3 text-sky-400" />
          <span>@技能：</span>
          <select
            value={selectedSkillId}
            onChange={(e) => onSelectSkill(e.target.value)}
            className="bg-transparent text-sky-300 focus:outline-none"
          >
            <option value="">自动意图匹配</option>
            {skills.map((s) => (
              <option key={s.id} value={s.id} className="bg-[#111620]">
                {s.name}
              </option>
            ))}
          </select>
        </div>

        <button
          type="button"
          onClick={onToggleWholeMarket}
          className={`flex items-center gap-1 rounded-full border px-2.5 py-0.5 ${
            wholeMarket
              ? "border-emerald-500/60 bg-emerald-500/15 text-emerald-300"
              : "border-slate-700 bg-slate-800/60 text-slate-400"
          }`}
        >
          <Globe className="h-3 w-3" />
          全市场 AI 选股：{wholeMarket ? "已开启" : "关闭"}
        </button>
      </div>

      <div className="relative">
        {trigger && paletteItems.length > 0 && (
          <div className="absolute right-0 bottom-full left-0 z-30 mb-1.5 overflow-hidden rounded-xl border border-slate-700 bg-[#0d121b] shadow-2xl">
            <div className="flex items-center justify-between border-b border-slate-800 px-3 py-1.5 text-[10px] text-slate-400">
              <span>
                {trigger.kind === "slash"
                  ? "选择选股 Skill 或研究指令"
                  : "引用股票标的、选股心法或股票池"}
              </span>
              <span className="text-slate-500">↑↓ 选择 · Enter/Tab 插入 · Esc 关闭</span>
            </div>
            <div className="max-h-60 overflow-y-auto p-1">
              {paletteItems.map((item, idx) => {
                const selected = idx === activeIdx;
                return (
                  <button
                    key={item.key}
                    type="button"
                    onMouseEnter={() => setActiveIdx(idx)}
                    onMouseDown={(e) => {
                      e.preventDefault();
                      applyPaletteItem(item);
                    }}
                    className={`flex w-full items-start gap-2 rounded-lg px-2.5 py-1.5 text-left transition ${
                      selected ? "bg-amber-500/15 text-slate-100" : "text-slate-300 hover:bg-slate-800/60"
                    }`}
                  >
                    <span
                      className={`mt-0.5 shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ${item.badgeTone}`}
                    >
                      {item.badge}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-xs font-medium">{item.title}</div>
                      <div className="truncate text-[10px] text-slate-400">{item.subtitle}</div>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>
        )}

        <textarea
          ref={textareaRef}
          rows={3}
          value={text}
          onChange={(e) => {
            const val = e.target.value;
            setText(val);
            syncCursorTrigger(val, e.currentTarget);
          }}
          onClick={(e) => syncCursorTrigger(text, e.currentTarget)}
          onKeyUp={(e) => {
            if (["ArrowUp", "ArrowDown", "Enter", "Tab", "Escape"].includes(e.key)) return;
            syncCursorTrigger(text, e.currentTarget);
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
              e.preventDefault();
              submit();
              return;
            }
            if (trigger && paletteItems.length > 0) {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setActiveIdx((i) => (i + 1) % paletteItems.length);
                return;
              }
              if (e.key === "ArrowUp") {
                e.preventDefault();
                setActiveIdx((i) => (i - 1 + paletteItems.length) % paletteItems.length);
                return;
              }
              if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
                e.preventDefault();
                applyPaletteItem(paletteItems[activeIdx] ?? paletteItems[0]);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                setTrigger(null);
                return;
              }
            }
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              submit();
            }
          }}
          placeholder={
            wholeMarket
              ? "输入全 A 股筛选条件，或输入 / 调用 Skill、@ 引用标的（Enter 发送 · Shift+Enter 换行）…"
              : "输入研究指令，支持 / 调用选股 Skill，@ 引用股票/股票池（Enter 发送 · Shift+Enter 换行）…"
          }
          className="w-full resize-none rounded-lg border border-slate-800 bg-[#0b0e14] p-2.5 text-xs text-slate-100 placeholder:text-slate-500 focus:border-amber-500/60 focus:outline-none"
        />
      </div>

      <div className="mt-2 flex items-center justify-end text-[11px] text-slate-500">
        <button
          type="button"
          onClick={submit}
          disabled={busy || !text.trim()}
          className="flex items-center gap-1.5 rounded-lg bg-amber-500 px-3.5 py-1.5 text-xs font-medium text-slate-950 hover:bg-amber-400 disabled:opacity-40"
        >
          <Send className="h-3.5 w-3.5" />
          {busy ? "推演中…" : "发送指令"}
        </button>
      </div>
    </div>
  );
}
