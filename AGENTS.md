# Ferret Agent Guide

## Product boundary

Ferret 1.0 does one thing: `ferret status` explains the current workloads most likely to be heating a Mac (hydrated on frame 1 from retained monitor history with a `Tab`-switched 24h Advisor X-Ray view), lets the user inspect their process trees, and can gracefully stop an explicitly selected target after confirmation. Opt-in read-only background recording (`ferret monitor install/status/uninstall`) and read-only evidence-backed advising (`ferret advise`) extend that observation loop across hours and days.

Keep observed workloads read-only until the exact stop confirmation. Local observation journals, rotation of Ferret's own validated journals, and opt-in read-only background monitoring via a user LaunchAgent running finite `ferret record --duration 86400` cycles are allowed. Never add system/user-file cleanup, fan control, automatic optimization/actions, unrequested or mutating background daemons, notifications, a general system-health score, or an unconfirmed/automatic process signal.

Use `docs/product-spec.md` as the authoritative product contract. `docs/product-discussion.md` records how the decision was reached, including superseded directions.

## Trust rules

- Treat CPU and memory as activity evidence, not exact energy consumption.
- Never claim exact per-process watts.
- Describe `WindowServer` and Docker as intermediate signals unless stronger attribution evidence exists.
- Prefer `unknown` or `likely` over a false causal claim.
- Keep terminal output compact and make severity distinct from attribution confidence.
- Say `POSSIBLE LEAK`, never `CONFIRMED LEAK`; lifetime or high RSS alone is not leak evidence.
- Revalidate the complete frozen fingerprint (PID/start time, command, cwd, effective owner UID) from the OS immediately before signaling.
- Never make `WindowServer`, virtualization intermediaries, Ferret itself, PID 0/1, foreign/unknown-owner, protected/system, `LIKELY`, or `UNKNOWN` targets actionable.
- Treat the frozen confirmation set as the complete authority boundary; a later child or changed command/cwd/owner needs a new confirmation.
- A confirmed stop uses graceful termination only. Force kill is outside V0.2.

## Engineering rules

- Keep collection, classification, rendering, and CLI parsing independently testable.
- Prefer macOS interfaces that work without root.
- Keep idle overhead low and bound the number of displayed processes.
- Persist only bounded diagnostic metrics and short native names, never command arguments, full working directories, environment, or owner identities. Historical logs grant no stop authority. `ferret record` must have an explicit finite duration; only the opt-in `ferret monitor install` user LaunchAgent may restart finite 24-hour read-only recording cycles.
- Do not copy Mole source, assets, text, or internal structure. Mole's rendered `status` experience is product inspiration only.

## Verification

Local-first SOTA harness is vendored in `tools/harness/` and enforced via `.githooks/pre-commit` and `.githooks/pre-push` (`git config core.hooksPath .githooks`), with pinned Rust toolchain (`rust-toolchain.toml`) and supply-chain policy (`deny.toml`).

For documentation-only wording or link edits that do not change a product,
safety or verification contract, run `git diff --check` and `node tools/harness/bin/tom-harness.mts lint`. No runtime invocation is needed for that scope.

For Rust, dependency/build changes, product or safety contracts, verification
rules, or uncertain impact, run the full local gate before committing:

```bash
node tools/harness/bin/tom-harness.mts check
cargo run -- status --once --no-log
```

Useful harness commands: `node tools/harness/bin/tom-harness.mts <audit|doctor|lint|privacy|affected --json|shards|perf>` and `node tools/worktree-new.mts <branch>` for isolated parallel agent worktrees.
