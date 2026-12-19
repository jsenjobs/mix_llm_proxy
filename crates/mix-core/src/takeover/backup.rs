//! Timestamped backups of agent config files, keeping the most recent 20.

use std::path::{Path, PathBuf};

use super::TakeoverError;

const KEEP: usize = 20;

/// Copy `file` into the backup directory; returns the backup path.
pub fn save(state: &Path, agent: &str, file: &Path) -> Result<PathBuf, TakeoverError> {
    let dir = state.join("backups");
    std::fs::create_dir_all(&dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".into());
    let target = dir.join(format!("{agent}-{stamp}-{name}"));
    if file.exists() {
        std::fs::copy(file, &target)?;
    } else {
        // Record absence so revert can delete a file we created.
        std::fs::write(&target, "")?;
        std::fs::write(dir.join(format!("{agent}-{stamp}-{name}.absent")), b"")?;
    }
    prune(&dir, agent);
    Ok(target)
}

fn prune(dir: &Path, agent: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut ours: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&format!("{agent}-")))
        })
        .collect();
    ours.sort();
    while ours.len() > KEEP {
        let oldest = ours.remove(0);
        let _ = std::fs::remove_file(&oldest);
        let _ = std::fs::remove_file(oldest.with_extension("absent"));
    }
}

/// Restore the newest backup of `file`; a recorded absence deletes it.
pub fn restore(state: &Path, agent: &str, file: &Path) -> Result<bool, TakeoverError> {
    let dir = state.join("backups");
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".into());
    let prefix = format!("{agent}-");
    let suffix = format!("-{name}");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(false);
    };
    let mut candidates: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|path| {
            path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.starts_with(&prefix) && n.ends_with(&suffix) && !n.ends_with(".absent")
            })
        })
        .collect();
    candidates.sort();
    let Some(latest) = candidates.pop() else {
        return Ok(false);
    };
    let absent_marker = latest
        .with_extension(format!("{}.absent", "yml"))
        .parent()
        .map(|_| PathBuf::from(format!("{}.absent", latest.display())));
    if let Some(marker) = absent_marker
        && marker.exists()
    {
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(marker);
        return Ok(true);
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(&latest, file)?;
    Ok(true)
}
