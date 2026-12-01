import { useState } from "react";
import { ipcInvoke } from "../../ipc/client";

const SOURCE_NAMES = {
  tencent: "腾讯财经公开行情",
  eastmoney: "东方财富公开行情",
  tdx_mcp: "通达信问小达 MCP",
  hithink_mcp: "同花顺问财 iFinD MCP",
  mcp: "自定义 MCP",
  http: "自定义 HTTP API",
  cli: "本地行情适配器",
  hithink: "同花顺 REST",
};
type Kind = keyof typeof SOURCE_NAMES;

interface SourceConfig {
  kind: Kind;
  address: string;
  mcp_profile?: string;
  mcp_auth?: "x_api_key" | "bearer";
  symbols: string[];
  adjust: string;
  time: string;
}

interface SavedSource {
  id: number;
  enabled: boolean;
  config: SourceConfig;
}

interface Profile {
  name: string;
  transport: string;
}

export interface MarketSourceView {
  sources: SavedSource[];
  mcpProfiles: Profile[];
}

const button =
  "rounded border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800 disabled:opacity-40";
const field =
  "mt-1 block w-full rounded border border-slate-700 bg-[#111620] px-2.5 py-1.5 text-xs text-slate-100";
const newConfig = (kind: Kind): SourceConfig => ({
  kind,
  address: "",
  symbols: [],
  adjust: "none",
  time: "16:30:00",
});

interface SaveOptions {
  config?: SourceConfig;
  id?: number;
  key?: string;
  enabled: boolean;
  primary?: boolean;
  test?: boolean;
}

export function MarketSourcesPanel({
  view,
  onChange,
}: {
  view: MarketSourceView;
  onChange: (view: MarketSourceView) => void;
}) {
  const primary = view.sources.find((source) => source.enabled);
  const [selection, setSelection] = useState<number | Kind>(primary?.id ?? view.sources[0]?.id ?? "tencent");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const selected = view.sources.find((s) => s.id === selection);
  const draftKind = typeof selection === "string" ? selection : "tencent";
  const hasConnections = view.sources.length > 0;

  async function save({ config, id, key, enabled, primary = false, test = false }: SaveOptions) {
    setBusy(true);
    setMessage("");
    let persisted = false;
    try {
      const updated = await ipcInvoke<MarketSourceView & { savedSourceId: number }>(
        "settings_save_market_source",
        {
          config: config ?? null,
          sourceId: id ?? null,
          key: key || null,
          enabled,
          makePrimary: primary,
        },
      );
      persisted = true;
      onChange(updated);
      if (id === undefined) setSelection(updated.savedSourceId);
      if (test) {
        const result = await ipcInvoke<{ message: string }>("settings_test_market_source", { config });
        setMessage(result.message);
      } else {
        setMessage("行情连接已保存");
      }
      return true;
    } catch (e) {
      const reason = e instanceof Error ? e.message : String(e);
      setMessage(persisted ? `行情连接已保存，测试失败：${reason}` : reason);
      return persisted;
    } finally {
      setBusy(false);
    }
  }

  async function importProfiles(file: File) {
    setBusy(true);
    setMessage("");
    try {
      let config: unknown;
      try {
        config = JSON.parse(await file.text());
      } catch {
        throw new Error("请使用有效的 MCP 配置 JSON 文件");
      }
      const profiles = await ipcInvoke<Profile[]>("settings_mcp_profiles", {
        body: { op: "import", config },
      });
      onChange({ ...view, mcpProfiles: profiles });
      setMessage("MCP 配置已导入，可在连接中选择");
    } catch (e) {
      setMessage(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="font-semibold text-slate-100">行情数据源</h3>
        <select
          aria-label="添加行情连接"
          disabled={busy}
          value=""
          onChange={(e) => {
            setSelection(e.target.value as Kind);
            setMessage("");
          }}
          className={button + " bg-[#111620]"}
        >
          <option value="" disabled>
            添加行情连接…
          </option>
          {Object.entries(SOURCE_NAMES).map(([kind, name]) => (
            <option key={kind} value={kind}>
              {name}
            </option>
          ))}
        </select>
      </div>
      {hasConnections ? (
        <ul className="space-y-2">
          {view.sources.map(({ id, enabled, config }) => (
            <li
              key={id}
              className={
                "flex flex-wrap items-center justify-between gap-2 rounded-lg border p-2.5 " +
                (selection === id ? "border-amber-500/50 bg-amber-500/5" : "border-slate-800 bg-[#0b0e14]")
              }
            >
              <div className="min-w-0">
                <span className="font-medium text-slate-100">{SOURCE_NAMES[config.kind]}</span>
                {primary?.id === id && <span className="ml-2 text-amber-300">主数据源</span>}
                <p className="break-all text-[11px] text-slate-400">
                  {[
                    config.mcp_profile || config.address,
                    config.symbols.length ? `${config.symbols.length} 只自选` : "全市场 A 股",
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </p>
              </div>
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  className={button}
                  disabled={busy}
                  role="switch"
                  aria-checked={enabled}
                  onClick={() => void save({ id, enabled: !enabled })}
                >
                  {enabled ? "已启用" : "已停用"}
                </button>
                {enabled && primary?.id !== id && (
                  <button
                    type="button"
                    className={button}
                    disabled={busy}
                    onClick={() => void save({ id, enabled, primary: true })}
                  >
                    设为主源
                  </button>
                )}
                <button
                  type="button"
                  className={button}
                  disabled={busy}
                  onClick={() => {
                    setSelection(id);
                    setMessage("");
                  }}
                >
                  编辑
                </button>
              </div>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-slate-400">保存第一个行情连接后，它将成为主数据源。</p>
      )}
      <SourceEditor
        key={selected?.id ?? draftKind}
        entry={selected}
        kind={draftKind}
        profiles={view.mcpProfiles}
        busy={busy}
        save={save}
        importProfiles={importProfiles}
      />
      {message && (
        <p role="status" className="break-words text-sky-300">
          {message}
        </p>
      )}
    </section>
  );
}

interface EditorProps {
  entry?: SavedSource;
  kind: Kind;
  profiles: Profile[];
  busy: boolean;
  save: (options: SaveOptions) => Promise<boolean>;
  importProfiles: (file: File) => Promise<void>;
}

function SourceEditor({ entry, kind, profiles, busy, save, importProfiles }: EditorProps) {
  const [cfg, setCfg] = useState<SourceConfig>(entry?.config ?? newConfig(kind));
  const [symbols, setSymbols] = useState(cfg.symbols.join(", "));
  const [key, setKey] = useState("");
  const isMcp = ["mcp", "tdx_mcp", "hithink_mcp"].includes(cfg.kind);
  const hasProfile = Boolean(cfg.mcp_profile);
  const needsAddress = !hasProfile && ["mcp", "http", "cli"].includes(cfg.kind);
  const acceptsKey = !hasProfile && ["mcp", "http", "hithink", "hithink_mcp"].includes(cfg.kind);
  const fullMarket = isMcp || ["tencent", "eastmoney"].includes(cfg.kind);

  async function submit(test: boolean) {
    const config = {
      ...cfg,
      symbols: symbols
        .toUpperCase()
        .split(/[\s,，]+/)
        .filter(Boolean),
    };
    const saved = await save({
      id: entry?.id,
      config,
      key: acceptsKey ? key.trim() : "",
      enabled: test || (entry?.enabled ?? true),
      test,
    });
    if (saved) setKey("");
  }

  return (
    <fieldset
      disabled={busy}
      className="grid grid-cols-2 gap-3 rounded-xl border border-slate-800 bg-[#0b0e14] p-3.5"
    >
      <legend className="px-1 font-semibold text-amber-300">
        {entry ? "编辑" : "添加"} · {SOURCE_NAMES[cfg.kind]}
      </legend>
      {isMcp && (
        <div className="col-span-2 flex items-end gap-2">
          <label className="grow text-slate-400">
            MCP 配置
            <select
              className={field}
              value={cfg.mcp_profile ?? ""}
              onChange={(e) => {
                setCfg({ ...cfg, mcp_profile: e.target.value });
                setKey("");
              }}
            >
              <option value="">{cfg.kind === "mcp" ? "直接连接端点" : "官方端点"}</option>
              {profiles.map((profile) => (
                <option key={profile.name} value={profile.name}>
                  {profile.name} · {profile.transport}
                </option>
              ))}
            </select>
          </label>
          <label className={button + " cursor-pointer"}>
            导入 MCP JSON
            <input
              type="file"
              accept=".json,application/json"
              className="hidden"
              onChange={(e) => {
                const file = e.target.files?.[0];
                e.target.value = "";
                if (file) void importProfiles(file);
              }}
            />
          </label>
        </div>
      )}
      {needsAddress && (
        <label className="col-span-2 text-slate-400">
          {cfg.kind === "cli" ? "适配器可执行文件绝对路径" : "服务地址"}
          <input
            className={field}
            value={cfg.address}
            onChange={(e) => setCfg({ ...cfg, address: e.target.value })}
          />
        </label>
      )}
      {cfg.kind === "mcp" && !hasProfile && (
        <label className="text-slate-400">
          认证方式
          <select
            className={field}
            value={cfg.mcp_auth ?? "x_api_key"}
            onChange={(e) => setCfg({ ...cfg, mcp_auth: e.target.value as SourceConfig["mcp_auth"] })}
          >
            <option value="x_api_key">X-API-Key</option>
            <option value="bearer">Bearer</option>
          </select>
        </label>
      )}
      {acceptsKey && (
        <label className="col-span-2 text-slate-400">
          Token / API Key
          <input
            type="password"
            autoComplete="off"
            className={field}
            value={key}
            placeholder="留空保留钥匙串中的凭据"
            onChange={(e) => setKey(e.target.value)}
          />
        </label>
      )}
      <label className="text-slate-400">
        复权口径
        <select
          className={field}
          value={cfg.adjust}
          onChange={(e) => setCfg({ ...cfg, adjust: e.target.value })}
        >
          <option value="none">不复权</option>
          <option value="forward">前复权</option>
          <option value="backward">后复权</option>
        </select>
      </label>
      <label className="text-slate-400">
        盘后筛选时间
        <input
          type="time"
          min="15:00"
          className={field}
          value={cfg.time.slice(0, 5)}
          onChange={(e) => setCfg({ ...cfg, time: e.target.value + ":00" })}
        />
      </label>
      <label className="col-span-2 text-slate-400">
        股票池{fullMarket ? "（留空使用全市场）" : "（必填）"}
        <input
          className={field}
          value={symbols}
          placeholder="000001.SZ, 600519.SH"
          onChange={(e) => setSymbols(e.target.value)}
        />
      </label>
      <div className="col-span-2 flex flex-wrap gap-2">
        <button
          type="button"
          className="rounded bg-amber-500 px-3 py-1.5 font-semibold text-slate-950 disabled:opacity-40"
          onClick={() => void submit(false)}
        >
          {entry ? "保存配置" : "保存并启用"}
        </button>
        <button type="button" className={button} onClick={() => void submit(true)}>
          {entry && !entry.enabled ? "启用并测试连接" : "保存并测试连接"}
        </button>
      </div>
    </fieldset>
  );
}
