//! Anchored metadata I/O. A directory stays open throughout a tag edit.
use std::fs::{File, Metadata, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

#[cfg(windows)]
use std::fs::{self, OpenOptions};
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};

// Storage errors carry their own category before the edit adds the public path.
#[derive(Debug)]
pub(super) enum Failure {
    Unsafe(&'static str),
    Io(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        if error.kind() == ErrorKind::InvalidInput {
            Self::Unsafe("unexpected file type or unsafe path")
        } else {
            Self::Io(error)
        }
    }
}

#[cfg(unix)]
impl From<rustix::io::Errno> for Failure {
    fn from(error: rustix::io::Errno) -> Self {
        use rustix::io::Errno;
        match error {
            Errno::LOOP | Errno::NOTDIR => Self::Unsafe("symbolic link or unexpected file type"),
            _ => io::Error::from(error).into(),
        }
    }
}

pub(super) struct Directory {
    pub path: PathBuf,
    #[cfg(unix)]
    handle: File,
    #[cfg(windows)]
    _ancestors: Vec<File>,
}

pub(super) struct Snapshot {
    pub bytes: Vec<u8>,
    metadata: Metadata,
}

impl Snapshot {
    pub(super) fn permissions(&self) -> Permissions {
        self.metadata.permissions()
    }

    pub(super) fn matches(&self, other: &Self) -> bool {
        #[cfg(unix)]
        let same_identity = same_unix_file(&self.metadata, &other.metadata);
        #[cfg(windows)]
        let same_identity = self.metadata.creation_time() == other.metadata.creation_time()
            && self.metadata.last_write_time() == other.metadata.last_write_time();
        same_identity && self.bytes == other.bytes
    }
}

pub(super) struct Staged<'a> {
    dir: &'a Directory,
    #[cfg(unix)]
    name: String,
    #[cfg(unix)]
    active: bool,
    #[cfg(windows)]
    temp: Option<tempfile::NamedTempFile>,
}

impl Directory {
    pub(super) fn within(root: &Path, path: &Path) -> Result<Self, Failure> {
        // Reject traversal before absolute() can simplify any components.
        if [root, path]
            .iter()
            .any(|path| path.components().any(|p| matches!(p, Component::ParentDir)))
        {
            return Err(Failure::Unsafe("parent path components are forbidden"));
        }
        let root = std::path::absolute(root)?;
        let path = std::path::absolute(path)?;
        let relative = path
            .strip_prefix(&root)
            .map_err(|_| Failure::Unsafe("task path lies outside the Trace Root"))?;
        if relative.as_os_str().is_empty() {
            return Err(Failure::Unsafe(
                "task directory cannot be the Trace Root itself",
            ));
        }
        #[cfg(windows)]
        if relative.components().any(|part| match part {
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                name.contains(':') || name.ends_with(['.', ' '])
            }
            _ => true,
        }) {
            return Err(Failure::Unsafe("unsafe Windows task path component"));
        }
        Self::open(path)
    }

    #[cfg(unix)]
    fn open(path: PathBuf) -> Result<Self, Failure> {
        use rustix::fs::{open, openat, Mode, OFlags};
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut handle: File = open("/", flags, Mode::empty())?.into();
        for component in path.components() {
            match component {
                Component::RootDir => {}
                Component::Normal(name) => {
                    handle = openat(&handle, name, flags, Mode::empty())?.into()
                }
                _ => return Err(Failure::Unsafe("invalid task directory component")),
            }
        }
        Ok(Self { path, handle })
    }

    #[cfg(windows)]
    fn open(path: PathBuf) -> Result<Self, Failure> {
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const SHARE_READ_WRITE: u32 = 3;
        let mut ancestors = Vec::new();
        for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if !ancestor.has_root() {
                continue;
            }
            let metadata = fs::symlink_metadata(ancestor)?;
            if !metadata.is_dir() || is_reparse(&metadata) {
                return Err(Failure::Unsafe("directory is a symlink or reparse point"));
            }
            let dir = OpenOptions::new()
                .access_mode(0)
                .share_mode(SHARE_READ_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(ancestor)?;
            let metadata = dir.metadata()?;
            if !metadata.is_dir() || is_reparse(&metadata) {
                return Err(Failure::Unsafe("directory is a symlink or reparse point"));
            }
            ancestors.push(dir);
        }
        Ok(Self {
            path,
            _ancestors: ancestors,
        })
    }

    #[cfg(unix)]
    pub(super) fn lock(&self) -> Result<(), Failure> {
        use rustix::fs::{flock, FlockOperation};
        flock(&self.handle, FlockOperation::LockExclusive)?;
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn lock(&self) -> Result<File, Failure> {
        const DELETE: u32 = 0x0001_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        Ok(OpenOptions::new()
            .write(true)
            .access_mode(DELETE | GENERIC_WRITE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .create_new(true)
            .open(self.path.join(".awm-tag-edit.lock"))?)
    }

    pub(super) fn read(&self, name: &str) -> Result<Option<Snapshot>, Failure> {
        let mut file = match self.open_read(name) {
            Ok(file) => file,
            Err(Failure::Io(error)) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(Failure::Unsafe("expected an ordinary file"));
        }
        #[cfg(windows)]
        if is_reparse(&metadata) {
            return Err(Failure::Unsafe("file is a symlink or reparse point"));
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(Some(Snapshot { bytes, metadata }))
    }

    #[cfg(unix)]
    fn open_read(&self, name: &str) -> Result<File, Failure> {
        use rustix::fs::{openat, Mode, OFlags};
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        Ok(openat(&self.handle, name, flags, Mode::empty())?.into())
    }

    #[cfg(windows)]
    fn open_read(&self, name: &str) -> Result<File, Failure> {
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let path = self.path.join(name);
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.is_file() || is_reparse(&metadata) {
            return Err(Failure::Unsafe(
                "file is not ordinary or is a reparse point",
            ));
        }
        Ok(OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?)
    }

    #[cfg(unix)]
    pub(super) fn stage(&self, bytes: &[u8], perms: Permissions) -> Result<Staged<'_>, Failure> {
        use rustix::fs::{openat, Mode, OFlags};
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let flags =
            OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        loop {
            let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let name = format!(".awm-tags-{}-{seq}.tmp", std::process::id());
            let mut file: File =
                match openat(&self.handle, name.as_str(), flags, Mode::RUSR | Mode::WUSR) {
                    Ok(file) => file.into(),
                    Err(rustix::io::Errno::EXIST) => continue,
                    Err(error) => return Err(error.into()),
                };
            let stage = Staged {
                dir: self,
                name,
                active: true,
            };
            stage_contents(&mut file, bytes, perms)?;
            return Ok(stage);
        }
    }

    #[cfg(windows)]
    pub(super) fn stage(&self, bytes: &[u8], perms: Permissions) -> Result<Staged<'_>, Failure> {
        let mut temp = tempfile::Builder::new()
            .prefix(".awm-tags-")
            .tempfile_in(&self.path)?;
        stage_contents(temp.as_file_mut(), bytes, perms)?;
        Ok(Staged {
            dir: self,
            temp: Some(temp),
        })
    }
}

fn stage_contents(file: &mut File, bytes: &[u8], perms: Permissions) -> io::Result<()> {
    file.write_all(bytes)?;
    file.set_permissions(perms)?;
    file.sync_all()
}

impl Staged<'_> {
    pub(super) fn snapshot(&self) -> Result<Snapshot, Failure> {
        #[cfg(unix)]
        let name = self.name.as_str();
        #[cfg(windows)]
        let name = self
            .temp
            .as_ref()
            .expect("staged tempfile")
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .expect("ASCII temporary filename");
        self.dir
            .read(name)?
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "staged file missing").into())
    }

    #[cfg(unix)]
    pub(super) fn replace(mut self, name: &str) -> Result<(), Failure> {
        let current = Directory::open(self.dir.path.clone())?;
        if !same_unix_file(&self.dir.handle.metadata()?, &current.handle.metadata()?) {
            return Err(Failure::Unsafe("task directory changed during the edit"));
        }
        rustix::fs::renameat(&self.dir.handle, self.name.as_str(), &self.dir.handle, name)?;
        self.active = false;
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn replace(mut self, name: &str) -> Result<(), Failure> {
        self.temp
            .take()
            .expect("staged tempfile")
            .persist(self.dir.path.join(name))
            .map_err(|error| error.error)?;
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = rustix::fs::unlinkat(
                &self.dir.handle,
                self.name.as_str(),
                rustix::fs::AtFlags::empty(),
            );
        }
    }
}

#[cfg(windows)]
fn is_reparse(metadata: &Metadata) -> bool {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(unix)]
fn same_unix_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}
