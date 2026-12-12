use crate::config::Config;
use crate::model::{FrozenEntry, HistoryEntry};
use anyhow::{Context, Result};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

pub struct HistoryLog {
    path: PathBuf,
}

impl HistoryLog {
    pub fn new(cfg: &Config) -> Result<Self> {
        let path = cfg.history_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        Ok(Self { path })
    }

    pub fn append(&self, entry: &HistoryEntry) -> Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("cannot open {}", self.path.display()))?;
        let line = serde_json::to_string(entry)?;
        writeln!(file, "{line}")?;
        Ok(())
    }

    pub fn read_last(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let file = fs::File::open(&self.path)?;
        let reader = BufReader::new(file);
        let mut entries: Vec<HistoryEntry> = reader
            .lines()
            .map_while(std::result::Result::ok)
            .filter_map(|line| serde_json::from_str(&line).ok())
            .collect();
        if entries.len() > limit {
            entries = entries.split_off(entries.len() - limit);
        }
        Ok(entries)
    }
}

pub struct FrozenStore {
    path: PathBuf,
    entries: Vec<FrozenEntry>,
}

impl FrozenStore {
    pub fn load(cfg: &Config) -> Result<Self> {
        let path = cfg.frozen_path();
        let entries = if path.exists() {
            let text = fs::read_to_string(&path)?;
            serde_json::from_str(&text).unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok(Self { path, entries })
    }

    pub fn reload(&mut self) -> Result<()> {
        if !self.path.exists() {
            self.entries.clear();
            return Ok(());
        }
        let text = fs::read_to_string(&self.path)?;
        self.entries = serde_json::from_str(&text).unwrap_or_default();
        Ok(())
    }

    pub fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&self.entries)?;
        fs::write(&self.path, text)?;
        Ok(())
    }

    pub fn entries(&self) -> &[FrozenEntry] {
        &self.entries
    }

    pub fn add(&mut self, entry: FrozenEntry) -> Result<()> {
        self.entries.retain(|e| e.key != entry.key);
        self.entries.push(entry);
        self.save()
    }

    pub fn remove(&mut self, key: &str) -> Option<FrozenEntry> {
        let index = self.entries.iter().position(|e| e.key == key)?;
        let entry = self.entries.remove(index);
        let _ = self.save();
        Some(entry)
    }

    pub fn take_all(&mut self) -> Vec<FrozenEntry> {
        let entries = std::mem::take(&mut self.entries);
        let _ = self.save();
        entries
    }

    pub fn keys(&self) -> std::collections::HashSet<String> {
        self.entries.iter().map(|e| e.key.clone()).collect()
    }

    pub fn find(&self, target: &str) -> Vec<FrozenEntry> {
        let target = target.to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                entry.name.to_ascii_lowercase().contains(&target)
                    || entry
                        .pid
                        .map(|pid| pid.to_string() == target)
                        .unwrap_or(false)
                    || entry
                        .cgroup
                        .as_deref()
                        .map(|cgroup| cgroup.to_ascii_lowercase().contains(&target))
                        .unwrap_or(false)
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FrozenEntry, HistoryEntry};
    use std::fs;

    fn entry(target: &str) -> HistoryEntry {
        HistoryEntry {
            ts_ms: 1,
            action: "freeze".to_string(),
            target: target.to_string(),
            pid: Some(42),
            start_time: Some(7),
            cgroup: Some("/app".to_string()),
            result: "frozen".to_string(),
            freed_bytes: Some(100),
            reason: None,
        }
    }

    fn frozen(key: &str, name: &str) -> FrozenEntry {
        FrozenEntry {
            key: key.to_string(),
            pid: Some(42),
            start_time: Some(7),
            cgroup: Some("/app".to_string()),
            name: name.to_string(),
            frozen_at_ms: 1,
            deadline_ms: Some(2),
        }
    }

    #[test]
    fn history_appends_and_limits() {
        let dir = tempfile::tempdir().unwrap();
        let log = HistoryLog {
            path: dir.path().join("history.jsonl"),
        };
        for index in 0..5 {
            let mut item = entry(&index.to_string());
            item.ts_ms = index;
            log.append(&item).unwrap();
        }
        let last = log.read_last(2).unwrap();
        assert_eq!(last.len(), 2);
        assert_eq!(last[0].target, "3");
        assert_eq!(last[1].target, "4");
    }

    #[test]
    fn malformed_history_lines_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.jsonl");
        fs::write(&path, "not json\n{\"ts_ms\":1}\n").unwrap();
        let log = HistoryLog { path };
        assert!(log.read_last(10).unwrap().is_empty());
    }

    #[test]
    fn missing_history_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let log = HistoryLog {
            path: dir.path().join("absent.jsonl"),
        };
        assert!(log.read_last(10).unwrap().is_empty());
    }

    #[test]
    fn frozen_store_round_trips_and_replaces_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frozen.json");
        let mut store = FrozenStore {
            path: path.clone(),
            entries: Vec::new(),
        };
        store.add(frozen("pid:1:2", "one")).unwrap();
        store.add(frozen("pid:1:2", "replaced")).unwrap();
        store.add(frozen("cg:/app", "two")).unwrap();
        assert_eq!(store.entries().len(), 2);

        let mut loaded = FrozenStore {
            path: path.clone(),
            entries: Vec::new(),
        };
        loaded.reload().unwrap();
        assert_eq!(loaded.entries().len(), 2);
        assert!(loaded.keys().contains("pid:1:2"));
        assert_eq!(loaded.find("REPLACED").len(), 1);
        assert_eq!(loaded.find("42").len(), 2);
        assert_eq!(loaded.remove("cg:/app").unwrap().name, "two");
        assert!(loaded.remove("missing").is_none());
    }

    #[test]
    fn take_all_clears_store_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frozen.json");
        let mut store = FrozenStore {
            path: path.clone(),
            entries: vec![frozen("a", "a"), frozen("b", "b")],
        };
        store.save().unwrap();
        assert_eq!(store.take_all().len(), 2);
        assert!(store.entries().is_empty());
        let mut loaded = FrozenStore {
            path,
            entries: Vec::new(),
        };
        loaded.reload().unwrap();
        assert!(loaded.entries().is_empty());
    }

    #[test]
    fn corrupt_frozen_file_is_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frozen.json");
        fs::write(&path, "{broken").unwrap();
        let store = FrozenStore {
            path,
            entries: Vec::new(),
        };
        let mut reloaded = store;
        reloaded.reload().unwrap();
        assert!(reloaded.entries().is_empty());
    }

    #[test]
    fn reload_missing_file_clears_entries() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = FrozenStore {
            path: dir.path().join("none.json"),
            entries: vec![frozen("a", "a")],
        };
        store.reload().unwrap();
        assert!(store.entries().is_empty());
    }
}
