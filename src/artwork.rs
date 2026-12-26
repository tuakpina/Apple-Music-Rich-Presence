use crate::config::{BadgeTheme, Config};
use crate::models::{ArtworkMetadata, PlaybackState, TrackInfo};
use crate::visualizer::{
    extract_dominant_color, generate_paused_equalizer_gif, generate_playing_equalizer_gif,
    DominantColor,
};
use reqwest::blocking::{multipart, Client};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{debug, info, warn};

const CACHE_HIT_TTL_SECS: u64 = 30 * 24 * 3600; // 30 days
const CACHE_MISS_TTL_SECS: u64 = 6 * 3600; // 6 hours
/// Public upload key documented on https://freeimage.host/page/api
const FREEIMAGE_PUBLIC_KEY: &str = "6d207e02198a847aa98d0a2a901485a5";
const MAX_CACHE_ENTRIES: usize = 2000;
const MIN_ITUNES_MATCH_SCORE: i32 = 65;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LocalUploadEntry {
    url: String,
    uploaded_at_unix: u64,
}

#[derive(Debug, Deserialize)]
struct FreeImageResponse {
    image: Option<FreeImageItem>,
}

#[derive(Debug, Deserialize)]
struct FreeImageItem {
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PomfResponse {
    #[serde(default)]
    files: Vec<PomfFile>,
}

#[derive(Debug, Deserialize)]
struct PomfFile {
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ItunesSearchResponse {
    #[serde(default)]
    results: Vec<ItunesSong>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItunesSong {
    #[serde(default)]
    track_name: String,
    #[serde(default)]
    artist_name: String,
    #[serde(default)]
    collection_name: String,
    artwork_url100: Option<String>,
    track_view_url: Option<String>,
    artist_view_url: Option<String>,
    release_date: Option<String>,
    primary_genre_name: Option<String>,
    track_explicitness: Option<String>,
}

pub struct ArtworkResolver {
    client: Client,
    upload_client: Client,
    cache_path: Option<PathBuf>,
    local_cache_path: Option<PathBuf>,
    cache: HashMap<String, ArtworkMetadata>,
    /// Maps SHA-256 hex digest of local/custom artwork bytes -> hosted HTTPS URL + timestamp.
    local_uploads: HashMap<String, LocalUploadEntry>,
}

impl ArtworkResolver {
    pub fn new() -> Self {
        let user_agent = concat!("apple-music-rpc/", env!("CARGO_PKG_VERSION"));
        let client = Client::builder()
            .timeout(Duration::from_secs(6))
            .user_agent(user_agent)
            .build()
            .expect("failed to construct HTTP client");

        let upload_client = Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(user_agent)
            .build()
            .expect("failed to construct upload HTTP client");

        let cache_dir = Config::cache_dir().ok();
        let cache_path = cache_dir.as_ref().map(|d| d.join("artwork_cache_v2.json"));
        let local_cache_path = cache_dir
            .as_ref()
            .map(|d| d.join("local_artwork_cache_v3.json"));

        let cache = cache_path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str::<HashMap<String, ArtworkMetadata>>(&raw).ok())
            .unwrap_or_default();

        let local_uploads = local_cache_path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str::<HashMap<String, LocalUploadEntry>>(&raw).ok())
            .unwrap_or_default();

        Self {
            client,
            upload_client,
            cache_path,
            local_cache_path,
            cache,
            local_uploads,
        }
    }

    /// Resolve full artwork & metadata, prioritizing the user's exact local/custom artwork
    /// from Apple Music when available and enabled.
    pub fn resolve_with_local(
        &mut self,
        track: &TrackInfo,
        local_bytes: Option<&[u8]>,
        config: &Config,
    ) -> ArtworkMetadata {
        let mut meta = self.resolve_itunes(track, config.fetch_artwork);

        if let Some(bytes) = local_bytes {
            let should_use_local = config.upload_local_artwork
                && (config.prefer_local_artwork || meta.artwork_url.is_none());

            if should_use_local {
                if let Some(hosted_url) = self.resolve_or_upload_local(bytes) {
                    meta.artwork_url = Some(hosted_url);
                }
            }
        }

        // Dynamic album-color animated 4-bar equalizer badge (cached by quantized color bucket).
        if config.badge_theme == BadgeTheme::Dynamic && config.small_image.trim().is_empty() {
            let dominant = local_bytes
                .and_then(extract_dominant_color)
                .or_else(|| {
                    meta.artwork_url
                        .as_deref()
                        .and_then(|u| self.download_bytes(u))
                        .and_then(|b| extract_dominant_color(&b))
                })
                .unwrap_or_default();

            meta.dominant_color_hex = Some(format!(
                "#{:02X}{:02X}{:02X}",
                dominant.rgb.0, dominant.rgb.1, dominant.rgb.2
            ));

            if track.state == PlaybackState::Paused {
                meta.dynamic_paused_badge_url = self.resolve_dynamic_badge(&dominant, true);
            } else {
                meta.dynamic_playing_badge_url = self.resolve_dynamic_badge(&dominant, false);
            }
        }

        meta
    }

    fn download_bytes(&self, url: &str) -> Option<Vec<u8>> {
        let resp = self.client.get(url).send().ok()?;
        if !resp.status().is_success() {
            return None;
        }
        resp.bytes().ok().map(|b| b.to_vec())
    }

    fn resolve_dynamic_badge(&mut self, dom: &DominantColor, paused: bool) -> Option<String> {
        let kind = if paused { "pause" } else { "play" };
        let cache_key = format!("dyn-eq-v1-{kind}-{}", dom.cache_key);
        if let Some(existing) = self.local_uploads.get(&cache_key) {
            debug!(key = %cache_key, url = %existing.url, "Using cached dynamic-color equalizer badge");
            return Some(existing.url.clone());
        }

        let gif_bytes = if paused {
            generate_paused_equalizer_gif(dom.rgb).ok()?
        } else {
            generate_playing_equalizer_gif(dom.rgb).ok()?
        };

        let filename = format!("{cache_key}.gif");
        info!(
            color = %format!("#{:02X}{:02X}{:02X}", dom.rgb.0, dom.rgb.1, dom.rgb.2),
            bucket = %dom.cache_key,
            size_kb = gif_bytes.len() / 1024,
            paused = paused,
            "Generated dynamic-color equalizer GIF; uploading once to cache"
        );

        let uploaded = self
            .upload_to_freeimage(&gif_bytes)
            .or_else(|| self.upload_to_pomf2(&gif_bytes, &filename, "image/gif"));

        if let Some(url) = uploaded {
            self.local_uploads.insert(
                cache_key,
                LocalUploadEntry {
                    url: url.clone(),
                    uploaded_at_unix: now_unix(),
                },
            );
            self.persist_local_cache();
            return Some(url);
        }

        None
    }

    fn resolve_itunes(&mut self, track: &TrackInfo, enabled: bool) -> ArtworkMetadata {
        if !enabled {
            return ArtworkMetadata {
                artwork_url: track.artwork_url.clone(),
                track_url: track.track_url.clone(),
                fetched_at_unix: now_unix(),
                ..Default::default()
            };
        }

        let key = track.identity_key();
        let now = now_unix();

        if let Some(cached) = self.cache.get(&key) {
            let has_enriched = cached.artwork_url.is_some()
                || cached.track_url.is_some()
                || cached.release_year.is_some();
            let ttl = if has_enriched {
                CACHE_HIT_TTL_SECS
            } else {
                CACHE_MISS_TTL_SECS
            };
            if now.saturating_sub(cached.fetched_at_unix) < ttl {
                return ArtworkMetadata {
                    artwork_url: track
                        .artwork_url
                        .clone()
                        .or_else(|| cached.artwork_url.clone()),
                    track_url: track.track_url.clone().or_else(|| cached.track_url.clone()),
                    artist_url: cached.artist_url.clone(),
                    release_year: cached.release_year.clone(),
                    genre: cached.genre.clone(),
                    is_explicit: cached.is_explicit,
                    fetched_at_unix: cached.fetched_at_unix,
                    ..Default::default()
                };
            }
        }

        let fetched = self.fetch_from_itunes(track);
        self.insert_cache(key, fetched.clone());

        ArtworkMetadata {
            artwork_url: track.artwork_url.clone().or(fetched.artwork_url),
            track_url: track.track_url.clone().or(fetched.track_url),
            artist_url: fetched.artist_url,
            release_year: fetched.release_year,
            genre: fetched.genre,
            is_explicit: fetched.is_explicit,
            fetched_at_unix: fetched.fetched_at_unix,
            ..Default::default()
        }
    }

    fn resolve_or_upload_local(&mut self, bytes: &[u8]) -> Option<String> {
        let hash = hash_artwork_bytes(bytes);
        let now = now_unix();

        if let Some(existing) = self.local_uploads.get(&hash) {
            debug!(hash = %&hash[..12], url = %existing.url, "Using cached uploaded custom artwork");
            return Some(existing.url.clone());
        }

        let (ext, mime) = detect_image_format(bytes);
        let filename = format!("cover.{ext}");
        info!(
            hash = %&hash[..12],
            size_kb = bytes.len() / 1024,
            format = ext,
            "Uploading local/custom Apple Music artwork for Discord"
        );

        // Both hosts are verified HTTP 200 through Discord's media.discordapp.net proxy.
        let uploaded = self
            .upload_to_freeimage(bytes)
            .or_else(|| self.upload_to_pomf2(bytes, &filename, mime));

        if let Some(url) = uploaded {
            info!(url = %url, "Uploaded custom artwork successfully");
            self.local_uploads.insert(
                hash,
                LocalUploadEntry {
                    url: url.clone(),
                    uploaded_at_unix: now,
                },
            );
            self.persist_local_cache();
            return Some(url);
        }

        warn!("Failed to upload local/custom artwork to image hosts");
        None
    }

    fn upload_to_freeimage(&self, bytes: &[u8]) -> Option<String> {
        let b64 = encode_base64(bytes);
        let resp = self
            .upload_client
            .post("https://freeimage.host/api/1/upload")
            .form(&[
                ("key", FREEIMAGE_PUBLIC_KEY),
                ("action", "upload"),
                ("format", "json"),
                ("source", b64.as_str()),
            ])
            .send()
            .ok()?;

        if !resp.status().is_success() {
            debug!(status = %resp.status(), "freeimage.host upload returned non-success status");
            return None;
        }

        let parsed = resp.json::<FreeImageResponse>().ok()?;
        let url = parsed.image.and_then(|img| img.url)?;
        if url.starts_with("https://") {
            Some(url)
        } else {
            None
        }
    }

    fn upload_to_pomf2(&self, bytes: &[u8], filename: &str, mime: &str) -> Option<String> {
        let part = multipart::Part::bytes(bytes.to_vec())
            .file_name(filename.to_string())
            .mime_str(mime)
            .ok()?;
        let form = multipart::Form::new().part("files[]", part);

        let resp = self
            .upload_client
            .post("https://pomf2.lain.la/upload.php")
            .multipart(form)
            .send()
            .ok()?;

        if !resp.status().is_success() {
            debug!(status = %resp.status(), "pomf2.lain.la upload returned non-success status");
            return None;
        }

        let parsed = resp.json::<PomfResponse>().ok()?;
        let url = parsed.files.into_iter().next().and_then(|f| f.url)?;
        if url.starts_with("https://") {
            Some(url)
        } else {
            None
        }
    }

    fn fetch_from_itunes(&self, track: &TrackInfo) -> ArtworkMetadata {
        let query = if track.artist.trim().is_empty() {
            track.title.trim().to_string()
        } else {
            format!("{} {}", track.artist.trim(), track.title.trim())
        };

        debug!(query = %query, "Looking up artwork & metadata via iTunes Search API");

        let response = self
            .client
            .get("https://itunes.apple.com/search")
            .query(&[
                ("term", query.as_str()),
                ("media", "music"),
                ("entity", "song"),
                ("limit", "6"),
            ])
            .send();

        let body = match response {
            Ok(resp) if resp.status().is_success() => match resp.json::<ItunesSearchResponse>() {
                Ok(parsed) => parsed,
                Err(err) => {
                    warn!(error = %err, "Failed to decode iTunes Search API JSON");
                    return ArtworkMetadata {
                        fetched_at_unix: now_unix(),
                        ..Default::default()
                    };
                }
            },
            Ok(resp) => {
                warn!(status = %resp.status(), "iTunes Search API returned non-success status");
                return ArtworkMetadata {
                    fetched_at_unix: now_unix(),
                    ..Default::default()
                };
            }
            Err(err) => {
                warn!(error = %err, "Failed to query iTunes Search API");
                return ArtworkMetadata {
                    fetched_at_unix: now_unix(),
                    ..Default::default()
                };
            }
        };

        let best = pick_best_match(track, &body.results);
        match best {
            Some(song) => {
                let release_year = song
                    .release_date
                    .as_deref()
                    .and_then(|d| d.get(0..4))
                    .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
                    .map(|y| y.to_string());

                let is_explicit = song
                    .track_explicitness
                    .as_deref()
                    .map(|e| e.eq_ignore_ascii_case("explicit"))
                    .unwrap_or(false);

                ArtworkMetadata {
                    artwork_url: song.artwork_url100.as_deref().map(upgrade_artwork_url),
                    track_url: song.track_view_url.clone(),
                    artist_url: song.artist_view_url.clone(),
                    release_year,
                    genre: song
                        .primary_genre_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|g| !g.is_empty())
                        .map(str::to_string),
                    is_explicit,
                    fetched_at_unix: now_unix(),
                    ..Default::default()
                }
            }
            None => ArtworkMetadata {
                fetched_at_unix: now_unix(),
                ..Default::default()
            },
        }
    }

    fn insert_cache(&mut self, key: String, meta: ArtworkMetadata) {
        self.cache.insert(key, meta);

        if self.cache.len() > MAX_CACHE_ENTRIES {
            let mut entries: Vec<(String, u64)> = self
                .cache
                .iter()
                .map(|(k, v)| (k.clone(), v.fetched_at_unix))
                .collect();
            entries.sort_by_key(|(_, ts)| *ts);
            let remove_count = self.cache.len() - MAX_CACHE_ENTRIES;
            for (k, _) in entries.into_iter().take(remove_count) {
                self.cache.remove(&k);
            }
        }

        self.persist_cache();
    }

    fn persist_cache(&self) {
        let Some(path) = &self.cache_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(&self.cache) {
            let _ = fs::write(path, json);
        }
    }

    fn persist_local_cache(&self) {
        let Some(path) = &self.local_cache_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.local_uploads) {
            let _ = fs::write(path, json);
        }
    }
}

pub fn hash_artwork_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn detect_image_format(bytes: &[u8]) -> (&'static str, &'static str) {
    if bytes.starts_with(b"\x89PNG\r\n\x1A\n") {
        ("png", "image/png")
    } else if bytes.starts_with(b"\xFF\xD8\xFF") {
        ("jpg", "image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        ("webp", "image/webp")
    } else if bytes.starts_with(b"GIF8") {
        ("gif", "image/gif")
    } else {
        ("jpg", "image/jpeg")
    }
}

fn score_itunes_candidate(track: &TrackInfo, song: &ItunesSong) -> i32 {
    let want_title = normalize_text(&track.title);
    let want_artist = normalize_text(&track.artist);
    let want_album = normalize_text(&track.album);

    let mut score: i32 = 0;
    let t = normalize_text(&song.track_name);
    let a = normalize_text(&song.artist_name);
    let alb = normalize_text(&song.collection_name);

    if !want_title.is_empty() {
        if t == want_title {
            score += 50;
        } else if t.contains(&want_title) || want_title.contains(&t) {
            score += 25;
        }
    }

    if !want_artist.is_empty() {
        if a == want_artist {
            score += 40;
        } else if a.contains(&want_artist) || want_artist.contains(&a) {
            score += 20;
        }
    }

    if !want_album.is_empty() {
        if alb == want_album {
            score += 30;
        } else if alb.contains(&want_album) || want_album.contains(&alb) {
            score += 15;
        }
    }

    if song.artwork_url100.is_some() {
        score += 5;
    }
    score
}

fn pick_best_match<'a>(track: &TrackInfo, candidates: &'a [ItunesSong]) -> Option<&'a ItunesSong> {
    candidates
        .iter()
        .map(|song| (song, score_itunes_candidate(track, song)))
        .filter(|(_, score)| *score >= MIN_ITUNES_MATCH_SCORE)
        .max_by_key(|(_, score)| *score)
        .map(|(song, _)| song)
}

pub fn upgrade_artwork_url(url: &str) -> String {
    url.replace("100x100bb", "600x600bb")
        .replace("60x60bb", "600x600bb")
}

/// Build a Genius lyrics search URL for the current track.
pub fn build_lyrics_url(track: &TrackInfo) -> String {
    let raw = if track.artist.trim().is_empty() {
        track.title.trim().to_string()
    } else {
        format!("{} {}", track.artist.trim(), track.title.trim())
    };
    let encoded = percent_encode_query(&raw);
    format!("https://genius.com/search?q={encoded}")
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn normalize_text(input: &str) -> String {
    input
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PlaybackState;

    #[test]
    fn upgrades_itunes_artwork_resolution() {
        let input = "https://is1-ssl.mzstatic.com/image/thumb/Music/100x100bb.jpg";
        assert_eq!(
            upgrade_artwork_url(input),
            "https://is1-ssl.mzstatic.com/image/thumb/Music/600x600bb.jpg"
        );
    }

    #[test]
    fn detects_jpeg_and_png_magic_bytes() {
        assert_eq!(
            detect_image_format(b"\x89PNG\r\n\x1A\nrest"),
            ("png", "image/png")
        );
        assert_eq!(
            detect_image_format(b"\xFF\xD8\xFF\xE0rest"),
            ("jpg", "image/jpeg")
        );
        assert_eq!(
            detect_image_format(b"RIFF1234WEBPrest"),
            ("webp", "image/webp")
        );
    }

    #[test]
    fn rejects_unrelated_itunes_match_for_custom_local_track() {
        let custom_track = TrackInfo {
            title: "My Custom Local Demo v3".into(),
            artist: "Bedroom Producer".into(),
            album: "Unreleased".into(),
            duration_secs: 180.0,
            position_secs: 10.0,
            state: PlaybackState::Playing,
            artwork_url: None,
            track_url: None,
            source: "test".into(),
        };

        let unrelated = vec![ItunesSong {
            track_name: "Demo".into(),
            artist_name: "Completely Different Artist".into(),
            collection_name: "Other Album".into(),
            artwork_url100: Some("https://example.com/wrong/100x100bb.jpg".into()),
            track_view_url: Some("https://music.apple.com/wrong".into()),
            artist_view_url: None,
            release_date: None,
            primary_genre_name: None,
            track_explicitness: None,
        }];

        assert!(pick_best_match(&custom_track, &unrelated).is_none());
    }

    #[test]
    fn encodes_genius_lyrics_url() {
        let track = TrackInfo {
            title: "Born to Die".into(),
            artist: "Lana Del Rey".into(),
            album: "".into(),
            duration_secs: 0.0,
            position_secs: 0.0,
            state: PlaybackState::Playing,
            artwork_url: None,
            track_url: None,
            source: "test".into(),
        };
        assert_eq!(
            build_lyrics_url(&track),
            "https://genius.com/search?q=Lana%20Del%20Rey%20Born%20to%20Die"
        );
    }

    #[test]
    fn picks_exact_album_and_track_match() {
        let track = TrackInfo {
            title: "Instant Crush".into(),
            artist: "Daft Punk".into(),
            album: "Random Access Memories".into(),
            duration_secs: 337.0,
            position_secs: 10.0,
            state: PlaybackState::Playing,
            artwork_url: None,
            track_url: None,
            source: "test".into(),
        };

        let candidates = vec![
            ItunesSong {
                track_name: "Instant Crush (Karaoke Version)".into(),
                artist_name: "Cover Band".into(),
                collection_name: "Hits".into(),
                artwork_url100: Some("https://example.com/wrong/100x100bb.jpg".into()),
                track_view_url: None,
                artist_view_url: None,
                release_date: None,
                primary_genre_name: None,
                track_explicitness: None,
            },
            ItunesSong {
                track_name: "Instant Crush (feat. Julian Casablancas)".into(),
                artist_name: "Daft Punk".into(),
                collection_name: "Random Access Memories".into(),
                artwork_url100: Some("https://example.com/right/100x100bb.jpg".into()),
                track_view_url: Some("https://music.apple.com/us/album/instant-crush".into()),
                artist_view_url: Some("https://music.apple.com/us/artist/daft-punk".into()),
                release_date: Some("2013-05-17T07:00:00Z".into()),
                primary_genre_name: Some("Electronic".into()),
                track_explicitness: Some("notExplicit".into()),
            },
        ];

        let chosen = pick_best_match(&track, &candidates).unwrap();
        assert_eq!(chosen.artist_name, "Daft Punk");
    }
}
