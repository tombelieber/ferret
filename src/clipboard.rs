use std::io::Write;
use std::process::{Command, Stdio};

pub trait ClipboardBackend {
    fn copy_text(&mut self, text: &str) -> Result<(), String>;
}

#[derive(Debug, Default)]
pub struct SystemClipboard;

impl ClipboardBackend for SystemClipboard {
    fn copy_text(&mut self, text: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            let mut child = Command::new("/usr/bin/pbcopy")
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|error| format!("could not start pbcopy: {error}"))?;
            child
                .stdin
                .as_mut()
                .ok_or_else(|| "pbcopy stdin was unavailable".to_owned())?
                .write_all(text.as_bytes())
                .map_err(|error| format!("could not write to pbcopy: {error}"))?;
            let status = child
                .wait()
                .map_err(|error| format!("could not wait for pbcopy: {error}"))?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("pbcopy exited with {status}"))
            }
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = text;
            Err("clipboard export is available on macOS only".to_owned())
        }
    }
}
