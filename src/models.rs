use serde::{Deserialize, Serialize};

/// Current playback state reported by the OS media adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
}

/// Normalized track metadata returned by any platform player adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Total duration of the track in seconds (0.0 for live radio/streams).
    pub duration_secs: f64,
    /// Current playback position in seconds.
    pub position_secs: f64,
    pub state: PlaybackState,
    /// Optional direct artwork URL if the player provides one (e.g. MPRIS artUrl).
    pub artwork_url: Option<String>,
    /// Optional direct Apple Music track URL if available.
    pub track_url: Option<String>,
    /// Name of the source backend that provided this track.
    pub source: String,
}

impl TrackInfo {
    /// Stable identity key used to detect track changes and cache artwork.
    pub fn identity_key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.artist.trim().to_lowercase(),
            self.title.trim().to_lowercase(),
            self.album.trim().to_lowercase()
        )
    }

    /// Returns true if the track has enough information to display on Discord.
    pub fn is_valid(&self) -> bool {
        !self.title.trim().is_empty()
    }
}

/// Resolved external metadata (high-res album art + Apple Music URL).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArtworkMetadata {
    pub artwork_url: Option<String>,
    pub track_url: Option<String>,
    pub fetched_at_unix: u64,
}
