use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

pub(super) struct Directory {
    pub path: PathBuf,
    fd: File,
}

pub(super) fn private(metadata: &fs::Metadata) -> bool {
    // SAFETY: geteuid is a side-effect-free identity query.
    metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0
}

fn error() -> io::Error {
    io::Error::last_os_error()
}
fn c_name(name: &std::ffi::OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes()).map_err(|_| io::Error::other("NUL in log path"))
}

impl Directory {
    pub fn open(path: &Path, create: bool) -> io::Result<Self> {
        let mut path = if path.is_absolute() {
            path.to_owned()
        } else {
            std::env::current_dir()?.join(path)
        };
        // macOS exposes these root-owned system aliases. Resolve only this trusted
        // first component, then refuse every symlink in the remaining path.
        if let Some(first) = path.components().nth(1) {
            let prefix = Path::new("/").join(first.as_os_str());
            if ["/tmp", "/var", "/etc"]
                .iter()
                .any(|p| prefix == Path::new(p))
                && let Ok(metadata) = fs::symlink_metadata(&prefix)
                && metadata.is_symlink()
                && metadata.uid() == 0
            {
                path = fs::canonicalize(&prefix)?
                    .join(path.strip_prefix(&prefix).expect("prefix checked"));
            }
        }
        let mut fd = File::open("/")?;
        for component in path.components() {
            let name = match component {
                Component::RootDir | Component::CurDir => continue,
                Component::Normal(name) => c_name(name)?,
                _ => {
                    return Err(io::Error::other(
                        "parent traversal is not allowed in log directory",
                    ));
                }
            };
            // SAFETY: fd is a live directory and name is NUL-terminated. Every
            // component is opened relative to the pinned parent without following links.
            let mut raw = unsafe {
                libc::openat(
                    fd.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if raw < 0 && error().kind() == io::ErrorKind::NotFound && create {
                if unsafe { libc::mkdirat(fd.as_raw_fd(), name.as_ptr(), 0o700) } != 0
                    && error().kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(error());
                }
                raw = unsafe {
                    libc::openat(
                        fd.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
            }
            if raw < 0 {
                return Err(error());
            }
            // SAFETY: openat returned a new owned descriptor.
            fd = unsafe { File::from_raw_fd(raw) };
        }
        if !private(&fd.metadata()?) {
            return Err(io::Error::other(
                "log directory must be private and owned (0700)",
            ));
        }
        Ok(Self { path, fd })
    }

    fn open_file(&self, name: &str, flags: i32) -> io::Result<File> {
        if name.contains('/') {
            return Err(io::Error::other("invalid log filename"));
        }
        let name = CString::new(name).map_err(|_| io::Error::other("invalid log filename"))?;
        // SAFETY: the verified directory stays open; the final component is never followed.
        let raw = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                0o600,
            )
        };
        if raw < 0 {
            return Err(error());
        }
        // SAFETY: openat returned a new owned descriptor.
        let file = unsafe { File::from_raw_fd(raw) };
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.nlink() != 1 || !private(&metadata) {
            return Err(io::Error::other("unsafe log file or lock"));
        }
        Ok(file)
    }
    pub fn create(&self, name: &str) -> io::Result<File> {
        self.open_file(name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
    }
    pub fn lock(&self) -> io::Result<File> {
        self.open_file(".writer.lock", libc::O_RDWR | libc::O_CREAT)
    }
    pub fn read(&self, name: &str) -> io::Result<File> {
        let file = self.open_file(name, libc::O_RDONLY)?;
        if file.metadata()?.len() > 4 * 1024 * 1024 {
            return Err(io::Error::other("log segment exceeds size limit"));
        }
        Ok(file)
    }
    pub fn remove(&self, name: &str) -> io::Result<()> {
        if !super::store::log_name(name) {
            return Err(io::Error::other("invalid log filename"));
        }
        let name = CString::new(name).map_err(|_| io::Error::other("invalid log filename"))?;
        // SAFETY: callers pass a validated single filename from names(); unlinkat
        // removes that entry in the pinned directory and never follows a target link.
        if unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return Err(error());
        }
        Ok(())
    }
    pub fn names(&self) -> io::Result<Vec<String>> {
        // Opening '.' creates an independent directory offset, unlike dup().
        let name = c".";
        let raw = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if raw < 0 {
            return Err(error());
        }
        let directory = unsafe { libc::fdopendir(raw) };
        if directory.is_null() {
            unsafe { libc::close(raw) };
            return Err(error());
        }
        struct Guard(*mut libc::DIR);
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe { libc::closedir(self.0) };
            }
        }
        let guard = Guard(directory);
        let mut names = Vec::new();
        loop {
            clear_errno();
            // SAFETY: readdir owns this stream and returns a name valid until its next call.
            let entry = unsafe { libc::readdir(guard.0) };
            if entry.is_null() {
                let error = error();
                if error.raw_os_error() != Some(0) {
                    return Err(error);
                }
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            if let Ok(name) = name.to_str()
                && super::store::log_name(name)
            {
                names.push(name.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }
}

fn clear_errno() {
    // SAFETY: libc exposes this thread's errno slot; readdir requires clearing it
    // to distinguish end-of-directory from a failed read.
    #[cfg(target_os = "macos")]
    unsafe {
        *libc::__error() = 0;
    }
    #[cfg(not(target_os = "macos"))]
    unsafe {
        *libc::__errno_location() = 0;
    }
}
