mod command;

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use crate::process::{DockerContainer, DockerContext, DockerProject};

const STATS_LIMIT: usize = 32;

#[derive(Debug)]
pub struct DockerInspector {
    refresh_interval: Duration,
    last_refresh: Option<Instant>,
    pending: Option<Observation>,
    cached: DockerContext,
}

#[derive(Debug)]
struct Observation {
    receiver: Receiver<io::Result<DockerContext>>,
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Observation {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl DockerInspector {
    pub fn new(refresh_interval: Duration) -> Self {
        Self {
            refresh_interval,
            last_refresh: None,
            pending: None,
            cached: DockerContext::default(),
        }
    }

    /// One in-flight read-only batch; a slow Docker daemon never blocks TUI input.
    pub fn context(&mut self) -> DockerContext {
        if let Some(pending) = &self.pending {
            match pending.receiver.try_recv() {
                Ok(result) => {
                    self.cached = result.unwrap_or_default();
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.cached = DockerContext::default();
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.pending.is_none()
            && self
                .last_refresh
                .is_none_or(|last| last.elapsed() >= self.refresh_interval)
        {
            let (sender, receiver) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let worker_cancelled = Arc::clone(&cancelled);
            let worker = std::thread::spawn(move || {
                let _ = sender.send(collect_with_cancel(&worker_cancelled));
            });
            self.pending = Some(Observation {
                receiver,
                cancelled,
                worker: Some(worker),
            });
            self.last_refresh = Some(Instant::now());
        }
        self.cached.clone()
    }
}

pub fn collect() -> io::Result<DockerContext> {
    collect_with_cancel(&AtomicBool::new(false))
}

fn collect_with_cancel(cancelled: &AtomicBool) -> io::Result<DockerContext> {
    let format = "{{.ID}}\t{{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.project.working_dir\"}}\t{{.Names}}";
    let output = command::run(&["ps", "--no-trunc", "--format", format], cancelled)?;
    let mut context = parse_container_rows(&output);
    if !context.containers.is_empty() {
        let mut args = vec![
            "stats",
            "--no-stream",
            "--no-trunc",
            "--format",
            "{{.ID}}\t{{.CPUPerc}}",
        ];
        args.extend(
            context
                .containers
                .iter()
                .take(STATS_LIMIT)
                .map(|c| c.id.as_str()),
        );
        // A stats failure does not erase inventory or invent zero activity.
        if let Ok(stats) = command::run(&args, cancelled) {
            apply_container_stats(&mut context, &stats);
        }
    }
    context.sampled_at = Some(SystemTime::now());
    Ok(context)
}

pub fn parse_container_rows(output: &str) -> DockerContext {
    let mut projects: BTreeMap<String, DockerProject> = BTreeMap::new();
    let mut containers = BTreeMap::new();
    for line in output.lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [id, project_name, working_dir, name] = fields.as_slice() else {
            continue;
        };
        if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) || !valid_name(name) {
            continue;
        }
        if containers.contains_key(*id) {
            continue;
        }
        containers.insert(
            (*id).to_owned(),
            DockerContainer {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
                cpu_percent: None,
            },
        );
        if project_name.is_empty() {
            continue;
        }
        let project = projects
            .entry((*project_name).to_owned())
            .or_insert_with(|| DockerProject {
                name: (*project_name).to_owned(),
                working_dir: None,
                running_containers: 0,
            });
        project.running_containers += 1;
        if project.working_dir.is_none() && !working_dir.is_empty() {
            project.working_dir = Some(PathBuf::from(working_dir));
        }
    }
    DockerContext {
        projects: projects.into_values().collect(),
        containers: containers.into_values().collect(),
        sampled_at: None,
    }
}

/// Join complete IDs only; a replacement container's name is not its identity.
pub fn apply_container_stats(context: &mut DockerContext, output: &str) {
    let mut readings = HashMap::new();
    for line in output.lines() {
        let Some((id, value)) = line.split_once('\t') else {
            continue;
        };
        let cpu = value
            .trim()
            .strip_suffix('%')
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0);
        // Conflicting duplicate rows are unavailable rather than arbitrarily selected.
        readings.entry(id).and_modify(|v| *v = None).or_insert(cpu);
    }
    for container in &mut context.containers {
        container.cpu_percent = readings.get(container.id.as_str()).copied().flatten();
    }
}

pub fn evidence(context: &DockerContext) -> Vec<String> {
    let mut evidence = vec![
        "Container readings show Docker guest activity; host VM CPU share is unknown".to_owned(),
    ];
    if let Some(age) = context.sampled_at.and_then(|at| at.elapsed().ok()) {
        evidence.push(format!(
            "Container sample {}s ago · up to {STATS_LIMIT} containers per batch",
            age.as_secs()
        ));
    }
    let mut containers = context.containers.iter().collect::<Vec<_>>();
    containers.sort_by(|a, b| {
        b.cpu_percent
            .partial_cmp(&a.cpu_percent)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.name.cmp(&b.name))
    });
    if containers.is_empty() {
        evidence.push("Container CPU unavailable · no running-container inventory".to_owned());
    }
    for container in containers.iter().take(3) {
        let cpu = container
            .cpu_percent
            .map_or_else(|| "unavailable".to_owned(), |v| format!("{v:.1}%"));
        evidence.push(format!("Container CPU {cpu} · {}", container.name));
    }
    if containers.len() > 3 {
        evidence.push(format!(
            "Container list shows 3 of {} running containers",
            containers.len()
        ));
    }
    for project in context.projects.iter().take(3) {
        evidence.push(format!(
            "Compose ownership only: {} · {} containers",
            project.name, project.running_containers
        ));
    }
    evidence
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn dropping_inspector_cancels_and_reaps_its_in_flight_cli() {
        let path = std::env::temp_dir().join(format!(
            "ferret-helper-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker_path = path.clone();
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = command::run_command(
                Command::new("sh")
                    .args(["-c", "printf '%s' $$ > \"$1\"; exec sleep 10", "fixture"])
                    .arg(worker_path),
                Duration::from_secs(3),
                &worker_cancelled,
            );
            let _ = sender.send(result.map(|_| DockerContext::default()));
        });
        let mut inspector = DockerInspector::new(Duration::from_secs(10));
        inspector.pending = Some(Observation {
            receiver,
            cancelled,
            worker: Some(worker),
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        let pid = loop {
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(pid) = text.parse::<i32>()
            {
                break pid;
            }
            assert!(Instant::now() < deadline, "helper did not start");
            std::thread::sleep(Duration::from_millis(5));
        };
        let started = Instant::now();
        drop(inspector);
        assert!(started.elapsed() < Duration::from_secs(1));
        // SAFETY: signal 0 only checks existence of this test's own exact helper.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "helper still alive");
        std::fs::remove_file(path).unwrap();
    }
}
