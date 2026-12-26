use crate::config::Config;
use crate::models::{ArtworkMetadata, PlaybackState, TrackInfo};
use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::debug;
use uuid::Uuid;

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

const MAX_IPC_FRAME_BYTES: usize = 1024 * 1024; // 1 MiB safety limit

#[cfg(unix)]
type IpcTransport = std::os::unix::net::UnixStream;

#[cfg(windows)]
type IpcTransport = std::fs::File;

pub struct DiscordIpcClient {
    client_id: String,
    stream: Option<IpcTransport>,
}

impl DiscordIpcClient {
    pub fn new(client_id: String) -> Self {
        Self {
            client_id,
            stream: None,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    pub fn connect(&mut self) -> Result<()> {
        let stream = open_ipc_socket()?;
        self.stream = Some(stream);

        let handshake = json!({
            "v": 1,
            "client_id": self.client_id,
        });

        if let Err(err) = self.send_frame(OP_HANDSHAKE, &handshake) {
            self.disconnect();
            return Err(err).context("Failed to send Discord IPC handshake");
        }

        let (op, resp) = match self.read_frame() {
            Ok(frame) => frame,
            Err(err) => {
                self.disconnect();
                return Err(err).context("Failed to read Discord IPC handshake response");
            }
        };

        if op == OP_CLOSE {
            self.disconnect();
            return Err(anyhow!(
                "Discord rejected IPC handshake (check your client_id): {resp}"
            ));
        }

        debug!(opcode = op, "Connected to Discord IPC");
        Ok(())
    }

    pub fn disconnect(&mut self) {
        if self.stream.is_some() {
            let _ = self.send_frame(OP_CLOSE, &json!({}));
            self.stream = None;
        }
    }

    pub fn set_activity(
        &mut self,
        track: &TrackInfo,
        artwork: &ArtworkMetadata,
        config: &Config,
    ) -> Result<()> {
        let activity = build_activity_payload(track, artwork, config);
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity,
            },
            "nonce": Uuid::new_v4().to_string(),
        });

        self.send_and_ack(&payload)
    }

    pub fn clear_activity(&mut self) -> Result<()> {
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": Value::Null,
            },
            "nonce": Uuid::new_v4().to_string(),
        });

        self.send_and_ack(&payload)
    }

    fn send_and_ack(&mut self, payload: &Value) -> Result<()> {
        if let Err(err) = self.send_frame(OP_FRAME, payload) {
            self.stream = None;
            return Err(err);
        }

        match self.read_frame() {
            Ok((OP_CLOSE, body)) => {
                self.stream = None;
                Err(anyhow!("Discord closed IPC connection: {body}"))
            }
            Ok((OP_PING, body)) => {
                let _ = self.send_frame(OP_PONG, &body);
                Ok(())
            }
            Ok((_, body)) => {
                if body.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
                    let msg = body
                        .pointer("/data/message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown Discord RPC error");
                    return Err(anyhow!("Discord RPC error: {msg}"));
                }
                Ok(())
            }
            Err(err) => {
                self.stream = None;
                Err(err)
            }
        }
    }

    fn send_frame(&mut self, opcode: u32, payload: &Value) -> Result<()> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| anyhow!("Discord IPC is not connected"))?;
        let bytes = serde_json::to_vec(payload)?;
        let len = u32::try_from(bytes.len()).context("IPC payload too large")?;

        let mut header = [0u8; 8];
        header[0..4].copy_from_slice(&opcode.to_le_bytes());
        header[4..8].copy_from_slice(&len.to_le_bytes());

        stream.write_all(&header)?;
        stream.write_all(&bytes)?;
        stream.flush()?;
        Ok(())
    }

    fn read_frame(&mut self) -> Result<(u32, Value)> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| anyhow!("Discord IPC is not connected"))?;

        let mut header = [0u8; 8];
        stream.read_exact(&mut header)?;

        let opcode = u32::from_le_bytes(header[0..4].try_into().unwrap());
        let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;

        if len > MAX_IPC_FRAME_BYTES {
            anyhow::bail!("Discord IPC frame exceeds maximum size ({len} bytes)");
        }

        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf)?;

        let value: Value = serde_json::from_slice(&buf)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&buf).into_owned()));

        Ok((opcode, value))
    }
}

impl Drop for DiscordIpcClient {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Build the Discord Rich Presence `activity` JSON object using ActivityType = 2 (Listening).
pub fn build_activity_payload(
    track: &TrackInfo,
    artwork: &ArtworkMetadata,
    config: &Config,
) -> Value {
    let details = sanitize_discord_field(&track.title, "Unknown Track");
    let state = if track.artist.trim().is_empty() {
        "Apple Music".to_string()
    } else {
        sanitize_discord_field(&track.artist, "Apple Music")
    };

    let mut activity = serde_json::Map::new();
    // 2 = Listening ("Listening to ...")
    activity.insert("type".to_string(), json!(2));
    activity.insert(
        "status_display_type".to_string(),
        json!(config.status_display.as_discord_code()),
    );
    activity.insert("details".to_string(), json!(details));
    activity.insert("state".to_string(), json!(state));

    // Timestamps (Discord IPC SET_ACTIVITY expects Unix epoch seconds).
    if config.show_timestamps && track.state == PlaybackState::Playing {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);

        let start = (now_secs - track.position_secs.max(0.0)).round() as i64;
        let mut ts = serde_json::Map::new();
        ts.insert("start".to_string(), json!(start));
        if track.duration_secs > 1.0 {
            let end = (start as f64 + track.duration_secs).round() as i64;
            if end > start {
                ts.insert("end".to_string(), json!(end));
            }
        }
        activity.insert("timestamps".to_string(), Value::Object(ts));
    }

    // Assets (album artwork + hover tooltip + optional small badge).
    let mut assets = serde_json::Map::new();
    let large_image = artwork
        .artwork_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .or_else(|| {
            let fb = config.fallback_image.trim();
            if fb.is_empty() {
                None
            } else {
                Some(fb)
            }
        });

    if let Some(img) = large_image {
        assets.insert("large_image".to_string(), json!(img));
    }

    let large_text = if !track.album.trim().is_empty() {
        sanitize_discord_field(&track.album, "Apple Music")
    } else {
        "Apple Music".to_string()
    };
    assets.insert("large_text".to_string(), json!(large_text));

    if !config.small_image.trim().is_empty() {
        assets.insert("small_image".to_string(), json!(config.small_image.trim()));
        let small_text = match track.state {
            PlaybackState::Playing => "Playing on Apple Music",
            PlaybackState::Paused => "Paused",
            PlaybackState::Stopped => "Apple Music",
        };
        assets.insert("small_text".to_string(), json!(small_text));
    }

    if !assets.is_empty() {
        activity.insert("assets".to_string(), Value::Object(assets));
    }

    // Optional button linking directly to Apple Music.
    if config.show_apple_music_button {
        if let Some(url) = artwork
            .track_url
            .as_deref()
            .filter(|u| u.starts_with("https://"))
        {
            activity.insert(
                "buttons".to_string(),
                json!([
                    {
                        "label": "Listen on Apple Music",
                        "url": url,
                    }
                ]),
            );
        }
    }

    Value::Object(activity)
}

/// Discord requires presence strings to be between 2 and 128 characters.
pub fn sanitize_discord_field(input: &str, fallback: &str) -> String {
    let trimmed = input.trim();
    let s = if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    };

    let mut chars: Vec<char> = s.chars().collect();
    if chars.len() > 128 {
        chars.truncate(127);
        chars.push('…');
    } else if chars.len() == 1 {
        // Pad single-character song/artist names (e.g. "X" or "Q") with a zero-width space
        // so Discord doesn't reject the payload for being shorter than 2 characters.
        chars.push('\u{200B}');
    }
    chars.into_iter().collect()
}

#[cfg(unix)]
fn open_ipc_socket() -> Result<IpcTransport> {
    use std::path::PathBuf;
    use std::time::Duration;

    let mut candidate_dirs: Vec<PathBuf> = Vec::new();
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Ok(val) = std::env::var(var) {
            if !val.is_empty() {
                let base = PathBuf::from(val);
                candidate_dirs.push(base.clone());
                // Support Flatpak & Snap Discord installations on Linux
                candidate_dirs.push(base.join("app/com.discordapp.Discord"));
                candidate_dirs.push(base.join("snap.discord"));
                candidate_dirs.push(base.join("app/com.discordapp.DiscordCanary"));
            }
        }
    }
    candidate_dirs.push(PathBuf::from("/tmp"));

    for dir in candidate_dirs {
        for i in 0..10 {
            let path = dir.join(format!("discord-ipc-{i}"));
            if !path.exists() {
                continue;
            }
            if let Ok(stream) = std::os::unix::net::UnixStream::connect(&path) {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                debug!(socket = %path.display(), "Opened Discord IPC socket");
                return Ok(stream);
            }
        }
    }

    Err(anyhow!(
        "Could not find a running Discord IPC socket (is Discord desktop running?)"
    ))
}

#[cfg(windows)]
fn open_ipc_socket() -> Result<IpcTransport> {
    use std::fs::OpenOptions;

    for i in 0..10 {
        let pipe = format!(r"\\.\pipe\discord-ipc-{i}");
        if let Ok(file) = OpenOptions::new().read(true).write(true).open(&pipe) {
            debug!(pipe = %pipe, "Opened Discord IPC named pipe");
            return Ok(file);
        }
    }

    Err(anyhow!(
        "Could not connect to any Discord IPC named pipe (is Discord desktop running?)"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_single_char_discord_fields() {
        let out = sanitize_discord_field("X", "Fallback");
        assert_eq!(out.chars().count(), 2);
        assert!(out.starts_with('X'));
    }

    #[test]
    fn truncates_overlong_discord_fields() {
        let long = "a".repeat(200);
        let out = sanitize_discord_field(&long, "Fallback");
        assert_eq!(out.chars().count(), 128);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn builds_listening_activity_with_timestamps_and_button() {
        let track = TrackInfo {
            title: "Starboy".into(),
            artist: "The Weeknd".into(),
            album: "Starboy".into(),
            duration_secs: 230.0,
            position_secs: 30.0,
            state: PlaybackState::Playing,
            artwork_url: None,
            track_url: None,
            source: "test".into(),
        };
        let art = ArtworkMetadata {
            artwork_url: Some("https://example.com/art.jpg".into()),
            track_url: Some("https://music.apple.com/us/album/starboy".into()),
            fetched_at_unix: 0,
        };
        let cfg = Config::default();
        let payload = build_activity_payload(&track, &art, &cfg);

        assert_eq!(payload["type"], 2);
        assert_eq!(payload["status_display_type"], 1);
        assert_eq!(payload["details"], "Starboy");
        assert_eq!(payload["state"], "The Weeknd");
        assert_eq!(
            payload["assets"]["large_image"],
            "https://example.com/art.jpg"
        );
        assert_eq!(payload["buttons"][0]["label"], "Listen on Apple Music");
        assert!(payload["timestamps"]["start"].is_i64());
        assert!(payload["timestamps"]["end"].is_i64());
    }
}
