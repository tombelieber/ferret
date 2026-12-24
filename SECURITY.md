# Security Policy

## Threat Model & Safety Guarantees

Ferret operates on local macOS process telemetry and supports explicitly confirmed graceful termination (`SIGTERM`) of current-user workloads:

- **Full-fingerprint stop authority:** Before sending `SIGTERM`, Ferret refreshes and revalidates every frozen PID, start time, command, working directory, and effective owner UID directly from the OS. Any mismatch fails closed with zero signal sent.
- **Fail-closed protections:** Ferret itself, PID 0/1, `WindowServer`, Docker/virtualization intermediaries, foreign/unknown owners, protected system processes, and `LIKELY`/`UNKNOWN` targets are never actionable.
- **Bounded private storage:** Observation logs live in `~/Library/Logs/Ferret` with `0700` directory and `0600` file permissions, no-follow symlink checks, pinned directory handles, and single-writer locks. Command arguments, full working directories, environment variables, and owner UIDs are never persisted.
- **Transparent, zero-PII update check (interactive TUI only):** When launched interactively (`ferret` / `ferret status` without `--once` or `--no-log`), Ferret performs at most **one** non-blocking HTTPS `GET` every 24 hours to `https://tomtang3.ai/api/ferret/version?v=<ver>&arch=<arm64|x86_64>&macos=<major>&ram=<bucket>&mon=<0|1>` to notify you when a newer release is available. Only those 5 coarse, non-identifying fields are sent — **never** hostnames, usernames, machine UUIDs, serials, process names, repo names, paths, or cookies, and the edge endpoint stores strictly pre-aggregated daily counts with zero raw IPs. The background `com.ferret.monitor` daemon, `ferret record`, `ferret status --once`, `ferret logs`, and `ferret advise` are **100% offline**. Opt out at any time with `FERRET_NO_UPDATE_CHECK=1`, `DO_NOT_TRACK=1`, or `--no-log`.
- **Supply-chain checks:** Dependencies are audited via `cargo audit` and `cargo deny check` (`deny.toml` denies yanked crates, wildcards, and unknown sources).

## Reporting a Vulnerability

If you discover a security issue (for example, symlink traversal, privilege/ownership bypass, or fingerprint revalidation flaw):

1. **Do not** open a public issue with exploit details.
2. Report privately via GitHub Security Advisories on `tombelieber/ferret` (or contact the maintainer directly via GitHub).
3. Include reproduction steps, macOS version, and `ferret --version`.
