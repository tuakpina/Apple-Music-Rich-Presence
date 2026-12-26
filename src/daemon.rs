use crate::artwork::ArtworkResolver;
use crate::config::Config;
use crate::discord::DiscordIpcClient;
use crate::models::{PlaybackState, TrackInfo};
use crate::player::create_player;
use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

const SEEK_DRIFT_THRESHOLD_SECS: f64 = 4.0;

#[derive(Debug, Clone)]
struct PublishedState {
    identity_key: String,
    playback_state: PlaybackState,
    position_secs: f64,
    published_at: Instant,
}

impl PublishedState {
    fn needs_update(&self, track: &TrackInfo) -> bool {
        if self.identity_key != track.identity_key() {
            return true;
        }
        if self.playback_state != track.state {
            return true;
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

pub fn run_daemon(config: Config, client_id: String) -> Result<()> {
    let running = Arc::new(AtomicBool::new(true));
    let running_flag = Arc::clone(&running);

    ctrlc::set_handler(move || {
        info!("Shutdown signal received, clearing Discord Rich Presence...");
        running_flag.store(false, Ordering::SeqCst);
    })?;

    let mut player = create_player(config.extra_sources.clone());
    let mut discord = DiscordIpcClient::new(client_id);
    let mut artwork = ArtworkResolver::new();
    let mut last_published: Option<PublishedState> = None;
    let mut reconnect_backoff_secs: u64 = 2;
    let mut next_reconnect_at = Instant::now();

    let poll_interval = Duration::from_secs(config.poll_interval_secs.max(1));

    info!(
        backend = player.backend_name(),
        poll_secs = config.poll_interval_secs,
        "Apple Music Rich Presence started"
    );

    while running.load(Ordering::SeqCst) {
        let track_opt = match player.current_track() {
            Ok(track) => track.filter(|t| t.is_valid()),
            Err(err) => {
                debug!(error = %err, "Failed to poll media player");
                None
            }
        };

        let should_display = match &track_opt {
            Some(t) if t.state == PlaybackState::Playing => true,
            Some(t) if t.state == PlaybackState::Paused => !config.clear_on_pause,
            _ => false,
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
            }
            sleep_interruptible(poll_interval, &running);
            continue;
        }

        // Ensure Discord IPC is connected (with exponential backoff when Discord is closed).
        if !discord.is_connected() {
            if Instant::now() < next_reconnect_at {
                sleep_interruptible(poll_interval, &running);
                continue;
            }
            match discord.connect() {
                Ok(()) => {
                    info!("Connected to Discord desktop client");
                    reconnect_backoff_secs = 2;
                    last_published = None; // Force immediate publish upon (re)connect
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
                    sleep_interruptible(poll_interval, &running);
                    continue;
                }
            }
        }

        if let Some(track) = track_opt {
            let needs_push = match &last_published {
                None => true,
                Some(prev) => prev.needs_update(&track),
            };

            if needs_push {
                let art_meta = artwork.resolve(&track, config.fetch_artwork);
                match discord.set_activity(&track, &art_meta, &config) {
                    Ok(()) => {
                        info!(
                            title = %track.title,
                            artist = %track.artist,
                            album = %track.album,
                            state = ?track.state,
                            "Updated Discord Rich Presence"
                        );
                        last_published = Some(PublishedState {
                            identity_key: track.identity_key(),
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

        sleep_interruptible(poll_interval, &running);
    }

    if discord.is_connected() {
        let _ = discord.clear_activity();
        discord.disconnect();
    }
    info!("Apple Music Rich Presence stopped cleanly");
    Ok(())
}

fn sleep_interruptible(total: Duration, running: &AtomicBool) {
    let step = Duration::from_millis(200);
    let mut elapsed = Duration::ZERO;
    while elapsed < total && running.load(Ordering::SeqCst) {
        let remaining = total.saturating_sub(elapsed);
        let chunk = remaining.min(step);
        thread::sleep(chunk);
        elapsed += chunk;
    }
}
