---
name: ferret
description: Diagnose Mac heat, fan spin, GPU contention, runaway AI agent builds, stuck CLIs, and orphan workers using Ferret's root-free macOS telemetry and 24h advisor.
---

# Ferret — macOS Heat & Agent Workload X-Ray

Use this skill whenever the user asks why their Mac is hot, loud, sluggish, draining battery, or wants to audit which AI coding agents, tests, browser tabs, or background processes are burning CPU/GPU over the last hours.

## Core Read-Only Workflow

1. **Instant live snapshot (always safe, zero side effects):**
   ```bash
   ferret status --once --no-log --no-color
   ```
2. **24h evidence-backed bottleneck audit (JSON for precision):**
   ```bash
   ferret advise --since 24 --json
   ```
3. **Check background monitor coverage:**
   ```bash
   ferret monitor status --json
   ```
   If `"installed": false`, suggest running `ferret monitor install` (opt-in read-only LaunchAgent, `0.0%` idle CPU, `<= 64 MiB` bounded disk). Never install the LaunchAgent without the user asking.
4. **Inspect recent heat episodes and eval hygiene:**
   ```bash
   ferret logs --last 3 --json
   ```

## Interpreting Results Honestly

- **Activity != Watts:** Report CPU% and `IOKit` GPU% as relative activity evidence, never claim exact per-process watts.
- **Shared intermediaries:** `WindowServer` (`UI rendering`) and `Docker VM · shared` are shared intermediaries (`LIKELY`), not proof of a single app or container culprit.
- **Conservative leak wording:** Only say `POSSIBLE LEAK` / suspected leak when sustained monotonic growth evidence exists; never claim `CONFIRMED LEAK`.
- **Safe remediation:** Never blindly `kill -9` user processes. Recommend opening `ferret` (or `ferret status`) so the user can inspect the process tree, press `Tab` for `24h Advisor`, hit `Enter` to jump to the live PID, and confirm graceful `SIGTERM` (`Space → Delete → Enter`).
