# AgentDock Bridge

Lightweight Windows desktop controller & auto-restart watchdog for [AgentDock](https://github.com/zakee039/agentdock-bridge), built with **Tauri 2 + Rust + TypeScript**.

## Features

- **Low-overhead tray residency**: Closing the main window destroys the WebView and keeps only the Rust tray icon & watchdog thread (~30 MB RAM vs ~390 MB for the original tray).
- **Auto-restart watchdog**: Configurable 1 / 2 / 5 / 10 / 30 min interval checking both local core health and public `/healthz` endpoint, with 10s double-check debounce, 60s cooldown, and 3-failure circuit breaker.
- **Credentials & quick actions**: DPAPI decryption for local OAuth password & Bearer token, one-click copy, public endpoint latency test, and click-logo desktop shortcut creation.
- **Takeover & autostart**: One-click takeover of the original `agentdock-tray.exe` and Windows `Run` registry background autostart (`--background`).
- **Full settings panel**: Port & OAuth TTL, Cloudflare Tunnel (`none` / `quick` / `named`), Chromium CDP browser automation, Coding Agent (ACP) profiles, MCP Apps mode, UAC elevated privilege switching, Nexus pairing, and separated update checks for AgentDock Core & AgentDock Bridge.

## Usage

Download the standalone portable `agentdock-bridge.exe` from [Releases](https://github.com/zakee039/agentdock-bridge/releases) and run it directly (requires Windows 10/11 with Edge WebView2 Runtime and an existing local AgentDock installation).

## Development

```bash
npm install
npm run dev              # Start Tauri dev mode
npm run check            # TypeScript check
npx tauri build --no-bundle  # Build portable single-file agentdock-bridge.exe
npm run build            # Build portable exe + NSIS installer
```
