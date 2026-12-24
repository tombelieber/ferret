use super::{FORMAT, MAX_LINE, now_ms};
use serde_json::{Value, json};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const SEGMENT_BYTES: u64 = 4 * 1024 * 1024;
const TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 16;
const MAX_AGE: Duration = Duration::from_secs(7 * 86400);

pub(crate) const MAX_TOTAL_BYTES: u64 = TOTAL_BYTES;
pub(crate) const MAX_RETAINED_FILES: usize = MAX_FILES;

pub struct SessionLog {
    directory: super::directory::Directory,
    session: String,
    started_ms: u64,
    started: Instant,
    segment: u32,
    file: File,
    path: PathBuf,
    bytes: u64,
    samples: u64,
    _lock: File,
}

pub(crate) fn log_name(name: &str) -> bool {
    name.strip_prefix("ferret-")
        .and_then(|s| s.strip_suffix(".jsonl"))
        .is_some_and(|s| {
            s.split('-').count() == 3
                && s.split('-')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        })
}

impl SessionLog {
    pub fn open(directory: &Path) -> io::Result<Self> {
        let directory = super::directory::Directory::open(directory, true)?;
        let lock = directory.lock()?;
        // SAFETY: this live File owns the descriptor. The kernel releases the lock on exit.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "another Ferret recorder is active",
            ));
        }
        let started_ms = now_ms();
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session = format!("{nonce}-{}", std::process::id());
        let path = directory.path.join(format!("ferret-{session}-0000.jsonl"));
        let file = directory.create(path.file_name().unwrap().to_str().unwrap())?;
        let mut log = Self {
            directory,
            session,
            started_ms,
            started: Instant::now(),
            segment: 0,
            file,
            path,
            bytes: 0,
            samples: 0,
            _lock: lock,
        };
        log.header()?;
        log.prune()?;
        Ok(log)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn header(&mut self) -> io::Result<()> {
        self.write(
            json!({"kind":"start","timestamp_ms":now_ms(),"started_ms":self.started_ms,
            "version":env!("CARGO_PKG_VERSION"),"segment":self.segment}),
        )
    }

    pub fn append(&mut self, mut observation: Value) -> io::Result<()> {
        if !observation.is_object() {
            return Err(io::Error::other("observation must be an object"));
        }
        observation["kind"] = json!("sample");
        observation["elapsed_ms"] = json!(self.started.elapsed().as_millis() as u64);
        self.write(observation)?;
        self.samples += 1;
        self.prune()
    }

    pub fn finish(&mut self, reason: &str) -> io::Result<()> {
        self.write(json!({"kind":"end","timestamp_ms":now_ms(),"reason":reason,"total_samples":self.samples}))?;
        self.file.sync_data()?;
        self.prune()
    }

    fn write(&mut self, mut value: Value) -> io::Result<()> {
        value["format"] = json!(FORMAT);
        value["schema_version"] = json!(1);
        value["session"] = json!(self.session);
        let mut bytes = serde_json::to_vec(&value)?;
        bytes.push(b'\n');
        if bytes.len() > MAX_LINE {
            return Err(io::Error::other("log record exceeds size limit"));
        }
        if self.bytes + bytes.len() as u64 > SEGMENT_BYTES {
            self.segment += 1;
            self.path = self
                .directory
                .path
                .join(format!("ferret-{}-{:04}.jsonl", self.session, self.segment));
            self.file = self
                .directory
                .create(self.path.file_name().unwrap().to_str().unwrap())?;
            self.bytes = 0;
            self.header()?;
        }
        self.file.write_all(&bytes)?;
        self.file.flush()?;
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    fn prune(&self) -> io::Result<()> {
        let mut logs = Vec::new();
        for name in self.directory.names()? {
            let path = self.directory.path.join(&name);
            let Ok(file) = self.directory.read(&name) else {
                continue;
            };
            let metadata = file.metadata()?;
            let mut header = Vec::new();
            BufReader::new(file)
                .take(MAX_LINE as u64)
                .read_until(b'\n', &mut header)?;
            let Ok(value) = serde_json::from_slice::<Value>(&header) else {
                continue;
            };
            if value["format"] != FORMAT || value["schema_version"] != 1 || value["kind"] != "start"
            {
                continue;
            }
            logs.push((path, metadata.len(), metadata.modified()?));
        }
        logs.sort_by_key(|(_, _, modified)| *modified);
        let mut count = logs.len();
        let mut bytes: u64 = logs.iter().map(|(_, size, _)| size).sum();
        for (path, size, modified) in logs {
            if path == self.path {
                continue;
            }
            let expired = SystemTime::now()
                .duration_since(modified)
                .unwrap_or_default()
                > MAX_AGE;
            if expired || count > MAX_FILES || bytes > TOTAL_BYTES {
                self.directory
                    .remove(path.file_name().unwrap().to_str().unwrap())?;
                count -= 1;
                bytes -= size;
            }
        }
        Ok(())
    }
}
