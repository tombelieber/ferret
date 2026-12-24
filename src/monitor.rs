use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use crate::process::{DiskIoSample, HeatSource, ProcessSample};

const MIN_GROWING_DELTA_BYTES: u64 = 16 * 1024 * 1024;
const MIN_POSSIBLE_LEAK_DELTA_BYTES: u64 = 64 * 1024 * 1024;
const MIN_GROWING_SAMPLES: usize = 3;
const MIN_POSSIBLE_LEAK_SAMPLES: usize = 5;
const MIN_POSSIBLE_LEAK_DURATION: Duration = Duration::from_secs(10 * 60);

/// A process identity which remains safe across PID reuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_time_seconds: u64,
}

impl ProcessIdentity {
    pub const fn new(pid: u32, start_time_seconds: u64) -> Self {
        Self {
            pid,
            start_time_seconds,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryTrend {
    Stable,
    Growing,
    PossibleLeak,
}

impl MemoryTrend {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Stable => "STABLE",
            Self::Growing => "GROWING",
            Self::PossibleLeak => "POSSIBLE LEAK",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RespawnEvidence {
    /// The number of observed replacements by the same direct parent.
    pub restart_count: usize,
    /// Present only when Ferret observed the immediate parent survive the replacement.
    pub supervisor: Option<ProcessIdentity>,
    pub supervisor_command: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProcessRecord {
    identity: ProcessIdentity,
    parent: Option<ProcessIdentity>,
    sample: ProcessSample,
    cpu_history: Vec<f64>,
    gpu_history: Vec<Option<f64>>,
    rss_history: Vec<u64>,
    observed_at: Vec<Instant>,
    io_history: Vec<Option<DiskIoSample>>,
    memory_trend: MemoryTrend,
    respawn: RespawnEvidence,
    missed_samples: usize,
}

impl ProcessRecord {
    pub const fn identity(&self) -> ProcessIdentity {
        self.identity
    }

    pub const fn parent(&self) -> Option<ProcessIdentity> {
        self.parent
    }

    pub fn sample(&self) -> &ProcessSample {
        &self.sample
    }

    pub fn cpu_history(&self) -> &[f64] {
        &self.cpu_history
    }

    pub fn gpu_history(&self) -> &[Option<f64>] {
        &self.gpu_history
    }

    pub fn rss_history(&self) -> &[u64] {
        &self.rss_history
    }

    pub fn io_history(&self) -> &[Option<DiskIoSample>] {
        &self.io_history
    }

    pub const fn memory_trend(&self) -> MemoryTrend {
        self.memory_trend
    }

    pub fn respawn(&self) -> &RespawnEvidence {
        &self.respawn
    }
}

/// Bounded, in-memory evidence collected only while Ferret is running.
///
/// Each process is keyed by PID and start time, while parent/child edges are
/// reconstructed from each complete collector snapshot.
#[derive(Debug)]
pub struct ProcessRegistry {
    history_samples: usize,
    grace_samples: usize,
    entries: HashMap<ProcessIdentity, ProcessRecord>,
}

impl ProcessRegistry {
    pub fn new(history_samples: usize, grace_samples: usize) -> Self {
        assert!(history_samples > 0, "history window must contain a sample");
        assert!(grace_samples > 0, "grace period must contain a sample");
        Self {
            history_samples,
            grace_samples,
            entries: HashMap::new(),
        }
    }

    /// Adds a complete process snapshot. Processes are tracked irrespective of
    /// their CPU use so low-CPU RSS growth remains visible.
    pub fn update(&mut self, samples: &[ProcessSample]) {
        self.update_at(samples, Instant::now());
    }

    /// As [`Self::update`], with an explicit capture time for deterministic
    /// callers and tests.
    pub fn update_at(&mut self, samples: &[ProcessSample], captured_at: Instant) {
        let current: HashMap<ProcessIdentity, &ProcessSample> = samples
            .iter()
            .map(|sample| (identity(sample), sample))
            .collect();

        for record in self.entries.values_mut() {
            if !current.contains_key(&record.identity) {
                record.missed_samples += 1;
            }
        }

        for (&process_identity, sample) in &current {
            let parent = sample
                .parent_pid
                .and_then(|pid| current.keys().find(|identity| identity.pid == pid).copied());
            let supervisor_command = parent.and_then(|identity| {
                current
                    .get(&identity)
                    .map(|supervisor| supervisor.command.clone())
            });

            if let Some(record) = self.entries.get_mut(&process_identity) {
                record.parent = parent;
                record.sample = (*sample).clone();
                record.missed_samples = 0;
                push_bounded_vec(
                    &mut record.cpu_history,
                    sample.cpu_percent,
                    self.history_samples,
                );
                push_bounded_vec(
                    &mut record.gpu_history,
                    sample.gpu_percent,
                    self.history_samples,
                );
                push_bounded_vec(
                    &mut record.rss_history,
                    sample.memory_bytes,
                    self.history_samples,
                );
                push_bounded_vec(&mut record.observed_at, captured_at, self.history_samples);
                push_bounded_vec(
                    &mut record.io_history,
                    sample.disk_io.clone(),
                    self.history_samples,
                );
                record.memory_trend =
                    classify_memory_trend(&record.rss_history, &record.observed_at);
                continue;
            }

            let respawn =
                self.respawn_evidence(process_identity, parent, sample, supervisor_command);
            let mut record = ProcessRecord {
                identity: process_identity,
                parent,
                sample: (*sample).clone(),
                cpu_history: Vec::with_capacity(self.history_samples),
                gpu_history: Vec::with_capacity(self.history_samples),
                rss_history: Vec::with_capacity(self.history_samples),
                observed_at: Vec::with_capacity(self.history_samples),
                io_history: Vec::with_capacity(self.history_samples),
                memory_trend: MemoryTrend::Stable,
                respawn,
                missed_samples: 0,
            };
            push_bounded_vec(
                &mut record.cpu_history,
                sample.cpu_percent,
                self.history_samples,
            );
            push_bounded_vec(
                &mut record.gpu_history,
                sample.gpu_percent,
                self.history_samples,
            );
            push_bounded_vec(
                &mut record.rss_history,
                sample.memory_bytes,
                self.history_samples,
            );
            push_bounded_vec(&mut record.observed_at, captured_at, self.history_samples);
            push_bounded_vec(
                &mut record.io_history,
                sample.disk_io.clone(),
                self.history_samples,
            );
            self.entries.insert(process_identity, record);
        }

        self.entries
            .retain(|_, record| record.missed_samples < self.grace_samples);
    }

    pub fn process(&self, identity: ProcessIdentity) -> Option<&ProcessRecord> {
        self.entries.get(&identity)
    }

    pub fn processes(&self) -> impl Iterator<Item = &ProcessRecord> {
        self.entries.values()
    }

    pub fn children_of(&self, parent: ProcessIdentity) -> Vec<&ProcessRecord> {
        let mut children: Vec<_> = self
            .entries
            .values()
            .filter(|record| record.parent == Some(parent) && record.missed_samples == 0)
            .collect();
        children.sort_by_key(|record| record.identity);
        children
    }

    fn respawn_evidence(
        &self,
        process_identity: ProcessIdentity,
        parent: Option<ProcessIdentity>,
        sample: &ProcessSample,
        supervisor_command: Option<String>,
    ) -> RespawnEvidence {
        let Some(parent) = parent else {
            return RespawnEvidence::default();
        };

        self.entries
            .values()
            .filter(|previous| {
                previous.missed_samples > 0
                    && previous.identity != process_identity
                    && previous.parent == Some(parent)
                    && same_respawn_target(previous.sample(), sample)
            })
            .max_by_key(|previous| previous.respawn.restart_count)
            .map(|previous| RespawnEvidence {
                restart_count: previous.respawn.restart_count + 1,
                supervisor: Some(parent),
                supervisor_command,
            })
            .unwrap_or_default()
    }
}

impl Default for ProcessRegistry {
    fn default() -> Self {
        Self::new(10, 2)
    }
}

fn identity(sample: &ProcessSample) -> ProcessIdentity {
    ProcessIdentity::new(sample.pid, sample.start_time_seconds)
}

fn same_respawn_target(left: &ProcessSample, right: &ProcessSample) -> bool {
    left.command == right.command && left.cwd == right.cwd
}

fn classify_memory_trend(history: &[u64], observed_at: &[Instant]) -> MemoryTrend {
    if history.len() < MIN_GROWING_SAMPLES {
        return MemoryTrend::Stable;
    }

    let first = history[0];
    let last = *history.last().expect("history length was checked");
    let growth = last.saturating_sub(first);
    let growing_threshold = MIN_GROWING_DELTA_BYTES.max(first / 10);
    if growth < growing_threshold {
        return MemoryTrend::Stable;
    }

    if history.len() >= MIN_POSSIBLE_LEAK_SAMPLES
        && growth >= MIN_POSSIBLE_LEAK_DELTA_BYTES
        && history.windows(2).all(|pair| pair[1] >= pair[0])
        && observed_at
            .first()
            .zip(observed_at.last())
            .is_some_and(|(first, last)| {
                last.saturating_duration_since(*first) >= MIN_POSSIBLE_LEAK_DURATION
            })
    {
        MemoryTrend::PossibleLeak
    } else {
        MemoryTrend::Growing
    }
}

fn push_bounded_vec<T>(values: &mut Vec<T>, value: T, limit: usize) {
    values.push(value);
    if values.len() > limit {
        values.remove(0);
    }
}

#[derive(Debug)]
struct Entry {
    source: HeatSource,
    cpu_samples: VecDeque<f64>,
    gpu_samples: VecDeque<Option<f64>>,
    missed_samples: usize,
}

#[derive(Debug)]
pub struct SourceHistory {
    window_samples: usize,
    grace_samples: usize,
    entries: HashMap<String, Entry>,
}

impl SourceHistory {
    pub fn new(window_samples: usize, grace_samples: usize) -> Self {
        assert!(window_samples > 0, "rolling window must contain a sample");
        assert!(grace_samples > 0, "grace period must contain a sample");
        Self {
            window_samples,
            grace_samples,
            entries: HashMap::new(),
        }
    }

    pub fn update(&mut self, sources: Vec<HeatSource>) -> Vec<HeatSource> {
        let mut seen = HashSet::new();

        for source in sources {
            seen.insert(source.key.clone());
            let entry = self
                .entries
                .entry(source.key.clone())
                .or_insert_with(|| Entry {
                    source: source.clone(),
                    cpu_samples: VecDeque::with_capacity(self.window_samples),
                    gpu_samples: VecDeque::with_capacity(self.window_samples),
                    missed_samples: 0,
                });

            entry.source = source;
            entry.missed_samples = 0;
            push_bounded(
                &mut entry.cpu_samples,
                entry.source.cpu_percent,
                self.window_samples,
            );
            push_bounded_opt(
                &mut entry.gpu_samples,
                entry.source.gpu_percent,
                self.window_samples,
            );
        }

        for (key, entry) in &mut self.entries {
            if seen.contains(key) {
                continue;
            }
            entry.missed_samples += 1;
            push_bounded(&mut entry.cpu_samples, 0.0, self.window_samples);
            push_bounded_opt(&mut entry.gpu_samples, None, self.window_samples);
            entry
                .source
                .evidence
                .retain(|item| !item.ends_with("CPU in current sample"));
            if !entry
                .source
                .evidence
                .iter()
                .any(|item| item == "not observed in latest sample")
            {
                entry
                    .source
                    .evidence
                    .push("not observed in latest sample".to_owned());
            }
        }

        self.entries
            .retain(|_, entry| entry.missed_samples < self.grace_samples);

        let mut visible: Vec<_> = self
            .entries
            .values()
            .map(|entry| {
                let mut source = entry.source.clone();
                source.cpu_percent =
                    entry.cpu_samples.iter().sum::<f64>() / entry.cpu_samples.len() as f64;
                if entry.gpu_samples.iter().any(Option::is_some) {
                    let sum: f64 = entry.gpu_samples.iter().copied().flatten().sum();
                    source.gpu_percent = Some(sum / entry.gpu_samples.len() as f64);
                } else {
                    source.gpu_percent = None;
                }
                source
                    .evidence
                    .retain(|item| !item.ends_with("-sample average"));
                source
                    .evidence
                    .push(format!("{}-sample average", entry.cpu_samples.len()));
                source
            })
            .collect();

        visible.sort_by(|left, right| {
            crate::process::heat_score(right.cpu_percent, right.gpu_percent)
                .total_cmp(&crate::process::heat_score(
                    left.cpu_percent,
                    left.gpu_percent,
                ))
                .then_with(|| left.label.cmp(&right.label))
        });
        visible
    }
}

fn push_bounded(values: &mut VecDeque<f64>, value: f64, limit: usize) {
    values.push_back(value);
    while values.len() > limit {
        values.pop_front();
    }
}

fn push_bounded_opt<T>(values: &mut VecDeque<Option<T>>, value: Option<T>, limit: usize) {
    values.push_back(value);
    while values.len() > limit {
        values.pop_front();
    }
}
