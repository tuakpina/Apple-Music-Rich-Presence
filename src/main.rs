mod artwork;
mod config;
mod daemon;
mod discord;
mod models;
mod player;
mod service;
mod stats;
mod ui;
mod visualizer;
mod web_ui;

use anyhow::{bail, Result};
use artwork::ArtworkResolver;
use clap::{Parser, Subcommand, ValueEnum};
use config::{
    is_valid_discord_client_id, BadgeTheme, Config, SecondButtonMode, StatusDisplayMode,
    DEFAULT_CLIENT_ID,
};
use discord::is_discord_running;
use player::create_player;
use stats::StatsTracker;
use std::io::{self, IsTerminal, Write};
use std::process::Command;
use tracing_subscriber::EnvFilter;

const DISCORD_DEV_PORTAL_URL: &str = "https://discord.com/developers/applications";

#[derive(Parser, Debug)]
#[command(
    name = "apple-music-rpc",
    version,
    about = "Cross-platform Apple Music Discord Rich Presence daemon (macOS, Windows, Linux)"
)]
struct Cli {
    /// Increase log verbosity (use multiple times or set RUST_LOG)
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Open the visual Control Center UI to manage settings, themes, and the background service
    #[command(visible_alias = "gui", visible_alias = "app")]
    Ui {
        /// Local port to bind on 127.0.0.1 (defaults to 39420)
        #[arg(long)]
        port: Option<u16>,
        /// Start the UI server without automatically opening a browser window
        #[arg(long)]
        no_open: bool,
    },

    /// Interactive quick setup wizard (Client ID + style + OS autostart service)
    Setup,

    /// Run the Rich Presence daemon in the foreground (default if no subcommand is passed)
    Run {
        /// Override Discord Application Client ID
        #[arg(long, env = "AMRP_CLIENT_ID")]
        client_id: Option<String>,
    },

    /// Display a styled live Now Playing card, artwork links, and Discord status
    #[command(visible_alias = "np", visible_alias = "test-player")]
    NowPlaying {
        /// Skip iTunes artwork & metadata lookup
        #[arg(long)]
        no_artwork: bool,
    },

    /// View or reset your local Apple Music listening statistics
    Stats {
        /// Clear all saved listening statistics
        #[arg(long)]
        reset: bool,
    },

    /// View or update configuration
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// Install, uninstall, or inspect the OS background autostart service
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

#[derive(Subcommand, Debug)]
enum ConfigAction {
    /// Print the active configuration and file location
    Show,
    /// Print the configuration file path
    Path,
    /// Update one or more settings and save config.toml
    Set {
        #[arg(long)]
        client_id: Option<String>,
        #[arg(long)]
        poll_interval: Option<u64>,
        #[arg(long)]
        clear_on_pause: Option<bool>,
        #[arg(long)]
        pause_timeout: Option<u64>,
        #[arg(long)]
        show_timestamps: Option<bool>,
        #[arg(long)]
        show_button: Option<bool>,
        #[arg(long, value_enum)]
        second_button: Option<CliSecondButton>,
        #[arg(long)]
        fetch_artwork: Option<bool>,
        #[arg(long)]
        prefer_local_artwork: Option<bool>,
        #[arg(long)]
        upload_local_artwork: Option<bool>,
        #[arg(long)]
        show_album_metadata: Option<bool>,
        #[arg(long)]
        show_explicit_badge: Option<bool>,
        #[arg(long)]
        show_paused_badge: Option<bool>,
        #[arg(long)]
        track_stats: Option<bool>,
        #[arg(long, value_enum)]
        status_display: Option<CliStatusDisplay>,
        #[arg(long, value_enum)]
        badge_theme: Option<CliBadgeTheme>,
        #[arg(long)]
        details_format: Option<String>,
        #[arg(long)]
        state_format: Option<String>,
        #[arg(long)]
        album_format: Option<String>,
        #[arg(long)]
        fallback_image: Option<String>,
        #[arg(long)]
        small_image: Option<String>,
    },
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum CliStatusDisplay {
    Name,
    Artist,
    Track,
}

impl From<CliStatusDisplay> for StatusDisplayMode {
    fn from(value: CliStatusDisplay) -> Self {
        match value {
            CliStatusDisplay::Name => StatusDisplayMode::Name,
            CliStatusDisplay::Artist => StatusDisplayMode::Artist,
            CliStatusDisplay::Track => StatusDisplayMode::Track,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum CliSecondButton {
    Songlink,
    Artist,
    Lyrics,
    None,
}

impl From<CliSecondButton> for SecondButtonMode {
    fn from(value: CliSecondButton) -> Self {
        match value {
            CliSecondButton::Songlink => SecondButtonMode::Songlink,
            CliSecondButton::Artist => SecondButtonMode::Artist,
            CliSecondButton::Lyrics => SecondButtonMode::Lyrics,
            CliSecondButton::None => SecondButtonMode::None,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum CliBadgeTheme {
    Dynamic,
    AppleLogo,
    Apple,
    Neon,
    Emerald,
    Mono,
    None,
}

impl From<CliBadgeTheme> for BadgeTheme {
    fn from(value: CliBadgeTheme) -> Self {
        match value {
            CliBadgeTheme::Dynamic => BadgeTheme::Dynamic,
            CliBadgeTheme::AppleLogo => BadgeTheme::AppleLogo,
            CliBadgeTheme::Apple => BadgeTheme::Apple,
            CliBadgeTheme::Neon => BadgeTheme::Neon,
            CliBadgeTheme::Emerald => BadgeTheme::Emerald,
            CliBadgeTheme::Mono => BadgeTheme::Mono,
            CliBadgeTheme::None => BadgeTheme::None,
        }
    }
}

#[derive(Subcommand, Debug)]
enum ServiceAction {
    /// Install and start the OS autostart background service (launchd / systemd / Windows Startup)
    Install,
    /// Restart the OS autostart background service cleanly
    Restart,
    /// Stop and remove the OS autostart background service
    Uninstall,
    /// Show whether the background service is installed and running
    Status,
}

fn init_logging(verbose: bool) {
    let default_level = if verbose { "debug" } else { "info" };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("apple_music_rpc={default_level},warn")));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

fn prompt_line(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(input.trim().to_string())
}

fn prompt_yes_no(prompt: &str, default_yes: bool) -> Result<bool> {
    let suffix = if default_yes { "[Y/n]" } else { "[y/N]" };
    let answer = prompt_line(&format!("{prompt} {suffix}: "))?.to_lowercase();
    if answer.is_empty() {
        return Ok(default_yes);
    }
    Ok(matches!(answer.as_str(), "y" | "yes" | "e" | "evet"))
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();

    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();

    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
}

fn run_interactive_setup() -> Result<Config> {
    println!("=== Apple Music Discord Rich Presence Setup ===\n");

    let mut cfg = Config::load()?;
    let has_builtin = !DEFAULT_CLIENT_ID.trim().is_empty();
    let has_saved = !cfg.client_id.trim().is_empty();

    if has_saved {
        println!("Current Discord Application ID: {}", cfg.client_id);
        if !prompt_yes_no("Keep this Application ID?", true)? {
            cfg.client_id = ask_for_client_id(has_builtin)?;
        }
    } else if has_builtin {
        println!("Built-in Apple Music Discord Application ID is available (zero config!).");
        if !prompt_yes_no("Use the built-in default Application ID?", true)? {
            cfg.client_id = ask_for_client_id(true)?;
        }
    } else {
        println!("Discord requires a public Application ID to display 'Listening to Apple Music'.");
        println!(
            "(This is NOT a secret/token, and your Discord account is detected automatically.)\n"
        );
        if prompt_yes_no("Open Discord Developer Portal in your browser now?", true)? {
            open_browser(DISCORD_DEV_PORTAL_URL);
        }
        println!("\n1. Click 'New Application' -> name it 'Apple Music'");
        println!("2. Copy the numeric 'Application ID' from General Information\n");
        cfg.client_id = ask_for_client_id(false)?;
    }

    println!("\nSecond Discord button (next to 'Listen on Apple Music'):");
    println!(
        "  1) Other Platforms (song.link — lets Spotify/YouTube friends open the song) [Default]"
    );
    println!("  2) View Artist (Apple Music artist page)");
    println!("  3) Lyrics (Genius search)");
    println!("  4) None");
    let btn_choice = prompt_line("Choose [1-4, Enter=1]: ")?;
    cfg.second_button = match btn_choice.as_str() {
        "2" => SecondButtonMode::Artist,
        "3" => SecondButtonMode::Lyrics,
        "4" => SecondButtonMode::None,
        _ => SecondButtonMode::Songlink,
    };

    println!("\nAnimated 'Listening' badge theme (corner of album cover):");
    println!("  1) Dynamic Album-Color Equalizer GIF (adapts color to each song!) [Default]");
    println!("  2) Apple Music Logo");
    println!("  3) Apple Music Red/Pink Equalizer GIF");
    println!("  4) Neon Purple/Cyan Equalizer GIF");
    println!("  5) Emerald Green Equalizer GIF");
    println!("  6) Minimal White Equalizer GIF");
    println!("  7) None");
    let badge_choice = prompt_line("Choose [1-7, Enter=1]: ")?;
    cfg.badge_theme = match badge_choice.as_str() {
        "2" => BadgeTheme::AppleLogo,
        "3" => BadgeTheme::Apple,
        "4" => BadgeTheme::Neon,
        "5" => BadgeTheme::Emerald,
        "6" => BadgeTheme::Mono,
        "7" => BadgeTheme::None,
        _ => BadgeTheme::Dynamic,
    };

    println!("\nTip: Upload 'assets/badges/apple-music.png' as your App Icon in Discord Developer Portal");
    println!(
        "     so the small Apple Music icon always appears in the header (just like Spotify)!"
    );

    let saved_path = cfg.save()?;
    println!("\nSaved config to {}", saved_path.display());

    if prompt_yes_no(
        "\nInstall background autostart service (starts automatically on login)?",
        true,
    )? {
        service::install()?;
    } else {
        println!("You can start it manually anytime with: apple-music-rpc run");
    }

    println!("\nSetup complete! Open Discord and play a song in Apple Music.");
    Ok(cfg)
}

fn ask_for_client_id(allow_empty_default: bool) -> Result<String> {
    loop {
        let prompt = if allow_empty_default {
            "Paste Discord Application ID (or press Enter for built-in default): "
        } else {
            "Paste Discord Application ID: "
        };
        let input = prompt_line(prompt)?;
        if input.is_empty() && allow_empty_default {
            return Ok(String::new());
        }
        if is_valid_discord_client_id(&input) {
            return Ok(input);
        }
        println!(
            "Invalid Application ID '{}'. Expected a 17-20 digit number (e.g. 123456789012345678).",
            input
        );
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    init_logging(cli.verbose);

    match cli.command.unwrap_or(Commands::Run { client_id: None }) {
        Commands::Ui { port, no_open } => web_ui::run_ui_server(port, !no_open),

        Commands::Setup => {
            run_interactive_setup()?;
            Ok(())
        }

        Commands::Run { client_id } => {
            let mut cfg = Config::load()?;
            let effective_id = match cfg.effective_client_id(client_id.as_deref()) {
                Some(id) => id,
                None if io::stdin().is_terminal() => {
                    println!(
                        "No Discord Application ID configured yet. Launching quick setup...\n"
                    );
                    cfg = run_interactive_setup()?;
                    match cfg.effective_client_id(client_id.as_deref()) {
                        Some(id) => id,
                        None => bail!("Setup finished without an Application ID."),
                    }
                }
                None => {
                    let cfg_path = Config::config_path()?;
                    bail!(
                        "Discord Application Client ID is not configured.\n\
                         Run `apple-music-rpc setup` (interactive) or set it via:\n  \
                         apple-music-rpc config set --client-id <APPLICATION_ID>\n  \
                         (or AMRP_CLIENT_ID env var / {})",
                        cfg_path.display()
                    );
                }
            };
            daemon::run_daemon(cfg, effective_id)
        }

        Commands::NowPlaying { no_artwork } => {
            let cfg = Config::load()?;
            let mut player = create_player(cfg.extra_sources.clone());
            let backend = player.backend_name();
            let discord_up = is_discord_running();
            let track = player.current_track()?;

            let art = match (&track, no_artwork) {
                (Some(t), false) => {
                    let local_bytes = if cfg.upload_local_artwork {
                        player.current_artwork_bytes().ok().flatten()
                    } else {
                        None
                    };
                    let mut resolver = ArtworkResolver::new();
                    Some(resolver.resolve_with_local(t, local_bytes.as_deref(), &cfg))
                }
                _ => None,
            };

            ui::print_now_playing_card(
                backend,
                discord_up,
                track.as_ref(),
                art.as_ref(),
                cfg.show_album_metadata,
            );
            Ok(())
        }

        Commands::Stats { reset } => {
            if reset {
                StatsTracker::reset()?;
                println!("Cleared local listening statistics.");
                return Ok(());
            }
            let tracker = StatsTracker::load();
            ui::print_stats_card(tracker.data());
            Ok(())
        }

        Commands::Config { action } => match action {
            ConfigAction::Path => {
                println!("{}", Config::config_path()?.display());
                Ok(())
            }
            ConfigAction::Show => {
                let path = Config::config_path()?;
                let cfg = Config::load()?;
                println!("# Config path: {}", path.display());
                println!("{}", toml::to_string_pretty(&cfg)?);
                Ok(())
            }
            ConfigAction::Set {
                client_id,
                poll_interval,
                clear_on_pause,
                pause_timeout,
                show_timestamps,
                show_button,
                second_button,
                fetch_artwork,
                prefer_local_artwork,
                upload_local_artwork,
                show_album_metadata,
                show_explicit_badge,
                show_paused_badge,
                track_stats,
                status_display,
                badge_theme,
                details_format,
                state_format,
                album_format,
                fallback_image,
                small_image,
            } => {
                let mut cfg = Config::load()?;
                if let Some(v) = client_id {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() && !is_valid_discord_client_id(trimmed) {
                        bail!("Invalid Discord Application ID '{trimmed}': expected 17-20 digits");
                    }
                    cfg.client_id = trimmed.to_string();
                }
                if let Some(v) = poll_interval {
                    cfg.poll_interval_secs = v.max(1);
                }
                if let Some(v) = clear_on_pause {
                    cfg.clear_on_pause = v;
                }
                if let Some(v) = pause_timeout {
                    cfg.pause_timeout_secs = v;
                }
                if let Some(v) = show_timestamps {
                    cfg.show_timestamps = v;
                }
                if let Some(v) = show_button {
                    cfg.show_apple_music_button = v;
                }
                if let Some(v) = second_button {
                    cfg.second_button = v.into();
                }
                if let Some(v) = fetch_artwork {
                    cfg.fetch_artwork = v;
                }
                if let Some(v) = prefer_local_artwork {
                    cfg.prefer_local_artwork = v;
                }
                if let Some(v) = upload_local_artwork {
                    cfg.upload_local_artwork = v;
                }
                if let Some(v) = show_album_metadata {
                    cfg.show_album_metadata = v;
                }
                if let Some(v) = show_explicit_badge {
                    cfg.show_explicit_badge = v;
                }
                if let Some(v) = show_paused_badge {
                    cfg.show_paused_badge = v;
                }
                if let Some(v) = track_stats {
                    cfg.track_stats = v;
                }
                if let Some(v) = status_display {
                    cfg.status_display = v.into();
                }
                if let Some(v) = badge_theme {
                    cfg.badge_theme = v.into();
                }
                if let Some(v) = details_format {
                    cfg.details_format = v;
                }
                if let Some(v) = state_format {
                    cfg.state_format = v;
                }
                if let Some(v) = album_format {
                    cfg.album_format = v;
                }
                if let Some(v) = fallback_image {
                    cfg.fallback_image = v;
                }
                if let Some(v) = small_image {
                    cfg.small_image = v;
                }

                let saved = cfg.save()?;
                println!("Saved configuration to {}", saved.display());
                Ok(())
            }
        },

        Commands::Service { action } => match action {
            ServiceAction::Install => service::install(),
            ServiceAction::Restart => service::restart(),
            ServiceAction::Uninstall => service::uninstall(),
            ServiceAction::Status => {
                println!("{}", service::status()?);
                Ok(())
            }
        },
    }
}
