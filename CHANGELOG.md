# Changelog

All notable changes to Ferret are documented here.

## [1.0.1] — 2026-12-25

- **Transparent, zero-PII 24h update check (interactive TUI only):** At most one non-blocking version check per 24h (`v`, `arch`, `macos` major, coarse `ram` bucket, `mon` flag; zero UUID/IP/PII, 0 new Cargo deps) with `DO_NOT_TRACK=1` / `FERRET_NO_UPDATE_CHECK=1` opt-out; `com.ferret.monitor` and `--once` remain 100% offline.
- **Always-On Flight Recorder framing & short installer:** Updated README positioning and added `https://tomtang3.ai/ferret/install.sh` (alongside the direct GitHub raw mirror).

## [1.0.0] — 2026-12-24

First public stable release under the **MIT License**.

### Highlights
- **Dual-arch prebuilt macOS releases:** Native `darwin-arm64` (Apple Silicon) and `darwin-x86_64` (Intel) tarballs with `SHA256SUMS` verification via `install.sh`, plus `Formula/ferret.rb` and `ferret completion <zsh|bash|fish>`.
- **Time-Machine frame-1 hydration:** `ferret` / `ferret status` opens with instant recent CPU + `IOKit` GPU sparklines (`History`) and per-source `Monitor` trends hydrated in `< 20 ms` from retained background monitor journals.
- **`Tab`-switched `[2] 24h Advisor` + `Enter` live jump:** Deterministic evidence-backed bottleneck analysis inside the TUI (concurrent builds, duplicate build/search CLIs, chronic GPU hogs, orphan/possible-leak workers, Spotlight churn, thermal spikes) with 1-key jump to live offending PIDs and `e` clipboard AI briefs.
- **Root-free macOS telemetry & safety:** Native `IOKit IOAccelerator` device + per-process GPU%, root-free foreign-UID CPU% (`WindowServer`), honest unavailable memory/runtime markers (`—`), `LaunchAgents`-aware orphan allowlist, AI coding agent attribution (`Antigravity`, `Claude Code`, `Codex`, `Cursor`, `Windsurf`, `OpenCode`, `Aider`), and exact full-fingerprint `SIGTERM` confirmation.
- **37h+ live soak verified:** Opt-in read-only LaunchAgent (`com.ferret.monitor`) verified across automatic 24h cycle rollovers (`0.0%` idle CPU, `~20 MiB` RAM, `~6.2 KiB/sample`, `0` warnings).
- **AI-agent ready:** Ships `llms.txt`, reusable `skills/ferret/SKILL.md`, and `.claude-plugin/` metadata.

## [0.4.0] — 2026-12-23

- Time-Machine frame-1 hydration, `Tab` 24h Advisor with `Enter` live PID jump, `s`/`/`/`p`/`?` interactive controls, root-free foreign-UID CPU supplement, build-vs-search advice split, native `cargo`/`xcodebuild` attribution, and modular `src/tui/` split (`<= 600` lines per module).

## [0.3.0] — 2026-12-21

- Opt-in read-only macOS LaunchAgent (`ferret monitor install|status|uninstall`), deterministic `ferret advise`, compact JSONL storage (`-71.9%` bytes/sample), and SOTA local-first verification harness.

## [0.2.18–0.2.20] — 2026-12-20

- Root-free macOS `IOKit` GPU telemetry, `HOT GPU`/`STUCK`/`ORPHAN`/`ZOMBIE` signals with `LaunchAgents` allowlist, AI coding agent attribution, and eval-ready `ferret logs --json` `hygiene` summary.
