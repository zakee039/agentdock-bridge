<p align="center">
  <img src="src/assets/icon.png" alt="AgentDock Bridge" width="96" height="96" />
</p>

<h1 align="center">AgentDock Bridge</h1>

<p align="center">
  轻量级 Windows AgentDock 桌面控制台与自动重启看门狗（Tauri 2 + Rust + TypeScript）
</p>

<p align="center">
  <a href="#中文说明">中文</a> · <a href="#english">English</a> · <a href="https://github.com/zakee039/agentdock-bridge/releases">下载 Releases</a>
</p>

---

## 中文说明

**AgentDock Bridge** 是一个面向 Windows 的 AgentDock 轻量级绿色单文件桌面管理工具，用于替代高内存占用的原版 `agentdock-tray.exe`，提供服务启停控制、公网连通性检测、自动重启看门狗与完整的高级配置面板。

### 主要特性

- **极低后台内存占用**：关闭主窗口即销毁 WebView 进程，后台仅保留 Rust 系统托盘与看门狗线程（约 `30 MB` 内存，对比原版托盘约 `390 MB`）。
- **绿色单文件免安装**：单文件 `agentdock-bridge.exe`（约 11 MB）内嵌全部前端与图标资源，拷到任意目录双击即可运行；点击左上角图标可一键创建桌面快捷方式（已存在则自动跳过）。
- **自动重启看门狗（Watchdog）**：
  - 支持 `关 / 1 / 2 / 5 / 10 / 30 分钟` 定时巡检本地核心健康状态与公网 `/healthz` 端点。
  - 内置 **10 秒二次复检防抖**、**60 秒自愈冷却期**、**连续 3 次失败自动熔断**与手动停止自动挂起策略。
- **凭据解密与快捷操作**：调用 Windows DPAPI 安全解密展示本地 OAuth 密码与 Bearer Token，支持一键复制与公网延迟探测。
- **原版托盘接管与开机自启**：一键接管/恢复原版 `agentdock-tray.exe`，支持将自身写入注册表以 `--background` 静默开机自启（不影响 AgentDock 核心与隧道自启）。
- **完整高级设置面板**：
  - **网络凭据**：监听端口、OAuth Token 有效期、Bearer Token、Cloudflare Tunnel（`none` / `quick` / `named`）及 `cloudflared` 组件管理。
  - **浏览器**：开关 Chromium CDP 自动化及 `managed` / `reuse` / `specified` 连接模式。
  - **ACP（Coding Agent）**：管理内置 `Codex`、`Claude`、`Grok Build` 及自定义代理配置。
  - **MCP**：切换 MCP Apps 暴露模式（`full` / `compact` / `off`）。
  - **其它**：UAC 管理员提权/标准用户运行模式切换（失败自动回滚）、日志级别与目录快捷入口、Nexus 配对，以及 **AgentDock 核心与 Bridge 独立检查更新**。

### 使用方式

1. 前往 [Releases](https://github.com/zakee039/agentdock-bridge/releases) 下载最新绿色单文件 `agentdock-bridge.exe`。
2. 建议放到固定目录（如 `D:\Tools\agentdock-bridge.exe`）后双击运行。
3. 可按需点击**「接管原版」**、**「开机自启」**以及左上角图标创建桌面快捷方式。

> **运行前提**：Windows 10/11（需已安装 Microsoft Edge WebView2 Runtime，Win11 默认内置）及本机已安装的 AgentDock 核心（默认位于 `%LOCALAPPDATA%\AgentDock`）。

### 本地开发与构建

```bash
npm install                   # 安装前端依赖
npm run dev                   # 启动 Tauri 本地开发模式
npm run check                 # TypeScript 类型检查
npx tauri build --no-bundle   # 编译绿色单文件 agentdock-bridge.exe
npm run build                 # 同时构建绿色版与 NSIS 安装包
```

推送 `v*` 格式标签（如 `git tag v0.1.0 && git push origin v0.1.0`）或在 Actions 页面手动触发 `Release Portable Windows EXE`，将自动编译并发布绿色单文件与 `.sha256` 校验文件至 GitHub Releases。

---

## English

**AgentDock Bridge** is a lightweight, standalone portable Windows desktop controller and auto-restart watchdog for AgentDock, built with **Tauri 2 + Rust + TypeScript**. It can cleanly replace or take over from the original `agentdock-tray.exe`.

### Highlights

- **Minimal memory footprint**: Closing the main window destroys the WebView process and keeps only the Rust tray icon and watchdog thread running (~`30 MB` RAM vs ~`390 MB` for the original tray).
- **Single-file portable EXE**: `agentdock-bridge.exe` bundles all frontend assets and icons with no external DLLs required. Click the top-left logo to create a Desktop shortcut (automatically skipped if it already exists).
- **Auto-restart Watchdog**:
  - Configurable `Off / 1 / 2 / 5 / 10 / 30 min` polling for both local core health and public `/healthz` reachability.
  - Built-in **10s double-check debounce**, **60s recovery cooldown**, **3-failure circuit breaker**, and automatic suspension on manual stop.
- **Credentials & Diagnostics**: Decrypts local OAuth password and Bearer token via Windows DPAPI, with one-click copy, live latency probing, and an in-app runtime log viewer.
- **Tray Takeover & Autostart**: One-click takeover/restore of the original `agentdock-tray.exe` and background autostart (`--background`) via `HKCU\...\Run`.
- **Full Settings Panel**:
  - **Network & Credentials**: Listen port, OAuth access token TTL, Bearer token, Cloudflare Tunnel (`none` / `quick` / `named`), and `cloudflared` component actions.
  - **Browser**: Toggle Chromium CDP automation with `managed` / `reuse` / `specified` connection modes.
  - **ACP (Coding Agent)**: Built-in `Codex`, `Claude`, `Grok Build`, and custom agent profiles.
  - **MCP**: Switch MCP Apps exposure mode (`full` / `compact` / `off`).
  - **Other**: UAC elevated/standard privilege mode switching with rollback, log level & folder shortcuts, Nexus pairing, and separated update checks for **AgentDock Core** and **AgentDock Bridge**.

### Getting Started

1. Download the portable `agentdock-bridge.exe` from [Releases](https://github.com/zakee039/agentdock-bridge/releases).
2. Place it in a permanent folder (e.g. `D:\Tools\agentdock-bridge.exe`) and launch it directly.
3. Optionally enable tray takeover, boot autostart, and click the top-left icon to create a Desktop shortcut.

> **Requirements**: Windows 10/11 with Microsoft Edge WebView2 Runtime (preinstalled on Windows 11) and an existing local AgentDock installation (`%LOCALAPPDATA%\AgentDock`).

### Development & Release

```bash
npm install                   # Install dependencies
npm run dev                   # Run Tauri in dev mode
npm run check                 # TypeScript type check
npx tauri build --no-bundle   # Build portable agentdock-bridge.exe
npm run build                 # Build portable exe + NSIS installer
```

Pushing a `v*` tag (e.g. `v0.1.0`) or manually dispatching `Release Portable Windows EXE` in GitHub Actions automatically builds and publishes `agentdock-bridge.exe` along with its SHA256 checksum to GitHub Releases.
