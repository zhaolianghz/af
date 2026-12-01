const marketProfiles = (() => {
  const dialog = $("marketProfileDialog");
  const api = (op, fields = {}) => nativeRequest("mcpProfiles", op, fields);
  let profiles = [],
    kind = "",
    target = null,
    busy = false,
    ticket = 0;
  const revision = (name) => profiles.find((item) => item.name === name)?.revision || "";
  function setList(items) {
    profiles = Array.isArray(items) ? items : [];
    if (view) updateMcpPanel();
  }
  let probedRevision = "";
  function selection() {
    const name = $("profileChoice").value;
    return { kind, name, ...(name ? { revision: revision(name) } : {}) };
  }
  const preset = (k) =>
    k === "tdx_mcp"
      ? "通达信问小达 · 官方地址"
      : k === "hithink_mcp"
        ? "同花顺 A 股 MCP · 官方地址"
        : "请选择已导入的 MCP";
  function fill(select, selected, k) {
    const options = [new Option(preset(k), "")];
    for (const item of profiles) options.push(new Option(item.name + " · " + item.transport, item.name));
    if (selected && !profiles.some((i) => i.name === selected)) options.push(new Option(selected, selected));
    select.replaceChildren(...options);
    select.value = selected || "";
  }
  function status(text, failed = false) {
    $("profileStatus").textContent = text;
    $("profileStatus").className = failed ? "inlineError" : "muted";
  }
  function controls() {
    const selected = $("profileChoice").value || kind !== "mcp";
    for (const id of [
      "profileChoice",
      "profileFile",
      "profileJson",
      "profileImport",
      "profileClose",
      "profileTemplate",
      "profileAsk",
    ])
      $(id).disabled = busy;
    $("profileProbe").disabled = busy || !selected;
    $("profileUse").disabled = busy || !selected;
  }
  function reset() {
    probedRevision = "";
    $("profileTools").hidden = true;
    $("profileToolList").replaceChildren();
    $("profileQuestionPanel").hidden = true;
    $("profileAnswer").hidden = true;
    $("profileQuestion").value = "";
    status("");
    controls();
  }
  async function open(k, select) {
    kind = k;
    target = select;
    ++ticket;
    $("profileImportPanel").open = k === "mcp" && !select.value;
    $("profileJson").value = "";
    fill($("profileChoice"), select.value, k);
    reset();
    dialog.showModal();
    const here = ticket;
    busy = true;
    controls();
    try {
      const list = await api("list");
      if (here === ticket) {
        setList(list);
        fill($("profileChoice"), select.value, k);
      }
    } catch (e) {
      if (here === ticket) status(e.message, true);
    } finally {
      if (here === ticket) {
        busy = false;
        controls();
      }
    }
  }
  async function action(fn) {
    if (busy) return;
    busy = true;
    controls();
    status("处理中…");
    try {
      await fn();
    } catch (e) {
      status(e.message, true);
    } finally {
      busy = false;
      controls();
    }
  }
  $("profileChoice").onchange = reset;
  $("profileClose").onclick = () => dialog.close();
  dialog.oncancel = (e) => {
    if (busy) e.preventDefault();
  };
  dialog.onclose = () => {
    ++ticket;
    $("profileJson").value = "";
    $("profileFile").value = "";
    $("profileAnswer").textContent = "";
  };
  $("profileUse").onclick = () => {
    fill(target, $("profileChoice").value, kind);
    target.dispatchEvent(new Event("change", { bubbles: true }));
    dialog.close();
  };
  $("profileTemplate").onclick = () => {
    const [name, spec] =
      kind === "hithink_mcp"
        ? [
            "hithink-finance-a-share",
            {
              type: "http",
              url: "https://fuyao.aicubes.cn/mcp/a-share",
              headers: { "X-api-key": "${HITHINK_FINANCE_API_KEY}" },
            },
          ]
        : kind === "tdx_mcp"
          ? ["tdx", { type: "http", url: "https://mcp.tdx.com.cn:3001/mcp" }]
          : ["my-market", { type: "http", url: "http://127.0.0.1:8080/mcp" }];
    $("profileJson").value = JSON.stringify({ mcpServers: { [name]: spec } }, null, 2);
  };
  $("profileFile").onchange = async () => {
    const file = $("profileFile").files[0];
    if (!file) return;
    try {
      if (file.size > 512 * 1024) throw Error("请选择 512 KiB 以内的 MCP 配置文件");
      $("profileJson").value = await file.text();
    } catch (e) {
      status(e.message, true);
    }
  };
  $("profileImport").onclick = () =>
    action(async () => {
      let config;
      try {
        config = JSON.parse($("profileJson").value);
      } catch {
        throw Error("请输入有效的 MCP 配置 JSON");
      }
      const list = await api("import", { config });
      const previous = $("profileChoice").value;
      const supplied = Object.keys(config.mcpServers || config.servers || config.mcp_servers || config);
      const candidate =
        supplied.find((n) => list.some((p) => p.name === n)) || previous || list[0]?.name || "";
      setList(list);
      fill($("profileChoice"), candidate, kind);
      $("profileJson").value = "";
      $("profileFile").value = "";
      $("profileImportPanel").open = false;
      reset();
      status("已导入配置。可发现工具或使用此连接。");
    });
  $("profileProbe").onclick = () =>
    action(async () => {
      const chosen = selection();
      const result = await api("discover", chosen);
      probedRevision = chosen.revision || "";
      const names = (result.tools || []).map((t) => t.name);
      $("profileToolsTitle").textContent = "可用工具（" + names.length + "）";
      $("profileToolList").replaceChildren(
        ...names.map((n) => {
          const li = document.createElement("li");
          li.textContent = n;
          return li;
        }),
      );
      $("profileTools").hidden = false;
      $("profileQuestionPanel").hidden = kind !== "tdx_mcp" || !result.capabilities?.question;
      status(
        result.capabilities?.universe
          ? "已连接，服务声明了全市场行情工具。"
          : result.capabilities?.question
            ? "已连接。问小达支持单只证券问答。全市场选股可使用内置行情。"
            : "已连接。工具目录中缺少可验证的全市场行情接口。",
      );
    });
  $("profileAsk").onclick = () =>
    action(async () => {
      const question = $("profileQuestion").value.trim();
      if (!question) throw Error("请输入单只证券的行情问题");
      $("profileAnswer").hidden = true;
      const chosen = selection();
      const result = await api("askTdx", { ...chosen, revision: probedRevision, question });
      $("profileAnswer").textContent =
        (result.content || [])
          .filter((c) => c.type === "text")
          .map((c) => c.text)
          .join("\n") || JSON.stringify(result.structuredContent ?? result, null, 2);
      $("profileAnswer").hidden = false;
      status(result.isError ? "服务返回了错误，请查看原文。" : "问小达已返回结果。", result.isError === true);
    });
  const instance = { open, fill, setList, revision };
  window.marketProfiles = instance;
  return instance;
})();
