// Shared browser transport for the compiled macOS desktop IPC commands.
const assert = require("node:assert/strict");
const { execFile } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const { chromium, webkit } = require("@playwright/test");

const desktop = path.resolve(__dirname, "..");
function native(binary, profile, flag, body) {
  const args = ["-p", "(version 1)(allow default)(deny network*)", binary, flag];
  return new Promise((resolve, reject) => {
    const child = execFile("/usr/bin/sandbox-exec", args, {
      env: { PATH: "/usr/bin:/bin:/usr/sbin:/sbin", LC_CTYPE: "UTF-8", AF_DESKTOP_HOME: profile },
      maxBuffer: 20 * 1024 * 1024, timeout: 120000,
    }, (error, stdout, stderr) => {
      if (error) reject(new Error(stderr.trim() || error.message));
      else {
        try { resolve(JSON.parse(stdout)); } catch (parseError) { reject(parseError); }
      }
    });
    child.stdin.end(body ? JSON.stringify(body) : "");
  });
}

function desktopHTML() {
  const read = (file) => fs.readFileSync(path.join(desktop, "src", file), "utf8");
  let html = read("index.html");
  for (const [marker, file] of [
    ["<!-- MARKET_PROFILES -->", "market_profiles.html"], ["// MARKET_PROFILES_JS", "market_profiles.js"],
    ["<!-- RESEARCH -->", "research.html"], ["<!-- STUDIO -->", "studio.html"],
    ["/* RESEARCH_CSS */", "research.css"], ["/* STUDIO_CSS */", "studio.css"],
    ["// RESEARCH_JS", "research.js"], ["// SKILLS_JS", "skills.js"], ["// STUDIO_JS", "studio.js"],
    ["/* WORKBENCH_CSS */", "workbench.css"], ["// WORKBENCH_JS", "workbench.js"],
    ["<!-- AI_PICK -->", "ai_pick.html"], ["/* AI_PICK_CSS */", "ai_pick.css"],
    ["// AI_PICK_JS", "ai_pick.js"],
  ]) {
    assert.ok(html.includes(marker), "Missing native HTML marker " + marker);
    html = html.replace(marker, () => read(file));
  }
  // This transports the native IPC envelope to the same compiled command dispatcher.
  const bridge = [
    "<script>",
    "window.ipc = { postMessage(raw) {",
    "  const request = JSON.parse(raw);",
    "  if (request.op) nativeIPC(request).then(window.__af_rpc_reply, e => window.__af_rpc_reply({ id: request.id, ok: false, error: { message: e.message } }));",
    "  else nativeIPC(request).then(window.receive, e => window.receive({ action: request.action, error: e.message }));",
    "} };",
    "</script>",
  ].join("\n");
  return html.replace("<head>", () => "<head>" + bridge);
}
function localWebKit() {
  if (fs.existsSync(webkit.executablePath())) return webkit;
  const cache = path.dirname(path.dirname(webkit.executablePath()));
  const links = path.join(cache, ".links");
  const npmCLI = path.join(process.env.npm_config_cache || path.join(os.homedir(), ".npm"), "_npx") + path.sep;
  // Playwright registers the driver that installed each browser. Its WebKit wire
  // protocol is version-specific. Reuse an installed npm CLI driver offline.
  if (fs.existsSync(links)) for (const file of fs.readdirSync(links)) {
    const pkg = fs.readFileSync(path.join(links, file), "utf8").trim();
    if (!pkg.startsWith(npmCLI) || path.basename(pkg) !== "playwright-core") continue;
    const registry = path.join(pkg, "browsers.json");
    if (!fs.existsSync(registry)) continue;
    const def = JSON.parse(fs.readFileSync(registry, "utf8")).browsers.find((item) => item.name === "webkit");
    if (def && fs.existsSync(path.join(cache, "webkit-" + def.revision, "pw_run.sh"))) return require(pkg).webkit;
  }
  return webkit;
}
async function run(check, { aiPick, mcpProfiles } = {}) {
  const binary = path.resolve(process.argv[2] || path.join(desktop, "target/debug/af-desktop"));
  fs.accessSync(binary, fs.constants.X_OK);
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "af-ui-acceptance-"));
  const profile = path.join(scratch, "profile");
  fs.mkdirSync(profile);
  const lab = (op, fields = {}) => native(binary, profile, "--lab", { op, ...fields });
  const engine = process.env.AF_UI_BROWSER || "chromium";
  assert.ok(["chromium", "webkit"].includes(engine), "AF_UI_BROWSER must be chromium or webkit");
  const chromiumBinary = fs.existsSync(chromium.executablePath()) ? { executablePath: chromium.executablePath() } : { channel: "chrome" };
  const browser = engine === "webkit" ? await localWebKit().launch({ headless: true })
    : await chromium.launch({ ...chromiumBinary, headless: true, args: ["--disable-background-networking"] });
  let passed = false;
  try {
    const context = await browser.newContext({ offline: true, viewport: { width: 1250, height: 820 } });
    const page = await context.newPage();
    const errors = [], remoteRequests = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("request", (request) => { if (/^https?:/.test(request.url())) remoteRequests.push(request.url()); });
    page.setDefaultTimeout(20000);
    await page.exposeFunction("nativeIPC", async (request) => {
      if (request.action === "state") return { action: "state", view: await native(binary, profile, "--state") };
      const handler = { aiPick, mcpProfiles }[request.action];
      if (handler) {
        try { return { action: request.action, id: request.id, payload: await handler(request) }; }
        catch (error) { return { action: request.action, id: request.id, error: error.message }; }
      }
      if (request.op) return native(binary, profile, "--rpc", request);
      assert.equal(request.action, "lab", "Unexpected native IPC action " + request.action);
      try { return { action: "lab", id: request.id, payload: await native(binary, profile, "--lab", request.body) }; }
      catch (error) { return { action: "lab", id: request.id, error: error.message }; }
    });
    const file = path.join(scratch, "desktop.html");
    fs.writeFileSync(file, desktopHTML());
    await page.goto(pathToFileURL(file).href);
    try {
      const result = await check(page, lab, scratch);
      assert.deepEqual(errors, []);
      assert.deepEqual(remoteRequests, []);
      console.log(JSON.stringify({ passed: true, browser: engine, browserVersion: browser.version(), ...result, remoteRequests }));
      passed = true;
    } finally {
      if (!passed) {
        await page.screenshot({ path: path.join(scratch, "failure.png") });
        fs.writeFileSync(path.join(scratch, "page.txt"), await page.locator("body").innerText());
        console.error("保存的失败现场", scratch, errors);
      }
    }
  } finally {
    await browser.close();
    if (passed) fs.rmSync(scratch, { recursive: true, force: true });
  }
}

async function openPage(page, name) {
  const tab = page.locator("#" + name + "Tab");
  if (!await tab.isVisible()) {
    const home = await tab.getAttribute("data-home");
    await page.locator('#workspaceNav button[data-home="' + home + '"]').click();
  }
  if (!await page.locator("#" + name).isVisible()) await tab.click();
  await page.locator("#" + name).waitFor({ state: "visible" });
}

module.exports = { run, openPage };
