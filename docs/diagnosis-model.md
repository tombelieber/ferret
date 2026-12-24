# Diagnosis Model

## Why Ferret exists

The original manual diagnosis repeatedly required the same chain:

```text
Mac feels hot
  → sample the busiest processes more than once
  → distinguish a process from the workload behind it
  → check macOS thermal state
  → explain uncertainty
  → watch whether the signal drops when work stops
```

Activity Monitor and `htop` answer “which process is using resources?” Ferret's eventual advantage is answering “which understandable workload is this, and is it a credible heat source?”

## V0.2 evidence hierarchy

1. **Observed process activity:** a persistent native collector refreshes process CPU twice and uses the time delta rather than a single command snapshot.
2. **Temporal evidence:** watch mode ranks a 10-second rolling average and keeps a short, explicitly labelled disappearance grace period.
3. **Workload attribution:** parent trees and working directories map Node, Bun, tests, browsers, and build tools to a repository where evidence permits.
4. **Owner and intermediary safety:** effective UID must match Ferret's user; WindowServer, Docker, and virtualization processes remain protected intermediaries.
5. **Visible bounded history:** expanded processes show recent CPU/RSS/I/O evidence, with missing I/O labelled unavailable.
6. **Live thermal state:** Apple `ProcessInfo.thermalState` reports Nominal, Fair, Serious, or Critical.
7. **Bounded memory evidence:** stable process identity tracks RSS slope and net growth only while Ferret runs.
8. **User-controlled outcomes:** an explicit graceful stop can produce before/after, per-target, and respawn evidence.

## Claims Ferret may make

- A process or grouped category is currently using significant CPU.
- macOS currently reports no recognized thermal warning, a thermal-management signal, or unavailable evidence.
- WindowServer activity is consistent with rendering load.
- Docker engine/VM activity exists. Separate Docker CLI readings can identify busy containers, including standalone containers, but do not measure each container's share of Mac VM CPU or heat. Compose labels establish ownership context only; the VM rank remains `Docker VM · shared`.
- A stable process identity has been running for a measured duration.
- RSS is stable, growing, or conservatively consistent with a possible leak over the observed window.
- A confirmed graceful stop succeeded, failed, or was followed by a respawn.

## Claims Ferret must not make yet

- A process consumes an exact number of watts.
- The hottest-ranked process is certainly the root cause.
- High memory usage or long runtime alone is a memory leak.
- A growing-memory signal proves a leak rather than `POSSIBLE LEAK`.
- WindowServer itself is broken.
- An active test, container, or worker is stale or safe to terminate.

## Later evidence upgrades

These are implementation candidates, not V0 commitments:

- Process wakeups and supported GPU signals.
- More workload classifiers learned from verified real examples.
- Persistent history or a background flight recorder.
- Optional JSON output for scripts and support evidence.
