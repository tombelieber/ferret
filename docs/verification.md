# Ferret Verification Evidence

Date: 2026-08-04

Machine: owner's macOS development machine

Scope under test: Ferret V0.2 interactive investigation and graceful-stop release candidate

## Automated gates

The following commands passed:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

Result: 75 tests passed across CLI parsing, the `mo status`-style dashboard contract, per-rank process subtotals, root/child Details parity, aggregate history across child-process churn, consumer-readable fixed-`GB` memory formatting, exact raw-byte export accounting, privacy-safe ANSI-free AI export, installed-Mac capacity and focused-workload share context, `Shared` treatment for non-comparable Docker/WindowServer intermediaries, Mole-style cursor/selection states, circular top/bottom navigation, full-width active-row highlighting, fixed and labelled parent/child bar alignment at normal and 48-character widths, explicit nested `├─`/`└─`/`│` tree depth, yellow suspected-leak warning semantics, heat-first recent-CPU ranking despite a competing heavy-I/O warning, a human-readable Details summary, exact `× Protected` reasons, directly identified current-user app selection, prioritized tall-terminal evidence, uninterrupted parent/child rank grouping, shared activity scaling, stable selection, frozen confirmation evidence, fresh full-fingerprint revalidation, current-user ownership, protected/virtualization targets, exact signal-set isolation, one bounded same-fingerprint SIGTERM retry, rejection of a changed fingerprint before retry, pageable per-target result reporting, attribution, visible bounded CPU/RSS/I/O history, conservative leak language, deduplicated evidence, respawn evidence, Docker context, live collection, app integration, and Apple thermal state.

## Live terminal UX

The release binary was exercised in a real PTY. It entered the alternate screen, hid the cursor, showed `Loading...`, rendered the load header and fixed 16-cell ranked rows, retained the `➤` cursor while ranks changed, and applied one continuous full-width active background across the current row. Root tokens such as `#1(57)`, `#4(34)`, and `#6(34)` showed the recursively counted process subtotal without moving parent or child bars. Down moved the background between live roots while preserving CPU-bar and selection-state colors. Right expanded live Spotify and Codex/ChatGPT process trees, kept every child directly beneath its parent before the next rank, and rendered every parent/child bar at one fixed column on the labelled shared scale. Expanding Spotify to two levels produced sibling branches `├─`/`└─` and grandchild guides `│  ├─`/`│  └─`, making the exact depth visible without shifting its activity bars. Moving the cursor into a child kept the full-width highlight and changed the Details section to that process. Taller-terminal evidence showed PID/parent identity, CPU/memory/disk trends, and `readings since Ferret opened`; the interactive frame exposed neither raw `OBSERVED` nor `samples` labels. The session accepted q, restored the cursor, and returned to the original terminal screen. Rendering is bounded to the current terminal height. Confirmation freezes PID/start time, full command, cwd and owner; Up/Down reviews every target one at a time without truncating the authority set.

The installed `0.2.14` binary was then focused on the live `Browser rendering` root at `21.1 GB` and `34 processes`. Pressing `e` displayed `✓ Copied for AI · Browser rendering · 34 processes`. After `q` restored the terminal, `pbpaste` returned the `Ferret AI diagnostic report` header, one exact-accounting line with `difference: 0 bytes`, and 31 role-labelled Chrome rows (`Renderer`, `GPU`, `Network`, or `Utility`). The clipboard report contained no ANSI escapes, `/Users/` or `/Applications/` paths, or `--type=` arguments. A separate live export of the focused Codex/ChatGPT root contained all 57 process rows, including descendants that were collapsed or off-screen.

At a screenshot-matched `130x32` PTY, the installed binary rendered a Mole-style `❊ Details` divider followed by exactly four aligned rows: `Status`, `CPU`, `Memory`, and `Workload`. The CPU row distinguished `recent` from `now` after the next live reading, the workload row combined `39 processes` with runtime, and only the single global navigation footer remained. A taller terminal continued to expose prioritized PID and CPU/memory/disk trend evidence.

At `130x45`, the `0.2.15` release showed the same rich history hierarchy for a root and its child. The Codex/ChatGPT root displayed aggregate `CPU trend █▃▂▂`, `Mem trend 14.2 GB → 14.2 GB`, and `Disk █▃▄▂`, each with four live readings. Moving into child PID 711 displayed the same three rows for that exact process, followed by its process-only `Folder` and `Owner` fields. A deterministic two-process browser fixture also proved that a renderer joining on reading three does not collapse the root history to one reading: the older group samples remain, and the renderer contributes only from its first real observation.

A deterministic TUI fixture set the cursor target to the conservative `POSSIBLE LEAK` state. Color mode rendered both `⚠ SUSPECTED LEAK` and its process-level supporting evidence with the yellow ANSI warning style; no-color mode retained the same language without escape codes.

The release TUI was also observed re-ranking only by recent rolling CPU. One live frame ordered `85.0%`, `51.6%`, `10.4%`, `3.9%`, and `2.3%` as ranks 1–5. On a later reading Codex/ChatGPT at `38.5%` moved above Docker at `35.6%` and became rank 1, while the stable cursor remained attached to Docker at rank 2. The public regression fixture independently proves that Spotify at `80.0%` ranks above Notion at `5.0%` even when Notion carries a heavy-disk-activity warning.

The live and `--once` renderers place a dimmed `RANK(N)  RECENT CPU  CPU%  MEMORY  SOURCE` header immediately above the ranked rows. A real PTY frame aligned `RECENT CPU` with the 16-cell activity bar, `CPU%` with values up to `184.4%`, `MEMORY` with fixed-unit values such as `21.1 GB`, `13.8 GB`, `0.5 GB`, and `<0.1 GB`, and `SOURCE` with the tree/label column. The same frame showed `Memory  128 GB installed · app use below`, while the focused browser workload Details row translated `21.1 GB` to `About 15% of this Mac · Stable`. The dedicated renderer tests compare actual Unicode character columns rather than byte offsets and prove the complete header remains visible at the 48-character minimum width; the live renderer shortens only the bar at widths 48–50 to preserve every label. A misleading prototype that derived “used” memory by subtracting macOS available memory from total was rejected during live verification because those counters are not complementary on macOS.

## Installed binary

`cargo install --path . --force --locked` replaced the previous binary. `ferret --version` returned `ferret 0.2.15`, and both the interactive selector and `ferret status --once --no-color --limit 2` completed successfully using the installed binary. The snapshot renderer retains `RANK(N)` root subtotals. The release and installed executable SHA-256 values matched: `0258e09310fe5f2ddf1f7a5da9ce04a0d461888b3407425a963b9189c53b6b42`.

## Safety integration

The production entry point wires Delete to confirmation only. Enter uses only the immutable confirmation set, rejects a later child or changed command/cwd/owner, deduplicates confirmed parent/child overlap, requires verified current-user ownership, rejects protected/uncertain/virtualization targets, freshly refreshes and revalidates PID/start time, command, cwd and effective owner UID, and only then requests `SIGTERM`. After a 750 ms grace period, only a still-live target with the same full frozen fingerprint may receive one bounded SIGTERM retry. A new PID or changed fingerprint is never retried. Every target outcome remains auditable in a pageable result panel. Fake-backend integration tests prove that no signal occurs before approval, after identity or metadata mismatch, or for a process that appeared after the prompt. Controlled real-process stops are recorded below.

## Spotify application stop E2E

The installed `ferret 0.2.10` binary was tested against a freshly launched Spotify process tree at 17:26 HKT. Spotify had root PID `63807` and seven total application processes. The live TUI ranked Spotify, Space selected all seven exact processes, and Delete opened the frozen confirmation with root PID/start time, full command, cwd and owner UID 501. No signal was sent before Enter.

The original E2E exposed a real application behavior: Spotify root PID `60135` survived its first SIGTERM and recreated helpers. The regression fix keeps the action graceful and within the original authority boundary: after 750 ms it revalidates the same complete frozen fingerprint and retries SIGTERM once. It never uses SIGKILL and never includes a new PID.

The retest showed the exact retry and final proof:

```text
✓ Stopped 7 processes
CPU 24.6% → 0.0%
Memory 1.5G → 0B
Thermal Nominal → Nominal
↳ PID 63807 · start 1785749184 · SIGTERM sent · bounded retry sent
```

Independent macOS checks returned `application "Spotify" is running = false` and zero processes under `/Applications/Spotify.app/`. Pressing q exited with status 0 and emitted the cursor-show and alternate-screen-leave terminal sequences.

Pass: the installed product performed the complete select, confirm, bounded graceful retry, live outcome, independent process-exit verification, and terminal-restoration path against Spotify.

## Controlled heat-source E2E

A disposable Node process with four CPU-bound worker threads was started from the Ferret repository after the full-fingerprint safety change. The newly installed binary ranked the source first at roughly 364% CPU and froze its exact identity (`PID 37339`, start time `1785697996`), full command, cwd, and owner `UID 501` in the confirmation panel. Enter produced:

```text
✓ SIGTERM sent to 1 process
↳ PID 37339 · start 1785697996 · SIGTERM sent
✓ Stopped 1 process
CPU 364.0% → 0.0%
Memory 95.4M → 0B
Thermal Nominal → Nominal
```

`ps -p 37339` returned no process, and Ferret restored the cursor and original terminal screen when q exited.

Pass: the intended user-owned workload was identified, no signal was sent before confirmation, only graceful `SIGTERM` was requested, the exact process disappeared, and the before/after outcome was visible.

## Live Docker attribution

The release binary grouped the Docker backend and Apple Virtualization VM into one source:

```text
Docker · demo-api
demo-api: 8 containers
```

The source remained `LIKELY` because Compose ownership does not prove which container consumed the host VM CPU.

## Live thermal state

The macOS integration test and release binary both returned a documented Apple thermal state using `ProcessInfo.thermalState`. At verification time the machine reported `Nominal`.

## Watch overhead

`target/release/ferret status --limit 5 --interval 1` ran in a real PTY while an external process sampled Ferret every second:

```text
samples=1.0,0.9,0.9,0.9,0.9
average_cpu=0.92%
resident_memory=51.6-51.8 MiB
```

This is a measured V0.2 baseline, not an acceptance threshold. The collector intentionally tracks bounded per-process history for live trends; performance optimization remains future work if longer sampling shows user-visible impact.

## Docker evidence correction (0.2.16)

The regression with an idle Compose container and a standalone worker first failed because the VM rank was named after the Compose project. The corrected source remains `Docker VM · shared`, retains standalone containers, and joins guest CPU by full container ID without adding it to host CPU. Parser tests cover reordered readings, missing/invalid metrics, duplicate IDs, stale/replaced containers, bounded display and unsafe names.

Integration tests use the real DashboardApp, live renderer and clipboard boundary. At 80×24 and 130×24, the protected Docker root retains a compact Guest CPU row with the reading's age and container name. At 130×45 the fuller evidence and AI report retain the measured standalone worker while omitting working directories. Attempting selection/confirmation still sends no signal to the VM.

Read-only helper tests cover output limits, deadlines when descendants inherit stdout, and cancellation/reaping on inspector drop. A release-binary PTY observation exited through q with status 0; five Ferret CPU readings were 1.1%, 0.0%, 0.5%, 3.0% and 0.1%. This short observation is not a long-run overhead benchmark. The live workload ranking changed during observation; no claim of a measured physical temperature reduction is made.

The complete repository gate passed: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (86 tests), and `cargo run -- status`. Compilation was limited to two jobs. Live Docker observations were also exercised through the snapshot entry point. Container readings use the active Docker CLI context and remain separate evidence from the Mac VM's CPU.

## Retained observation journals (0.2.17)

The full gate passed with compilation limited to two jobs: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (99 tests), and the real `cargo run -- status` entry point. The optimized candidate also built with `--locked`.

CLI integration checks run finite recorders through the actual binary, read their observations after exit with `logs` in JSON and human form, interrupt an owned recorder with SIGINT, verify its completion marker and lock recovery, reject invalid/unbounded options before storage, and confirm that `status --once --no-log` creates no journal directory. Human summaries include readable UTC timestamps and process CPU peaks.

Storage regressions cover 0700/0600 permissions, single-writer locking, rotation, retention bounds, expiry, unrelated-file preservation, interrupted final records, leaf/ancestor symlinks, and unsafe lock redirection. The privacy regression places a secret and `.app/Contents` inside a process argument and proves neither arguments, full working directory nor owner identity cross the journal boundary. Replacement Docker containers keep complete distinct IDs; a deliberately mismatched cached age cannot replace the fixed batch wall timestamp. Recorder clock-budget cases cover sleep and wall-clock rollback without putting the live Mac to sleep.

Independent review found and rechecked the privacy, identity, directory traversal, recording cadence, and cached timestamp boundaries. Status writes only available dashboard readings, so its save interval is rounded up to the next refresh. Headless recording is finite; no daemon, automatic restart, notification or workload action was added.

## Native GPU telemetry, anomaly signals, and heat episodes (0.2.18)

Added root-free macOS GPU telemetry via `IOKit` `IOAccelerator` + `AGXDeviceUserClient` `AppUsage` (`src/gpu.rs`, zero new Cargo dependencies), privacy-safe anomaly detection (`src/anomaly.rs`: `HOT GPU`, `STUCK`, `ORPHAN`, `ZOMBIE`), `ProcessState` mapping in `src/collector.rs`, combined CPU+GPU rolling heat-first ranking, inline GPU/anomaly badges and GPU Details/trend lines, and heat-episode/anomaly/GPU reporting in `ferret logs`.

The full gate passed: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (109 passed, 0 failed), and live `cargo run -- status --once --no-log`. A live PTY session of `ferret status --no-log` rendered the `GPU` header and `Heat Sources` and exited cleanly via `q` with status 0. A live 4-second `ferret record --duration 4 --interval 1` session captured real `IOKit IOAccelerator` device/renderer/process GPU percentages (`Google Chrome Helper`, `Antigravity Helper`, `WindowServer`), a heat episode, and a genuine user-owned `PPID=1` orphan `node` worker (`~23.4 KiB` per sample, well below the `64 KiB` line cap), while pre-0.2.18 JSONL logs remained readable.

Privacy and safety regressions confirmed command arguments, full working directories, and owner UIDs never cross the journal boundary, normal macOS `.app` bundles / system daemons / foreign-owned workers are never flagged as orphans, and unknown/protected targets remain non-actionable even when flagged.

## Dogfooding polish (0.2.19)

Live dogfooding of `0.2.18` surfaced five real usability gaps: `ferret logs` hid the GPU culprit on CPU-dominated heat episodes, lacked a 1-line summary and session-wide `possible_leak` check, printed raw UTC instead of local time, `--once` lacked inline anomaly badges and jittered columns at `CPU% >= 1000%`, and compact `80x24` `Details` dropped `Workload` on GPU-hot rows. Fixed all five across `src/process.rs`, `src/app.rs`, `src/render.rs`, `src/tui/` (originally `tui.rs`, split in `0.4.0`), and `src/logging/report.rs`, including combined CPU+GPU child sorting and `1%` inline GPU badge parity.

## LaunchAgent allowlist, AI agent attribution, and eval hygiene (0.2.20)

Added cached macOS `LaunchAgents` plist inspection (`src/launch_agents.rs`, zero new crates; XML + CoreFoundation binary fallback) so intentional user services like `local.agent-rsi.observer` are excluded from `ORPHAN` flags while unrelated `node`/script orphans sharing the same interpreter remain caught. Added verified same-user parent-chain attribution for AI coding agent subprocesses (`Antigravity`, `Claude Code`, `Codex`, `Cursor`, `Windsurf`, `OpenCode`, `Aider`) kept separate from the host IDE root and excluding Apple system paths such as `CursorUIViewService`. Added an additive `hygiene` summary object to `ferret logs --json`.

## Continuous background monitor and workflow advisor (0.3.0)

Added opt-in read-only macOS LaunchAgent management (`src/monitor_service.rs`: `ferret monitor install|status|uninstall`, label `com.ferret.monitor`, `Nice=10`, `LowPriorityIO=true`, `ProcessType=Background`, finite 24-hour `ferret record --duration 86400` cycles) and deterministic, evidence-backed workflow advising (`src/advise.rs`: `ferret advise [--since <hours>] [--from <ms>] [--to <ms>] [--json] [--log-dir <dir>]`). Compacted JSONL observations in `src/logging/mod.rs` (omitting null/empty/default/sleeping/zero-CPU fields and inert rows; keeping anomalous, active CPU/GPU >= 0.5%, 256 MiB+ RSS, and zombie rows up to 24 processes) and filtered mild single-sample `Nominal` blips from `ferret logs` heat episodes.

The full gate passed: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (126 passed, 0 failed), and live `cargo run -- status --once --no-log`. Built and installed `ferret 0.3.0` (`cargo build --release --locked && cargo install --path . --locked --force`). Live `ferret monitor install` started `com.ferret.monitor` at `PID 75490` (`0.0%` CPU, `16.8 MiB` RSS) writing compact samples at `6,352–6,712 bytes` (`avg 6,532.0 bytes`, down 71.9% from `23,245.8 bytes`), extending retention inside the unchanged `64 MiB` / `16`-segment cap to `~28.1h` at a 10-second interval. Live `ferret monitor status --json` reported `"running": true, "state": "running", "pid": 75490` (after fixing top-level `launchctl print` parsing so nested `state = active` endpoint lines cannot override `state = running`). Live `ferret advise` analyzed 2,537 retained readings (`3h33m`, 3 sessions, 0 warnings) with zero false positives.

## Dependency security patch and SOTA local-first harness

Upgraded `serde`, `serde_core`, and `serde_derive` from yanked `1.0.229` to `1.0.230`, and `serde_json` from `1.0.154` to `1.0.157`, resolving `RUSTSEC-2026-0649`, `RUSTSEC-2026-0650`, and `RUSTSEC-2026-0659`. Pinned Rust `1.100.1` (`rust-toolchain.toml`), marked `publish = false` in `Cargo.toml`, and added `deny.toml` (`yanked = "deny"`, license allowlist, wildcard/unknown-source bans). Replaced hardcoded personal paths in test fixtures with portable `/opt/dev/...` and `/var/tmp/...` paths so `privacy-safety` reports 0 violations.

Vendored `@tomtang/harness` `1.3.0` into `tools/harness/` (`tools/harness.manifest.json`), configured `harness.config.json`, `tools/size-ratchet.json`, `tools/speed-budgets.json`, `tools/worktree-new.mts`, `tools/cargo-shard.sh` (preserving `CARGO_HOME`/`RUSTUP_HOME` inside isolated shard `HOME` sandboxes), 4 Cargo test shards, and `GIT_DIR`-scrubbed `.githooks/pre-commit` + `.githooks/pre-push`. Verified `audit` `10/10 (SOTA Complete)`, `lint` `0 violations (P50 0.05s)`, `privacy` `0 violations`, `.githooks/pre-commit` `0.278s`, `check` `P50 0.69s` (cached receipt reuse), `typecheck` `P50 0.49s`, `test` `P50 5.62s` (`126/126` passed), 4/4 `shards` passed in `1.84s`, `cargo audit` `0` vulnerabilities (1 informational transitive warning: `rustix 1.1.4` `RUSTSEC-2026-0486` via `crossterm 0.29.0`), and `cargo deny check` `advisories ok, bans ok, licenses ok, sources ok`. Reinstalled `~/.cargo/bin/ferret` with zero yanked warnings and restarted `com.ferret.monitor` (`PID 83190`).

## Time-Machine TUI, live 24h Advisor tab, foreign-UID CPU, and TUI split (0.4.0)

Added frame-1 Time-Machine history hydration (`src/history_hydrate.rs`, `src/logging/reader.rs` walking newest-to-oldest across up to 6 retained segments and stopping at 60 samples), the `Tab`-switched `[2] 24h Advisor` view with word-wrapped `Evidence`/`Action` and `Enter` 1-key live PID/workload jump (`src/tui/advisor_view.rs`), pro TUI controls (`s` Heat/CPU/GPU/RAM sort cycle, `/` live incremental filter, `p` pause/resume, `r` advisor refresh, `e` 24h AI Agent Performance Brief export), root-free foreign-UID macOS CPU supplement (`src/macos_cpu.rs` via `/bin/ps -ax -o pid=,uid=,%cpu=` so `WindowServer` and root daemons report real CPU% while staying `×` protected), native build-tool attribution (`src/process.rs`, `src/process_classify.rs`: `cargo`/`rustc`/`xcodebuild`/`swiftc` no longer fold under ancestor `node` wrappers), and build-vs-search CLI deduplication advice split (`src/advise.rs`, `src/advise_format.rs`). Split the monolithic 2,203-line TUI module into `src/tui/` (`mod.rs`, `types.rs`, `tree.rs`, `dashboard.rs`, `advisor_view.rs`, `inspector.rs`, `tui_tests.rs`) and removed both the old TUI file and `src/process.rs` from `tools/size-ratchet.json` legacy baselines (every non-test file under `src/tui/` and `src/process.rs` is `<= 600` lines).

The full SOTA gate passed: `tom-harness audit` `10/10 (SOTA Complete)`, `tom-harness lint` `0 violations`, `tom-harness privacy` `0 violations`, `tom-harness check` (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo deny --offline check`, `cargo test`: `137 passed, 0 failed`), `tom-harness shards` `4/4 PASS`, `cargo audit` `0` vulnerabilities (1 allowed transitive warning `rustix 1.1.4` `RUSTSEC-2026-0486`), and `cargo deny check` `advisories ok, bans ok, licenses ok, sources ok`. Launch-readiness polish additionally eliminated the Unix-epoch (`20809d`) runtime artifact and `0 GB` memory misreport on foreign-owner processes (`—` + `Runtime unavailable` / `Unavailable · owned by another user`), added the `?` Keyboard Shortcuts overlay, added `ferret completion <zsh|bash|fish>`, added OSS launch packaging (`install.sh`, `Formula/ferret.rb`, `tools/package-release.sh`, `llms.txt`, `skills/ferret/SKILL.md`, `.claude-plugin/`, `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`), and shipped a Hypit-grade README with validated adaptive dark/light SVG logos, `GATE G5: PASS` (15/15) 1080p demo video + `felt-piano` audio, `4.1 MiB` GitHub-Camo `docs/assets/demo-reel.gif`, and `1600×908` `docs/assets/preview-strip.png`.

## Public 1.0.0 release qualification (2026-12-24)

Licensed under MIT (`LICENSE`, `Cargo.toml` `license = "MIT"`, `Formula/ferret.rb` `license "MIT"`). Scrubbed remaining private sample project names from test fixtures and docs, squashed pre-launch private history onto a clean initial public commit authored with the maintainer's GitHub noreply email, and verified `37h+` continuous live soak of `com.ferret.monitor` across automatic 24h cycle rollover (`10,428` retained samples, `~6.2 KiB/sample`, `0` warnings). Verified dual-architecture release packaging (`ferret-darwin-arm64.tar.gz` and `ferret-darwin-x86_64.tar.gz` + `SHA256SUMS`), full SOTA gate (`audit 10/10`, `lint 0 violations`, `privacy 0 violations`, `137/137` tests, `4/4` shards, `cargo audit`, `cargo deny check`), and end-to-end live `install.sh` download/checksum installation against the published `v1.0.0` GitHub Release.

## Honest limits

- Rankings estimate likely heat contribution from sustained CPU + measured GPU active-time activity; they are not per-process watt measurements.
- Per-process GPU attribution relies on macOS `IOAccelerator` user-client counters and does not map shared Chrome GPU work back to individual browser tabs.
- Repository attribution depends on available cwd and parent-process evidence.
- Docker project names establish ownership context, not per-container heat share.
- WindowServer correlation does not prove which app triggered every redraw.
