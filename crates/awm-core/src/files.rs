use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct DirectoryUsage {
    pub file_count: usize,
    pub bytes: u64,
}

pub(crate) fn directory_usage(path: &Path, warnings: &mut Vec<String>) -> DirectoryUsage {
    let mut usage = DirectoryUsage::default();
    let mut pending = vec![PathBuf::from(path)];
    while let Some(path) = pending.pop() {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => continue,
            Err(error) => {
                if error.kind() != ErrorKind::NotFound {
                    warnings.push(format!("Cannot inspect {}: {error}", path.display()));
                }
                continue;
            }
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
            match entry.metadata() {
                Ok(metadata) if metadata.is_dir() => pending.push(entry.path()),
                Ok(metadata) if metadata.is_file() => {
                    usage.file_count += 1;
                    usage.bytes = usage.bytes.saturating_add(metadata.len());
                }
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
    usage
}

pub(crate) fn visible_directories(path: &Path, warnings: &mut Vec<String>) -> Vec<PathBuf> {
    let mut directories = Vec::new();
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return directories,
        Err(error) if error.kind() == ErrorKind::NotFound => return directories,
        Err(error) => {
            warnings.push(format!("Cannot inspect {}: {error}", path.display()));
            return directories;
        }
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
