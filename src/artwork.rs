use crate::config::Config;
use crate::models::{ArtworkMetadata, TrackInfo};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{debug, warn};

const CACHE_HIT_TTL_SECS: u64 = 30 * 24 * 3600; // 30 days
const CACHE_MISS_TTL_SECS: u64 = 6 * 3600; // 6 hours
const MAX_CACHE_ENTRIES: usize = 2000;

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
}

pub struct ArtworkResolver {
    client: Client,
    cache_path: Option<PathBuf>,
    cache: HashMap<String, ArtworkMetadata>,
}

impl ArtworkResolver {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(6))
            .user_agent(concat!("apple-music-rpc/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("failed to construct HTTP client");

        let cache_path = Config::cache_dir()
            .ok()
            .map(|dir| dir.join("artwork_cache.json"));

        let cache = cache_path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str::<HashMap<String, ArtworkMetadata>>(&raw).ok())
            .unwrap_or_default();

        Self {
            client,
            cache_path,
            cache,
        }
    }

    pub fn resolve(&mut self, track: &TrackInfo, enabled: bool) -> ArtworkMetadata {
        // If the player adapter already gave us both artwork and Apple Music link, use them directly.
        if track.artwork_url.is_some() && track.track_url.is_some() {
            return ArtworkMetadata {
                artwork_url: track.artwork_url.clone(),
                track_url: track.track_url.clone(),
                fetched_at_unix: now_unix(),
            };
        }

        if !enabled {
            return ArtworkMetadata {
                artwork_url: track.artwork_url.clone(),
                track_url: track.track_url.clone(),
                fetched_at_unix: now_unix(),
            };
        }

        let key = track.identity_key();
        let now = now_unix();

        if let Some(cached) = self.cache.get(&key) {
            let ttl = if cached.artwork_url.is_some() || cached.track_url.is_some() {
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
                    fetched_at_unix: cached.fetched_at_unix,
                };
            }
        }

        let fetched = self.fetch_from_itunes(track);
        self.insert_cache(key, fetched.clone());

        ArtworkMetadata {
            artwork_url: track.artwork_url.clone().or(fetched.artwork_url),
            track_url: track.track_url.clone().or(fetched.track_url),
            fetched_at_unix: fetched.fetched_at_unix,
        }
    }

    fn fetch_from_itunes(&self, track: &TrackInfo) -> ArtworkMetadata {
        let query = if track.artist.trim().is_empty() {
            track.title.trim().to_string()
        } else {
            format!("{} {}", track.artist.trim(), track.title.trim())
        };

        debug!(query = %query, "Looking up artwork via iTunes Search API");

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
            Some(song) => ArtworkMetadata {
                artwork_url: song.artwork_url100.as_deref().map(upgrade_artwork_url),
                track_url: song.track_view_url.clone(),
                fetched_at_unix: now_unix(),
            },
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
}

fn pick_best_match<'a>(track: &TrackInfo, candidates: &'a [ItunesSong]) -> Option<&'a ItunesSong> {
    let want_title = normalize_text(&track.title);
    let want_artist = normalize_text(&track.artist);
    let want_album = normalize_text(&track.album);

    candidates.iter().max_by_key(|song| {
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
    })
}

pub fn upgrade_artwork_url(url: &str) -> String {
    url.replace("100x100bb", "512x512bb")
        .replace("60x60bb", "512x512bb")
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
            "https://is1-ssl.mzstatic.com/image/thumb/Music/512x512bb.jpg"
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
            },
            ItunesSong {
                track_name: "Instant Crush (feat. Julian Casablancas)".into(),
                artist_name: "Daft Punk".into(),
                collection_name: "Random Access Memories".into(),
                artwork_url100: Some("https://example.com/right/100x100bb.jpg".into()),
                track_view_url: Some("https://music.apple.com/us/album/instant-crush".into()),
            },
        ];

        let chosen = pick_best_match(&track, &candidates).unwrap();
        assert_eq!(chosen.artist_name, "Daft Punk");
    }
}
