import "./style.css";
import appIcon from "./assets/icon.png";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface AcpProfile {
  id: string;
  display_name: string;
  kind: string;
  command: string;
  args: string[];
  enabled: boolean;
}

interface ControlPanelSettings {
  port: number;
  log_level: string;
  oauth_access_token_ttl: string;
  mcp_apps_mode: string;
  browser_enabled: boolean;
  browser_cdp_url: string;
  browser_reuse_existing_cdp: boolean;
  acp_enabled: boolean;
  acp_profiles: AcpProfile[];
  acp_default_profile: string;
}

interface NexusStatus {
  paired: boolean;
  connected: boolean;
  endpoint: string;
  device_id: string;
}

interface FullSnapshot {
  runtime_root: string;
  version: string;
  bridge_version: string;
  proxy_url: string;
  core_running: boolean;
  healthy: boolean;
  local_mcp_url: string;
  public_origin: string;
  public_mcp_url: string;
  saved_named_origin: string;
  tunnel_mode: string;
  tunnel_running: boolean;
  tunnel_token_stored: boolean;
  cloudflared_state: string;
  cloudflared_version: string;
  oauth_password: string;
  bearer_token: string;
  privilege_mode: string;
  core_startup_enabled: boolean;
  tray_startup_enabled: boolean;
  launcher_autostart: boolean;
  taken_over: boolean;
  settings: ControlPanelSettings;
  nexus: NexusStatus;
}

interface WatchdogStatus {
  interval_min: number;
  state: string;
  next_check_sec: number;
  last_check_time: string;
  last_check_result: string;
  recovery_count: number;
  consecutive_restarts: number;
}

interface PublicCheckResult {
  ok: boolean;
  status_code: number | null;
  latency_ms: number | null;
  message: string;
}

interface UpdateCheckResult {
  current_version: string;
  latest_version: string;
  update_available: boolean;
  can_auto_update: boolean;
  release_url: string;
  download_url: string;
  sha256_url: string;
  release_notes: string;
  message: string;
}

interface DashboardResponse {
  snapshot: FullSnapshot;
  watchdog: WatchdogStatus;
  public_check: PublicCheckResult | null;
}

type AdvTab = "network" | "browser" | "acp" | "mcp" | "other";

const ui = {
  view: "home" as "home" | "advanced",
  advTab: "network" as AdvTab,
  loading: false,
  probing: false,
  checkingCoreUpdate: false,
  coreUpdateResult: null as UpdateCheckResult | null,
  checkingBridgeUpdate: false,
  bridgeUpdateResult: null as UpdateCheckResult | null,
  showBridgeUpdateModal: false,
  updatingBridge: false,
  showOAuth: false,
  showBearer: false,
  showLogs: false,
  showAddAcp: false,
  logs: [] as string[],
  dashboard: null as DashboardResponse | null,
  draftSettings: null as ControlPanelSettings | null,
  draftProxyUrl: "",
  draftTunnelMode: "none",
  draftTunnelUrl: "",
  draftTunnelToken: "",
  nexusEndpoint: "",
  nexusCode: "",
  notice: "",
  noticeTimer: 0 as number,
  countdownSec: 0,
};

function esc(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function showNotice(msg: string) {
  ui.notice = msg;
  const el = document.getElementById("notice-el");
  if (el) {
    el.textContent = msg;
    el.classList.add("show");
  }
  window.clearTimeout(ui.noticeTimer);
  ui.noticeTimer = window.setTimeout(() => {
    ui.notice = "";
    const cur = document.getElementById("notice-el");
    if (cur) cur.classList.remove("show");
  }, 10000);
}

function fmtSec(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

async function copyText(text: string, label: string) {
  if (!text) {
    showNotice(`${label}为空`);
    return;
  }
  try {
    await navigator.clipboard.writeText(text);
    showNotice(`已复制${label}`);
  } catch {
    showNotice("复制失败");
  }
}

async function refreshDashboard(syncDraft = false) {
  try {
    const res = await invoke<DashboardResponse>("get_dashboard");
    ui.dashboard = res;
    ui.countdownSec = res.watchdog.next_check_sec;
    if (syncDraft || !ui.draftSettings) {
      ui.draftSettings = JSON.parse(JSON.stringify(res.snapshot.settings));
      if (!ui.draftSettings!.oauth_access_token_ttl) {
        ui.draftSettings!.oauth_access_token_ttl = "never";
      }
      ui.draftProxyUrl = res.snapshot.proxy_url || "";
      ui.draftTunnelMode = res.snapshot.tunnel_mode || "none";
      ui.draftTunnelUrl =
        res.snapshot.saved_named_origin || res.snapshot.public_origin || "";
      ui.draftTunnelToken = "";
    }
    render();
  } catch (e) {
    showNotice(`读取状态失败: ${String(e)}`);
  }
}

async function doServiceAction(action: "start" | "stop" | "restart") {
  if (ui.loading) return;
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("service_action", { action });
    showNotice(msg);
    await refreshDashboard(false);
  } catch (e) {
    showNotice(`操作失败: ${String(e)}`);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doTestPublic() {
  const pub = ui.dashboard?.snapshot.public_origin || "";
  if (!pub) {
    showNotice("未配置公网地址");
    return;
  }
  ui.probing = true;
  render();
  try {
    const res = await invoke<PublicCheckResult>("test_public_endpoint", { url: pub });
    if (ui.dashboard) ui.dashboard.public_check = res;
    showNotice(`公网检测: ${res.message}`);
  } catch (e) {
    showNotice(`探测失败: ${String(e)}`);
  } finally {
    ui.probing = false;
    render();
  }
}

async function doSetWatchdog(minutes: number) {
  try {
    const wd = await invoke<WatchdogStatus>("set_watchdog_interval", { minutes });
    if (ui.dashboard) ui.dashboard.watchdog = wd;
    ui.countdownSec = wd.next_check_sec;
    showNotice(minutes === 0 ? "已关闭自动重启守护" : `自动重启已设为每 ${minutes} 分钟检测`);
    render();
  } catch (e) {
    showNotice(`设置失败: ${String(e)}`);
  }
}

async function doToggleTakeover() {
  const taken = ui.dashboard?.snapshot.taken_over ?? false;
  try {
    const msg = await invoke<string>("toggle_takeover", { takeover: !taken });
    showNotice(msg);
    await refreshDashboard(false);
  } catch (e) {
    showNotice(`切换失败: ${String(e)}`);
  }
}

async function doToggleAutostart() {
  const enabled = ui.dashboard?.snapshot.launcher_autostart ?? false;
  try {
    const msg = await invoke<string>("toggle_autostart", { enabled: !enabled });
    showNotice(msg);
    await refreshDashboard(false);
  } catch (e) {
    showNotice(`设置自启失败: ${String(e)}`);
  }
}

async function doSaveSettings(restartAfter = true) {
  if (!ui.draftSettings) return;
  if (ui.draftSettings.acp_enabled) {
    const active = ui.draftSettings.acp_profiles.filter((p) => p.enabled);
    if (active.length === 0) {
      showNotice("开启 ACP 时请至少勾选 1 个代理");
      return;
    }
    if (!active.some((p) => p.id === ui.draftSettings!.acp_default_profile)) {
      ui.draftSettings.acp_default_profile = active[0].id;
    }
  }
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("save_settings", {
      settings: ui.draftSettings,
      restartAfter,
    });
    showNotice(msg);
    await refreshDashboard(true);
  } catch (e) {
    showNotice(`保存失败: ${String(e)}`);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doSaveProxy(overrideUrl?: string) {
  if (ui.loading) return;
  const targetUrl = overrideUrl !== undefined ? overrideUrl : ui.draftProxyUrl;
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("save_proxy", { proxyUrl: targetUrl });
    ui.draftProxyUrl = targetUrl.trim();
    showNotice(msg);
    await refreshDashboard(true);
  } catch (e) {
    showNotice(`代理设置失败: ${String(e)}`);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doSaveTunnel() {
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("save_tunnel", {
      mode: ui.draftTunnelMode,
      serverUrl: ui.draftTunnelUrl,
      token: ui.draftTunnelToken,
    });
    ui.draftTunnelToken = "";
    showNotice(msg);
    await refreshDashboard(true);
  } catch (e) {
    showNotice(`隧道设置失败: ${String(e)}`);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doComponentAction(action: "install" | "update" | "uninstall") {
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("component_action", { action });
    showNotice(msg);
    await refreshDashboard(true);
  } catch (e) {
    showNotice(`组件操作失败: ${String(e)}`);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doPairNexus() {
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("pair_nexus", {
      endpoint: ui.nexusEndpoint,
      pairingCode: ui.nexusCode,
    });
    ui.nexusCode = "";
    showNotice(msg);
    await refreshDashboard(false);
  } catch (e) {
    showNotice(`Nexus 配对失败: ${String(e)}`);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doUnpairNexus() {
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("unpair_nexus");
    showNotice(msg);
    await refreshDashboard(false);
  } catch (e) {
    showNotice(`断开失败: ${String(e)}`);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doTogglePrivilege(elevated: boolean) {
  if (ui.loading) return;
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("set_privilege_mode", { elevated });
    showNotice(msg);
    await refreshDashboard(false);
  } catch (e) {
    showNotice(String(e));
    await refreshDashboard(false);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doCheckCoreUpdates() {
  if (ui.checkingCoreUpdate) return;
  ui.checkingCoreUpdate = true;
  render();
  try {
    const res = await invoke<UpdateCheckResult>("check_updates");
    ui.coreUpdateResult = res;
    showNotice(res.message);
  } catch (e) {
    showNotice(`检查核心更新失败: ${String(e)}`);
  } finally {
    ui.checkingCoreUpdate = false;
    render();
  }
}

async function doCheckBridgeUpdates() {
  if (ui.checkingBridgeUpdate) return;
  ui.checkingBridgeUpdate = true;
  render();
  try {
    const res = await invoke<UpdateCheckResult>("check_bridge_updates");
    ui.bridgeUpdateResult = res;
    if (res.update_available) {
      ui.showBridgeUpdateModal = true;
    }
    showNotice(res.message);
  } catch (e) {
    showNotice(`检查 Bridge 更新失败: ${String(e)}`);
  } finally {
    ui.checkingBridgeUpdate = false;
    render();
  }
}

async function doCheckAllUpdates() {
  if (ui.checkingCoreUpdate || ui.checkingBridgeUpdate || ui.updatingBridge) return;
  ui.checkingCoreUpdate = true;
  ui.checkingBridgeUpdate = true;
  render();
  try {
    const [bridgeRes, coreRes] = await Promise.allSettled([
      invoke<UpdateCheckResult>("check_bridge_updates"),
      invoke<UpdateCheckResult>("check_updates"),
    ]);

    let bridgeUpd: UpdateCheckResult | null = null;
    let coreUpd: UpdateCheckResult | null = null;
    const errs: string[] = [];

    if (bridgeRes.status === "fulfilled") {
      bridgeUpd = bridgeRes.value;
      ui.bridgeUpdateResult = bridgeUpd;
      if (bridgeUpd.update_available) {
        ui.showBridgeUpdateModal = true;
      }
    } else {
      errs.push("Bridge 检查失败");
    }

    if (coreRes.status === "fulfilled") {
      coreUpd = coreRes.value;
      ui.coreUpdateResult = coreUpd;
    } else {
      errs.push("核心检查失败");
    }

    if (bridgeUpd?.update_available && coreUpd?.update_available) {
      showNotice(`发现新版本：Bridge v${bridgeUpd.latest_version} / Core v${coreUpd.latest_version}`);
    } else if (bridgeUpd?.update_available) {
      showNotice(`发现 Bridge 新版本 v${bridgeUpd.latest_version}`);
    } else if (coreUpd?.update_available) {
      showNotice(`发现 AgentDock 新版本 v${coreUpd.latest_version}`);
    } else if (errs.length > 0) {
      showNotice(errs.join("，"));
    } else {
      showNotice("Bridge 与 AgentDock 均已是最新版本");
    }
  } finally {
    ui.checkingCoreUpdate = false;
    ui.checkingBridgeUpdate = false;
    render();
  }
}

async function doRunBridgeUpdate() {
  const upd = ui.bridgeUpdateResult;
  if (!upd || !upd.download_url || ui.updatingBridge) return;
  ui.updatingBridge = true;
  render();
  try {
    const msg = await invoke<string>("run_bridge_update", {
      downloadUrl: upd.download_url,
      sha256Url: upd.sha256_url || "",
    });
    showNotice(msg);
  } catch (e) {
    ui.updatingBridge = false;
    showNotice(`更新失败: ${String(e)}`);
    render();
  }
}

async function doRunUpdate() {
  if (ui.loading) return;
  ui.loading = true;
  render();
  try {
    const msg = await invoke<string>("run_update");
    showNotice(msg);
    await refreshDashboard(false);
  } catch (e) {
    showNotice(`更新失败: ${String(e)}`);
  } finally {
    ui.loading = false;
    render();
  }
}

async function doOpenExternalUrl(url: string) {
  try {
    await invoke("open_external_url", { url });
  } catch (e) {
    showNotice(`打开链接失败: ${String(e)}`);
  }
}

async function doCreateDesktopShortcut() {
  try {
    const msg = await invoke<string>("create_desktop_shortcut");
    showNotice(msg);
  } catch (e) {
    showNotice(String(e));
  }
}

async function openLogsModal() {
  try {
    ui.logs = await invoke<string[]>("get_logs");
  } catch {
    ui.logs = [];
  }
  ui.showLogs = true;
  render();
  const pre = document.querySelector(".log-pre");
  if (pre) pre.scrollTop = pre.scrollHeight;
}

function getBrowserMode(s: ControlPanelSettings): "managed" | "reuse" | "specified" {
  if (s.browser_cdp_url && s.browser_cdp_url.trim().length > 0) return "specified";
  if (s.browser_reuse_existing_cdp) return "reuse";
  return "managed";
}

function renderStatusBadge(snap: FullSnapshot): string {
  if (snap.core_running && snap.healthy) {
    return `<span class="status-badge good"><span class="dot"></span>正在运行</span>`;
  }
  if (snap.core_running && !snap.healthy) {
    return `<span class="status-badge warn"><span class="dot"></span>运行异常</span>`;
  }
  return `<span class="status-badge dim"><span class="dot"></span>已停止</span>`;
}

function renderWatchdogChip(wd: WatchdogStatus): string {
  if (wd.state === "off") return `<span class="chip dim" id="wd-chip">已关闭</span>`;
  if (wd.state === "suspended") return `<span class="chip dim" id="wd-chip">手动停止·已挂起</span>`;
  if (wd.state === "retrying") return `<span class="chip warn" id="wd-chip">异常·复检中</span>`;
  if (wd.state === "cooldown") return `<span class="chip warn" id="wd-chip">冷却中 · ${fmtSec(ui.countdownSec)}</span>`;
  if (wd.state === "tripped") return `<span class="chip bad" id="wd-chip">连续失败·已熔断</span>`;
  return `<span class="chip" id="wd-chip">运行中 · ${fmtSec(ui.countdownSec)}</span>`;
}

function renderHome(snap: FullSnapshot, wd: WatchdogStatus, pub: PublicCheckResult | null): string {
  const oauthDisplay = snap.oauth_password
    ? ui.showOAuth
      ? snap.oauth_password
      : "••••••••••••••••••••"
    : "未读取到凭据";

  const probeText = ui.probing
    ? "正在探测公网 /healthz ..."
    : pub
    ? pub.message
    : snap.public_origin
    ? "尚未检测，点击右侧测试"
    : "未启用公网隧道";
  const probeClass = ui.probing
    ? "dim"
    : pub
    ? pub.ok
      ? ""
      : "bad"
    : "dim";

  const intervals = [
    { v: 0, l: "关" },
    { v: 1, l: "1分" },
    { v: 2, l: "2分" },
    { v: 5, l: "5分" },
    { v: 10, l: "10分" },
    { v: 30, l: "30分" },
  ];

  return `
    <header class="app-header">
      <div class="brand">
        <button class="brand-icon" id="btn-create-shortcut" title="点击创建桌面快捷方式">
          <img class="brand-icon-img" src="${appIcon}" alt="AgentDock Bridge" />
        </button>
        <div class="brand-text">
          <h1>AgentDock Bridge</h1>
          <small>LOCAL MCP BRIDGE</small>
        </div>
      </div>
      <div class="header-right">
        ${renderStatusBadge(snap)}
        <button class="link-btn" id="btn-open-logs">查看运行日志</button>
      </div>
    </header>

    <main class="home-body">
      <div class="action-grid">
        <button class="act-btn primary" id="btn-start" ${ui.loading || snap.core_running ? "disabled" : ""}>启动</button>
        <button class="act-btn danger" id="btn-stop" ${ui.loading || !snap.core_running ? "disabled" : ""}>停止</button>
        <button class="act-btn" id="btn-restart" ${ui.loading ? "disabled" : ""}>重启</button>
      </div>

      <section class="card">
        <div class="card-head">
          <span class="card-title">连接地址</span>
          <span class="chip">HTTP / MCP</span>
        </div>
        <div class="kv-row">
          <span class="kv-label">本地 MCP</span>
          <input class="mono-input" readonly value="${esc(snap.local_mcp_url)}" />
          <button class="small-btn" id="btn-copy-local">复制</button>
        </div>
        <div class="kv-row">
          <span class="kv-label">公网 MCP</span>
          <input class="mono-input" readonly value="${esc(snap.public_mcp_url || "未配置")}" />
          <button class="small-btn" id="btn-copy-public" ${snap.public_mcp_url ? "" : "disabled"}>复制</button>
        </div>
        <div class="probe-row">
          <span class="kv-label">公网检测</span>
          <span class="probe-text ${probeClass}" title="${esc(probeText)}">${esc(probeText)}</span>
          <button class="small-btn" id="btn-probe" ${ui.probing || !snap.public_origin ? "disabled" : ""}>${ui.probing ? "..." : "测试"}</button>
        </div>
      </section>

      <section class="card">
        <div class="card-head">
          <span class="card-title">访问凭据</span>
          <span class="chip">DPAPI</span>
        </div>
        <div class="kv-row">
          <span class="kv-label">OAuth 密码</span>
          <input class="mono-input" readonly value="${esc(oauthDisplay)}" />
          <button class="small-btn ghost" id="btn-toggle-oauth">${ui.showOAuth ? "隐藏" : "显示"}</button>
          <button class="small-btn" id="btn-copy-oauth" ${snap.oauth_password ? "" : "disabled"}>复制</button>
        </div>
      </section>

      <section class="card">
        <div class="card-head">
          <span class="card-title">自动重启守护</span>
          ${renderWatchdogChip(wd)}
        </div>
        <div class="seg-group">
          ${intervals
            .map(
              (item) =>
                `<button class="seg-btn ${wd.interval_min === item.v ? "active" : ""}" data-wd="${item.v}">${item.l}</button>`
            )
            .join("")}
        </div>
        <div class="wd-meta">
          <span>上次检测 ${esc(wd.last_check_time)} ${esc(wd.last_check_result)}</span>
          <span>累计自愈 ${wd.recovery_count} 次</span>
        </div>
      </section>

      <div class="dual-action-row">
        <button class="dual-btn ${snap.taken_over ? "active" : ""}" id="btn-takeover">
          <span class="dot-ind"></span>
          <span>${snap.taken_over ? "恢复原版" : "接管原版"}</span>
        </button>
        <button class="dual-btn ${snap.launcher_autostart ? "active" : ""}" id="btn-autostart">
          <span class="dot-ind"></span>
          <span>${snap.launcher_autostart ? "取消自启" : "开机自启"}</span>
        </button>
      </div>
    </main>

    <footer class="app-footer">
      <div class="footer-left">
        <button class="adv-btn" id="btn-open-adv">高级设置</button>
        <span class="notice-text ${ui.notice ? "show" : ""}" id="notice-el">${esc(ui.notice)}</span>
      </div>
      <div class="footer-right">
        <button class="ver-stack ver-btn" id="btn-ver-about" title="查看版本与更新">
          <span class="ver-line bridge">bridge:v${esc(snap.bridge_version)}</span>
          <span class="ver-line core">agentdock:v${esc(snap.version)}</span>
        </button>
        <button class="icon-btn" id="btn-check-all-updates" title="检查 Bridge 与 AgentDock 更新" ${ui.checkingCoreUpdate || ui.checkingBridgeUpdate || ui.updatingBridge ? "disabled" : ""}>
          <svg class="${ui.checkingCoreUpdate || ui.checkingBridgeUpdate ? "spin" : ""}" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M21 12a9 9 0 1 1-2.64-6.36"></path>
            <polyline points="21 3 21 9 15 9"></polyline>
          </svg>
        </button>
      </div>
    </footer>
  `;
}

function renderAdvanced(snap: FullSnapshot, s: ControlPanelSettings): string {
  const tabs: { id: AdvTab; label: string }[] = [
    { id: "network", label: "网络" },
    { id: "browser", label: "浏览器" },
    { id: "acp", label: "ACP" },
    { id: "mcp", label: "MCP" },
    { id: "other", label: "其它" },
  ];

  let body = "";
  if (ui.advTab === "network") {
    const bearerDisp = snap.bearer_token
      ? ui.showBearer
        ? snap.bearer_token
        : "••••••••••••••••••••••••"
      : "未读取到令牌";
    body = `
      <section class="card">
        <div class="card-head">
          <span class="card-title">代理</span>
          <span class="chip ${snap.proxy_url ? "" : "dim"}" title="用于更新检查/下载、公网检测及注入 cftunnel/agentdock 环境变量">${snap.proxy_url ? "已启用" : "直连"}</span>
        </div>
        <div class="kv-row">
          <input class="mono-input" id="inp-proxy-url" value="${esc(ui.draftProxyUrl)}" placeholder="http://127.0.0.1:7890（留空直连）" />
          ${
            snap.proxy_url
              ? `<button class="small-btn ghost" id="btn-clear-proxy" ${ui.loading ? "disabled" : ""}>清除</button>`
              : ""
          }
          <button class="small-btn primary-sm" id="btn-save-proxy" ${ui.loading ? "disabled" : ""}>保存</button>
        </div>
      </section>

      <section class="card">
        <div class="card-head"><span class="card-title">核心监听与鉴权</span></div>
        <div class="field-group">
          <label class="field-label">本地监听端口</label>
          <input class="text-input" id="inp-port" type="number" value="${s.port}" />
        </div>
        <div class="field-group">
          <label class="field-label">OAuth Access Token 有效期</label>
          <select class="select-input" id="sel-oauth-ttl">
            <option value="never" ${s.oauth_access_token_ttl === "never" ? "selected" : ""}>永不过期 (never · 推荐)</option>
            <option value="30d" ${s.oauth_access_token_ttl === "30d" ? "selected" : ""}>30 天 (30d)</option>
            <option value="24h" ${s.oauth_access_token_ttl === "24h" ? "selected" : ""}>24 小时 (24h)</option>
            <option value="1h" ${s.oauth_access_token_ttl === "1h" ? "selected" : ""}>默认 1 小时 (1h)</option>
          </select>
        </div>
        <div class="field-group">
          <label class="field-label">Bearer Token (DPAPI)</label>
          <div class="kv-row">
            <input class="mono-input" readonly value="${esc(bearerDisp)}" />
            <button class="small-btn ghost" id="btn-toggle-bearer">${ui.showBearer ? "隐藏" : "显示"}</button>
            <button class="small-btn" id="btn-copy-bearer">复制</button>
          </div>
        </div>
        <button class="save-btn" id="btn-save-net" ${ui.loading ? "disabled" : ""}>保存并重启服务</button>
      </section>

      <section class="card">
        <div class="card-head">
          <span class="card-title">Cloudflare Tunnel 公网隧道</span>
          <span class="chip">${esc(snap.cloudflared_state)}</span>
        </div>
        <div class="field-group">
          <label class="field-label">隧道模式</label>
          <select class="select-input" id="sel-tunnel-mode">
            <option value="none" ${ui.draftTunnelMode === "none" ? "selected" : ""}>关闭 (none)</option>
            <option value="quick" ${ui.draftTunnelMode === "quick" ? "selected" : ""}>临时随机域名 (quick)</option>
            <option value="named" ${ui.draftTunnelMode === "named" ? "selected" : ""}>固定命名隧道 (named)</option>
          </select>
        </div>
        ${
          ui.draftTunnelMode === "named"
            ? `
          <div class="field-group">
            <label class="field-label">公网域名 (https://...)</label>
            <input class="text-input" id="inp-tunnel-url" value="${esc(ui.draftTunnelUrl)}" placeholder="https://agentdock.example.com" />
          </div>
          <div class="field-group">
            <label class="field-label">Tunnel Token（${snap.tunnel_token_stored ? "已加密保存，留空则保持不变" : "未配置"}）</label>
            <input class="text-input" id="inp-tunnel-token" type="password" value="${esc(ui.draftTunnelToken)}" placeholder="粘贴新的 Cloudflare Tunnel Token" />
          </div>
        `
            : ""
        }
        <button class="save-btn" id="btn-save-tunnel" ${ui.loading ? "disabled" : ""}>应用隧道配置</button>
        <div class="btn-row">
          <button class="small-btn ghost" id="btn-cf-install" ${ui.loading ? "disabled" : ""}>安装/更新组件</button>
          <button class="small-btn danger-outline" id="btn-cf-uninstall" ${ui.loading ? "disabled" : ""}>卸载组件</button>
        </div>
      </section>
    `;
  } else if (ui.advTab === "browser") {
    const mode = getBrowserMode(s);
    body = `
      <section class="card">
        <div class="toggle-line">
          <div>
            <b>启用浏览器自动化</b>
            <small>允许 AgentDock 通过 CDP 控制 Chromium 浏览器</small>
          </div>
          <label class="switch">
            <input type="checkbox" id="chk-browser-enabled" ${s.browser_enabled ? "checked" : ""} />
            <span class="slider"></span>
          </label>
        </div>
      </section>

      <section class="card">
        <div class="card-head"><span class="card-title">浏览器连接模式</span></div>
        <div class="radio-card ${mode === "managed" ? "selected" : ""}" data-bmode="managed">
          <b>隔离浏览器 (managed)</b>
          <small>由 AgentDock 独立启动并管理专属浏览器实例</small>
        </div>
        <div class="radio-card ${mode === "reuse" ? "selected" : ""}" data-bmode="reuse">
          <b>复用本机浏览器 (reuse)</b>
          <small>自动连接本机已开启远程调试的浏览器会话</small>
        </div>
        <div class="radio-card ${mode === "specified" ? "selected" : ""}" data-bmode="specified">
          <b>指定 CDP 地址 (specified)</b>
          <small>手动填写远程或自定义调试端口地址</small>
        </div>
        ${
          mode === "specified"
            ? `
          <div class="field-group" style="margin-top:10px">
            <label class="field-label">CDP 地址</label>
            <input class="text-input" id="inp-cdp-url" value="${esc(s.browser_cdp_url)}" placeholder="http://127.0.0.1:9222" />
          </div>
        `
            : ""
        }
        <button class="save-btn" id="btn-save-browser" ${ui.loading ? "disabled" : ""}>保存并重启服务</button>
      </section>
    `;
  } else if (ui.advTab === "acp") {
    const enabledProfiles = s.acp_profiles.filter((p) => p.enabled);
    body = `
      <section class="card">
        <div class="toggle-line">
          <div>
            <b>启用 Coding Agent (ACP)</b>
            <small>通过本地代码代理执行编程与终端协作任务</small>
          </div>
          <label class="switch">
            <input type="checkbox" id="chk-acp-enabled" ${s.acp_enabled ? "checked" : ""} />
            <span class="slider"></span>
          </label>
        </div>
      </section>

      <section class="card">
        <div class="card-head">
          <span class="card-title">可用代理列表</span>
          <button class="small-btn" id="btn-open-add-acp">+ 自定义</button>
        </div>
        ${
          enabledProfiles.length > 0
            ? `
          <div class="field-group">
            <label class="field-label">默认代理</label>
            <select class="select-input" id="sel-acp-default">
              ${enabledProfiles
                .map(
                  (p) =>
                    `<option value="${esc(p.id)}" ${p.id === s.acp_default_profile ? "selected" : ""}>${esc(p.display_name || p.id)}</option>`
                )
                .join("")}
            </select>
          </div>
        `
            : ""
        }
        <div>
          ${s.acp_profiles
            .map(
              (p) => `
            <div class="profile-item">
              <label class="profile-left">
                <input type="checkbox" class="acp-chk" data-pid="${esc(p.id)}" ${p.enabled ? "checked" : ""} />
                <span>${esc(p.display_name || p.id)}</span>
              </label>
              ${
                p.kind === "custom"
                  ? `<button class="small-btn danger-outline del-acp" data-pid="${esc(p.id)}">删除</button>`
                  : `<span class="chip dim">${esc(p.kind)}</span>`
              }
            </div>
          `
            )
            .join("")}
        </div>
        <button class="save-btn" id="btn-save-acp" ${ui.loading ? "disabled" : ""}>保存并重启服务</button>
      </section>
    `;
  } else if (ui.advTab === "mcp") {
    const m = s.mcp_apps_mode || "full";
    body = `
      <section class="card">
        <div class="card-head"><span class="card-title">MCP Apps 暴露模式</span></div>
        <div class="radio-card ${m === "full" ? "selected" : ""}" data-mcpmode="full">
          <b>完整模式 (full)</b>
          <small>暴露全部内置工具与交互式应用能力（推荐）</small>
        </div>
        <div class="radio-card ${m === "compact" ? "selected" : ""}" data-mcpmode="compact">
          <b>精简模式 (compact)</b>
          <small>仅暴露核心精简工具集，降低上下文占用</small>
        </div>
        <div class="radio-card ${m === "off" ? "selected" : ""}" data-mcpmode="off">
          <b>关闭 (off)</b>
          <small>禁用 MCP Apps 扩展输出</small>
        </div>
        <button class="save-btn" id="btn-save-mcp" ${ui.loading ? "disabled" : ""}>保存并重启服务</button>
      </section>
    `;
  } else {
    const isElevated = snap.privilege_mode === "elevated";
    const coreUpd = ui.coreUpdateResult;
    const bridgeUpd = ui.bridgeUpdateResult;
    body = `
      <section class="card">
        <div class="card-head">
          <span class="card-title">系统、日志与权限</span>
          <span class="chip">${isElevated ? "管理员提权" : "标准用户"}</span>
        </div>
        <div class="toggle-line" style="margin-bottom:8px;padding-bottom:8px;border-bottom:1px dashed #e5efec;">
          <div>
            <b>管理员提权运行核心</b>
            <small>通过计划任务提权运行，切换时会弹出一次 UAC 确认</small>
          </div>
          <label class="switch">
            <input type="checkbox" id="chk-privilege-elevated" ${isElevated ? "checked" : ""} ${ui.loading ? "disabled" : ""} />
            <span class="slider"></span>
          </label>
        </div>
        <div class="field-group">
          <label class="field-label">核心日志级别</label>
          <select class="select-input" id="sel-log-level">
            <option value="debug" ${s.log_level === "debug" ? "selected" : ""}>debug</option>
            <option value="info" ${s.log_level === "info" ? "selected" : ""}>info</option>
            <option value="warn" ${s.log_level === "warn" ? "selected" : ""}>warn</option>
            <option value="error" ${s.log_level === "error" ? "selected" : ""}>error</option>
          </select>
        </div>
        <button class="save-btn" id="btn-save-log" ${ui.loading ? "disabled" : ""}>保存日志级别</button>
        <div class="btn-row">
          <button class="small-btn ghost" id="btn-open-logs-dir">打开日志目录</button>
          <button class="small-btn ghost" id="btn-open-cfg-dir">打开配置目录</button>
        </div>
      </section>

      <section class="card">
        <div class="card-head">
          <span class="card-title">版本与更新</span>
        </div>
        <div class="upd-row">
          <div class="upd-info">
            <div class="upd-top">
              <b>AgentDock</b>
              <span class="chip">v${esc(snap.version)}</span>
            </div>
            ${
              ui.checkingCoreUpdate || coreUpd
                ? `<small class="upd-status ${coreUpd?.update_available ? "accent" : ""}">${esc(ui.checkingCoreUpdate ? "正在检查..." : coreUpd!.message)}</small>`
                : ""
            }
          </div>
          <div class="upd-acts">
            ${
              coreUpd && coreUpd.update_available
                ? coreUpd.can_auto_update
                  ? `<button class="small-btn primary-sm" id="btn-run-update" ${ui.loading ? "disabled" : ""}>更新</button>`
                  : `<button class="small-btn ghost" id="btn-open-core-release">下载</button>`
                : ""
            }
            <button class="small-btn" id="btn-check-core-update" ${ui.checkingCoreUpdate || ui.loading ? "disabled" : ""}>${ui.checkingCoreUpdate ? "..." : "检查"}</button>
          </div>
        </div>
        <div class="upd-row">
          <div class="upd-info">
            <div class="upd-top">
              <b>Bridge</b>
              <span class="chip">v${esc(snap.bridge_version)}</span>
            </div>
            ${
              ui.checkingBridgeUpdate || bridgeUpd
                ? `<small class="upd-status ${bridgeUpd?.update_available ? "accent" : ""}">${esc(ui.checkingBridgeUpdate ? "正在检查..." : bridgeUpd!.message)}</small>`
                : ""
            }
          </div>
          <div class="upd-acts">
            ${
              bridgeUpd && bridgeUpd.update_available
                ? bridgeUpd.can_auto_update
                  ? `<button class="small-btn primary-sm" id="btn-open-bridge-modal" ${ui.updatingBridge ? "disabled" : ""}>更新</button>`
                  : bridgeUpd.release_url
                  ? `<button class="small-btn ghost" id="btn-open-bridge-release">下载</button>`
                  : ""
                : ""
            }
            <button class="small-btn" id="btn-check-bridge-update" ${ui.checkingBridgeUpdate || ui.loading || ui.updatingBridge ? "disabled" : ""}>${ui.checkingBridgeUpdate ? "..." : "检查"}</button>
          </div>
        </div>
      </section>

      <section class="card">
        <div class="card-head">
          <span class="card-title">Nexus 配对</span>
          <span class="chip ${snap.nexus.paired ? "" : "dim"}">${snap.nexus.paired ? (snap.nexus.connected ? "已连接" : "已配对") : "未配对"}</span>
        </div>
        ${
          snap.nexus.paired
            ? `
          <div class="field-group">
            <label class="field-label">当前端点</label>
            <input class="mono-input" readonly value="${esc(snap.nexus.endpoint || "已绑定")}" style="width:100%" />
          </div>
          <button class="small-btn danger-outline" id="btn-unpair-nexus" style="width:100%" ${ui.loading ? "disabled" : ""}>断开 Nexus 配对</button>
        `
            : `
          <div class="field-group">
            <label class="field-label">Nexus 服务地址</label>
            <input class="text-input" id="inp-nexus-ep" value="${esc(ui.nexusEndpoint)}" placeholder="https://nexus.example.com" />
          </div>
          <div class="field-group">
            <label class="field-label">配对码</label>
            <input class="text-input" id="inp-nexus-code" value="${esc(ui.nexusCode)}" placeholder="输入 6 位配对码" />
          </div>
          <button class="save-btn" id="btn-pair-nexus" ${ui.loading ? "disabled" : ""}>执行配对并重启</button>
        `
        }
      </section>

      <section class="card">
        <div class="card-head">
          <span class="card-title">关于与看门狗策略</span>
          <span class="chip dim">bridge:v${esc(snap.bridge_version)}</span>
        </div>
        <ul class="info-list">
          <li><b>二次复检防抖</b>：首次检测失败后 10 秒复检，连续 2 次失败才重启。</li>
          <li><b>60 秒冷却期</b>：自愈重启后冷却 60 秒，避免重复拉起。</li>
          <li><b>连续 3 次熔断</b>：连续 3 次自愈仍异常时自动挂起并标红提示。</li>
          <li><b>低开销托盘</b>：关闭窗口即销毁 WebView，后台仅留 Rust 托盘与守护线程。</li>
        </ul>
      </section>
    `;
  }

  return `
    <div class="adv-view">
      <div class="adv-topbar">
        <button class="back-btn" id="btn-back-home">← 返回首页</button>
        <span class="adv-title">高级设置</span>
        <span style="width:74px"></span>
      </div>
      <div class="adv-tabs">
        ${tabs
          .map(
            (t) =>
              `<button class="adv-tab ${ui.advTab === t.id ? "active" : ""}" data-tab="${t.id}">${t.label}</button>`
          )
          .join("")}
      </div>
      <div class="adv-scroll">${body}</div>
      <footer class="app-footer">
        <div class="footer-left">
          <span class="notice-text ${ui.notice ? "show" : ""}" id="notice-el">${esc(ui.notice)}</span>
        </div>
        <div class="footer-right">
          <div class="ver-stack">
            <span class="ver-line bridge">bridge:v${esc(snap.bridge_version)}</span>
            <span class="ver-line core">agentdock:v${esc(snap.version)}</span>
          </div>
          <button class="icon-btn" id="btn-check-all-updates" title="检查 Bridge 与 AgentDock 更新" ${ui.checkingCoreUpdate || ui.checkingBridgeUpdate || ui.updatingBridge ? "disabled" : ""}>
            <svg class="${ui.checkingCoreUpdate || ui.checkingBridgeUpdate ? "spin" : ""}" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
              <path d="M21 12a9 9 0 1 1-2.64-6.36"></path>
              <polyline points="21 3 21 9 15 9"></polyline>
            </svg>
          </button>
        </div>
      </footer>
    </div>
  `;
}

function renderModals(): string {
  let html = "";
  if (ui.showLogs) {
    const content = ui.logs.length > 0 ? ui.logs.join("\n") : "暂无运行日志";
    html += `
      <div class="modal-mask" id="modal-logs-mask">
        <div class="modal-box log-modal">
          <div class="modal-head">
            <b>Bridge 运行日志</b>
            <div class="modal-actions">
              <button class="small-btn" id="btn-copy-logs">复制</button>
              <button class="small-btn ghost" id="btn-clear-logs">清空</button>
              <button class="small-btn ghost" id="btn-close-logs">关闭</button>
            </div>
          </div>
          <pre class="log-pre">${esc(content)}</pre>
        </div>
      </div>
    `;
  }
  if (ui.showAddAcp) {
    html += `
      <div class="modal-mask" id="modal-acp-mask">
        <div class="modal-box">
          <div class="modal-head">
            <b>添加自定义 Coding Agent</b>
            <button class="small-btn ghost" id="btn-close-add-acp">取消</button>
          </div>
          <div class="modal-body">
            <div class="field-group">
              <label class="field-label">显示名称</label>
              <input class="text-input" id="inp-acp-name" placeholder="例如 MyAgent" />
            </div>
            <div class="field-group">
              <label class="field-label">启动命令</label>
              <input class="text-input" id="inp-acp-cmd" placeholder="例如 npx 或可执行文件路径" />
            </div>
            <div class="field-group">
              <label class="field-label">参数（每行一个）</label>
              <textarea class="textarea-input" id="inp-acp-args" placeholder="--stdio"></textarea>
            </div>
            <button class="save-btn" id="btn-confirm-add-acp">添加到列表</button>
          </div>
        </div>
      </div>
    `;
  }
  if (ui.showBridgeUpdateModal && ui.bridgeUpdateResult) {
    const u = ui.bridgeUpdateResult;
    html += `
      <div class="modal-mask" id="modal-bridge-update-mask">
        <div class="modal-box">
          <div class="modal-head">
            <b>发现 AgentDock Bridge 新版本</b>
            <button class="small-btn ghost" id="btn-close-bridge-modal" ${ui.updatingBridge ? "disabled" : ""}>取消</button>
          </div>
          <div class="modal-body">
            <div class="update-modal-ver">
              <span class="chip dim">当前 v${esc(u.current_version)}</span>
              <span class="arrow">→</span>
              <span class="chip">最新 v${esc(u.latest_version)}</span>
            </div>
            <p class="update-modal-desc">
              ${
                u.can_auto_update
                  ? "点击立即下载后，程序将自动下载新版绿色单文件并校验完整性，随后替换当前可执行文件并自动重启。"
                  : "当前版本未附带直链安装包，请前往 GitHub Release 页面手动下载。"
              }
            </p>
            ${
              u.release_notes
                ? `<pre class="release-notes">${esc(u.release_notes)}</pre>`
                : ""
            }
            ${
              u.can_auto_update
                ? `<button class="save-btn" id="btn-confirm-bridge-update" ${ui.updatingBridge ? "disabled" : ""}>${ui.updatingBridge ? "正在下载并校验更新..." : "立即下载并覆盖重启"}</button>`
                : ""
            }
            <div class="btn-row">
              ${
                u.release_url
                  ? `<button class="small-btn ghost" id="btn-modal-bridge-release" ${ui.updatingBridge ? "disabled" : ""}>打开 Release 页</button>`
                  : ""
              }
              <button class="small-btn ghost" id="btn-later-bridge-modal" ${ui.updatingBridge ? "disabled" : ""}>稍后再说</button>
            </div>
          </div>
        </div>
      </div>
    `;
  }
  return html;
}

function bindEvents() {
  document.getElementById("btn-create-shortcut")?.addEventListener("click", doCreateDesktopShortcut);
  document.getElementById("btn-start")?.addEventListener("click", () => doServiceAction("start"));
  document.getElementById("btn-stop")?.addEventListener("click", () => doServiceAction("stop"));
  document.getElementById("btn-restart")?.addEventListener("click", () => doServiceAction("restart"));
  document.getElementById("btn-copy-local")?.addEventListener("click", () =>
    copyText(ui.dashboard?.snapshot.local_mcp_url || "", "本地 MCP 地址")
  );
  document.getElementById("btn-copy-public")?.addEventListener("click", () =>
    copyText(ui.dashboard?.snapshot.public_mcp_url || "", "公网 MCP 地址")
  );
  document.getElementById("btn-probe")?.addEventListener("click", doTestPublic);
  document.getElementById("btn-toggle-oauth")?.addEventListener("click", () => {
    ui.showOAuth = !ui.showOAuth;
    render();
  });
  document.getElementById("btn-copy-oauth")?.addEventListener("click", () =>
    copyText(ui.dashboard?.snapshot.oauth_password || "", "OAuth 密码")
  );
  document.querySelectorAll<HTMLButtonElement>("[data-wd]").forEach((btn) => {
    btn.addEventListener("click", () => doSetWatchdog(Number(btn.dataset.wd)));
  });
  document.getElementById("btn-takeover")?.addEventListener("click", doToggleTakeover);
  document.getElementById("btn-autostart")?.addEventListener("click", doToggleAutostart);
  document.getElementById("btn-open-adv")?.addEventListener("click", () => {
    ui.view = "advanced";
    render();
  });
  document.getElementById("btn-ver-about")?.addEventListener("click", () => {
    ui.view = "advanced";
    ui.advTab = "other";
    render();
  });
  document.getElementById("btn-check-all-updates")?.addEventListener("click", doCheckAllUpdates);
  document.getElementById("btn-open-logs")?.addEventListener("click", openLogsModal);

  // Advanced navigation
  document.getElementById("btn-back-home")?.addEventListener("click", () => {
    ui.view = "home";
    render();
  });
  document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      ui.advTab = btn.dataset.tab as AdvTab;
      render();
    });
  });

  // Network tab
  document.getElementById("inp-proxy-url")?.addEventListener("input", (e) => {
    ui.draftProxyUrl = (e.target as HTMLInputElement).value;
  });
  document.getElementById("btn-save-proxy")?.addEventListener("click", () => doSaveProxy());
  document.getElementById("btn-clear-proxy")?.addEventListener("click", () => doSaveProxy(""));
  document.getElementById("inp-port")?.addEventListener("input", (e) => {
    if (ui.draftSettings) ui.draftSettings.port = Number((e.target as HTMLInputElement).value) || 8765;
  });
  document.getElementById("sel-oauth-ttl")?.addEventListener("change", (e) => {
    if (ui.draftSettings) ui.draftSettings.oauth_access_token_ttl = (e.target as HTMLSelectElement).value;
  });
  document.getElementById("btn-toggle-bearer")?.addEventListener("click", () => {
    ui.showBearer = !ui.showBearer;
    render();
  });
  document.getElementById("btn-copy-bearer")?.addEventListener("click", () =>
    copyText(ui.dashboard?.snapshot.bearer_token || "", "Bearer Token")
  );
  document.getElementById("btn-save-net")?.addEventListener("click", () => doSaveSettings(true));
  document.getElementById("sel-tunnel-mode")?.addEventListener("change", (e) => {
    ui.draftTunnelMode = (e.target as HTMLSelectElement).value;
    render();
  });
  document.getElementById("inp-tunnel-url")?.addEventListener("input", (e) => {
    ui.draftTunnelUrl = (e.target as HTMLInputElement).value;
  });
  document.getElementById("inp-tunnel-token")?.addEventListener("input", (e) => {
    ui.draftTunnelToken = (e.target as HTMLInputElement).value;
  });
  document.getElementById("btn-save-tunnel")?.addEventListener("click", doSaveTunnel);
  document.getElementById("btn-cf-install")?.addEventListener("click", () => doComponentAction("install"));
  document.getElementById("btn-cf-uninstall")?.addEventListener("click", () => doComponentAction("uninstall"));

  // Browser tab
  document.getElementById("chk-browser-enabled")?.addEventListener("change", (e) => {
    if (ui.draftSettings) ui.draftSettings.browser_enabled = (e.target as HTMLInputElement).checked;
  });
  document.querySelectorAll<HTMLElement>("[data-bmode]").forEach((el) => {
    el.addEventListener("click", () => {
      if (!ui.draftSettings) return;
      const m = el.dataset.bmode;
      if (m === "managed") {
        ui.draftSettings.browser_reuse_existing_cdp = false;
        ui.draftSettings.browser_cdp_url = "";
      } else if (m === "reuse") {
        ui.draftSettings.browser_reuse_existing_cdp = true;
        ui.draftSettings.browser_cdp_url = "";
      } else {
        ui.draftSettings.browser_reuse_existing_cdp = false;
        if (!ui.draftSettings.browser_cdp_url) {
          ui.draftSettings.browser_cdp_url = "http://127.0.0.1:9222";
        }
      }
      render();
    });
  });
  document.getElementById("inp-cdp-url")?.addEventListener("input", (e) => {
    if (ui.draftSettings) ui.draftSettings.browser_cdp_url = (e.target as HTMLInputElement).value;
  });
  document.getElementById("btn-save-browser")?.addEventListener("click", () => doSaveSettings(true));

  // ACP tab
  document.getElementById("chk-acp-enabled")?.addEventListener("change", (e) => {
    if (ui.draftSettings) ui.draftSettings.acp_enabled = (e.target as HTMLInputElement).checked;
  });
  document.getElementById("sel-acp-default")?.addEventListener("change", (e) => {
    if (ui.draftSettings) ui.draftSettings.acp_default_profile = (e.target as HTMLSelectElement).value;
  });
  document.querySelectorAll<HTMLInputElement>(".acp-chk").forEach((chk) => {
    chk.addEventListener("change", () => {
      const p = ui.draftSettings?.acp_profiles.find((x) => x.id === chk.dataset.pid);
      if (p) p.enabled = chk.checked;
      render();
    });
  });
  document.querySelectorAll<HTMLButtonElement>(".del-acp").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (!ui.draftSettings) return;
      ui.draftSettings.acp_profiles = ui.draftSettings.acp_profiles.filter((x) => x.id !== btn.dataset.pid);
      render();
    });
  });
  document.getElementById("btn-open-add-acp")?.addEventListener("click", () => {
    ui.showAddAcp = true;
    render();
  });
  document.getElementById("btn-save-acp")?.addEventListener("click", () => doSaveSettings(true));

  // MCP tab
  document.querySelectorAll<HTMLElement>("[data-mcpmode]").forEach((el) => {
    el.addEventListener("click", () => {
      if (ui.draftSettings && el.dataset.mcpmode) {
        ui.draftSettings.mcp_apps_mode = el.dataset.mcpmode;
        render();
      }
    });
  });
  document.getElementById("btn-save-mcp")?.addEventListener("click", () => doSaveSettings(true));

  // Other tab
  document.getElementById("chk-privilege-elevated")?.addEventListener("change", (e) => {
    const elevated = (e.target as HTMLInputElement).checked;
    doTogglePrivilege(elevated);
  });
  document.getElementById("btn-check-core-update")?.addEventListener("click", doCheckCoreUpdates);
  document.getElementById("btn-run-update")?.addEventListener("click", doRunUpdate);
  document.getElementById("btn-open-core-release")?.addEventListener("click", () => {
    if (ui.coreUpdateResult?.release_url) {
      doOpenExternalUrl(ui.coreUpdateResult.release_url);
    }
  });
  document.getElementById("btn-check-bridge-update")?.addEventListener("click", doCheckBridgeUpdates);
  document.getElementById("btn-open-bridge-modal")?.addEventListener("click", () => {
    ui.showBridgeUpdateModal = true;
    render();
  });
  document.getElementById("btn-open-bridge-release")?.addEventListener("click", () => {
    if (ui.bridgeUpdateResult?.release_url) {
      doOpenExternalUrl(ui.bridgeUpdateResult.release_url);
    }
  });
  document.getElementById("sel-log-level")?.addEventListener("change", (e) => {
    if (ui.draftSettings) ui.draftSettings.log_level = (e.target as HTMLSelectElement).value;
  });
  document.getElementById("btn-save-log")?.addEventListener("click", () => doSaveSettings(true));
  document.getElementById("btn-open-logs-dir")?.addEventListener("click", () =>
    invoke("open_dir", { kind: "logs" }).catch((e) => showNotice(String(e)))
  );
  document.getElementById("btn-open-cfg-dir")?.addEventListener("click", () =>
    invoke("open_dir", { kind: "config" }).catch((e) => showNotice(String(e)))
  );
  document.getElementById("inp-nexus-ep")?.addEventListener("input", (e) => {
    ui.nexusEndpoint = (e.target as HTMLInputElement).value;
  });
  document.getElementById("inp-nexus-code")?.addEventListener("input", (e) => {
    ui.nexusCode = (e.target as HTMLInputElement).value;
  });
  document.getElementById("btn-pair-nexus")?.addEventListener("click", doPairNexus);
  document.getElementById("btn-unpair-nexus")?.addEventListener("click", doUnpairNexus);

  // Modals
  document.getElementById("modal-logs-mask")?.addEventListener("click", (e) => {
    if ((e.target as HTMLElement).id === "modal-logs-mask") {
      ui.showLogs = false;
      render();
    }
  });
  document.getElementById("modal-acp-mask")?.addEventListener("click", (e) => {
    if ((e.target as HTMLElement).id === "modal-acp-mask") {
      ui.showAddAcp = false;
      render();
    }
  });
  document.getElementById("modal-bridge-update-mask")?.addEventListener("click", (e) => {
    if ((e.target as HTMLElement).id === "modal-bridge-update-mask" && !ui.updatingBridge) {
      ui.showBridgeUpdateModal = false;
      render();
    }
  });
  document.getElementById("btn-close-bridge-modal")?.addEventListener("click", () => {
    if (!ui.updatingBridge) {
      ui.showBridgeUpdateModal = false;
      render();
    }
  });
  document.getElementById("btn-later-bridge-modal")?.addEventListener("click", () => {
    if (!ui.updatingBridge) {
      ui.showBridgeUpdateModal = false;
      render();
    }
  });
  document.getElementById("btn-modal-bridge-release")?.addEventListener("click", () => {
    if (ui.bridgeUpdateResult?.release_url) {
      doOpenExternalUrl(ui.bridgeUpdateResult.release_url);
    }
  });
  document.getElementById("btn-confirm-bridge-update")?.addEventListener("click", doRunBridgeUpdate);
  document.getElementById("btn-close-logs")?.addEventListener("click", () => {
    ui.showLogs = false;
    render();
  });
  document.getElementById("btn-copy-logs")?.addEventListener("click", () =>
    copyText(ui.logs.join("\n"), "运行日志")
  );
  document.getElementById("btn-clear-logs")?.addEventListener("click", async () => {
    await invoke("clear_logs").catch(() => {});
    ui.logs = [];
    render();
  });
  document.getElementById("btn-close-add-acp")?.addEventListener("click", () => {
    ui.showAddAcp = false;
    render();
  });
  document.getElementById("btn-confirm-add-acp")?.addEventListener("click", () => {
    const name = (document.getElementById("inp-acp-name") as HTMLInputElement)?.value.trim();
    const cmd = (document.getElementById("inp-acp-cmd") as HTMLInputElement)?.value.trim();
    const argsRaw = (document.getElementById("inp-acp-args") as HTMLTextAreaElement)?.value || "";
    if (!name || !cmd) {
      showNotice("请填写名称和启动命令");
      return;
    }
    const id = name.toLowerCase().replace(/[^a-z0-9_-]+/g, "-") || `custom-${Date.now()}`;
    ui.draftSettings?.acp_profiles.push({
      id,
      display_name: name,
      kind: "custom",
      command: cmd,
      args: argsRaw
        .split(/\r?\n/)
        .map((x) => x.trim())
        .filter(Boolean),
      enabled: true,
    });
    ui.showAddAcp = false;
    render();
  });
}

let lastRenderedView: "home" | "advanced" | null = null;
let lastRenderedAdvTab: AdvTab | null = null;

function render() {
  const root = document.getElementById("app");
  if (!root) return;
  if (!ui.dashboard || !ui.draftSettings) {
    root.innerHTML = `<div style="display:grid;place-items:center;height:100vh;color:#758e90;font-size:12px;">正在加载 AgentDock Bridge 状态...</div>`;
    return;
  }

  const prevAdvScroll =
    ui.view === "advanced" &&
    lastRenderedView === "advanced" &&
    lastRenderedAdvTab === ui.advTab
      ? root.querySelector<HTMLElement>(".adv-scroll")?.scrollTop ?? 0
      : 0;
  const prevLogScroll = ui.showLogs
    ? root.querySelector<HTMLElement>(".log-pre")?.scrollTop ?? null
    : null;

  const content =
    ui.view === "home"
      ? renderHome(ui.dashboard.snapshot, ui.dashboard.watchdog, ui.dashboard.public_check)
      : renderAdvanced(ui.dashboard.snapshot, ui.draftSettings);
  root.innerHTML = content + renderModals();
  lastRenderedView = ui.view;
  lastRenderedAdvTab = ui.advTab;

  if (prevAdvScroll > 0) {
    const advEl = root.querySelector<HTMLElement>(".adv-scroll");
    if (advEl) advEl.scrollTop = prevAdvScroll;
  }
  if (prevLogScroll !== null) {
    const logEl = root.querySelector<HTMLElement>(".log-pre");
    if (logEl) logEl.scrollTop = prevLogScroll;
  }

  bindEvents();
}

async function bootstrap() {
  render();
  await refreshDashboard(true);
  await listen("watchdog-updated", () => {
    refreshDashboard(false);
  });

  // Escape key closes open modal
  window.addEventListener("keydown", (e) => {
    if (
      e.key === "Escape" &&
      (ui.showLogs || ui.showAddAcp || (ui.showBridgeUpdateModal && !ui.updatingBridge))
    ) {
      ui.showLogs = false;
      ui.showAddAcp = false;
      if (!ui.updatingBridge) ui.showBridgeUpdateModal = false;
      render();
    }
  });

  // Smooth local countdown tick (patch only #wd-chip to avoid DOM flicker)
  window.setInterval(() => {
    const wd = ui.dashboard?.watchdog;
    if (wd && (wd.state === "running" || wd.state === "cooldown") && ui.countdownSec > 0) {
      ui.countdownSec -= 1;
      const chip = document.getElementById("wd-chip");
      if (chip) {
        chip.textContent =
          wd.state === "cooldown"
            ? `冷却中 · ${fmtSec(ui.countdownSec)}`
            : `运行中 · ${fmtSec(ui.countdownSec)}`;
      }
    }
  }, 1000);
}

bootstrap();
