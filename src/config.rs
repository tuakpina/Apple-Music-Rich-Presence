use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Optional built-in public Discord Application Client ID (NOT a secret/token).
/// When set by the project maintainer before building, end users get zero-config
/// Rich Presence out of the box (while still being able to override via `setup` or `config`).
pub const DEFAULT_CLIENT_ID: &str = "";

/// Fallback icon shown only when iTunes Search API returns no artwork.
pub const DEFAULT_FALLBACK_IMAGE: &str = "";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Discord Application Client ID (create one named "Apple Music" at https://discord.com/developers/applications).
    pub client_id: String,

    /// How often (in seconds) to poll the OS media player.
    pub poll_interval_secs: u64,

    /// Clear Discord presence when playback is paused.
    pub clear_on_pause: bool,

    /// Wait this many seconds in Paused state before clearing presence (when `clear_on_pause` is true).
    /// Prevents flickering when pausing briefly; set to 0 to clear immediately.
    pub pause_timeout_secs: u64,

    /// Show the "Listen on Apple Music" button when a track URL is resolved.
    pub show_apple_music_button: bool,

    /// Optional second Discord button:
    /// - "songlink" -> "Other Platforms" (opens song.link for Spotify/YouTube Music friends)
    /// - "artist"   -> "View Artist" (Apple Music artist page)
    /// - "lyrics"   -> "Lyrics" (Genius search link)
    /// - "none"     -> disabled
    pub second_button: SecondButtonMode,

    /// Show playback progress bar (start/end timestamps) on Discord.
    pub show_timestamps: bool,

    /// Fetch high-resolution album artwork & metadata via the iTunes Search API.
    pub fetch_artwork: bool,

    /// Prefer the exact artwork embedded/customized in Apple Music over iTunes catalog artwork.
    /// Ensures externally imported songs and user-edited covers show the exact photo you set.
    pub prefer_local_artwork: bool,

    /// Upload local/custom artwork once (cached by SHA-256 hash) so Discord can display it.
    pub upload_local_artwork: bool,

    /// Enrich album hover text with release year and genre (e.g. "Born to Die (2012) • Alternative").
    pub show_album_metadata: bool,

    /// Append subtle 🅴 badge next to explicit tracks.
    pub show_explicit_badge: bool,

    /// Show a paused indicator in Discord state when playback is paused.
    pub show_paused_badge: bool,

    /// Track local listening statistics (`apple-music-rpc stats`).
    pub track_stats: bool,

    /// Animated "Listening" small badge theme shown on the corner of album art:
    /// - "dynamic"    -> 4-bar symmetric equalizer GIF colored dynamically from each song's album cover (default)
    /// - "apple-logo" -> Crisp Apple Music logo badge
    /// - "apple"      -> Apple Music crimson/pink animated equalizer GIF
    /// - "neon"       -> Purple/cyan animated neon equalizer GIF
    /// - "emerald"    -> Emerald green animated equalizer GIF
    /// - "mono"       -> Minimal white animated equalizer GIF
    /// - "none"       -> Disabled
    pub badge_theme: BadgeTheme,

    /// Custom template for Discord line 1 (details).
    /// Variables: {title}, {artist}, {album}, {year}, {year_paren}, {genre}, {genre_bullet}, {explicit}, {state}, {state_icon}, {duration}
    pub details_format: String,

    /// Custom template for Discord line 2 (state).
    pub state_format: String,

    /// Custom template for album cover hover tooltip (large_text).
    pub album_format: String,

    /// Fallback asset key or HTTPS URL when album art cannot be resolved.
    pub fallback_image: String,

    /// Small icon asset key or HTTPS URL shown on the badge (empty to disable).
    pub small_image: String,

    /// Discord status display mode in server member list:
    /// - "name"    -> "Listening to Apple Music" (status_display_type = 0)
    /// - "artist"  -> "Listening to <Artist>"    (status_display_type = 1)
    /// - "track"   -> "Listening to <Track>"     (status_display_type = 2)
    pub status_display: StatusDisplayMode,

    /// Windows/Linux: optional extra app IDs or MPRIS player names to match.
    pub extra_sources: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusDisplayMode {
    Name,
    Artist,
    Track,
}

impl StatusDisplayMode {
    pub fn as_discord_code(self) -> u8 {
        match self {
            StatusDisplayMode::Name => 0,
            StatusDisplayMode::Artist => 1,
            StatusDisplayMode::Track => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecondButtonMode {
    Songlink,
    Artist,
    Lyrics,
    None,
}

const BADGE_BASE_URL: &str =
    "https://raw.githubusercontent.com/tuakpina/Apple-Music-Rich-Presence/main/assets/badges";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BadgeTheme {
    Dynamic,
    AppleLogo,
    Apple,
    Neon,
    Emerald,
    Mono,
    None,
}

impl BadgeTheme {
    pub fn playing_badge_url(self) -> Option<String> {
        let file = match self {
            BadgeTheme::Dynamic | BadgeTheme::Apple => "eq-apple.gif",
            BadgeTheme::AppleLogo => "apple-music.png",
            BadgeTheme::Neon => "eq-neon.gif",
            BadgeTheme::Emerald => "eq-emerald.gif",
            BadgeTheme::Mono => "eq-mono.gif",
            BadgeTheme::None => return None,
        };
        Some(format!("{BADGE_BASE_URL}/{file}"))
    }

    pub fn paused_badge_url(self) -> Option<String> {
        match self {
            BadgeTheme::None => None,
            BadgeTheme::AppleLogo => Some(format!("{BADGE_BASE_URL}/apple-music.png")),
            _ => Some(format!("{BADGE_BASE_URL}/paused.png")),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            poll_interval_secs: 3,
            clear_on_pause: true,
            pause_timeout_secs: 30,
            show_apple_music_button: true,
            second_button: SecondButtonMode::Songlink,
            show_timestamps: true,
            fetch_artwork: true,
            prefer_local_artwork: true,
            upload_local_artwork: true,
            show_album_metadata: true,
            show_explicit_badge: true,
            show_paused_badge: true,
            track_stats: true,
            badge_theme: BadgeTheme::Dynamic,
            details_format: "{title}{explicit}".to_string(),
            state_format: "{artist}".to_string(),
            album_format: "{album}{year_paren}{genre_bullet}".to_string(),
            fallback_image: DEFAULT_FALLBACK_IMAGE.to_string(),
            small_image: String::new(),
            status_display: StatusDisplayMode::Artist,
            extra_sources: Vec::new(),
        }
    }
}

impl Config {
    pub fn config_dir() -> Result<PathBuf> {
        let base = dirs::config_dir().context("Could not determine OS configuration directory")?;
        Ok(base.join("apple-music-rpc"))
    }

    pub fn config_path() -> Result<PathBuf> {
        Ok(Self::config_dir()?.join("config.toml"))
    }

    pub fn cache_dir() -> Result<PathBuf> {
        let base = dirs::cache_dir()
            .or_else(dirs::config_dir)
            .context("Could not determine OS cache directory")?;
        Ok(base.join("apple-music-rpc"))
    }

    pub fn stats_path() -> Result<PathBuf> {
        Ok(Self::config_dir()?.join("stats.json"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::config_path()?;
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file at {}", path.display()))?;
        let cfg: Config = toml::from_str(&raw)
            .with_context(|| format!("Failed to parse TOML config at {}", path.display()))?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = Self::config_path()?;
        self.save_to(&path)?;
        Ok(path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create config directory {}", parent.display())
            })?;
        }
        let content = toml::to_string_pretty(self).context("Failed to serialize config")?;
        fs::write(path, content)
            .with_context(|| format!("Failed to write config file to {}", path.display()))?;
        Ok(())
    }

    pub fn effective_client_id(&self, cli_override: Option<&str>) -> Option<String> {
        if let Some(id) = cli_override {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let Ok(env_id) = std::env::var("AMRP_CLIENT_ID") {
            let trimmed = env_id.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        let trimmed = self.client_id.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
        let builtin = DEFAULT_CLIENT_ID.trim();
        if !builtin.is_empty() {
            Some(builtin.to_string())
        } else {
            None
        }
    }
}

/// Validates a Discord Application Client ID (Snowflake: 17-20 ASCII digits).
pub fn is_valid_discord_client_id(id: &str) -> bool {
    let trimmed = id.trim();
    (17..=20).contains(&trimmed.len()) && trimmed.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_roundtrips_toml() {
        let cfg = Config::default();
        let serialized = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&serialized).unwrap();
        assert_eq!(parsed.poll_interval_secs, 3);
        assert_eq!(parsed.pause_timeout_secs, 30);
        assert!(parsed.clear_on_pause);
        assert_eq!(parsed.status_display, StatusDisplayMode::Artist);
        assert_eq!(parsed.second_button, SecondButtonMode::Songlink);
    }

    #[test]
    fn client_id_precedence_prefers_cli_override() {
        let cfg = Config {
            client_id: "111111111111111111".to_string(),
            ..Default::default()
        };
        assert_eq!(
            cfg.effective_client_id(Some("222222222222222222"))
                .as_deref(),
            Some("222222222222222222")
        );
    }

    #[test]
    fn validates_discord_snowflake_ids() {
        assert!(is_valid_discord_client_id("123456789012345678"));
        assert!(is_valid_discord_client_id("1234567890123456789"));
        assert!(!is_valid_discord_client_id(""));
        assert!(!is_valid_discord_client_id("abc123456789012345"));
        assert!(!is_valid_discord_client_id("12345"));
    }
}
