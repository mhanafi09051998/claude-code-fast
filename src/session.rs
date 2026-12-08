//! Saving conversations so `ccf --continue` can resume them.

use crate::config::data_dir;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    pub model: String,
    pub cwd: String,
    pub messages: Vec<Value>,
}

pub fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}

/// FNV-1a hash of the working directory, to keep sessions per project.
fn project_dir(cwd: &Path) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in cwd.to_string_lossy().to_lowercase().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    data_dir().join("sessions").join(format!("{h:016x}"))
}

pub fn save(cwd: &Path, id: &str, model: &str, messages: &[Value]) -> Result<()> {
    if messages.is_empty() {
        return Ok(());
    }
    let dir = project_dir(cwd);
    std::fs::create_dir_all(&dir)?;
    let saved = Saved {
        id: id.to_string(),
        model: model.to_string(),
        cwd: cwd.display().to_string(),
        messages: messages.to_vec(),
    };
    let tmp = dir.join(format!("{id}.json.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&saved)?)?;
    std::fs::rename(&tmp, dir.join(format!("{id}.json")))?;
    Ok(())
}

pub fn load_latest(cwd: &Path) -> Result<Option<Saved>> {
    let dir = project_dir(cwd);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(None);
    };
    let newest = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t);
    match newest {
        Some((_, path)) => Ok(Some(serde_json::from_slice(&std::fs::read(path)?)?)),
        None => Ok(None),
    }
}
