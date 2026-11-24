use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct DirectoryUsage {
    pub file_count: usize,
    pub bytes: u64,
}

pub(crate) fn directory_usage(path: &Path, warnings: &mut Vec<String>) -> DirectoryUsage {
    let mut usage = DirectoryUsage::default();
    visit_files(
        path,
        warnings,
        |_| true,
        |_, metadata| {
            usage.file_count += 1;
            usage.bytes = usage.bytes.saturating_add(metadata.len());
        },
    );
    usage
}

pub(crate) fn visit_files(
    path: &Path,
    warnings: &mut Vec<String>,
    include_entry: impl Fn(&OsStr) -> bool,
    mut visit: impl FnMut(PathBuf, fs::Metadata),
) {
    let mut pending = vec![PathBuf::from(path)];
    while let Some(path) = pending.pop() {
        if !existing_directory(&path, warnings) {
            continue;
        }

        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) => {
                warnings.push(format!("Cannot list {}: {error}", path.display()));
                continue;
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    warnings.push(format!("Cannot read entry in {}: {error}", path.display()));
                    continue;
                }
            };
            if !include_entry(&entry.file_name()) {
                continue;
            }
            match entry.metadata() {
                Ok(metadata) if metadata.is_dir() => pending.push(entry.path()),
                Ok(metadata) if metadata.is_file() => visit(entry.path(), metadata),
                Ok(_) => {}
                Err(error) => {
                    warnings.push(format!(
                        "Cannot inspect {}: {error}",
                        entry.path().display()
                    ));
                }
            }
        }
    }
}

pub(crate) fn visible_directories(path: &Path, warnings: &mut Vec<String>) -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if !existing_directory(path, warnings) {
        return directories;
    }
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) => {
            warnings.push(format!("Cannot list {}: {error}", path.display()));
            return directories;
        }
    };

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                warnings.push(format!("Cannot read entry in {}: {error}", path.display()));
                continue;
            }
        };
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => directories.push(entry.path()),
            Ok(_) => {}
            Err(error) => warnings.push(format!(
                "Cannot inspect {}: {error}",
                entry.path().display()
            )),
        }
    }
    directories.sort_unstable();
    directories
}

pub(crate) fn existing_directory(path: &Path, warnings: &mut Vec<String>) -> bool {
    match fs::symlink_metadata(path) {
        Ok(metadata) => metadata.is_dir(),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => {
            warnings.push(format!("Cannot inspect {}: {error}", path.display()));
            false
        }
    }
}

#[cfg(unix)]
pub(crate) fn open_file(path: &Path) -> io::Result<File> {
    use rustix::fs::{open, openat, Mode, OFlags};
    use std::path::Component;

    let directory = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut components = path.components().peekable();
    if components.next() != Some(Component::RootDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected an absolute path",
        ));
    }

    // Open each component relative to the previous descriptor so replacing an
    // ancestor with a symlink after path validation cannot redirect the read.
    let mut parent = open("/", directory, Mode::empty())?;
    while let Some(Component::Normal(name)) = components.next() {
        if components.peek().is_none() {
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            return Ok(openat(&parent, name, flags, Mode::empty())?.into());
        }
        parent = openat(&parent, name, directory, Mode::empty())?;
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "Expected a file path",
    ))
}

#[cfg(not(unix))]
pub(crate) fn open_file(path: &Path) -> io::Result<File> {
    File::open(path)
}
