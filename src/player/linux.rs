use crate::models::{PlaybackState, TrackInfo};
use crate::player::MediaPlayer;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const KNOWN_PLAYERS: &[&str] = &["cider", "apple-music", "applemusic", "apple_music"];
const MAX_ARTWORK_BYTES: usize = 15 * 1024 * 1024;

pub struct LinuxPlayer {
    conn: Option<Connection>,
    extra_sources: Vec<String>,
    last_local_art_path: Option<PathBuf>,
}

impl LinuxPlayer {
    pub fn new(extra_sources: Vec<String>) -> Self {
        Self {
            conn: None,
            extra_sources: extra_sources
                .into_iter()
                .map(|s| s.to_lowercase())
                .collect(),
            last_local_art_path: None,
        }
    }

    fn ensure_connection(&mut self) -> Result<&Connection> {
        if self.conn.is_none() {
            let conn = Connection::session().context(
                "Failed to connect to D-Bus session bus (is DBUS_SESSION_BUS_ADDRESS set?)",
            )?;
            self.conn = Some(conn);
        }
        Ok(self.conn.as_ref().expect("connection initialized"))
    }

    fn bus_name_matches_directly(&self, bus_name: &str) -> bool {
        let lower = bus_name.to_lowercase();
        if KNOWN_PLAYERS.iter().any(|p| lower.contains(p)) {
            return true;
        }
        self.extra_sources
            .iter()
            .any(|p| !p.is_empty() && lower.contains(p))
    }

    fn inspect_mpris_player(
        &self,
        conn: &Connection,
        bus_name: &str,
    ) -> Result<Option<(TrackInfo, Option<PathBuf>)>> {
        let proxy = Proxy::new(
            conn,
            bus_name,
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
        )?;

        let status: String = proxy
            .get_property("PlaybackStatus")
            .unwrap_or_else(|_| "Stopped".to_string());

        let state = match status.as_str() {
            "Playing" => PlaybackState::Playing,
            "Paused" => PlaybackState::Paused,
            _ => return Ok(None),
        };

        let metadata: HashMap<String, OwnedValue> =
            proxy.get_property("Metadata").unwrap_or_default();

        let track_url = extract_string(&metadata, "xesam:url");

        // If this isn't Cider or a dedicated Apple Music app, only accept browser players
        // whose active media URL points to Apple Music.
        if !self.bus_name_matches_directly(bus_name) {
            let is_apple_music_web = track_url
                .as_deref()
                .map(|u| {
                    let lower = u.to_lowercase();
                    lower.contains("music.apple.com") || lower.contains("beta.music.apple.com")
                })
                .unwrap_or(false);
            if !is_apple_music_web {
                return Ok(None);
            }
        }

        let title = extract_string(&metadata, "xesam:title").unwrap_or_default();
        if title.trim().is_empty() {
            return Ok(None);
        }

        let artist = extract_artist(&metadata).unwrap_or_default();
        let album = extract_string(&metadata, "xesam:album").unwrap_or_default();

        let length_us = extract_i64(&metadata, "mpris:length").unwrap_or(0);
        let duration_secs = (length_us.max(0) as f64) / 1_000_000.0;

        let position_us: i64 = proxy.get_property("Position").unwrap_or(0);
        let position_secs = (position_us.max(0) as f64) / 1_000_000.0;

        let raw_art_url = extract_string(&metadata, "mpris:artUrl");
        let artwork_url = raw_art_url
            .as_ref()
            .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
            .cloned();
        let local_art_path = raw_art_url.as_deref().and_then(parse_file_url_path);

        let clean_track_url = track_url.filter(|u| u.starts_with("https://music.apple.com"));

        Ok(Some((
            TrackInfo {
                title: title.trim().to_string(),
                artist: artist.trim().to_string(),
                album: album.trim().to_string(),
                duration_secs,
                position_secs,
                state,
                artwork_url,
                track_url: clean_track_url,
                source: format!(
                    "Linux MPRIS ({})",
                    bus_name.trim_start_matches(MPRIS_PREFIX)
                ),
            },
            local_art_path,
        )))
    }
}

impl MediaPlayer for LinuxPlayer {
    fn backend_name(&self) -> &'static str {
        "Linux MPRIS (D-Bus)"
    }

    fn current_track(&mut self) -> Result<Option<TrackInfo>> {
        let conn = match self.ensure_connection() {
            Ok(c) => c.clone(),
            Err(err) => {
                self.conn = None;
                return Err(err);
            }
        };

        let dbus_proxy = Proxy::new(
            &conn,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )?;

        let names: Vec<String> = match dbus_proxy.call("ListNames", &()) {
            Ok(list) => list,
            Err(err) => {
                self.conn = None;
                return Err(err.into());
            }
        };

        let mut paused_fallback: Option<(TrackInfo, Option<PathBuf>)> = None;

        for name in names.into_iter().filter(|n| n.starts_with(MPRIS_PREFIX)) {
            if let Ok(Some((track, local_art))) = self.inspect_mpris_player(&conn, &name) {
                if track.state == PlaybackState::Playing {
                    self.last_local_art_path = local_art;
                    return Ok(Some(track));
                }
                if paused_fallback.is_none() {
                    paused_fallback = Some((track, local_art));
                }
            }
        }

        if let Some((track, local_art)) = paused_fallback {
            self.last_local_art_path = local_art;
            return Ok(Some(track));
        }

        self.last_local_art_path = None;
        Ok(None)
    }

    fn current_artwork_bytes(&mut self) -> Result<Option<Vec<u8>>> {
        let Some(path) = &self.last_local_art_path else {
            return Ok(None);
        };
        let bytes = fs::read(path).ok();
        Ok(bytes.filter(|b| !b.is_empty() && b.len() <= MAX_ARTWORK_BYTES))
    }
}

fn parse_file_url_path(url: &str) -> Option<PathBuf> {
    let stripped = url.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(stripped.len());
    let raw = stripped.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(hex) = std::str::from_utf8(&raw[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    bytes.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        bytes.push(raw[i]);
        i += 1;
    }
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

fn extract_string(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let val = map.get(key)?;
    match &**val {
        Value::Str(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn extract_artist(map: &HashMap<String, OwnedValue>) -> Option<String> {
    let val = map.get("xesam:artist")?;
    match &**val {
        Value::Array(arr) => {
            let joined = arr
                .iter()
                .filter_map(|item| match item {
                    Value::Str(s) => {
                        let trimmed = s.as_str().trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        }
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(", ");
            if joined.is_empty() {
                None
            } else {
                Some(joined)
            }
        }
        Value::Str(s) => {
            let trimmed = s.as_str().trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => None,
    }
}

fn extract_i64(map: &HashMap<String, OwnedValue>, key: &str) -> Option<i64> {
    let val = map.get(key)?;
    match &**val {
        Value::I64(n) => Some(*n),
        Value::U64(n) => i64::try_from(*n).ok(),
        Value::I32(n) => Some(i64::from(*n)),
        Value::U32(n) => Some(i64::from(*n)),
        _ => None,
    }
}
