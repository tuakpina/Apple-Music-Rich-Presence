use crate::models::TrackInfo;
use anyhow::Result;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Common interface implemented by each operating system's Apple Music reader.
pub trait MediaPlayer {
    /// Human-readable backend name for logging and diagnostics.
    fn backend_name(&self) -> &'static str;

    /// Returns the currently playing or paused track, or `Ok(None)` if Apple Music
    /// is closed, idle, or stopped.
    fn current_track(&mut self) -> Result<Option<TrackInfo>>;

    /// Extracts raw embedded/custom artwork image bytes (JPEG/PNG/WEBP) for the current track.
    /// Used so externally imported songs and user-edited cover art appear accurately on Discord.
    fn current_artwork_bytes(&mut self) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

/// Construct the appropriate platform media player adapter.
pub fn create_player(extra_sources: Vec<String>) -> Box<dyn MediaPlayer> {
    #[cfg(target_os = "macos")]
    {
        let _ = extra_sources;
        Box::new(macos::MacOsPlayer::new())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsPlayer::new(extra_sources))
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxPlayer::new(extra_sources))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = extra_sources;
        compile_error!(
            "Unsupported operating system; supported targets are macOS, Windows, and Linux."
        )
    }
}

/// Apple Music on Windows SMTC often packs "Artist — Album" into the Artist field
/// (separated by an em-dash) while leaving AlbumTitle empty.
/// This helper splits it cleanly when needed.
#[allow(dead_code)]
pub fn normalize_artist_album(artist: &str, album: &str) -> (String, String) {
    let artist_trimmed = artist.trim();
    let album_trimmed = album.trim();

    if album_trimmed.is_empty() {
        if let Some((a, b)) = artist_trimmed.split_once(" \u{2014} ") {
            return (a.trim().to_string(), b.trim().to_string());
        }
        if let Some((a, b)) = artist_trimmed.split_once(" \u{2013} ") {
            return (a.trim().to_string(), b.trim().to_string());
        }
    } else if let Some((a, b)) = artist_trimmed.split_once(" \u{2014} ") {
        if b.trim().eq_ignore_ascii_case(album_trimmed) {
            return (a.trim().to_string(), album_trimmed.to_string());
        }
    }

    (artist_trimmed.to_string(), album_trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_windows_em_dash_artist_album() {
        let (artist, album) =
            normalize_artist_album("Daft Punk \u{2014} Random Access Memories", "");
        assert_eq!(artist, "Daft Punk");
        assert_eq!(album, "Random Access Memories");
    }

    #[test]
    fn strips_duplicate_album_from_artist() {
        let (artist, album) = normalize_artist_album("Daft Punk \u{2014} Discovery", "Discovery");
        assert_eq!(artist, "Daft Punk");
        assert_eq!(album, "Discovery");
    }

    #[test]
    fn preserves_clean_artist_and_album() {
        let (artist, album) = normalize_artist_album("Radiohead", "In Rainbows");
        assert_eq!(artist, "Radiohead");
        assert_eq!(album, "In Rainbows");
    }
}
