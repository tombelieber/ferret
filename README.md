<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/logo-light.svg">
    <img alt="Ferret — macOS Heat and Agent X-Ray" src="./docs/assets/logo-dark.svg" width="440">
  </picture>
</p>

<h3 align="center">Always-On Flight Recorder &amp; AI-Agent Hardware X-Ray for macOS — find what's heating your Mac in one frame, see why across continuous background logs, and stop runaway workloads safely.</h3>

<p align="center">1.7 MB native Rust binary &middot; Root-free <code>IOKit</code> GPU &amp; <code>WindowServer</code> CPU &middot; <code>0.0%</code> idle always-on monitor</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> &middot;
  <a href="#why-ferret">Why Ferret</a> &middot;
  <a href="#interactive-keys">Keys</a> &middot;
  <a href="#continuous-24h-monitor--advisor">24h Monitor</a> &middot;
  <a href="#for-ai-agents">AI Agents</a> &middot;
  <a href="./docs/product-spec.md">Contract</a>
</p>

<p align="center">
  <a href="https://github.com/tombelieber/ferret/releases"><img src="https://img.shields.io/github/v/release/tombelieber/ferret?style=flat-square&color=EA580C" alt="Release"></a>
  <a href="https://github.com/tombelieber/ferret/stargazers"><img src="https://img.shields.io/github/stars/tombelieber/ferret?style=flat-square" alt="Stars"></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/license-MIT-16A34A?style=flat-square" alt="MIT License"></a>
  <img src="https://img.shields.io/badge/macOS-Apple%20Silicon%20%26%20Intel-0F172A?style=flat-square&logo=apple" alt="macOS">
  <img src="https://img.shields.io/badge/binary-1.7%20MB-0284C7?style=flat-square" alt="Binary size">
  <img src="https://img.shields.io/badge/sudo-not_required-0F766E?style=flat-square" alt="Root-free">
</p>

<p align="center">
  <a href="#quickstart"><img src="https://img.shields.io/badge/Install-macOS_CLI-F97316?style=for-the-badge&logo=gnubash&logoColor=white" alt="Install macOS CLI"></a>
  <a href="https://github.com/tombelieber/ferret/releases/download/v1.0.0/ferret-demo.mp4"><img src="https://img.shields.io/badge/Watch-1080p_Demo-0284C7?style=for-the-badge&logo=youtube&logoColor=white" alt="Watch 1080p Demo"></a>
  <a href="./llms.txt"><img src="https://img.shields.io/badge/AI_Agents-llms.txt-0EA5E9?style=for-the-badge&logo=anthropic&logoColor=white" alt="llms.txt"></a>
</p>

<p align="center">
  &#11088; <em>Built for engineers &amp; vibe coders whose Mac fans spin up during parallel AI agent runs, WebGL tabs, and runaway builds.</em>
</p>

<div align="center">
  <a href="https://github.com/tombelieber/ferret/releases/download/v1.0.0/ferret-demo.mp4">
    <img src="./docs/assets/demo-reel.gif" alt="Ferret live Time-Machine TUI and 24h Advisor demo" width="820" />
  </a>
</div>

<p align="center">
  <a href="https://github.com/tombelieber/ferret/releases/download/v1.0.0/ferret-demo.mp4">Watch full 1080p MP4 with sound</a> &middot;
  <a href="./docs/assets/preview-strip.png">4-panel high-DPI reel</a> &middot;
  <a href="./CHANGELOG.md">Changelog</a> &middot;
  <a href="./SECURITY.md">Security model</a>
</p>

---

> **Honest telemetry:** Ferret reports measured CPU, `IOKit IOAccelerator` GPU active time, memory, and Apple `ProcessInfo.thermalState` as relative activity evidence. It never fabricates per-process watts, never claims `CONFIRMED LEAK`, and never signals a process without exact full-fingerprint confirmation.

## Why Ferret

Traditional monitors show raw process lists after your fan already spun down. Cleaners clean caches. **Ferret answers three engineering questions in under two seconds:** *what is heating my Mac right now*, *what burned CPU/GPU over the last 24 hours*, and *which exact process subtree is safe to stop*.

| Capability | `htop` / Activity Monitor | General Cleaners (`mo status`) | **Ferret `1.0.0`** |
| :--- | :--- | :--- | :--- |
| Root-free Apple Silicon per-process GPU% (`IOKit`) | No | System-level only | **Yes (device + per-process GPU% + GPU heat rank)** |
| Root-free `WindowServer` / foreign-UID CPU% | Activity Monitor only | Partial | **Yes (native `ps` supplement, zero `sudo`, honest `—` RAM)** |
| Zero cold-start **Time-Machine** sparklines on frame 1 | Cold start | Cold start | **Yes (hydrates 60 recent monitor readings in `< 20 ms`)** |
| Built-in **`Tab` 24h Advisor** + 1-key live PID jump | No | No | **Yes (`Tab` → `Enter` focuses & expands live offending PID)** |
| AI coding agent & worktree attribution | Raw `node` / `cargo` | No | **Yes (Antigravity, Claude Code, Codex, Cursor, `{repo} · cargo/bun/node`)** |
| Orphan / Stuck / Zombie / `POSSIBLE LEAK` signals | No | No | **Yes (`LaunchAgents`-aware allowlist, zero false alarms)** |
| Exact full-fingerprint graceful stop (`SIGTERM`) | Raw `kill` / `SIGKILL` | No | **Revalidates PID, start time, cmd, cwd, UID + before/after proof** |
| 24h background monitor footprint | N/A | N/A | **`0.0%` idle CPU · `~20 MiB` RAM · `~6.2 KiB`/sample (`~30h+` in `64 MiB`)** |

<details>
<summary><strong>See the 4-panel high-DPI walkthrough (Live Heat · 24h Advisor · Enter Jump · ? Shortcuts)</strong></summary>
<p align="center">
  <img src="./docs/assets/preview-strip.png" alt="Ferret 4-panel walkthrough" width="900" />
</p>
</details>

## Quickstart

Requires macOS (Apple Silicon `arm64` or Intel `x86_64`).

### Option 1 — One-Line Installer (Prebuilt Binary + SHA-256 Verification, No Rust Needed)

```bash
curl -fsSL https://tomtang3.ai/ferret/install.sh | bash
```

*(Direct GitHub raw mirror: `curl -fsSL https://raw.githubusercontent.com/tombelieber/ferret/main/install.sh | bash`)*

### Option 2 — Homebrew Formula

```bash
brew install --formula https://raw.githubusercontent.com/tombelieber/ferret/main/Formula/ferret.rb
```

### Option 3 — Cargo (Rust 1.88+)

```bash
cargo install --git https://github.com/tombelieber/ferret.git --tag v1.0.1 --locked
```

### First 30 seconds

```bash
# 1. Open the Time-Machine live dashboard (bare `ferret` == `ferret status`)
ferret

# 2. Print a single read-only snapshot for scripts or AI agents
ferret status --once --no-log

# 3. Turn on the opt-in read-only 24h background monitor (0.0% idle CPU, <= 64 MiB)
ferret monitor install
ferret monitor status

# 4. Run the deterministic workflow advisor (human or JSON)
ferret advise
ferret advise --since 24 --json

# 5. Optional: install native shell completions (zsh, bash, or fish)
ferret completion zsh > "${fpath[1]}/_ferret"
```

## For AI Agents

Tell Claude Code, Codex, Cursor, or Antigravity:

> Install and run Ferret to diagnose my Mac's heat and agent bottlenecks by reading `https://raw.githubusercontent.com/tombelieber/ferret/main/llms.txt`.

Ferret ships an agent-first [`llms.txt`](./llms.txt), reusable [`skills/ferret/SKILL.md`](./skills/ferret/SKILL.md), and [`.claude-plugin/`](./.claude-plugin/marketplace.json) metadata:

```bash
# Install the reusable Ferret agent skill (Claude Code, Codex, Cursor)
npx skills add tombelieber/ferret -a claude-code codex cursor -g -y
```

Non-interactive agent commands (strictly read-only):

```bash
ferret status --once --no-log --no-color   # Live CPU, IOKit GPU, anomalies, Apple thermal state
ferret advise --since 24 --json            # Deterministic findings + time-weighted workloads
ferret logs --last 5 --json                # Eval-ready sessions + `hygiene` summary
ferret monitor status --json               # LaunchAgent health, PID, retention hours
```

## Interactive Keys

Press **`?`** anywhere inside `ferret` to toggle the in-app Keyboard Shortcuts overlay.

| Key | Action |
| :--- | :--- |
| `↑` / `↓` | Move cursor · pick Advisor finding · review every frozen target during confirmation |
| `→` / `←` | Expand / collapse process tree, or ascend to parent |
| `Tab` | Switch `[1] Live Heat` ⇄ `[2] 24h Advisor` |
| `Enter` | In Advisor: **jump straight to live PID/workload** · In Confirmation: execute `SIGTERM` |
| `s` | Cycle sort mode: `Heat` (CPU+GPU) → `CPU` → `GPU` → `RAM` |
| `/` | Live incremental filter (`Enter` locks · `Esc` clears · `Backspace` edits) |
| `p` | Pause / resume live telemetry updates while inspecting |
| `Space` | Toggle selection on an actionable subtree (`○` / `●` / `◐`; `×` is protected) |
| `Delete` / `Backspace` | Open exact full-fingerprint graceful-stop confirmation |
| `r` | Refresh 24h Advisor findings from retained monitor logs |
| `e` | Copy privacy-safe AI diagnostic report (Live) or `24h AI Agent Brief` (Advisor) |
| `?` / `Esc` | Toggle keyboard shortcuts overlay, cancel confirmation, or clear filter |
| `q` / `Ctrl-C` | Exit cleanly and restore terminal state without changing any process |

Useful `status` flags:

```text
--watch                 force the live dashboard
--once                  print one snapshot and exit
--interval <seconds>    refresh interval (0.25–60, default 2)
--limit <count>         source cap (1–10; default 10 live, 5 once)
--no-color              disable ANSI colors (also honors NO_COLOR)
--no-log                disable automatic local observation logging
--log-dir <directory>   override private local log directory
```

## Continuous 24h Monitor & Advisor

```bash
ferret monitor install [--interval 10]   # installs user LaunchAgent com.ferret.monitor
ferret monitor status [--json]           # live PID, disk footprint, retained window
ferret monitor uninstall                 # stops & removes LaunchAgent (preserves saved logs)
ferret record --duration 1800            # bounded foreground recording (1–86400s)
ferret logs --last 3                     # local-time summary, heat episodes, CPU+GPU culprits
```

- **Low-priority finite cycles:** `com.ferret.monitor` runs finite 24-hour `ferret record --duration 86400` cycles (`Nice=10`, `LowPriorityIO=true`, `ProcessType=Background`). When one cycle completes, `launchd` starts the next finite cycle with zero memory drift.
- **Bounded private storage:** Stored exclusively in `~/Library/Logs/Ferret` (`0700` dir, `0600` files, no-follow symlink checks, single-writer lock). Rotates strictly its own validated journals at `4 MiB`/segment, max `16` segments (`64 MiB`), `7`-day retention (`~5.5–6.4 KiB`/sample → `~29–33h` at 10s).
- **Zero secret leakage & transparent update check:** Command arguments, full working directories, environment variables, and owner UIDs are never persisted to logs or copied to the clipboard. Historical logs grant **no stop authority**. Interactive TUI sessions perform at most one 24h non-blocking version check (`v`, `arch`, `macos` major, coarse `ram` bucket, `mon` flag; zero PII/UUID/IP) — `com.ferret.monitor` and `--once` are 100% offline. Opt out anytime with `DO_NOT_TRACK=1` or `FERRET_NO_UPDATE_CHECK=1` (details in [SECURITY.md](./SECURITY.md)).

## Architecture & Trust Contracts

Ferret keeps collection, macOS `IOKit` GPU deltas, foreign-UID CPU supplementation, attribution, history hydration, deterministic advising, full-fingerprint control safety, and rendering cleanly separated and independently tested (`137/137` tests, zero `unsafe` outside macOS FFI bindings, only 5 direct Cargo dependencies: `crossterm`, `libc`, `objc2-foundation`, `serde_json`, `sysinfo`).

- **Explicit non-goals:** No system/user-file cleanup, no cache purging, no fan/SMC control, no exact per-process watt claims, no `CONFIRMED LEAK` claims, no automatic killing, no `SIGKILL`, no notifications, and no mutating background daemons.
- Read the [product contract](./docs/product-spec.md), [diagnosis model](./docs/diagnosis-model.md), [verification evidence](./docs/verification.md), [security policy](./SECURITY.md), and [contributing guide](./CONTRIBUTING.md).

## License

Released under the [MIT License](./LICENSE).
