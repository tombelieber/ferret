use super::directory::Directory;
use super::{FORMAT, MAX_LINE, MAX_RETAINED_FILES, MAX_TOTAL_BYTES};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

pub(crate) struct RetainedSample {
    pub session: String,
    pub timestamp_ms: u64,
    pub row: Value,
}

pub(crate) struct RetainedCorpus {
    pub samples: Vec<RetainedSample>,
    pub sessions: BTreeSet<String>,
    pub files_inspected: usize,
    pub disk_bytes: u64,
    pub max_disk_bytes: u64,
    pub latest_segment_bytes: u64,
    pub latest_segment_samples: u64,
    pub warnings: Vec<String>,
}

pub(crate) fn read_retained_samples(directory: &Path) -> io::Result<RetainedCorpus> {
    read_samples_bounded(directory, MAX_RETAINED_FILES)
}

pub(crate) fn read_recent_samples(
    directory: &Path,
    max_segments: usize,
    max_samples: usize,
) -> io::Result<Vec<RetainedSample>> {
    let opened = match Directory::open(directory, false) {
        Ok(value) => value,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let paths = opened.names()?;
    let cap = max_segments.clamp(1, MAX_RETAINED_FILES);
    let mut collected = Vec::new();
    for name in paths.into_iter().rev().take(cap) {
        let mut segment = Vec::new();
        let mut corpus = RetainedCorpus {
            samples: Vec::new(),
            sessions: BTreeSet::new(),
            files_inspected: 0,
            disk_bytes: 0,
            max_disk_bytes: MAX_TOTAL_BYTES,
            latest_segment_bytes: 0,
            latest_segment_samples: 0,
            warnings: Vec::new(),
        };
        read_segment_file(&opened, &name, &mut corpus)?;
        segment.append(&mut corpus.samples);
        collected.extend(segment);
        if collected.len() >= max_samples {
            break;
        }
    }
    collected.sort_by(|a, b| {
        a.timestamp_ms
            .cmp(&b.timestamp_ms)
            .then(a.session.cmp(&b.session))
    });
    if collected.len() > max_samples {
        collected = collected.split_off(collected.len() - max_samples);
    }
    Ok(collected)
}

fn read_segment_file(dir: &Directory, name: &str, corpus: &mut RetainedCorpus) -> io::Result<()> {
    let path = dir.path.join(name);
    let file = match dir.read(name) {
        Ok(f) => f,
        Err(e) => {
            corpus
                .warnings
                .push(format!("Skipped {}: {e}", path.display()));
            return Ok(());
        }
    };
    let size = file.metadata()?.len();
    corpus.disk_bytes = corpus.disk_bytes.saturating_add(size);
    let mut segment_samples = 0_u64;
    let mut reader = BufReader::new(file.take(size));
    let mut header_session = None;
    loop {
        let mut line = Vec::new();
        let count = (&mut reader)
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if count == 0 {
            break;
        }
        if count > MAX_LINE {
            corpus
                .warnings
                .push(format!("Oversized record in {}", path.display()));
            break;
        }
        if !line.ends_with(b"\n") {
            corpus
                .warnings
                .push(format!("Incomplete final record in {}", path.display()));
            break;
        }
        let row: Value = match serde_json::from_slice(&line) {
            Ok(v) => v,
            Err(_) => {
                corpus
                    .warnings
                    .push(format!("Invalid record in {}", path.display()));
                break;
            }
        };
        if row["format"] != FORMAT || row["schema_version"] != 1 {
            corpus
                .warnings
                .push(format!("Unsupported log schema in {}", path.display()));
            break;
        }
        let Some(id) = row["session"].as_str() else {
            corpus
                .warnings
                .push("Record without session identity".to_owned());
            break;
        };
        if header_session.is_none() {
            if row["kind"] != "start" {
                corpus
                    .warnings
                    .push(format!("Missing header in {}", path.display()));
                break;
            }
            header_session = Some(id.to_owned());
            corpus.sessions.insert(id.to_owned());
        }
        if header_session.as_deref() != Some(id) {
            corpus
                .warnings
                .push("Session identity changed inside a segment".to_owned());
            break;
        }
        if row["kind"] != "sample" {
            continue;
        }
        let Some(at) = row["timestamp_ms"].as_u64() else {
            corpus.warnings.push("Sample without timestamp".to_owned());
            continue;
        };
        corpus.samples.push(RetainedSample {
            session: id.to_owned(),
            timestamp_ms: at,
            row,
        });
        segment_samples += 1;
    }
    if segment_samples > 0 {
        corpus.latest_segment_bytes = size;
        corpus.latest_segment_samples = segment_samples;
    }
    Ok(())
}

fn read_samples_bounded(directory: &Path, max_segments: usize) -> io::Result<RetainedCorpus> {
    let mut corpus = RetainedCorpus {
        samples: Vec::new(),
        sessions: BTreeSet::new(),
        files_inspected: 0,
        disk_bytes: 0,
        max_disk_bytes: MAX_TOTAL_BYTES,
        latest_segment_bytes: 0,
        latest_segment_samples: 0,
        warnings: Vec::new(),
    };
    let opened = match Directory::open(directory, false) {
        Ok(value) => Some(value),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut paths = match &opened {
        Some(dir) => dir.names()?,
        None => Vec::new(),
    };
    if paths.len() > max_segments {
        if max_segments == MAX_RETAINED_FILES {
            corpus
                .warnings
                .push("Only the newest 16 log segments were inspected".to_owned());
        }
        paths = paths.split_off(paths.len() - max_segments);
    }
    corpus.files_inspected = paths.len();
    for name in paths {
        let dir = opened.as_ref().expect("paths require directory");
        read_segment_file(dir, &name, &mut corpus)?;
    }
    corpus.samples.sort_by(|a, b| {
        a.timestamp_ms
            .cmp(&b.timestamp_ms)
            .then(a.session.cmp(&b.session))
    });
    Ok(corpus)
}
