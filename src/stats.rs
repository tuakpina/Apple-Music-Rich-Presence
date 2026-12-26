use crate::config::Config;
use crate::models::TrackInfo;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackStat {
    pub title: String,
    pub artist: String,
    pub plays: u64,
    pub listening_secs: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ListeningStats {
    pub total_plays: u64,
    pub total_listening_secs: u64,
    pub artists: HashMap<String, u64>,
    pub tracks: HashMap<String, TrackStat>,
}

pub struct StatsTracker {
    path: Option<PathBuf>,
    stats: ListeningStats,
    dirty_ticks: u32,
}

impl StatsTracker {
    pub fn load() -> Self {
        let path = Config::stats_path().ok();
        let stats = path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str::<ListeningStats>(&raw).ok())
            .unwrap_or_default();
        Self {
            path,
            stats,
            dirty_ticks: 0,
        }
    }

    pub fn record_play(&mut self, track: &TrackInfo) {
        self.stats.total_plays += 1;

        let artist = if track.artist.trim().is_empty() {
            "Unknown Artist".to_string()
        } else {
            track.artist.trim().to_string()
        };
        *self.stats.artists.entry(artist.clone()).or_insert(0) += 1;

        let key = track.identity_key();
        let entry = self.stats.tracks.entry(key).or_insert_with(|| TrackStat {
            title: track.title.trim().to_string(),
            artist,
            plays: 0,
            listening_secs: 0,
        });
        entry.plays += 1;
        self.save();
    }

    pub fn add_listening_time(&mut self, track: &TrackInfo, secs: u64) {
        if secs == 0 {
            return;
        }
        self.stats.total_listening_secs += secs;
        let key = track.identity_key();
        if let Some(entry) = self.stats.tracks.get_mut(&key) {
            entry.listening_secs += secs;
        }
        self.dirty_ticks += 1;
        if self.dirty_ticks >= 10 {
            self.dirty_ticks = 0;
            self.save();
        }
    }

    pub fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.stats) {
            let _ = fs::write(path, json);
        }
    }

    pub fn data(&self) -> &ListeningStats {
        &self.stats
    }

    pub fn reset() -> Result<()> {
        let path = Config::stats_path()?;
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

pub fn format_duration_human(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m {secs}s")
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_human_durations() {
        assert_eq!(format_duration_human(45), "45s");
        assert_eq!(format_duration_human(125), "2m 5s");
        assert_eq!(format_duration_human(3725), "1h 2m");
    }
}
