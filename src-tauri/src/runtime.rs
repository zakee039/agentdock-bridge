use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

use crate::dpapi;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const LAUNCHER_RUN_NAME: &str = "AgentDockBridge";
const LEGACY_LAUNCHER_RUN_NAME: &str = "AgentDockLauncher";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RuntimeManifest {
    pub agentdock_home: String,
    pub install_root: String,
    pub agentdock_binary: String,
    pub tray_binary: String,
    pub local_mcp_url: String,
    pub public_mcp_url: String,
    pub public_url: String,
    pub port: u16,
    pub privilege_mode: String,
    pub agentdock_task_name: String,
    pub startup_value_name: String,
    pub tray_startup_value_name: String,
    pub tunnel_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AcpProfileSettings {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub display_name: String,
    pub kind: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlPanelSettings {
    pub port: u16,
    pub log_level: String,
    pub oauth_access_token_ttl: String,
    pub mcp_apps_mode: String,
    pub browser_enabled: bool,
    pub browser_cdp_url: String,
    pub browser_reuse_existing_cdp: bool,
    pub acp_enabled: bool,
    pub acp_profiles: Vec<AcpProfileSettings>,
    pub acp_default_profile: String,
}

impl Default for ControlPanelSettings {
    fn default() -> Self {
        Self {
            port: 8765,
            log_level: "info".into(),
            oauth_access_token_ttl: "never".into(),
            mcp_apps_mode: "full".into(),
            browser_enabled: true,
            browser_cdp_url: String::new(),
            browser_reuse_existing_cdp: false,
            acp_enabled: false,
            acp_profiles: vec![
                AcpProfileSettings {
                    id: "codex".into(),
                    display_name: "Codex".into(),
                    kind: "codex".into(),
                    command: String::new(),
                    args: vec![],
                    enabled: false,
                },
                AcpProfileSettings {
                    id: "claude".into(),
                    display_name: "Claude".into(),
                    kind: "claude".into(),
                    command: String::new(),
                    args: vec![],
                    enabled: false,
                },
                AcpProfileSettings {
                    id: "grok".into(),
                    display_name: "Grok Build".into(),
                    kind: "grok".into(),
                    command: String::new(),
                    args: vec![],
                    enabled: false,
                },
            ],
            acp_default_profile: "codex".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NativeServiceStatus {
    pub running: bool,
    pub healthy: bool,
    pub startup_enabled: bool,
    pub nexus_connected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NativeTunnelStatus {
    pub mode: String,
    pub running: bool,
    pub ready: bool,
    pub public_url: String,
    pub dependency_state: String,
    pub component_version: String,
    pub connection_state: String,
    pub ready_connections: i32,
    pub recovery_count: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NexusStatus {
    pub paired: bool,
    pub connected: bool,
    pub endpoint: String,
    pub device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicCheckResult {
    pub ok: bool,
    pub status_code: Option<u16>,
    pub latency_ms: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub can_auto_update: bool,
    pub release_url: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullSnapshot {
    pub runtime_root: String,
    pub version: String,
    pub bridge_version: String,
    pub core_running: bool,
    pub healthy: bool,
    pub local_mcp_url: String,
    pub public_origin: String,
    pub public_mcp_url: String,
    pub saved_named_origin: String,
    pub tunnel_mode: String,
    pub tunnel_running: bool,
    pub tunnel_token_stored: bool,
    pub cloudflared_state: String,
    pub cloudflared_version: String,
    pub oauth_password: String,
    pub bearer_token: String,
    pub privilege_mode: String,
    pub core_startup_enabled: bool,
    pub tray_startup_enabled: bool,
    pub launcher_autostart: bool,
    pub taken_over: bool,
    pub settings: ControlPanelSettings,
    pub nexus: NexusStatus,
}

pub fn resolve_runtime_root() -> PathBuf {
    if let Ok(p) = std::env::var("AGENTDOCK_RUNTIME_DIR") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(local_app_data).join("AgentDock");
        if candidate.join("runtime.json").is_file() || candidate.is_dir() {
            return candidate;
        }
    }
    PathBuf::from(".")
}

pub fn resolve_agentdock_home(manifest: &RuntimeManifest) -> PathBuf {
    let configured = manifest.agentdock_home.trim();
    if !configured.is_empty() {
        return PathBuf::from(configured);
    }
    if let Ok(env_home) = std::env::var("AGENTDOCK_HOME") {
        if !env_home.trim().is_empty() {
            return PathBuf::from(env_home.trim());
        }
    }
    let user_profile = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    PathBuf::from(user_profile).join(".agentdock")
}

pub fn read_manifest(root: &Path) -> RuntimeManifest {
    let path = root.join("runtime.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<RuntimeManifest>(&s).ok())
        .unwrap_or_default()
}

pub fn resolve_binary(root: &Path, manifest: &RuntimeManifest) -> PathBuf {
    if !manifest.agentdock_binary.trim().is_empty() {
        let p = PathBuf::from(manifest.agentdock_binary.trim());
        if p.is_file() {
            return p;
        }
    }
    let fallback = root.join("bin").join("agentdock.exe");
    if fallback.is_file() {
        return fallback;
    }
    PathBuf::from("agentdock.exe")
}

pub fn run_cli(binary: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(binary)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法执行 {}: {}", binary.display(), e))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let msg = if !stderr.is_empty() {
            stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(&stderr).to_string()
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("命令退出码 {:?}", output.status.code())
        };
        Err(msg)
    }
}

pub fn read_service_status(root: &Path, binary: &Path) -> NativeServiceStatus {
    let root_str = root.to_string_lossy().to_string();
    run_cli(binary, &["service", "status", "--runtime-root", &root_str])
        .ok()
        .and_then(|out| serde_json::from_str::<NativeServiceStatus>(&out).ok())
        .unwrap_or_default()
}

pub fn read_version(binary: &Path) -> String {
    run_cli(binary, &["version", "--json"])
        .ok()
        .and_then(|out| serde_json::from_str::<Value>(&out).ok())
        .and_then(|v| v["version"].as_str().map(str::to_string))
        .unwrap_or_else(|| "0.8.2".into())
}

pub fn read_tunnel_status(root: &Path, binary: &Path) -> NativeTunnelStatus {
    let root_str = root.to_string_lossy().to_string();
    run_cli(binary, &["tunnel", "status", "--runtime-root", &root_str])
        .ok()
        .and_then(|out| serde_json::from_str::<NativeTunnelStatus>(&out).ok())
        .unwrap_or_default()
}

pub fn read_settings(root: &Path, manifest: &RuntimeManifest) -> ControlPanelSettings {
    let path = root.join("control-panel-settings.json");
    let mut settings = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<ControlPanelSettings>(&s).ok())
        .unwrap_or_default();

    if settings.port == 0 {
        settings.port = if manifest.port > 0 { manifest.port } else { 8765 };
    }
    if settings.log_level.trim().is_empty() {
        settings.log_level = "info".into();
    }
    if settings.mcp_apps_mode.trim().is_empty() {
        settings.mcp_apps_mode = "full".into();
    }
    // Ensure built-in ACP profiles exist
    for (id, name) in [("codex", "Codex"), ("claude", "Claude"), ("grok", "Grok Build")] {
        if !settings.acp_profiles.iter().any(|p| p.id.eq_ignore_ascii_case(id)) {
            settings.acp_profiles.push(AcpProfileSettings {
                id: id.into(),
                display_name: name.into(),
                kind: id.into(),
                command: String::new(),
                args: vec![],
                enabled: false,
            });
        }
    }
    settings
}

pub fn read_nexus_status(manifest: &RuntimeManifest, connected: bool) -> NexusStatus {
    let path = resolve_agentdock_home(manifest).join("nexus").join("device.json");
    if !path.is_file() {
        return NexusStatus::default();
    }
    let val = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok());
    if let Some(v) = val {
        let endpoint = v["endpoint"]
            .as_str()
            .or_else(|| v["server_url"].as_str())
            .unwrap_or("")
            .to_string();
        let device_id = v["device_id"]
            .as_str()
            .or_else(|| v["id"].as_str())
            .unwrap_or("")
            .to_string();
        NexusStatus {
            paired: true,
            connected,
            endpoint,
            device_id,
        }
    } else {
        NexusStatus::default()
    }
}

fn read_text_trimmed(path: &Path) -> String {
    fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn is_run_value_present(name: &str) -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(RUN_KEY_PATH, KEY_READ) {
        return key.get_value::<String, _>(name).is_ok();
    }
    false
}

pub fn set_launcher_autostart(enabled: bool) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(RUN_KEY_PATH, KEY_WRITE)
        .map_err(|e| format!("无法打开注册表启动项: {}", e))?;
    let _ = key.delete_value(LEGACY_LAUNCHER_RUN_NAME);
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("获取当前路径失败: {}", e))?;
        let val = format!("\"{}\" --background", exe.display());
        key.set_value(LAUNCHER_RUN_NAME, &val)
            .map_err(|e| format!("写入开机自启失败: {}", e))?;
    } else {
        let _ = key.delete_value(LAUNCHER_RUN_NAME);
    }
    Ok(())
}

pub fn kill_original_tray() {
    let _ = Command::new("taskkill")
        .args(["/IM", "agentdock-tray.exe", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

pub fn start_original_tray(root: &Path, manifest: &RuntimeManifest) {
    let tray_path = if !manifest.tray_binary.trim().is_empty() {
        PathBuf::from(manifest.tray_binary.trim())
    } else {
        root.join("bin").join("agentdock-tray.exe")
    };
    if tray_path.is_file() {
        let _ = Command::new(tray_path)
            .arg("--background")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

pub fn get_full_snapshot(root: &Path) -> FullSnapshot {
    let manifest = read_manifest(root);
    let settings = read_settings(root, &manifest);
    let binary = resolve_binary(root, &manifest);
    let svc = read_service_status(root, &binary);
    let version = read_version(&binary);
    let tunnel = read_tunnel_status(root, &binary);

    let local_origin = format!("{}127.0.0.1:{}", concat!("http", "://"), settings.port);
    let local_mcp_url = format!("{}/mcp", local_origin);

    let mut public_origin = read_text_trimmed(&root.join("quick-tunnel-url.txt"));
    if public_origin.is_empty() {
        public_origin = read_text_trimmed(&root.join("server-url.txt"));
    }
    if public_origin.is_empty() {
        public_origin = manifest.public_url.clone();
    }
    if !tunnel.public_url.trim().is_empty() {
        public_origin = tunnel.public_url.trim().to_string();
    }
    public_origin = public_origin.trim_end_matches('/').to_string();
    let public_mcp_url = if public_origin.is_empty() {
        String::new()
    } else {
        format!("{}/mcp", public_origin)
    };

    let saved_named_origin = read_text_trimmed(&root.join("named-server-url.txt"))
        .trim_end_matches('/')
        .to_string();

    let mut tunnel_mode = tunnel.mode.clone();
    if tunnel_mode.is_empty() {
        tunnel_mode = read_text_trimmed(&root.join("cloudflared-mode.txt"));
    }
    if tunnel_mode.is_empty() {
        tunnel_mode = if manifest.tunnel_mode.is_empty() {
            "none".into()
        } else {
            manifest.tunnel_mode.clone()
        };
    }

    let tray_val_name = if manifest.tray_startup_value_name.is_empty() {
        "AgentDockTray"
    } else {
        &manifest.tray_startup_value_name
    };
    let tray_startup_enabled = is_run_value_present(tray_val_name);
    let launcher_autostart = is_run_value_present(LAUNCHER_RUN_NAME);

    let oauth_password =
        dpapi::read_protected_text(&root.join("oauth-password.dpapi"), dpapi::OAUTH_PASSWORD_ENTROPY);
    let bearer_token =
        dpapi::read_protected_text(&root.join("auth-token.dpapi"), dpapi::AUTH_ENTROPY);
    let tunnel_token_stored = root.join("cloudflared-token.dpapi").is_file();

    let nexus = read_nexus_status(&manifest, svc.nexus_connected);

    FullSnapshot {
        runtime_root: root.to_string_lossy().to_string(),
        version,
        bridge_version: env!("CARGO_PKG_VERSION").to_string(),
        core_running: svc.running,
        healthy: svc.healthy,
        local_mcp_url,
        public_origin,
        public_mcp_url,
        saved_named_origin,
        tunnel_mode,
        tunnel_running: tunnel.running,
        tunnel_token_stored,
        cloudflared_state: if tunnel.dependency_state.is_empty() {
            "ready".into()
        } else {
            tunnel.dependency_state
        },
        cloudflared_version: tunnel.component_version,
        oauth_password,
        bearer_token,
        privilege_mode: if manifest.privilege_mode.is_empty() {
            "standard".into()
        } else {
            manifest.privilege_mode
        },
        core_startup_enabled: svc.startup_enabled,
        tray_startup_enabled,
        launcher_autostart,
        taken_over: !tray_startup_enabled,
        settings,
        nexus,
    }
}

pub fn check_public_endpoint(public_origin: &str) -> PublicCheckResult {
    let base = public_origin.trim().trim_end_matches('/');
    if base.is_empty() {
        return PublicCheckResult {
            ok: false,
            status_code: None,
            latency_ms: None,
            message: "未配置公网地址".into(),
        };
    }
    let clean = base.strip_suffix("/mcp").unwrap_or(base);
    let health_url = format!("{}/healthz", clean);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .build();
    let start = Instant::now();
    match agent
        .get(&health_url)
        .set("Accept", "application/json")
        .set("Cache-Control", "no-cache")
        .call()
    {
        Ok(resp) => {
            let ms = start.elapsed().as_millis() as u64;
            let code = resp.status();
            let body: Value = resp.into_json().unwrap_or(Value::Null);
            let ok = body.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            if ok {
                PublicCheckResult {
                    ok: true,
                    status_code: Some(code),
                    latency_ms: Some(ms),
                    message: format!("访问正常 · {} · {} ms", code, ms),
                }
            } else {
                PublicCheckResult {
                    ok: false,
                    status_code: Some(code),
                    latency_ms: Some(ms),
                    message: format!("健康响应异常 · {}", code),
                }
            }
        }
        Err(ureq::Error::Status(code, _)) => {
            let ms = start.elapsed().as_millis() as u64;
            PublicCheckResult {
                ok: false,
                status_code: Some(code),
                latency_ms: Some(ms),
                message: format!("访问异常 · HTTP {} · {} ms", code, ms),
            }
        }
        Err(_) => PublicCheckResult {
            ok: false,
            status_code: None,
            latency_ms: None,
            message: "访问超时 · 连接失败".into(),
        },
    }
}

pub fn save_control_settings(root: &Path, settings: &ControlPanelSettings) -> Result<(), String> {
    let manifest = read_manifest(root);
    let binary = resolve_binary(root, &manifest);
    let root_str = root.to_string_lossy().to_string();
    let port_str = settings.port.to_string();
    let browser_enabled = format!("--browser-enabled={}", settings.browser_enabled);
    let browser_reuse = format!("--browser-reuse-existing-cdp={}", settings.browser_reuse_existing_cdp);
    let acp_enabled = format!("--acp-enabled={}", settings.acp_enabled);
    let profiles_json =
        serde_json::to_string(&settings.acp_profiles).unwrap_or_else(|_| "[]".into());

    let modern_res = run_cli(
        &binary,
        &[
            "config",
            "update",
            "--runtime-root",
            &root_str,
            "--port",
            &port_str,
            "--log-level",
            &settings.log_level,
            "--oauth-access-token-ttl",
            &settings.oauth_access_token_ttl,
            "--mcp-apps-mode",
            &settings.mcp_apps_mode,
            &browser_enabled,
            "--browser-cdp-url",
            &settings.browser_cdp_url,
            &browser_reuse,
            &acp_enabled,
            "--acp-profiles-json",
            &profiles_json,
            "--acp-default-profile",
            &settings.acp_default_profile,
        ],
    );

    match modern_res {
        Ok(_) => Ok(()),
        Err(err) if err.contains("flag provided but not defined") => {
            // Fallback for AgentDock v0.8.x CLI flags
            let mcp_enabled = format!("--mcp-apps-enabled={}", settings.mcp_apps_mode != "off");
            let selected = settings
                .acp_profiles
                .iter()
                .find(|p| p.id == settings.acp_default_profile && p.enabled)
                .or_else(|| settings.acp_profiles.iter().find(|p| p.enabled));

            let acp_agent = selected
                .map(|p| {
                    if p.kind.is_empty() {
                        p.id.as_str()
                    } else {
                        p.kind.as_str()
                    }
                })
                .unwrap_or("codex");
            let acp_command = selected.map(|p| p.command.as_str()).unwrap_or("");
            let acp_args_json = selected
                .and_then(|p| serde_json::to_string(&p.args).ok())
                .unwrap_or_else(|| "[]".into());

            run_cli(
                &binary,
                &[
                    "config",
                    "update",
                    "--runtime-root",
                    &root_str,
                    "--port",
                    &port_str,
                    "--log-level",
                    &settings.log_level,
                    "--oauth-access-token-ttl",
                    &settings.oauth_access_token_ttl,
                    &mcp_enabled,
                    &browser_enabled,
                    "--browser-cdp-url",
                    &settings.browser_cdp_url,
                    &browser_reuse,
                    &acp_enabled,
                    "--acp-agent",
                    acp_agent,
                    "--acp-command",
                    acp_command,
                    "--acp-args-json",
                    &acp_args_json,
                ],
            )?;
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn parse_semver(v: &str) -> (u32, u32, u32) {
    let cleaned = v.trim().trim_start_matches(['v', 'V']);
    let main = cleaned.split(['-', '+']).next().unwrap_or("");
    let mut parts = main.split('.').map(|s| s.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub fn check_for_updates(root: &Path) -> Result<UpdateCheckResult, String> {
    let manifest = read_manifest(root);
    let binary = resolve_binary(root, &manifest);
    let current = read_version(&binary);

    // 1. Try native `agentdock update --check` first (works on v0.9.2+ / v1.x)
    if let Ok(out) = run_cli(&binary, &["update", "--check"]) {
        if let Ok(v) = serde_json::from_str::<Value>(&out) {
            let latest = v["latest_version"]
                .as_str()
                .unwrap_or(&current)
                .trim_start_matches(['v', 'V'])
                .to_string();
            let cur = v["current_version"]
                .as_str()
                .unwrap_or(&current)
                .trim_start_matches(['v', 'V'])
                .to_string();
            let update_available = v["update_available"]
                .as_bool()
                .unwrap_or_else(|| parse_semver(&latest) > parse_semver(&cur));
            let msg = v["message"].as_str().unwrap_or("").to_string();
            let release_url = format!(
                "https://download.nexusdock.co/update/v{}/AgentDockSetup-amd64.exe",
                latest
            );
            return Ok(UpdateCheckResult {
                current_version: cur.clone(),
                latest_version: latest.clone(),
                update_available,
                can_auto_update: update_available,
                release_url,
                message: if !msg.is_empty() {
                    msg
                } else if update_available {
                    format!("发现新版本 v{}（当前 v{}）", latest, cur)
                } else {
                    format!("当前已是最新版本 v{}", cur)
                },
            });
        }
    }

    // 2. Fallback to official AgentDock release manifest (supports v0.8.x when CLI update fails)
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let resp = agent
        .get("https://download.nexusdock.co/latest.json")
        .set("User-Agent", "AgentDock-Bridge")
        .set("Accept", "application/json")
        .call()
        .map_err(|e| format!("检查更新失败: {}", e))?;

    let body: Value = resp
        .into_json()
        .map_err(|e| format!("解析发布信息失败: {}", e))?;
    let tag = body["tag_name"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();
    let latest = tag.trim_start_matches(['v', 'V']).to_string();
    if latest.is_empty() {
        return Err("未能获取最新版本号".into());
    }
    let release_url = body["assets"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|a| a["name"].as_str() == Some("AgentDockSetup-amd64.exe"))
                .and_then(|a| a["browser_download_url"].as_str())
        })
        .unwrap_or("https://download.nexusdock.co/latest.json")
        .to_string();
    let cur = current.trim_start_matches(['v', 'V']).to_string();
    let update_available = parse_semver(&latest) > parse_semver(&cur);

    let message = if update_available {
        format!("发现新版本 v{}（当前 v{}，点击下载新版安装包升级）", latest, cur)
    } else {
        format!("当前已是最新版本 v{}", cur)
    };

    Ok(UpdateCheckResult {
        current_version: cur,
        latest_version: latest,
        update_available,
        can_auto_update: false,
        release_url,
        message,
    })
}

pub fn run_core_update(root: &Path) -> Result<String, String> {
    let manifest = read_manifest(root);
    let binary = resolve_binary(root, &manifest);
    run_cli(&binary, &["update"])?;
    Ok("核心更新已完成".into())
}

const DEFAULT_BRIDGE_RELEASES_API: &str =
    "https://api.github.com/repos/zakee039/agentdock-bridge/releases/latest";
const DEFAULT_BRIDGE_RELEASES_PAGE: &str =
    "https://github.com/zakee039/agentdock-bridge/releases";

pub fn check_bridge_updates(update_url: Option<&str>) -> Result<UpdateCheckResult, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let url = update_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("AGENTDOCK_BRIDGE_UPDATE_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| DEFAULT_BRIDGE_RELEASES_API.to_string());

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let resp = match agent
        .get(&url)
        .set("User-Agent", "AgentDock-Bridge")
        .set("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => {
            return Ok(UpdateCheckResult {
                current_version: current.clone(),
                latest_version: current.clone(),
                update_available: false,
                can_auto_update: false,
                release_url: DEFAULT_BRIDGE_RELEASES_PAGE.into(),
                message: format!("仓库暂未发布 Release（当前 v{}）", current),
            });
        }
        Err(e) => return Err(format!("检查 Bridge 更新失败: {}", e)),
    };

    let body: Value = resp
        .into_json()
        .map_err(|e| format!("解析 Bridge 发布信息失败: {}", e))?;
    let raw_tag = body["tag_name"]
        .as_str()
        .or_else(|| body["version"].as_str())
        .unwrap_or("")
        .trim();
    let latest = raw_tag.trim_start_matches(['v', 'V']).to_string();
    if latest.is_empty() {
        return Err("未能从发布源获取 Bridge 最新版本号".into());
    }

    let release_url = body["html_url"]
        .as_str()
        .or_else(|| body["download_url"].as_str())
        .or_else(|| {
            body["assets"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|a| a["browser_download_url"].as_str())
        })
        .unwrap_or(DEFAULT_BRIDGE_RELEASES_PAGE)
        .to_string();

    let update_available = parse_semver(&latest) > parse_semver(&current);
    let message = if update_available {
        format!("发现 Bridge 新版本 v{}（当前 v{}）", latest, current)
    } else {
        format!("AgentDock Bridge 已是最新版本 v{}", current)
    };

    Ok(UpdateCheckResult {
        current_version: current,
        latest_version: latest,
        update_available,
        can_auto_update: false,
        release_url,
        message,
    })
}

pub fn open_external_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("无效的链接地址".into());
    }
    Command::new("cmd")
        .args(["/C", "start", "", trimmed])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("无法打开浏览器: {}", e))?;
    Ok(())
}

fn current_windows_identity() -> Result<(String, String), String> {
    let out = Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法获取当前 Windows 用户身份: {}", e))?;
    if !out.status.success() {
        return Err("获取当前 Windows 用户身份失败".into());
    }
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let parts: Vec<&str> = line.split("\",\"").collect();
    if parts.len() < 2 {
        return Err("解析当前 Windows 用户身份失败".into());
    }
    let user_name = parts[0].trim_matches('"').to_string();
    let user_sid = parts[1].trim_matches('"').to_string();
    Ok((user_name, user_sid))
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn run_elevated_task_admin(
    tray_binary: &Path,
    args: &[String],
) -> Result<(), String> {
    let args_literal = args
        .iter()
        .map(|a| ps_quote(a))
        .collect::<Vec<_>>()
        .join(", ");
    let script = format!(
        "$ErrorActionPreference='Stop'; try {{ $p = Start-Process -FilePath {} -ArgumentList @({}) -Verb RunAs -Wait -PassThru -WindowStyle Hidden; exit $p.ExitCode }} catch {{ if ($_.Exception.NativeErrorCode -eq 1223 -or $_.Exception.Message -match '1223|canceled|取消') {{ exit 1223 }}; Write-Error $_.Exception.Message; exit 1 }}",
        ps_quote(&tray_binary.to_string_lossy()),
        args_literal
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法启动提权操作: {}", e))?;

    if output.status.success() {
        return Ok(());
    }
    let code = output.status.code().unwrap_or(1);
    if code == 1223 {
        return Err("已取消管理员权限切换（UAC 未授权）".into());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        Err(format!("权限切换失败: {}", stderr))
    } else {
        Err(format!("权限切换失败（退出码 {}）", code))
    }
}

fn write_privilege_mode_to_manifest(root: &Path, elevated: bool) -> Result<(), String> {
    let path = root.join("runtime.json");
    let text = fs::read_to_string(&path).map_err(|e| format!("读取 runtime.json 失败: {}", e))?;
    let mut val: Value =
        serde_json::from_str(&text).map_err(|e| format!("解析 runtime.json 失败: {}", e))?;
    let obj = val
        .as_object_mut()
        .ok_or_else(|| "runtime.json 格式无效".to_string())?;
    obj.insert(
        "privilege_mode".into(),
        Value::String(if elevated { "elevated" } else { "standard" }.into()),
    );
    obj.insert(
        "agentdock_task_name".into(),
        Value::String(if elevated { "AgentDock" } else { "" }.into()),
    );
    let tmp = root.join(format!("runtime.json.tmp.{}", std::process::id()));
    let pretty =
        serde_json::to_string_pretty(&val).map_err(|e| format!("序列化 runtime.json 失败: {}", e))?;
    fs::write(&tmp, pretty).map_err(|e| format!("写入临时 runtime.json 失败: {}", e))?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("替换 runtime.json 失败: {}", e)
    })?;
    Ok(())
}

fn set_standard_core_startup(root: &Path, manifest: &RuntimeManifest, enabled: bool) -> Result<(), String> {
    let val_name = if manifest.startup_value_name.trim().is_empty() {
        "AgentDock"
    } else {
        manifest.startup_value_name.trim()
    };
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(RUN_KEY_PATH, KEY_WRITE)
        .map_err(|e| format!("无法打开注册表启动项: {}", e))?;
    if !enabled {
        let _ = key.delete_value(val_name);
        return Ok(());
    }
    let tray_binary = if !manifest.tray_binary.trim().is_empty() {
        PathBuf::from(manifest.tray_binary.trim())
    } else {
        root.join("bin").join("agentdock-tray.exe")
    };
    let val = format!(
        "\"{}\" --start-core --runtime-root \"{}\"",
        tray_binary.display(),
        root.display()
    );
    key.set_value(val_name, &val)
        .map_err(|e| format!("写入核心开机自启失败: {}", e))?;
    Ok(())
}

pub fn set_privilege_mode(root: &Path, elevated: bool) -> Result<String, String> {
    let manifest = read_manifest(root);
    let was_elevated = manifest.privilege_mode.eq_ignore_ascii_case("elevated");
    if was_elevated == elevated {
        return Ok(if elevated {
            "当前已是管理员提权模式".into()
        } else {
            "当前已是标准用户模式".into()
        });
    }

    let tray_binary = if !manifest.tray_binary.trim().is_empty() {
        PathBuf::from(manifest.tray_binary.trim())
    } else {
        root.join("bin").join("agentdock-tray.exe")
    };
    if !tray_binary.is_file() {
        return Err(format!("未找到管理程序: {}", tray_binary.display()));
    }

    let binary = resolve_binary(root, &manifest);
    let svc = read_service_status(root, &binary);
    let task_name = if manifest.agentdock_task_name.trim().is_empty() {
        "AgentDock".to_string()
    } else {
        manifest.agentdock_task_name.trim().to_string()
    };
    let root_str = root.to_string_lossy().to_string();
    let backup_dir = std::env::temp_dir().join(format!(
        "agentdock-privilege-{}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_millis()
    ));
    fs::create_dir_all(&backup_dir).map_err(|e| format!("创建临时备份目录失败: {}", e))?;
    let backup_str = backup_dir.to_string_lossy().to_string();

    let action = if elevated {
        "prepare-elevated"
    } else {
        "prepare-standard"
    };
    let mut args = vec![
        "--task-admin".to_string(),
        action.to_string(),
        "--task-name".to_string(),
        task_name.clone(),
        "--backup-directory".to_string(),
        backup_str.clone(),
        "--runtime-root".to_string(),
        root_str.clone(),
    ];
    if elevated {
        let (user_name, user_sid) = current_windows_identity()?;
        args.extend([
            "--launcher-path".to_string(),
            tray_binary.to_string_lossy().to_string(),
            "--user-sid".to_string(),
            user_sid,
            "--user-name".to_string(),
            user_name,
        ]);
    }

    let res = (|| -> Result<(), String> {
        run_elevated_task_admin(&tray_binary, &args)?;

        let apply_res = (|| -> Result<(), String> {
            write_privilege_mode_to_manifest(root, elevated)?;
            if elevated {
                let _ = set_standard_core_startup(root, &manifest, false);
                if svc.startup_enabled || svc.running {
                    let _ = run_cli(
                        &binary,
                        &[
                            "service",
                            "autostart",
                            "--runtime-root",
                            &root_str,
                            "--component",
                            "core",
                            "--enabled",
                            "true",
                        ],
                    );
                }
                if svc.running {
                    run_cli(&binary, &["service", "start", "--runtime-root", &root_str])?;
                }
                if !svc.startup_enabled {
                    let _ = run_cli(
                        &binary,
                        &[
                            "service",
                            "autostart",
                            "--runtime-root",
                            &root_str,
                            "--component",
                            "core",
                            "--enabled",
                            "false",
                        ],
                    );
                }
            } else {
                set_standard_core_startup(root, &manifest, svc.startup_enabled)?;
                if svc.running {
                    run_cli(&binary, &["service", "start", "--runtime-root", &root_str])?;
                }
            }
            Ok(())
        })();

        if let Err(e) = apply_res {
            let restore_args = vec![
                "--task-admin".to_string(),
                "restore".to_string(),
                "--task-name".to_string(),
                task_name,
                "--backup-directory".to_string(),
                backup_str,
                "--runtime-root".to_string(),
                root_str.clone(),
            ];
            let _ = run_elevated_task_admin(&tray_binary, &restore_args);
            let _ = write_privilege_mode_to_manifest(root, was_elevated);
            let _ = set_standard_core_startup(root, &manifest, !was_elevated && svc.startup_enabled);
            if !was_elevated && svc.running {
                let _ = run_cli(&binary, &["service", "start", "--runtime-root", &root_str]);
            }
            return Err(e);
        }
        Ok(())
    })();

    let _ = fs::remove_dir_all(&backup_dir);
    res?;

    Ok(if elevated {
        "已切换为管理员提权模式".into()
    } else {
        "已切换为标准用户模式".into()
    })
}

pub fn configure_tunnel(
    root: &Path,
    mode: &str,
    server_url: &str,
    token: &str,
) -> Result<(), String> {
    let manifest = read_manifest(root);
    let binary = resolve_binary(root, &manifest);
    let root_str = root.to_string_lossy().to_string();
    let mut args = vec![
        "tunnel".to_string(),
        "configure".to_string(),
        "--runtime-root".to_string(),
        root_str,
        "--mode".to_string(),
        mode.to_string(),
        "--server-url".to_string(),
        server_url.trim().to_string(),
    ];

    let mut temp_secret: Option<PathBuf> = None;
    if !token.trim().is_empty() {
        let p = std::env::temp_dir().join(format!(
            "agentdock-tunnel-token-{}.tmp",
            std::process::id()
        ));
        fs::write(&p, token.trim()).map_err(|e| format!("写入临时令牌失败: {}", e))?;
        args.push("--token-file".to_string());
        args.push(p.to_string_lossy().to_string());
        temp_secret = Some(p);
    }

    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let res = run_cli(&binary, &arg_refs);
    if let Some(p) = temp_secret {
        let _ = fs::remove_file(p);
    }
    res.map(|_| ())
}

pub fn open_directory(path: &Path) -> Result<(), String> {
    Command::new("explorer.exe")
        .arg(path)
        .spawn()
        .map_err(|e| format!("无法打开目录: {}", e))?;
    Ok(())
}

pub fn create_desktop_shortcut() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {}", e))?;
    let exe_str = exe.to_string_lossy().to_string();
    let work_dir = exe
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let script = format!(
        "$ErrorActionPreference='Stop'; \
         $desktop = [Environment]::GetFolderPath('Desktop'); \
         $lnk = Join-Path $desktop 'AgentDock Bridge.lnk'; \
         if (Test-Path -LiteralPath $lnk) {{ Write-Output 'EXISTS'; exit 0 }}; \
         $sh = New-Object -ComObject WScript.Shell; \
         $sc = $sh.CreateShortcut($lnk); \
         $sc.TargetPath = {target}; \
         $sc.WorkingDirectory = {workdir}; \
         $sc.IconLocation = ({target} + ',0'); \
         $sc.Description = 'AgentDock Bridge'; \
         $sc.Save(); \
         Write-Output 'CREATED'",
        target = ps_quote(&exe_str),
        workdir = ps_quote(&work_dir),
    );

    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法执行快捷方式创建: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "创建桌面快捷方式失败".into()
        } else {
            format!("创建桌面快捷方式失败: {}", stderr)
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if stdout.contains("EXISTS") {
        Ok("桌面快捷方式已存在，已跳过".into())
    } else {
        Ok("已创建桌面快捷方式".into())
    }
}
