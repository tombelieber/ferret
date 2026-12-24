# Ferret Product Discussion and Decision Record

This document preserves the product reasoning from the conversation that produced Ferret. It separates current decisions from superseded explorations so future work does not repeat the same debate or accidentally restore removed scope.

## 1. The repeated real-world problem

The discussion began with a concrete request: “my mac is so hot, can you check why”. The manual diagnosis did not have one permanent culprit. It changed across checks:

- WindowServer repeatedly consumed roughly 46–83% CPU while ChatGPT/Codex renderer activity was also high.
- The Mac had no thermal warning, memory pressure, or swap problem, so “hot” did not mean hardware failure or a memory leak.
- Docker Desktop had VM overhead, while the containers themselves were sometimes nearly idle. The user needed to know which projects owned the containers, not merely that Docker existed.
- A later hot episode was dominated by Playwright, headless Chromium, FFmpeg, TypeScript compilation, and Docker work from `sample-web`.
- Rechecking mattered: after screen activity changed, WindowServer and renderer load changed too. A single process snapshot could identify suspects but not always prove causality.

The recurring user questions were:

- What exactly is WindowServer—is it the Mac UI?
- Who is using Docker?
- Is this a leak, or simply a running process?
- What is making the Mac hot now?
- Can the diagnosis be repeated without asking an agent every time?

These questions define the job more accurately than “system monitor”:

> Turn opaque system processes into an understandable, current explanation of likely Mac heat sources.

## 2. The first tool concept

The first concept was “htop-like, but it tells the user what causes heat or energy consumption.” The proposed diagnosis path was:

```text
sample repeatedly
  → inspect process tree
  → map generic processes to apps, repositories, tests, and Docker projects
  → distinguish symptoms from root workloads
  → label confidence
  → compare again after the workload changes
```

Mole was inspected because its `mo status` experience already presents macOS health information in a compact terminal dashboard. The key observed product gap was that a health dashboard could show high system power, high renderer CPU, and high WindowServer CPU while still giving an excellent aggregate health score. That made causal attribution—not another metric list—the interesting missing section.

## 3. The desired Heat Sources section

The user clarified that the desired product should look like `mo status` with one additional real-time section:

```text
Heat Sources
  Browser/test workload       observed high CPU
  UI rendering               WindowServer correlation
  Docker development stack   VM/container activity
```

The required product qualities were:

- Human-readable workloads instead of only raw process names.
- Relative impact rather than invented per-process watt readings.
- Explicit treatment of WindowServer as a possible symptom/intermediary.
- Stable output using rolling evidence rather than flickering rankings.
- A compact healthy state when there is no sustained contributor.

This became the enduring core of Ferret.

## 4. Go versus Rust

Mole itself is a Bash and Go project: its status dashboard is implemented in Go. Go was initially recommended as the shortest general path to market. The user personally preferred Rust and expected to keep polishing a small native CLI.

The final language decision is **Rust** because:

- Developer motivation and long-term ownership matter more than a small initial implementation-speed difference.
- macOS metric availability and sampling quality are the real constraints, not Go-versus-Rust runtime performance.
- Rust fits a low-overhead native CLI and leaves a path to richer terminal rendering later.

The original stack discussion considered Ratatui, Crossterm, Sysinfo, Clap, Serde, and macOS adapters. The delivered V0 uses a small custom ANSI renderer, `sysinfo` for a persistent process collector, Docker CLI labels for Compose ownership, and Apple's native `ProcessInfo.thermalState`. Ratatui and command frameworks remain unnecessary until the interface needs interaction beyond watching.

## 5. Naming discussion

The user preferred a short animal name with the personality of Mole or Marmot rather than a literal utility name. Names and directions discussed included:

| Candidate | Decision |
|---|---|
| CoolMyMac | Rejected: an active similarly scoped thermal/fan product already uses it, and it implies fan control |
| Speed | Rejected: too broad and generic |
| Purge | Rejected: implies deletion |
| Leak Killer | Rejected: aggressive and falsely assumes heat means a leak |
| `heat-src` | Useful only as an internal descriptive codename |
| Shrew, Pika, Jerboa, Marten, Stoat | Animal-name territory considered but not selected |
| **Ferret** | Selected working product and CLI name; it suggests finding a hidden culprit |

Working promise:

> Ferret — find what's heating your Mac.

Formal domain, package, Homebrew, and trademark clearance has not yet been completed. This does not block a local prototype.

## 6. The optimization-product detour

The scope temporarily expanded from heat attribution into a CleanMyMac/360-style, always-on “Mac Performance Autopilot.” Ideas included:

- Continuous baseline monitoring.
- Detecting slowdown, heat, power drain, storage growth, and stale work.
- Recommendations, safe actions, and before/after verification.
- Automatic cleanup, learning exclusions, notifications, and a menu bar agent.

The useful principle from that detour was:

```text
Observe continuously → detect regression → explain → act safely → verify
```

However, the user explicitly recognized the drift and removed this scope. These ideas are not Ferret V0 requirements. Cleaner, optimizer, daemon, and automatic-action features require a future explicit product decision.

## 7. Product-idea and AI-history detours

The same conversation also covered two separate products:

- An Innovation Lab backlog, with Notion recommended as the lowest-friction capture tool.
- An AI History Demand Miner for finding repeated pains and latent demand across Codex and Claude conversations.

They provided evidence that Mac heat diagnosis is a repeated personal pain, but neither belongs inside the Ferret repository or runtime. They were intentionally moved to separate tasks.

## 8. Mole reuse and licensing detour

The discussion explored three different intentions:

1. A source-independent implementation inspired by the rendered `mo status` experience.
2. A one-to-one Mole fork or Rust port under GPLv3 with independent branding.
3. The final narrow product: only a Ferret Heat Sources monitor.

There was unnecessary drift because “copy the already solved product structure” was interpreted as a complete Mole clone. The final correction is simpler:

- Ferret may use the compact, colored, in-place terminal-dashboard experience the user likes.
- Ferret does not need Mole's cleanup, uninstall, optimization, health-score, or disk-analysis product.
- The current repository contains an independently written Rust implementation and no Mole source or assets.
- If the owner later chooses to import or translate Mole source, that is a deliberate licensing and architecture change, not a V0 shortcut.

The local Mole reference was updated read-only on 2026-08-02 to commit `926c2efa2db0ce3c1943b58fbddd9d83c56bfc15`. That fact belongs to the historical research record; Ferret does not depend on that checkout.

## 9. Final scope reset

The final user correction was:

> “I just want a heat src section from the mo status ... I want to use it later to monitor my heat src. ferret is a good name.”

That statement overrides the earlier optimizer, full-clone, and licensing branches.

The resulting product is:

- Name and command: `ferret`.
- Primary command: `ferret status`.
- Interactive behavior: `ferret status` opens the live dashboard; `--once` prints one snapshot.
- Primary section: `Heat Sources`.
- Behavior: rank current activity, explain common intermediaries, show thermal status, inspect process trees, and remain read-only until the user confirms an exact graceful-stop plan.

## V0.2 interaction decision (2026-08-03)

The owner expanded the narrow monitor into an investigation-and-control loop. Up/Down navigate; Right expands or enters a child; Left collapses or returns to the parent; Space multi-selects stable process identities; macOS Delete/Backspace opens a confirmation; Enter confirms `SIGTERM`; Esc cancels; q exits. Protected and uncertain sources remain inspect-only.

The later diagnosis handoff adds `e`: one key copies a privacy-safe, ANSI-free snapshot for pasting into an AI. Every root rank now carries a process subtotal in parentheses, and the export proves whether the focused root's raw RSS equals the complete listed process-tree sum. Browser helpers are labelled by role (`Renderer`, `GPU`, `Network`, `Utility`) instead of collapsing app-bundle paths to the unhelpful word `Google`.

Runtime is factual evidence. Memory growth is bounded time-series evidence labelled `STABLE`, `GROWING`, or `POSSIBLE LEAK`, never a confirmed leak. The live view also exposes supported disk-I/O and respawn signals, then keeps monitoring after a confirmed stop to show before/after CPU, RSS, thermal state, and supervisor-driven restart evidence.

Root and child Details now share one visual hierarchy. The earlier difference was data availability, not an intentional UX tier: a leaf already had one stable PID history, while a root was only a computed group. Ferret now aggregates real member readings for the root's CPU, RSS, and disk sparklines and keeps older group readings when a new child joins; it still avoids fake root PID, folder, or owner fields.

The current source of truth is `docs/product-spec.md`.

## 10. Future questions that remain genuinely open

- Whether “Ferret” is clear for public distribution across repositories, package managers, domains, and trademarks.
- Which public/non-root macOS APIs provide the most reliable sustained heat signals.
- When parent-process, repository, and Docker Compose attribution is accurate enough to ship.
- Whether a later product should remain a CLI or add a menu bar companion.
- Which license the independent Ferret repository should use.

None of these questions block the local V0 heat-source monitor.
