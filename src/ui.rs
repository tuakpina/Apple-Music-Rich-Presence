use crate::discord::format_album_tooltip;
use crate::models::{ArtworkMetadata, PlaybackState, TrackInfo};
use crate::stats::{format_duration_human, ListeningStats};

const PINK: &str = "\x1b[38;5;204m";
const CYAN: &str = "\x1b[36m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RESET: &str = "\x1b[0m";

pub fn format_mm_ss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins:02}:{rem:02}")
}

pub fn render_progress_bar(position: f64, duration: f64, width: usize) -> String {
    if duration <= 0.0 || width < 3 {
        return format!("{DIM}LIVE STREAM{RESET}");
    }
    let ratio = (position / duration).clamp(0.0, 1.0);
    let filled = ((ratio * (width as f64)).round() as usize).min(width);
    let left = "━".repeat(filled);
    let right = "─".repeat(width.saturating_sub(filled));
    format!(
        "{PINK}{left}●{DIM}{right}{RESET} {BOLD}{}{RESET} {DIM}/ {}{RESET}",
        format_mm_ss(position),
        format_mm_ss(duration)
    )
}

pub fn print_now_playing_card(
    backend: &str,
    discord_running: bool,
    track: Option<&TrackInfo>,
    artwork: Option<&ArtworkMetadata>,
    enrich_album: bool,
) {
    let discord_badge = if discord_running {
        format!("{GREEN}● Discord Connected{RESET}")
    } else {
        format!("{YELLOW}○ Discord Offline{RESET}")
    };

    println!();
    println!("{PINK}{BOLD}♫  Apple Music Rich Presence{RESET}  {DIM}•{RESET}  {discord_badge}");
    println!("{DIM}──────────────────────────────────────────────────────────{RESET}");

    match track {
        None => {
            println!("  {DIM}No active Apple Music playback detected.{RESET}");
            println!("  {DIM}Backend:{RESET} {backend}");
        }
        Some(t) => {
            let state_badge = match t.state {
                PlaybackState::Playing => format!("{GREEN}▶ Playing{RESET}"),
                PlaybackState::Paused => format!("{YELLOW}⏸ Paused{RESET}"),
                PlaybackState::Stopped => format!("{DIM}■ Stopped{RESET}"),
            };

            let explicit = if artwork.map(|a| a.is_explicit).unwrap_or(false) {
                " 🅴"
            } else {
                ""
            };

            let album_line = artwork
                .map(|a| format_album_tooltip(t, a, enrich_album))
                .unwrap_or_else(|| t.album.clone());

            println!("  {BOLD}{}{explicit}{RESET}   {state_badge}", t.title);
            println!("  {CYAN}{}{RESET}", t.artist);
            if !album_line.trim().is_empty() {
                println!("  {DIM}{album_line}{RESET}");
            }
            println!();
            println!(
                "  {}",
                render_progress_bar(t.position_secs, t.duration_secs, 26)
            );
            println!();
            println!("  {DIM}Source:{RESET}  {}", t.source);

            if let Some(meta) = artwork {
                if let Some(url) = &meta.track_url {
                    println!("  {DIM}Apple:{RESET}   {url}");
                }
                if let Some(songlink) = meta.song_link_url() {
                    println!("  {DIM}Share:{RESET}   {songlink}");
                }
                if let Some(art) = &meta.artwork_url {
                    println!("  {DIM}Artwork:{RESET} {art}");
                }
                if let Some(hex) = &meta.dominant_color_hex {
                    println!("  {DIM}Accent:{RESET}  {hex}");
                }
                if let Some(badge) = meta
                    .dynamic_playing_badge_url
                    .as_deref()
                    .or(meta.dynamic_paused_badge_url.as_deref())
                {
                    println!("  {DIM}Badge:{RESET}   {badge}");
                }
            }
        }
    }
    println!("{DIM}──────────────────────────────────────────────────────────{RESET}");
    println!();
}

pub fn print_stats_card(stats: &ListeningStats) {
    println!();
    println!("{PINK}{BOLD}♫  Apple Music Listening Stats{RESET}");
    println!("{DIM}──────────────────────────────────────────────────────────{RESET}");
    println!("  {BOLD}Total Plays:{RESET}     {}", stats.total_plays);
    println!(
        "  {BOLD}Listening Time:{RESET}  {}",
        format_duration_human(stats.total_listening_secs)
    );

    if !stats.artists.is_empty() {
        let mut artists: Vec<(&String, &u64)> = stats.artists.iter().collect();
        artists.sort_by(|a, b| b.1.cmp(a.1));
        println!();
        println!("  {CYAN}{BOLD}Top Artists{RESET}");
        for (idx, (artist, plays)) in artists.into_iter().take(5).enumerate() {
            println!(
                "    {DIM}{}. {RESET}{artist} {DIM}({plays} plays){RESET}",
                idx + 1
            );
        }
    }

    if !stats.tracks.is_empty() {
        let mut tracks: Vec<_> = stats.tracks.values().collect();
        tracks.sort_by_key(|t| std::cmp::Reverse(t.plays));
        println!();
        println!("  {CYAN}{BOLD}Top Tracks{RESET}");
        for (idx, track) in tracks.into_iter().take(5).enumerate() {
            println!(
                "    {DIM}{}. {RESET}{} {DIM}— {} ({} plays){RESET}",
                idx + 1,
                track.title,
                track.artist,
                track.plays
            );
        }
    }

    if stats.total_plays == 0 {
        println!();
        println!(
            "  {DIM}No listening history yet. Start `apple-music-rpc run` and play music!{RESET}"
        );
    }

    println!("{DIM}──────────────────────────────────────────────────────────{RESET}");
    println!();
}
