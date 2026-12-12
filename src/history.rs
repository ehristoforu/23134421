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
