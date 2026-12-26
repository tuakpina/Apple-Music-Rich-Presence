use crate::models::{PlaybackState, TrackInfo};
use crate::player::MediaPlayer;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::fs;
use std::process::Command;

const MAX_ARTWORK_BYTES: usize = 15 * 1024 * 1024;

/// AppleScript that extracts the exact embedded/custom artwork bytes of `current track`.
const APPLESCRIPT_EXPORT_ARTWORK: &str = r#"
on run argv
  set outPath to item 1 of argv
  tell application "Music"
    if not running then return "none"
    try
      if (count of artworks of current track) < 1 then return "none"
      set rawBytes to raw data of artwork 1 of current track
      set f to open for access POSIX file outPath with write permission
      set eof of f to 0
      write rawBytes to f
      close access f
      return "ok"
    on error
      try
        close access POSIX file outPath
      end try
      return "none"
    end try
  end tell
end run
"#;

/// JXA script that queries `Music.app` safely without launching it if closed.
const JXA_QUERY_SCRIPT: &str = r#"
(function() {
  const music = Application("Music");
  if (!music.running()) {
    return JSON.stringify({ running: false });
  }
  const state = String(music.playerState() || "stopped");
  if (state !== "playing" && state !== "paused" && state !== "fast forwarding" && state !== "rewinding") {
    return JSON.stringify({ running: true, state: "stopped" });
  }
  const safe = (fn, fallback) => {
    try {
      const val = fn();
      return (val === null || val === undefined) ? fallback : val;
    } catch (_) {
      return fallback;
    }
  };
  const track = music.currentTrack;
  const title = String(safe(() => track.name(), "")).trim();
  const artist = String(safe(() => track.artist(), "")).trim();
  const album = String(safe(() => track.album(), "")).trim();
  const duration = Number(safe(() => track.duration(), 0)) || 0;
  const position = Number(safe(() => music.playerPosition(), 0)) || 0;
  return JSON.stringify({
    running: true,
    state: state,
    title: title,
    artist: artist,
    album: album,
    duration: duration,
    position: position
  });
})();
"#;

#[derive(Debug, Deserialize)]
struct JxaResponse {
    running: bool,
    #[serde(default)]
    state: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    album: String,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    position: f64,
}

pub struct MacOsPlayer;

impl MacOsPlayer {
    pub fn new() -> Self {
        Self
    }
}

impl MediaPlayer for MacOsPlayer {
    fn backend_name(&self) -> &'static str {
        "macOS Music.app (JXA)"
    }

    fn current_track(&mut self) -> Result<Option<TrackInfo>> {
        let output = Command::new("osascript")
            .args(["-l", "JavaScript", "-e", JXA_QUERY_SCRIPT])
            .output()
            .context("Failed to execute osascript to query Apple Music")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("osascript failed: {}", stderr.trim());
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let trimmed = stdout.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }

        let parsed: JxaResponse = serde_json::from_str(trimmed)
            .with_context(|| format!("Failed to parse JXA JSON output: {trimmed}"))?;

        if !parsed.running {
            return Ok(None);
        }

        let state = match parsed.state.as_str() {
            "playing" | "fast forwarding" | "rewinding" => PlaybackState::Playing,
            "paused" => PlaybackState::Paused,
            _ => return Ok(None),
        };

        if parsed.title.trim().is_empty() {
            return Ok(None);
        }

        Ok(Some(TrackInfo {
            title: parsed.title,
            artist: parsed.artist,
            album: parsed.album,
            duration_secs: parsed.duration.max(0.0),
            position_secs: parsed.position.max(0.0),
            state,
            artwork_url: None,
            track_url: None,
            source: self.backend_name().to_string(),
        }))
    }

    fn current_artwork_bytes(&mut self) -> Result<Option<Vec<u8>>> {
        let tmp_path =
            std::env::temp_dir().join(format!("apple-music-rpc-art-{}.bin", std::process::id()));
        let path_str = tmp_path.to_string_lossy().to_string();

        let output = Command::new("osascript")
            .args(["-e", APPLESCRIPT_EXPORT_ARTWORK, "--", &path_str])
            .output()
            .context("Failed to execute osascript to extract Apple Music artwork")?;

        if !output.status.success() {
            let _ = fs::remove_file(&tmp_path);
            return Ok(None);
        }

        let status_text = String::from_utf8_lossy(&output.stdout);
        if status_text.trim() != "ok" {
            let _ = fs::remove_file(&tmp_path);
            return Ok(None);
        }

        let bytes = fs::read(&tmp_path).ok();
        let _ = fs::remove_file(&tmp_path);

        Ok(bytes.filter(|b| !b.is_empty() && b.len() <= MAX_ARTWORK_BYTES))
    }
}
