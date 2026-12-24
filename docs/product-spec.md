# Ferret 1.0 Product Contract

Status: authoritative

Date: 2026-12-24

## Promise

Ferret tells a Mac user what understandable workload is consuming resources, why it is suspicious, how it changes over time, and whether an explicitly confirmed graceful stop improves the machine.

## Primary experience

`ferret status` opens a live, Mole-style terminal dashboard. `ferret status --once` remains a read-only, script-friendly snapshot.

```text
Load   3.64 / 2.70 / 2.51, 18 cores
Memory  128 GB installed · app use below

❊ Heat Sources · 2 selected · shared 0–100% scale  ╌╌╌╌╌╌
   RANK(N)  RECENT CPU     CPU%    MEMORY SOURCE
➤ ◐ #1(4)   ████████████░░░░  76.2%   2.4 GB ▾ sample-web · bun
  ◐          █████████████░░░  81.0%   1.4 GB   ↳ ▾ bun test
          ⚠ POSSIBLE LEAK · +31.8 MB/min over 10m
  ●       ███████████░░░░░  68.0%   0.4 GB     ↳ · node worker
  ○       ██░░░░░░░░░░░░░  13.0%   0.6 GB     ↳ · Chromium
  ○ #2(39)  █████░░░░░░░░░░░  31.2%   2.0 GB ▸ Codex / ChatGPT
  × #3(1)   ██░░░░░░░░░░░░░░  13.4%    Shared ▸ WindowServer · correlated

↑↓ Move  ←→ Collapse/expand  Space Select  Delete Stop  e Copy for AI  q Exit
```

## Interaction contract

| Key | Result |
|---|---|
| `Up` / `Down` | Move through visible rows; in Advisor, move between findings; while confirming, review every frozen exact target |
| `Right` | Expand a node; when already expanded, move to its first child |
| `Left` | Collapse a node; when already collapsed, move to its parent |
| `Tab` | Switch between `[1] Live Heat` and `[2] 24h Advisor` (triggering a fresh read-only advisor load) |
| `s` | Cycle live sort mode: `Heat` (combined CPU+GPU) → `CPU` → `GPU` → `RAM` |
| `/` | Enter live incremental substring filter (`Enter` locks, `Esc` clears, `Backspace` edits) |
| `p` | Pause / resume live telemetry updates while keeping inspection and selection responsive |
| `r` | Refresh `[2] 24h Advisor` from retained logs |
| `Space` | Toggle the stable-identity selection for an actionable node/subtree |
| `Delete` / macOS `Backspace` | Open the exact-target stop confirmation; never signal immediately |
| `Enter` | In Advisor: jump to the live offending PID or workload in `[1] Live Heat` (historical-only findings refuse stop authority); while confirmation is open: execute graceful stop |
| `Esc` | Cancel confirmation, clear active filter, or return from Advisor to Live Heat without mutation |
| `PageUp` / `PageDown` | Review every per-target action result when the result panel is longer than one page |
| `e` | Copy a privacy-safe plain-text diagnostic report (Live) or `Ferret AI Agent Performance Brief` (Advisor); no process is changed |
| `?` | Toggle the interactive Keyboard Shortcuts overlay (`?` or `Esc` closes) |
| `q` / `Ctrl-C` | Exit Ferret without changing another process |

Selecting a parent selects its actionable subtree. The cursor row receives a full-width active highlight and retains `➤` as a positional cue; `●` is selected, `○` is selectable, `◐` is partially selected, and `×` is inspectable but protected. A protected row's Details panel says why Ferret will not stop it. The header always shows the exact selected-target count. Parent/child overlap is deduplicated.

Top-level navigation wraps continuously: `Up` from the first visible row moves to the final visible row, and `Down` from the final visible row returns to the first. While a stop confirmation is open, review navigation remains bounded so the exact first/last target is never skipped accidentally.

Every visible parent and child uses the same fixed activity-bar column and one shared, explicitly labelled `0–N%` scale. Tree indentation moves into the label column, so expanding a process never shifts or removes its bar.

The ranked list always includes one dimmed fixed-column header: `RANK(N)`, `RECENT CPU`, `CPU%`, `MEMORY`, and `SOURCE`. `N` is the recursively counted process subtotal for that root, including protected descendants; for example `#2(34)`. Each label aligns to the exact cell beneath it and remains complete at the 48-character minimum terminal width. The normal dashboard retains the 16-cell activity bar; only the 48–50-character minimum-width fallback shortens it enough to keep every column label complete. Every comparable current footprint uses a complete, fixed `GB` unit (`12.5 GB`, `0.4 GB`, `1.5 GB`) so users never have to compare mixed `M/G` values. The compact system header supplies installed-memory context, the focused Details row translates the raw value into an approximate share of that Mac, and Docker/WindowServer/virtualization intermediaries render `Shared` because their aggregate RSS is not directly comparable to an app footprint.

Like Mole's selectable lists, the live dashboard keeps a bounded five-source window instead of filling the terminal with every candidate. The header shows the visible rank range and total candidate count whenever more exist (for example `showing 1–5 of 10`); `Up` / `Down` scroll that window naturally while retaining selection and expanded state. `--limit` remains an explicit cap. Without it, live mode retains up to 10 candidates while `--once` prints five.

Expanding a rank keeps its complete process subtree directly beneath that rank. Nested `├─`/`└─` branches and continuing `│` guides identify each node's exact depth and sibling relationship without moving the fixed activity-bar column. Diagnostic prose never appears between activity rows: the ranked list remains one uninterrupted top-to-bottom scan, and the cursor's explanation appears in one Details panel below it.

Pressing `e` copies a plain-text diagnostic report for the currently focused root. The report includes all ranked roots, the complete focused process tree even when descendants are collapsed or off-screen, exact raw-byte group and listed-process RSS sums, their difference, thermal/load context, and explicit caveats that RSS may overlap through shared pages and displayed rows are rounded. It omits full process arguments, working directories, and owner details so a paste does not silently disclose common local secrets. A one-line success or failure notice appears in the existing footer grammar.

## Diagnosis contract

A process or workload may appear for any explainable signal, not CPU alone:

- `HOT CPU`: sustained process CPU activity.
- `HOT GPU`: measured per-process active-time percentage (`>= 25%`) from macOS `IOKit IOAccelerator` user-client `accumulatedGPUTime` deltas. Header `GPU` summarizes device/renderer/tiler utilization and in-use memory. GPU percentages are activity evidence, not measured watts.
- `GROWING MEMORY`: bounded RSS history has a sustained positive trend.
- `POSSIBLE LEAK`: conservative memory-growth evidence survives the minimum observation window; the TUI renders a yellow `⚠ SUSPECTED LEAK` warning, never a confirmed leak claim.
- `HEAVY I/O`: supported and measured disk-I/O evidence, otherwise unavailable rather than invented.
- `STUCK`: ephemeral CLI command (`grep`, `rg`, `find`, `du`, etc.) running at high CPU (`>= 50%`) past `60s`.
- `ORPHAN`: current-user dev/worker binary reparented to PID 1 (`launchd`) past `30s` with sustained CPU, GPU, or memory footprint; macOS `.app` bundles, registered `LaunchAgents` (`~/Library/LaunchAgents` and `/Library/LaunchAgents`, requiring script-argument match for generic runtimes), system paths, and foreign-owner processes are excluded.
- `ZOMBIE`: OS defunct process (`ProcessState::Zombie`) waiting to be reaped (typically 0 CPU/RAM); surfaced distinctly from hot or stuck workloads.
- `RESPAWNING`: a stopped stable identity reappears under a supervisor or equivalent workload owner.
- Renderer/Docker correlation remains `LIKELY` and non-actionable without stronger evidence. Docker's rank is labelled `Docker VM · shared`; a Compose project name never names the VM's CPU owner. Separately measured container guest CPU is joined by complete container ID, includes standalone containers, and is never added to host CPU. Details and AI export retain up to three readings and their observation age. The active Docker CLI context supplies these readings; it does not prove which container caused Mac heat. Live refreshes run off the UI thread at most once per 10 seconds, use at most 32 container IDs per batch, and cancel/reap only Ferret's own CLI helper on exit. CLI calls have a three-second deadline and 1 MiB output cap. Missing, failed, or omitted metrics remain unavailable.

The Mole-style Details section leads with four aligned, human-readable rows: status/control, recent-versus-current CPU, memory/health, and workload/runtime. Taller terminals reveal the same bounded CPU, memory, and disk sparklines for every focused node. A root chart aggregates its complete current process group at each available reading; a child chart represents that exact PID. Process-only identity, folder, and owner fields appear only on real process nodes rather than being invented for a grouped root. A newly joined child contributes from its first real reading without truncating older group history or being backfilled into earlier readings. The panel never repeats navigation hints already shown in the global footer. Internal labels such as `OBSERVED` and sampling terminology are translated into user-facing explanations such as `Directly identified` and `readings since Ferret opened`. Missing disk activity is labelled unavailable.

For the protected Docker root, the compact Details panel prioritizes one `Guest CPU` row after host CPU, including the busiest measured container and reading age even at 80×24. Taller views retain additional container readings and shared-memory context. Container names may truncate at narrow widths, but the percentage and age precede the name.

Dashboard trend history remains bounded and in-memory. Since 0.4.0, startup also performs a fast read-only **Time-Machine hydration** of the newest 2 retained journal segments (up to 60 samples) to populate the header `History` CPU/GPU sparklines, a per-source `Monitor` trend row in `Details`, and the `Tab`-switched `[2] 24h Advisor` view on frame 1. Historical readings remain strictly observational and grant no stop authority; jumping via `Enter` only focuses a process if it is currently live in `[1] Live Heat`. Since 0.4.0, macOS collection also supplements missing foreign-UID CPU% (such as `WindowServer` under `_windowserver` UID 88) via root-free `/bin/ps -ax -o pid=,uid=,%cpu=` without weakening foreign-owner protection, attributes native build tools (`cargo`, `rustc`, `xcodebuild`, `swiftc`) directly rather than folding them under ancestor `node` wrappers, and distinguishes duplicate build/lint CLIs from recursive search CLIs (`grep`/`find`) in `ferret advise`. Since 0.2.17, `status` also saves private local observation journals by default, with `--no-log` to opt out. It saves the first sample and subsequent available dashboard readings at least five seconds apart (normally six seconds at the default refresh; longer refresh intervals increase this gap). A snapshot saves one reading.

`ferret record` collects without a dashboard for a finite duration: default 1800 seconds, range 1–86400 seconds, default interval five seconds, supported interval 0.25–60 seconds. Duration includes sleep; a Mac asleep at the deadline exits on waking. Wall-clock rollback must not extend the awake-time limit. Ctrl-C/SIGTERM ends the recorder and releases its writer lock; it cancels only Ferret's own Docker helper. Only one writer owns each log directory; a live dashboard can still observe while that writer runs. Collection delays and sleep can leave gaps; only actual observations are represented.

`ferret monitor install [--interval <seconds>] [--log-dir <directory>]`, `ferret monitor status [--log-dir <directory>] [--json]`, and `ferret monitor uninstall` provide an opt-in, read-only macOS `LaunchAgent` (`com.ferret.monitor`) that runs finite 24-hour `ferret record --duration 86400` cycles at low priority (`Nice=10`, `LowPriorityIO=true`, `ProcessType=Background`, default interval 10 seconds). Installing or removing the LaunchAgent never touches observed workloads or deletes saved logs.

`ferret advise [--since <hours>] [--from <ms>] [--to <ms>] [--json] [--log-dir <directory>]` performs deterministic, read-only, evidence-backed analysis of retained observation segments (up to 16 newest segments). It computes time-weighted workload cost (`cpu_core_seconds`, `gpu_active_seconds`, average/peak CPU and GPU, peak RSS) and reports findings only when observed evidence crosses explicit thresholds: concurrent builds/tests, duplicate/stuck CLI scanners, chronic GPU contention, orphan/possible-leak processes (always `POSSIBLE LEAK`, never `CONFIRMED LEAK`), Spotlight dev churn, and thermal pressure. Findings without observed evidence are omitted.

`ferret logs --last N [--json]` inspects at most 16 retained JSONL segments and reports actual retained windows (local time with explicit `UTC` offset), a factual 1-line `Summary:`, an eval-ready JSON `hygiene` summary (`clean`, `max_thermal`, `thermal_throttling_risk`, `elevated_episodes`, `anomaly_counts`), workload/process CPU and GPU peaks, heat episodes (naming both CPU `#1` and GPU `#1` culprits when different, filtering single-sample mild `Nominal` blips), anomaly summaries (`hot_gpu`, `stuck`, `orphan`, `possible_leak`, `zombie`), separate guest-container peaks (omitted in human output when empty), completion markers, and damaged/incomplete-record warnings. A missing completion marker means active or interrupted, never a claimed successful exit. Partial retention is not a complete session history. Guest peaks preserve full container identity and the original measurement time of cached readings. Pre-0.2.18 logs without GPU/anomaly fields remain readable. No observation can grant later stop authority.

Storage defaults to `~/Library/Logs/Ferret`, with owned private directories/files (0700/0600), no-follow path traversal and pinned directory handles. Journals omit command arguments, full working directories, environment, and owner identities. Short native process/app names and repository/container names can remain. Since 0.3.0, observations use compact JSON (omitting null/empty/default/sleeping/zero-CPU fields and inert rows, while preserving anomalous, active CPU/GPU >= 0.5%, 256 MiB+ RSS, and zombie rows up to 24 processes) so the unchanged 16-segment / 64 MiB / 7-day cap retains roughly 30–50 hours at a 10-second interval. Samples cap workloads at ten, processes at 24 (prioritizing anomalous and highest CPU+GPU entries), and Docker containers at 32. Ferret rotates only its own validated journals at 4 MiB per segment, at most 16 segments/64 MiB, and seven days checked during writes. Reads are bounded and interrupted final records cannot fabricate readings. Ferret does not claim knowledge of activity before launch.

Top-level rank is heat-first: `#1` is the grouped workload with the highest recent rolling combined CPU + measured GPU activity, Ferret's strongest currently available heat proxy. Memory growth, suspected leak, heavy I/O, stuck, orphan, zombie, and respawn evidence remain prominent diagnostic warnings and never weaken attribution safety or protection checks. Equal activity scores use the human-readable label as a deterministic tie-breaker. This is an activity ranking, not an exact watt or temperature measurement.

## Stop contract

1. Observation and selection never mutate observed workloads. Ferret may write and rotate its own private observation journals.
2. Delete freezes the complete exact target set plus command, cwd and effective owner. The confirmation shows one full target at a time; Up/Down reviews every target before approval.
3. Before signaling, Ferret refreshes and revalidates every frozen PID/start time, command, cwd and effective owner UID; any mismatch fails closed.
4. Confirmation sends `SIGTERM` only to deduplicated actionable targets. After a 750 ms grace period, an exact frozen identity that is still alive is fully revalidated again and may receive one bounded `SIGTERM` retry; a new PID or changed fingerprint is never included.
5. Ferret remains open and reports each success, already-exited, stale-identity, protected, permission-denied, or other error result.
6. Ferret continues sampling and shows before/after CPU, RSS, thermal state, and respawn evidence.

Ferret itself, PID 0/1, `WindowServer`, Docker/virtualization intermediaries, foreign or unknown owners, protected/system processes, and `LIKELY`/`UNKNOWN` targets cannot be stopped. Generic activity without a proven workload attribution remains `UNKNOWN`. V0.2 has no force-kill path.

A current-user application whose executable is directly inside `/Applications/Name.app/...` or the user's own `Applications` folder is `OBSERVED` by bundle-path evidence and may be selected. This covers ordinary apps such as Spotify, iTerm, and Notion without weakening the system, ownership, intermediary, fingerprint, or confirmation gates.

## Acceptance gates

| Scenario | Pass condition |
|---|---|
| Heat-first ranking | The highest recent rolling CPU workload is `#1`; leak, memory, I/O, respawn, confidence, and protection annotations do not reorder it |
| Keyboard tree navigation | Cursor, expand/collapse, parent/child transitions and selection remain stable while rows reorder |
| Multi-select stop | Delete freezes the full target/evidence set; Enter signals each confirmed exact target once and never includes a later child |
| Stale or changed process | PID/start-time, command, cwd or effective-owner mismatch produces a visible failure and no signal |
| Protected source | Row renders `×`, Details names the actual safety reason, Space cannot select it, and no stop plan includes it |
| Memory-only growth | A low-CPU process can become visible through bounded growing-memory evidence |
| Leak language | Only `Stable`, `Growing`, or `POSSIBLE LEAK` appears; no confirmed diagnosis |
| Respawn | A stopped workload that returns is labelled with supervisor/ownership evidence |
| Outcome proof | The live screen shows initial/retry action details, before/after signals, and continues monitoring |
| Terminal lifecycle | Alternate screen, cursor, resize, `q`/`Ctrl-C`, and error paths restore the terminal |
| AI export | `e` copies ANSI-free text, exports the complete focused tree with exact memory accounting, omits command arguments and paths, and never signals a process |
| Root Details parity | At the same terminal height, roots and children both expose bounded CPU/memory/disk sparklines; root values aggregate real group readings and survive child-process churn |
| Saved observations | A finite recorder exits and its observations remain readable through `logs`; Ctrl-C leaves an interrupted completion marker and releases the lock; private-file, privacy, retention, unknown-data and damaged-final-record cases pass |

## Explicit exclusions

- Unrequested or mutating background daemons, notifications, menu bar UI, or automatic actions.
- `SIGKILL`/force kill, killing on selection, or killing without exact confirmation.
- System/user-file cleanup, purge, cache deletion, fan/SMC control, antivirus, or system repair. Rotation is restricted to Ferret's own validated observation journals.
- Exact per-process watts, unmeasured/invented GPU attribution, or a confirmed memory-leak claim.
- Uncontrolled termination of system services, WindowServer, Docker Desktop/VM, or uncertain intermediaries.
- A general Activity Monitor, `top`, `htop`, or Mole replacement.

## Product success

Within one screen, the owner can answer: what is consuming resources, why Ferret suspects it, who owns it, how it changed over time, and whether a confirmed graceful stop improved the Mac.
