# Contributing to Ferret

Thank you for helping make Ferret sharper, lighter, and more honest for macOS engineers and AI-agent builders.

## Design Boundaries (Read Before Opening a PR)

Ferret stays fast and trustworthy by staying focused. Before proposing changes, read [`docs/product-spec.md`](docs/product-spec.md):

- **Keep it read-only by default.** No unrequested process signaling, no `SIGKILL`, no file/cache cleanup, no fan/SMC control, no notifications.
- **Keep telemetry honest.** Never invent per-process watts, never claim `CONFIRMED LEAK`, and keep `WindowServer` / Docker VM as protected shared intermediaries.
- **Keep dependencies minimal.** Prefer native macOS interfaces (`IOKit`, `ProcessInfo.thermalState`) over heavy crates. All crates must pass `cargo deny check`.
- **Keep logs privacy-safe.** Never persist command arguments, full working directories, environment variables, or owner UIDs.

## Local Development & Verification

Enable the local-first Git hooks once after cloning:

```bash
git config core.hooksPath .githooks
```

Run the full local verification gate before submitting a PR:

```bash
node tools/harness/bin/tom-harness.mts check
node tools/harness/bin/tom-harness.mts shards
cargo run -- status --once --no-log
```

For isolated parallel worktrees:

```bash
node tools/worktree-new.mts <branch-name>
```
