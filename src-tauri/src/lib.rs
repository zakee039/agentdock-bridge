mod dpapi;
mod runtime;

use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder,
};

use runtime::{ControlPanelSettings, FullSnapshot, PublicCheckResult, UpdateCheckResult};

const MAX_LOGS: usize = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherPrefs {
    pub watchdog_interval_min: u32, // 0 = off, 1, 2, 5, 10, 30
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bridge_update_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxy_url: String,
}

impl Default for LauncherPrefs {
    fn default() -> Self {
        Self {
            watchdog_interval_min: 5,
            bridge_update_url: String::new(),
            proxy_url: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchdogStatus {
    pub interval_min: u32,
    pub state: String, // off | running | suspended | retrying | cooldown | tripped
    pub next_check_sec: u64,
    pub last_check_time: String,
    pub last_check_result: String,
    pub recovery_count: u32,
    pub consecutive_restarts: u32,
}

struct SharedState {
    runtime_root: PathBuf,
    prefs: LauncherPrefs,
    manual_stopped: bool,
    watchdog_state: String,
    next_check_at: Option<Instant>,
    cooldown_until: Option<Instant>,
    last_check_time: String,
    last_check_result: String,
    recovery_count: u32,
    consecutive_restarts: u32,
    last_public_check: Option<PublicCheckResult>,
    logs: VecDeque<String>,
}

struct AppState {
    inner: Arc<Mutex<SharedState>>,
    allow_exit: Arc<AtomicBool>,
}

fn prefs_path(root: &PathBuf) -> PathBuf {
    let manifest = runtime::read_manifest(root);
    let home = runtime::resolve_agentdock_home(&manifest);
    home.join("bridge-settings.json")
}

fn load_prefs(root: &PathBuf) -> LauncherPrefs {
    let p = prefs_path(root);
    if let Some(prefs) = fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<LauncherPrefs>(&s).ok())
    {
        return prefs;
    }
    let legacy = p
        .parent()
        .map(|d| d.join("launcher-settings.json"))
        .unwrap_or(p);
    fs::read_to_string(legacy)
        .ok()
        .and_then(|s| serde_json::from_str::<LauncherPrefs>(&s).ok())
        .unwrap_or_default()
}

fn save_prefs(root: &PathBuf, prefs: &LauncherPrefs) {
    let p = prefs_path(root);
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(prefs) {
        let _ = fs::write(p, json);
    }
}

fn push_log(inner: &Arc<Mutex<SharedState>>, level: &str, msg: &str) {
    let ts = Local::now().format("%H:%M:%S").to_string();
    let line = format!("[{}] [{}] {}", ts, level, msg);
    if let Ok(mut guard) = inner.lock() {
        if guard.logs.len() >= MAX_LOGS {
            guard.logs.pop_front();
        }
        guard.logs.push_back(line);
    }
}

fn build_watchdog_status(s: &SharedState) -> WatchdogStatus {
    let next_check_sec = if s.prefs.watchdog_interval_min == 0 || s.manual_stopped {
        0
    } else if let Some(cd) = s.cooldown_until {
        cd.saturating_duration_since(Instant::now()).as_secs()
    } else if let Some(next) = s.next_check_at {
        next.saturating_duration_since(Instant::now()).as_secs()
    } else {
        0
    };

    WatchdogStatus {
        interval_min: s.prefs.watchdog_interval_min,
        state: s.watchdog_state.clone(),
        next_check_sec,
        last_check_time: s.last_check_time.clone(),
        last_check_result: s.last_check_result.clone(),
        recovery_count: s.recovery_count,
        consecutive_restarts: s.consecutive_restarts,
    }
}

static OPENING_MAIN_WINDOW: AtomicBool = AtomicBool::new(false);

fn open_or_focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        return;
    }
    if OPENING_MAIN_WINDOW
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let app_handle = app.clone();
    thread::spawn(move || {
        let res = WebviewWindowBuilder::new(&app_handle, "main", WebviewUrl::App("index.html".into()))
            .title("AgentDock Bridge")
            .inner_size(412.0, 620.0)
            .min_inner_size(412.0, 620.0)
            .resizable(false)
            .maximizable(false)
            .center()
            .build();
        match res {
            Ok(win) => {
                let _ = win.show();
                let _ = win.set_focus();
            }
            Err(e) => {
                let state = app_handle.state::<AppState>();
                push_log(&state.inner, "ERROR", &format!("重建主窗口失败: {}", e));
            }
        }
        OPENING_MAIN_WINDOW.store(false, Ordering::SeqCst);
    });
}

#[derive(Serialize)]
struct DashboardResponse {
    snapshot: FullSnapshot,
    watchdog: WatchdogStatus,
    public_check: Option<PublicCheckResult>,
}

#[tauri::command]
async fn get_dashboard(state: State<'_, AppState>) -> Result<DashboardResponse, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        let snapshot = runtime::get_full_snapshot(&root, &proxy_url);
        let (watchdog, public_check) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (build_watchdog_status(&g), g.last_public_check.clone())
        };
        Ok(DashboardResponse {
            snapshot,
            watchdog,
            public_check,
        })
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn service_action(action: String, state: State<'_, AppState>) -> Result<String, String> {
    if !matches!(action.as_str(), "start" | "stop" | "restart") {
        return Err("不支持的服务动作".into());
    }
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        let manifest = runtime::read_manifest(&root);
        let binary = runtime::resolve_binary(&root, &manifest);
        let root_str = root.to_string_lossy().to_string();
        runtime::run_cli_with_proxy(
            &binary,
            &["service", &action, "--runtime-root", &root_str],
            &proxy_url,
        )?;

        {
            let mut g = inner.lock().map_err(|_| "状态锁异常")?;
            match action.as_str() {
                "stop" => {
                    g.manual_stopped = true;
                    g.watchdog_state = if g.prefs.watchdog_interval_min == 0 {
                        "off".into()
                    } else {
                        "suspended".into()
                    };
                    g.next_check_at = None;
                }
                "start" | "restart" => {
                    g.manual_stopped = false;
                    g.consecutive_restarts = 0;
                    g.cooldown_until = None;
                    if g.prefs.watchdog_interval_min > 0 {
                        g.watchdog_state = "running".into();
                        g.next_check_at = Some(
                            Instant::now()
                                + Duration::from_secs(g.prefs.watchdog_interval_min as u64 * 60),
                        );
                    } else {
                        g.watchdog_state = "off".into();
                    }
                }
                _ => {}
            }
        }
        let label = match action.as_str() {
            "start" => "服务已启动",
            "stop" => "服务已停止（看门狗已自动挂起）",
            _ => "服务已重启",
        };
        push_log(&inner, "INFO", label);
        Ok(label.into())
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn test_public_endpoint(
    url: String,
    state: State<'_, AppState>,
) -> Result<PublicCheckResult, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let proxy_url = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            g.prefs.proxy_url.clone()
        };
        let result = runtime::check_public_endpoint(&url, &proxy_url);
        if let Ok(mut g) = inner.lock() {
            g.last_public_check = Some(result.clone());
        }
        let level = if result.ok { "INFO" } else { "WARN" };
        push_log(&inner, level, &format!("公网检测: {}", result.message));
        Ok(result)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
fn set_watchdog_interval(minutes: u32, state: State<AppState>) -> Result<WatchdogStatus, String> {
    let mut g = state.inner.lock().map_err(|_| "状态锁异常")?;
    g.prefs.watchdog_interval_min = minutes;
    g.consecutive_restarts = 0;
    g.cooldown_until = None;
    if minutes == 0 {
        g.watchdog_state = "off".into();
        g.next_check_at = None;
    } else if g.manual_stopped {
        g.watchdog_state = "suspended".into();
        g.next_check_at = None;
    } else {
        g.watchdog_state = "running".into();
        g.next_check_at = Some(Instant::now() + Duration::from_secs(minutes as u64 * 60));
    }
    let root = g.runtime_root.clone();
    let prefs = g.prefs.clone();
    let status = build_watchdog_status(&g);
    drop(g);
    save_prefs(&root, &prefs);
    let msg = if minutes == 0 {
        "已关闭自动重启守护".to_string()
    } else {
        format!("自动重启守护已设为每 {} 分钟检测", minutes)
    };
    push_log(&state.inner, "INFO", &msg);
    Ok(status)
}

#[tauri::command]
async fn save_proxy(proxy_url: String, state: State<'_, AppState>) -> Result<String, String> {
    let normalized = runtime::normalize_proxy_url(&proxy_url)?;
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, prefs) = {
            let mut g = inner.lock().map_err(|_| "状态锁异常")?;
            g.prefs.proxy_url = normalized.clone();
            (g.runtime_root.clone(), g.prefs.clone())
        };
        save_prefs(&root, &prefs);
        let tunnel_restarted = runtime::restart_tunnel_if_active(&root, &normalized).unwrap_or(false);
        let msg = if normalized.is_empty() {
            if tunnel_restarted {
                "已清除代理设置（恢复直连）并重启隧道".to_string()
            } else {
                "已清除代理设置（恢复直连）".to_string()
            }
        } else if tunnel_restarted {
            format!("代理已保存为 {} 并重启隧道", normalized)
        } else {
            format!("代理已保存为 {}", normalized)
        };
        push_log(&inner, "INFO", &msg);
        Ok(msg)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn toggle_takeover(takeover: bool, state: State<'_, AppState>) -> Result<String, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let root = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            g.runtime_root.clone()
        };
        let manifest = runtime::read_manifest(&root);
        let binary = runtime::resolve_binary(&root, &manifest);
        let root_str = root.to_string_lossy().to_string();

        if takeover {
            runtime::run_cli(
                &binary,
                &[
                    "service",
                    "autostart",
                    "--runtime-root",
                    &root_str,
                    "--component",
                    "tray",
                    "--enabled",
                    "false",
                ],
            )?;
            runtime::kill_original_tray();
            push_log(&inner, "INFO", "已接管原版托盘并禁用 agentdock-tray");
            Ok("已接管原版托盘，原版 Tray 已禁用并退出".into())
        } else {
            runtime::run_cli(
                &binary,
                &[
                    "service",
                    "autostart",
                    "--runtime-root",
                    &root_str,
                    "--component",
                    "tray",
                    "--enabled",
                    "true",
                ],
            )?;
            runtime::start_original_tray(&root, &manifest);
            push_log(&inner, "INFO", "已恢复原版 agentdock-tray 自启并重新拉起");
            Ok("已恢复原版托盘".into())
        }
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
fn toggle_autostart(enabled: bool, state: State<AppState>) -> Result<String, String> {
    runtime::set_launcher_autostart(enabled)?;
    let msg = if enabled {
        "已开启 AgentDock Bridge 开机自启"
    } else {
        "已取消 AgentDock Bridge 开机自启"
    };
    push_log(&state.inner, "INFO", msg);
    Ok(msg.into())
}

#[tauri::command]
async fn save_settings(
    settings: ControlPanelSettings,
    restart_after: bool,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        runtime::save_control_settings(&root, &settings)?;
        if restart_after {
            let manifest = runtime::read_manifest(&root);
            let binary = runtime::resolve_binary(&root, &manifest);
            let root_str = root.to_string_lossy().to_string();
            runtime::run_cli_with_proxy(
                &binary,
                &["service", "restart", "--runtime-root", &root_str],
                &proxy_url,
            )?;
        }
        let msg = if restart_after {
            "配置已保存并重启核心服务"
        } else {
            "配置已保存"
        };
        push_log(&inner, "INFO", msg);
        Ok(msg.into())
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn save_tunnel(
    mode: String,
    server_url: String,
    token: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        runtime::configure_tunnel(&root, &mode, &server_url, &token, &proxy_url)?;
        let msg = format!("公网隧道已切换为 {} 模式", mode);
        push_log(&inner, "INFO", &msg);
        Ok(msg)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn component_action(action: String, state: State<'_, AppState>) -> Result<String, String> {
    if !matches!(action.as_str(), "install" | "update" | "uninstall") {
        return Err("不支持的组件动作".into());
    }
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        let manifest = runtime::read_manifest(&root);
        let binary = runtime::resolve_binary(&root, &manifest);
        let root_str = root.to_string_lossy().to_string();
        if action == "uninstall" {
            let _ = runtime::configure_tunnel(&root, "none", "", "", &proxy_url);
        }
        let cli_res = runtime::run_cli_with_proxy(
            &binary,
            &[
                "component",
                &action,
                "cloudflared",
                "--runtime-root",
                &root_str,
                "--json",
            ],
            &proxy_url,
        );
        if let Err(err) = cli_res {
            if err.contains("未知命令") || err.to_lowercase().contains("unknown command") {
                return Err("当前 AgentDock 核心版本暂不支持 component 子命令，请先升级核心版本".into());
            }
            return Err(err);
        }
        let msg = match action.as_str() {
            "install" => "cloudflared 组件已安装",
            "update" => "cloudflared 组件已更新",
            _ => "cloudflared 组件已卸载",
        };
        push_log(&inner, "INFO", msg);
        Ok(msg.into())
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn set_privilege_mode(elevated: bool, state: State<'_, AppState>) -> Result<String, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let root = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            g.runtime_root.clone()
        };
        let msg = runtime::set_privilege_mode(&root, elevated)?;
        push_log(&inner, "INFO", &msg);
        Ok(msg)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn check_updates(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        let res = runtime::check_for_updates(&root, &proxy_url)?;
        push_log(&inner, "INFO", &format!("检查核心更新: {}", res.message));
        Ok(res)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn check_bridge_updates(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (url, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.prefs.bridge_update_url.clone(), g.prefs.proxy_url.clone())
        };
        let res = runtime::check_bridge_updates(
            if url.trim().is_empty() { None } else { Some(&url) },
            &proxy_url,
        )?;
        push_log(&inner, "INFO", &format!("检查 Bridge 更新: {}", res.message));
        Ok(res)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn run_bridge_update(
    download_url: String,
    sha256_url: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let inner = state.inner.clone();
    let allow_exit = state.allow_exit.clone();
    let msg = tauri::async_runtime::spawn_blocking(move || {
        let proxy_url = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            g.prefs.proxy_url.clone()
        };
        push_log(&inner, "INFO", "开始下载 AgentDock Bridge 新版本...");
        let msg = runtime::download_and_prepare_bridge_update(&download_url, &sha256_url, &proxy_url)?;
        push_log(&inner, "INFO", &msg);
        Ok::<String, String>(msg)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))??;

    // Exit cleanly shortly after returning message so the updater script can overwrite and relaunch
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(350));
        allow_exit.store(true, Ordering::SeqCst);
        app.exit(0);
    });
    Ok(msg)
}

#[tauri::command]
async fn run_update(state: State<'_, AppState>) -> Result<String, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        let msg = runtime::run_core_update(&root, &proxy_url)?;
        push_log(&inner, "INFO", &msg);
        Ok(msg)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    runtime::open_external_url(&url)
}

#[tauri::command]
async fn pair_nexus(
    endpoint: String,
    pairing_code: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let ep = endpoint.trim().to_string();
    let code = pairing_code.trim().to_string();
    if ep.is_empty() || code.is_empty() {
        return Err("请填写 Nexus 地址与配对码".into());
    }
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        let manifest = runtime::read_manifest(&root);
        let binary = runtime::resolve_binary(&root, &manifest);
        let home_str = runtime::resolve_agentdock_home(&manifest)
            .to_string_lossy()
            .to_string();
        let root_str = root.to_string_lossy().to_string();

        runtime::run_cli_with_proxy(
            &binary,
            &[
                "nexus",
                "pair",
                "--endpoint",
                &ep,
                "--code",
                &code,
                "--agentdock-home",
                &home_str,
            ],
            &proxy_url,
        )?;
        runtime::run_cli_with_proxy(
            &binary,
            &["service", "restart", "--runtime-root", &root_str],
            &proxy_url,
        )?;
        push_log(&inner, "INFO", &format!("已配对 Nexus: {}", ep));
        Ok("Nexus 配对成功并已重启核心服务".into())
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
async fn unpair_nexus(state: State<'_, AppState>) -> Result<String, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, proxy_url) = {
            let g = inner.lock().map_err(|_| "状态锁异常")?;
            (g.runtime_root.clone(), g.prefs.proxy_url.clone())
        };
        let manifest = runtime::read_manifest(&root);
        let binary = runtime::resolve_binary(&root, &manifest);
        let home = runtime::resolve_agentdock_home(&manifest);
        let device_file = home.join("nexus").join("device.json");
        if device_file.is_file() {
            fs::remove_file(&device_file).map_err(|e| format!("移除配对凭据失败: {}", e))?;
        }
        let root_str = root.to_string_lossy().to_string();
        let _ = runtime::run_cli_with_proxy(
            &binary,
            &["service", "restart", "--runtime-root", &root_str],
            &proxy_url,
        );
        push_log(&inner, "INFO", "已断开 Nexus 配对");
        Ok("已断开 Nexus 配对".into())
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
fn open_dir(kind: String, state: State<AppState>) -> Result<(), String> {
    let root = {
        let g = state.inner.lock().map_err(|_| "状态锁异常")?;
        g.runtime_root.clone()
    };
    let target = if kind == "logs" {
        root.join("logs")
    } else {
        root
    };
    runtime::open_directory(&target)
}

#[tauri::command]
async fn create_desktop_shortcut(state: State<'_, AppState>) -> Result<String, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let msg = runtime::create_desktop_shortcut()?;
        push_log(&inner, "INFO", &msg);
        Ok(msg)
    })
    .await
    .map_err(|e| format!("后台任务异常: {}", e))?
}

#[tauri::command]
fn get_logs(state: State<AppState>) -> Result<Vec<String>, String> {
    let g = state.inner.lock().map_err(|_| "状态锁异常")?;
    Ok(g.logs.iter().cloned().collect())
}

#[tauri::command]
fn clear_logs(state: State<AppState>) -> Result<(), String> {
    let mut g = state.inner.lock().map_err(|_| "状态锁异常")?;
    g.logs.clear();
    Ok(())
}

fn spawn_watchdog_thread(app: AppHandle, inner: Arc<Mutex<SharedState>>) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(1));

        let should_check = {
            let mut g = match inner.lock() {
                Ok(g) => g,
                Err(_) => continue,
            };
            if g.prefs.watchdog_interval_min == 0 || g.manual_stopped || g.watchdog_state == "tripped" {
                false
            } else if let Some(cd) = g.cooldown_until {
                if Instant::now() >= cd {
                    g.cooldown_until = None;
                    g.watchdog_state = "running".into();
                    g.next_check_at = Some(
                        Instant::now()
                            + Duration::from_secs(g.prefs.watchdog_interval_min as u64 * 60),
                    );
                }
                false
            } else if let Some(next) = g.next_check_at {
                Instant::now() >= next
            } else {
                g.next_check_at = Some(
                    Instant::now() + Duration::from_secs(g.prefs.watchdog_interval_min as u64 * 60),
                );
                false
            }
        };

        if !should_check {
            continue;
        }

        let (root, proxy_url) = {
            match inner.lock() {
                Ok(g) => (g.runtime_root.clone(), g.prefs.proxy_url.clone()),
                Err(_) => continue,
            }
        };

        let check_once = || -> (bool, String) {
            let snap = runtime::get_full_snapshot(&root, &proxy_url);
            if !snap.core_running || !snap.healthy {
                return (false, "本地核心未运行或健康检查失败".into());
            }
            if !snap.public_origin.is_empty() && snap.tunnel_mode != "none" {
                let pub_res = runtime::check_public_endpoint(&snap.public_origin, &proxy_url);
                if let Ok(mut g) = inner.lock() {
                    g.last_public_check = Some(pub_res.clone());
                }
                if !pub_res.ok {
                    return (false, format!("公网探测失败: {}", pub_res.message));
                }
            }
            (true, "正常".into())
        };

        let (ok1, reason1) = check_once();
        let now_str = Local::now().format("%H:%M:%S").to_string();

        if ok1 {
            if let Ok(mut g) = inner.lock() {
                g.last_check_time = now_str;
                g.last_check_result = "正常".into();
                g.consecutive_restarts = 0;
                g.watchdog_state = "running".into();
                g.next_check_at = Some(
                    Instant::now() + Duration::from_secs(g.prefs.watchdog_interval_min as u64 * 60),
                );
            }
            let _ = app.emit("watchdog-updated", ());
            continue;
        }

        push_log(&inner, "WARN", &format!("看门狗首次检测异常（{}），10 秒后复检", reason1));
        if let Ok(mut g) = inner.lock() {
            g.watchdog_state = "retrying".into();
            g.last_check_time = now_str;
            g.last_check_result = "复检中".into();
        }
        let _ = app.emit("watchdog-updated", ());

        thread::sleep(Duration::from_secs(10));

        let still_active = inner
            .lock()
            .map(|g| !g.manual_stopped && g.prefs.watchdog_interval_min > 0)
            .unwrap_or(false);
        if !still_active {
            continue;
        }

        let (ok2, reason2) = check_once();
        let now_str2 = Local::now().format("%H:%M:%S").to_string();
        if ok2 {
            push_log(&inner, "INFO", "看门狗二次复检已恢复正常，取消重启");
            if let Ok(mut g) = inner.lock() {
                g.last_check_time = now_str2;
                g.last_check_result = "正常".into();
                g.watchdog_state = "running".into();
                g.next_check_at = Some(
                    Instant::now() + Duration::from_secs(g.prefs.watchdog_interval_min as u64 * 60),
                );
            }
            let _ = app.emit("watchdog-updated", ());
            continue;
        }

        let manifest = runtime::read_manifest(&root);
        let binary = runtime::resolve_binary(&root, &manifest);
        let root_str = root.to_string_lossy().to_string();
        let restart_res = runtime::run_cli_with_proxy(
            &binary,
            &["service", "restart", "--runtime-root", &root_str],
            &proxy_url,
        );

        if let Ok(mut g) = inner.lock() {
            g.last_check_time = now_str2;
            g.consecutive_restarts += 1;
            if restart_res.is_ok() {
                g.recovery_count += 1;
                g.last_check_result = "已触发自愈".into();
            } else {
                g.last_check_result = "自愈失败".into();
            }

            if g.consecutive_restarts >= 3 {
                g.watchdog_state = "tripped".into();
                g.next_check_at = None;
                g.cooldown_until = None;
            } else {
                g.watchdog_state = "cooldown".into();
                g.cooldown_until = Some(Instant::now() + Duration::from_secs(60));
            }
        }

        match restart_res {
            Ok(_) => push_log(
                &inner,
                "WARN",
                &format!("连续 2 次检测失败（{}），已自动重启服务并进入 60s 冷却", reason2),
            ),
            Err(e) => push_log(&inner, "ERROR", &format!("自动重启执行失败: {}", e)),
        }
        let _ = app.emit("watchdog-updated", ());
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let runtime_root = runtime::resolve_runtime_root();
    let prefs = load_prefs(&runtime_root);
    let start_background = std::env::args().any(|a| a.eq_ignore_ascii_case("--background"));

    let initial_wd_state = if prefs.watchdog_interval_min == 0 {
        "off".to_string()
    } else {
        "running".to_string()
    };
    let initial_next = if prefs.watchdog_interval_min == 0 {
        None
    } else {
        Some(Instant::now() + Duration::from_secs(prefs.watchdog_interval_min as u64 * 60))
    };

    let shared = Arc::new(Mutex::new(SharedState {
        runtime_root,
        prefs,
        manual_stopped: false,
        watchdog_state: initial_wd_state,
        next_check_at: initial_next,
        cooldown_until: None,
        last_check_time: "--:--:--".into(),
        last_check_result: "等待检测".into(),
        recovery_count: 0,
        consecutive_restarts: 0,
        last_public_check: None,
        logs: VecDeque::new(),
    }));
    push_log(&shared, "INFO", "AgentDock Bridge 已启动");

    let allow_exit = Arc::new(AtomicBool::new(false));
    let allow_exit_for_run = allow_exit.clone();
    let allow_exit_for_tray = allow_exit.clone();
    let shared_for_setup = shared.clone();
    let shared_for_tray = shared.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            open_or_focus_main_window(app);
        }))
        .manage(AppState {
            inner: shared,
            allow_exit,
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard,
            service_action,
            test_public_endpoint,
            set_watchdog_interval,
            save_proxy,
            toggle_takeover,
            toggle_autostart,
            save_settings,
            save_tunnel,
            component_action,
            set_privilege_mode,
            check_updates,
            check_bridge_updates,
            run_bridge_update,
            run_update,
            open_external_url,
            pair_nexus,
            unpair_nexus,
            open_dir,
            create_desktop_shortcut,
            get_logs,
            clear_logs,
        ])
        .setup(move |app| {
            let show_i = MenuItem::with_id(app, "show", "打开 AgentDock Bridge", true, None::<&str>)?;
            let restart_i = MenuItem::with_id(app, "restart", "重启服务", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出 AgentDock Bridge", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &restart_i, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("AgentDock Bridge")
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => open_or_focus_main_window(app),
                    "restart" => {
                        let inner_clone = shared_for_tray.clone();
                        let app_clone = app.clone();
                        thread::spawn(move || {
                            if let Ok(g) = inner_clone.lock() {
                                let root = g.runtime_root.clone();
                                let proxy_url = g.prefs.proxy_url.clone();
                                drop(g);
                                let manifest = runtime::read_manifest(&root);
                                let binary = runtime::resolve_binary(&root, &manifest);
                                let root_str = root.to_string_lossy().to_string();
                                let _ = runtime::run_cli_with_proxy(
                                    &binary,
                                    &["service", "restart", "--runtime-root", &root_str],
                                    &proxy_url,
                                );
                                push_log(&inner_clone, "INFO", "已从托盘菜单重启核心服务");
                                let _ = app_clone.emit("watchdog-updated", ());
                            }
                        });
                    }
                    "quit" => {
                        allow_exit_for_tray.store(true, Ordering::SeqCst);
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        open_or_focus_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _tray = tray_builder.build(app)?;

            if start_background {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.close();
                }
            }

            spawn_watchdog_thread(app.handle().clone(), shared_for_setup);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building AgentDock Bridge");

    app.run(move |_app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if !allow_exit_for_run.load(Ordering::SeqCst) {
                api.prevent_exit();
            }
        }
    });
}
