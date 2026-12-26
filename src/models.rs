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

/// Resolved external metadata (high-res album art, links, year, genre, explicit flag).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtworkMetadata {
    pub artwork_url: Option<String>,
    pub track_url: Option<String>,
    pub artist_url: Option<String>,
    pub release_year: Option<String>,
    pub genre: Option<String>,
    pub is_explicit: bool,
    pub fetched_at_unix: u64,
    /// Dynamic album-color animated equalizer GIF URL (resolved at runtime, cached by color bucket).
    #[serde(skip)]
    pub dynamic_playing_badge_url: Option<String>,
    /// Dynamic album-color 4pt resting equalizer GIF URL for paused state.
    #[serde(skip)]
    pub dynamic_paused_badge_url: Option<String>,
    /// Extracted dominant accent color as `#RRGGBB` hex.
    #[serde(skip)]
    pub dominant_color_hex: Option<String>,
}

impl ArtworkMetadata {
    /// Universal cross-platform link via song.link (lets Spotify/YouTube Music friends open the song).
    pub fn song_link_url(&self) -> Option<String> {
        let url = self
            .track_url
            .as_deref()
            .filter(|u| u.starts_with("https://"))?;
        // Strip `&uo=4` query suffix for a cleaner song.link URL while preserving `?i=<trackId>`
        let cleaned = url.split("&uo=").next().unwrap_or(url);
        Some(format!("https://song.link/{cleaned}"))
    }
}
