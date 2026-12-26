use crate::models::{PlaybackState, TrackInfo};
use crate::player::{normalize_artist_album, MediaPlayer};
use anyhow::{Context, Result};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::Interface;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IInputStream};

const MAX_ARTWORK_BYTES: usize = 15 * 1024 * 1024;

/// 100-nanosecond intervals between 1601-01-01 (Windows epoch) and 1970-01-01 (Unix epoch).
const WINDOWS_TO_UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
const TICKS_PER_SECOND: f64 = 10_000_000.0;

const DEFAULT_MATCHERS: &[&str] = &[
    "applemusic",
    "appleinc.applemusic",
    "music.apple.com",
    "itunes",
];

pub struct WindowsPlayer {
    extra_sources: Vec<String>,
}

impl WindowsPlayer {
    pub fn new(extra_sources: Vec<String>) -> Self {
        Self {
            extra_sources: extra_sources
                .into_iter()
                .map(|s| s.to_lowercase())
                .collect(),
        }
    }

    fn matches_source(&self, app_id: &str) -> bool {
        let lower = app_id.to_lowercase();
        if DEFAULT_MATCHERS.iter().any(|m| lower.contains(m)) {
            return true;
        }
        self.extra_sources
            .iter()
            .any(|m| !m.is_empty() && lower.contains(m))
    }

    fn read_session(
        &self,
        session: &GlobalSystemMediaTransportControlsSession,
    ) -> Result<Option<TrackInfo>> {
        let playback_info = session
            .GetPlaybackInfo()
            .context("Failed to get SMTC playback info")?;
        let status = playback_info
            .PlaybackStatus()
            .context("Failed to get SMTC playback status")?;

        let state = match status {
            GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing => {
                PlaybackState::Playing
            }
            GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused => {
                PlaybackState::Paused
            }
            _ => return Ok(None),
        };

        let media_props = session
            .TryGetMediaPropertiesAsync()
            .context("Failed to request SMTC media properties")?
            .get()
            .context("Failed to resolve SMTC media properties")?;

        let title = media_props.Title().unwrap_or_default().to_string();
        if title.trim().is_empty() {
            return Ok(None);
        }

        let raw_artist = media_props.Artist().unwrap_or_default().to_string();
        let raw_album = media_props.AlbumTitle().unwrap_or_default().to_string();
        let (artist, album) = normalize_artist_album(&raw_artist, &raw_album);

        let (duration_secs, position_secs) = match session.GetTimelineProperties() {
            Ok(timeline) => {
                let end_ticks = timeline.EndTime().map(|t| t.Duration).unwrap_or(0);
                let pos_ticks = timeline.Position().map(|t| t.Duration).unwrap_or(0);
                let last_updated = timeline
                    .LastUpdatedTime()
                    .map(|dt| dt.UniversalTime)
                    .unwrap_or(0);

                let duration = (end_ticks.max(0) as f64) / TICKS_PER_SECOND;
                let mut position = (pos_ticks.max(0) as f64) / TICKS_PER_SECOND;

                if state == PlaybackState::Playing && last_updated > 0 {
                    if let Ok(now_unix) = SystemTime::now().duration_since(UNIX_EPOCH) {
                        let now_ticks = (now_unix.as_secs() as i64) * 10_000_000
                            + (now_unix.subsec_nanos() as i64) / 100
                            + WINDOWS_TO_UNIX_EPOCH_TICKS;
                        let elapsed = ((now_ticks - last_updated).max(0) as f64) / TICKS_PER_SECOND;
                        // Guard against wildly stale LastUpdatedTime values
                        if elapsed < 3600.0 {
                            position += elapsed;
                        }
                    }
                }

                if duration > 0.0 && position > duration {
                    position = duration;
                }

                (duration, position.max(0.0))
            }
            Err(_) => (0.0, 0.0),
        };

        Ok(Some(TrackInfo {
            title: title.trim().to_string(),
            artist,
            album,
            duration_secs,
            position_secs,
            state,
            artwork_url: None,
            track_url: None,
            source: self.backend_name().to_string(),
        }))
    }
}

impl MediaPlayer for WindowsPlayer {
    fn backend_name(&self) -> &'static str {
        "Windows SMTC (Apple Music)"
    }

    fn current_track(&mut self) -> Result<Option<TrackInfo>> {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .context("Failed to request Windows SMTC session manager")?
            .get()
            .context("Failed to obtain Windows SMTC session manager")?;

        let sessions = manager
            .GetSessions()
            .context("Failed to enumerate Windows SMTC sessions")?;

        let mut paused_fallback: Option<TrackInfo> = None;

        for session in sessions {
            let app_id = match session.SourceAppUserModelId() {
                Ok(id) => id.to_string(),
                Err(_) => continue,
            };

            if !self.matches_source(&app_id) {
                continue;
            }

            if let Ok(Some(track)) = self.read_session(&session) {
                if track.state == PlaybackState::Playing {
                    return Ok(Some(track));
                }
                if paused_fallback.is_none() {
                    paused_fallback = Some(track);
                }
            }
        }

        Ok(paused_fallback)
    }

    fn current_artwork_bytes(&mut self) -> Result<Option<Vec<u8>>> {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .context("Failed to request Windows SMTC session manager")?
            .get()
            .context("Failed to obtain Windows SMTC session manager")?;

        let sessions = manager
            .GetSessions()
            .context("Failed to enumerate Windows SMTC sessions")?;

        let mut paused_bytes: Option<Vec<u8>> = None;

        for session in sessions {
            let app_id = match session.SourceAppUserModelId() {
                Ok(id) => id.to_string(),
                Err(_) => continue,
            };
            if !self.matches_source(&app_id) {
                continue;
            }
            let status = match session.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()) {
                Ok(s) => s,
                Err(_) => continue,
            };
            if status != GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
                && status != GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused
            {
                continue;
            }
            if let Ok(props) = session.TryGetMediaPropertiesAsync().and_then(|op| op.get()) {
                if let Some(bytes) = read_thumbnail_bytes(&props) {
                    if status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing {
                        return Ok(Some(bytes));
                    }
                    if paused_bytes.is_none() {
                        paused_bytes = Some(bytes);
                    }
                }
            }
        }

        Ok(paused_bytes)
    }
}

fn read_thumbnail_bytes(
    media_props: &GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<Vec<u8>> {
    let thumb_ref = media_props.Thumbnail().ok()?;
    let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
    let size = usize::try_from(stream.Size().ok()?).ok()?;
    if size == 0 || size > MAX_ARTWORK_BYTES {
        return None;
    }
    let input_stream: IInputStream = stream.cast().ok()?;
    let reader = DataReader::CreateDataReader(&input_stream).ok()?;
    reader
        .LoadAsync(u32::try_from(size).ok()?)
        .ok()?
        .get()
        .ok()?;
    let mut buf = vec![0u8; size];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}
