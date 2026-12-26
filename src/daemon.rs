use crate::artwork::{hash_artwork_bytes, ArtworkResolver};
use crate::config::Config;
use crate::discord::DiscordIpcClient;
use crate::models::{PlaybackState, TrackInfo};
use crate::player::create_player;
use crate::stats::StatsTracker;
use anyhow::Result;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use tracing::{debug, info, warn};

const SEEK_DRIFT_THRESHOLD_SECS: f64 = 4.0;
const ARTWORK_RECHECK_INTERVAL: Duration = Duration::from_secs(12);

#[derive(Debug, Clone)]
struct PublishedState {
    identity_key: String,
    artwork_hash: Option<String>,
    playback_state: PlaybackState,
    position_secs: f64,
    published_at: Instant,
}

impl PublishedState {
    fn needs_update(&self, track: &TrackInfo, new_artwork_hash: Option<&str>) -> bool {
        if self.identity_key != track.identity_key() {
            return true;
        }
        if self.playback_state != track.state {
            return true;
        }
        if let Some(hash) = new_artwork_hash {
            if self.artwork_hash.as_deref() != Some(hash) {
                return true;
            }
        }
        if track.state == PlaybackState::Playing {
            let expected_pos = self.position_secs + self.published_at.elapsed().as_secs_f64();
            if (expected_pos - track.position_secs).abs() > SEEK_DRIFT_THRESHOLD_SECS {
                return true;
            }
        }
        false
    }
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

pub fn run_daemon(initial_config: Config, initial_client_id: String) -> Result<()> {
    let running = Arc::new(AtomicBool::new(true));
    let running_flag = Arc::clone(&running);

    ctrlc::set_handler(move || {
        info!("Shutdown signal received, clearing Discord Rich Presence...");
        running_flag.store(false, Ordering::SeqCst);
    })?;

    let mut config = initial_config;
    let mut active_client_id = initial_client_id;
    let config_path = Config::config_path().ok();
    let mut last_config_mtime = config_path.as_deref().and_then(file_mtime);

    let mut player = create_player(config.extra_sources.clone());
    let mut discord = DiscordIpcClient::new(active_client_id.clone());
    let mut artwork = ArtworkResolver::new();
    let mut stats = StatsTracker::load();
    let mut last_published: Option<PublishedState> = None;
    let mut last_recorded_key: Option<String> = None;
    let mut last_artwork_check: Option<Instant> = None;
    let mut paused_since: Option<Instant> = None;
    let mut reconnect_backoff_secs: u64 = 2;
    let mut next_reconnect_at = Instant::now();

    info!(
        backend = player.backend_name(),
        poll_secs = config.poll_interval_secs.max(1),
        second_button = ?config.second_button,
        badge_theme = ?config.badge_theme,
        prefer_local_artwork = config.prefer_local_artwork,
        "Apple Music Rich Presence started"
    );

    while running.load(Ordering::SeqCst) {
        // Hot-reload config.toml whenever modified (e.g. from the Control Center UI or CLI)
        // without restarting the service or dropping the Discord connection.
        if let Some(ref cfg_path) = config_path {
            let current_mtime = file_mtime(cfg_path);
            if current_mtime != last_config_mtime {
                last_config_mtime = current_mtime;
                match Config::load_from(cfg_path) {
                    Ok(new_cfg) => {
                        let new_id = new_cfg
                            .effective_client_id(None)
                            .unwrap_or_else(|| active_client_id.clone());

                        if new_cfg.extra_sources != config.extra_sources {
                            player = create_player(new_cfg.extra_sources.clone());
                        }
                        if new_id != active_client_id {
                            info!("Discord Application ID changed; reconnecting IPC");
                            discord.disconnect();
                            active_client_id = new_id;
                            discord = DiscordIpcClient::new(active_client_id.clone());
                            next_reconnect_at = Instant::now();
                            reconnect_backoff_secs = 2;
                        }

                        config = new_cfg;
                        last_published = None;
                        last_artwork_check = None;
                        info!(
                            badge_theme = ?config.badge_theme,
                            second_button = ?config.second_button,
                            "Hot-reloaded config.toml"
                        );
                    }
                    Err(err) => {
                        warn!(error = %err, "Failed to hot-reload config.toml; keeping current settings");
                    }
                }
            }
        }

        let poll_secs = config.poll_interval_secs.max(1);
        let poll_interval = Duration::from_secs(poll_secs);

        let track_opt = match player.current_track() {
            Ok(track) => track.filter(|t| t.is_valid()),
            Err(err) => {
                debug!(error = %err, "Failed to poll media player");
                None
            }
        };

        // Track local listening stats when playing.
        if config.track_stats {
            if let Some(track) = &track_opt {
                if track.state == PlaybackState::Playing {
                    let key = track.identity_key();
                    if last_recorded_key.as_deref() != Some(key.as_str()) {
                        stats.record_play(track);
                        last_recorded_key = Some(key);
                    }
                    stats.add_listening_time(track, poll_secs);
                }
            }
        }

        // Smart pause handling: wait `pause_timeout_secs` before clearing presence.
        let should_display = match &track_opt {
            Some(t) if t.state == PlaybackState::Playing => {
                paused_since = None;
                true
            }
            Some(t) if t.state == PlaybackState::Paused => {
                if !config.clear_on_pause {
                    paused_since = None;
                    true
                } else if config.pause_timeout_secs == 0 {
                    false
                } else {
                    let started = *paused_since.get_or_insert_with(Instant::now);
                    started.elapsed() < Duration::from_secs(config.pause_timeout_secs)
                }
            }
            _ => {
                paused_since = None;
                false
            }
        };

        if !should_display {
            if last_published.is_some() {
                if discord.is_connected() {
                    if let Err(err) = discord.clear_activity() {
                        debug!(error = %err, "Failed to clear Discord activity");
                    } else {
                        info!("Cleared Discord presence (playback paused or stopped)");
                    }
                }
                last_published = None;
                last_artwork_check = None;
            }
            sleep_interruptible(
                poll_interval,
                &running,
                config_path.as_deref(),
                last_config_mtime,
            );
            continue;
        }

        // Ensure Discord IPC is connected (with exponential backoff when Discord is closed).
        if !discord.is_connected() {
            if Instant::now() < next_reconnect_at {
                sleep_interruptible(
                    poll_interval,
                    &running,
                    config_path.as_deref(),
                    last_config_mtime,
                );
                continue;
            }
            match discord.connect() {
                Ok(()) => {
                    info!("Connected to Discord desktop client");
                    reconnect_backoff_secs = 2;
                    last_published = None;
                    last_artwork_check = None;
                }
                Err(err) => {
                    debug!(
                        error = %err,
                        retry_in_secs = reconnect_backoff_secs,
                        "Discord not available yet"
                    );
                    next_reconnect_at =
                        Instant::now() + Duration::from_secs(reconnect_backoff_secs);
                    reconnect_backoff_secs = (reconnect_backoff_secs * 2).min(30);
                    sleep_interruptible(
                        poll_interval,
                        &running,
                        config_path.as_deref(),
                        last_config_mtime,
                    );
                    continue;
                }
            }
        }

        if let Some(track) = track_opt {
            let is_new_track = last_published
                .as_ref()
                .map(|p| p.identity_key != track.identity_key())
                .unwrap_or(true);

            let due_for_art_recheck = last_artwork_check
                .map(|t| t.elapsed() >= ARTWORK_RECHECK_INTERVAL)
                .unwrap_or(true);

            // Inspect local artwork bytes on track changes or periodically to detect
            // live cover edits made by the user in Apple Music.
            let mut local_bytes: Option<Vec<u8>> = None;
            let mut checked_hash: Option<String> = None;

            if config.upload_local_artwork && (is_new_track || due_for_art_recheck) {
                last_artwork_check = Some(Instant::now());
                match player.current_artwork_bytes() {
                    Ok(Some(bytes)) => {
                        checked_hash = Some(hash_artwork_bytes(&bytes));
                        local_bytes = Some(bytes);
                    }
                    Ok(None) => {}
                    Err(err) => {
                        debug!(error = %err, "Failed to inspect local track artwork");
                    }
                }
            }

            let needs_push = match &last_published {
                None => true,
                Some(prev) => prev.needs_update(&track, checked_hash.as_deref()),
            };

            if needs_push {
                if config.upload_local_artwork && local_bytes.is_none() {
                    if let Ok(Some(bytes)) = player.current_artwork_bytes() {
                        checked_hash = Some(hash_artwork_bytes(&bytes));
                        local_bytes = Some(bytes);
                    }
                }

                let art_meta = artwork.resolve_with_local(&track, local_bytes.as_deref(), &config);

                match discord.set_activity(&track, &art_meta, &config) {
                    Ok(()) => {
                        info!(
                            title = %track.title,
                            artist = %track.artist,
                            album = %track.album,
                            state = ?track.state,
                            custom_art = local_bytes.is_some(),
                            "Updated Discord Rich Presence"
                        );
                        last_published = Some(PublishedState {
                            identity_key: track.identity_key(),
                            artwork_hash: checked_hash.or_else(|| {
                                last_published.as_ref().and_then(|p| p.artwork_hash.clone())
                            }),
                            playback_state: track.state,
                            position_secs: track.position_secs,
                            published_at: Instant::now(),
                        });
                    }
                    Err(err) => {
                        warn!(error = %err, "Failed to update Discord presence; will reconnect");
                        discord.disconnect();
                        last_published = None;
                        next_reconnect_at = Instant::now() + Duration::from_secs(2);
                    }
                }
            }
        }

        sleep_interruptible(
            poll_interval,
            &running,
            config_path.as_deref(),
            last_config_mtime,
        );
    }

    if config.track_stats {
        stats.save();
    }
    if discord.is_connected() {
        let _ = discord.clear_activity();
        discord.disconnect();
    }
    info!("Apple Music Rich Presence stopped cleanly");
    Ok(())
}

/// Sleeps up to `total`, waking up immediately on Ctrl+C/SIGTERM or when `config.toml` changes.
fn sleep_interruptible(
    total: Duration,
    running: &AtomicBool,
    config_path: Option<&Path>,
    known_mtime: Option<SystemTime>,
) {
    let step = Duration::from_millis(250);
    let mut elapsed = Duration::ZERO;
    while elapsed < total && running.load(Ordering::SeqCst) {
        if let Some(path) = config_path {
            if file_mtime(path) != known_mtime {
                break;
            }
        }
        let remaining = total.saturating_sub(elapsed);
        let chunk = remaining.min(step);
        thread::sleep(chunk);
        elapsed += chunk;
    }
}
