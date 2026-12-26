mod artwork;
mod config;
mod daemon;
mod discord;
mod models;
mod player;
mod service;

use anyhow::{bail, Result};
use artwork::ArtworkResolver;
use clap::{Parser, Subcommand, ValueEnum};
use config::{is_valid_discord_client_id, Config, StatusDisplayMode, DEFAULT_CLIENT_ID};
use player::create_player;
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
    /// Interactive quick setup wizard (Client ID + OS autostart service)
    Setup,

    /// Run the Rich Presence daemon in the foreground (default if no subcommand is passed)
    Run {
        /// Override Discord Application Client ID
        #[arg(long, env = "AMRP_CLIENT_ID")]
        client_id: Option<String>,
    },

    /// Read the current track from Apple Music once and verify artwork lookup (no Discord needed)
    TestPlayer {
        /// Skip iTunes artwork/link lookup
        #[arg(long)]
        no_artwork: bool,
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
        show_timestamps: Option<bool>,
        #[arg(long)]
        show_button: Option<bool>,
        #[arg(long)]
        fetch_artwork: Option<bool>,
        #[arg(long, value_enum)]
        status_display: Option<CliStatusDisplay>,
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

#[derive(Subcommand, Debug)]
enum ServiceAction {
    /// Install and start the OS autostart background service (launchd / systemd / Windows Startup)
    Install,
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
        if prompt_yes_no("Keep this Application ID?", true)? {
            // keep existing
        } else {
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
            "(This is NOT a secret/token, and your Discord login is detected automatically.)\n"
        );
        if prompt_yes_no("Open Discord Developer Portal in your browser now?", true)? {
            open_browser(DISCORD_DEV_PORTAL_URL);
        }
        println!("\n1. Click 'New Application' -> name it 'Apple Music'");
        println!("2. Copy the numeric 'Application ID' from General Information\n");
        cfg.client_id = ask_for_client_id(false)?;
    }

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

        Commands::TestPlayer { no_artwork } => {
            let cfg = Config::load()?;
            let mut player = create_player(cfg.extra_sources.clone());
            println!("Backend: {}", player.backend_name());

            match player.current_track()? {
                None => {
                    println!("No active Apple Music playback detected.");
                }
                Some(track) => {
                    println!("State:    {:?}", track.state);
                    println!("Title:    {}", track.title);
                    println!("Artist:   {}", track.artist);
                    println!("Album:    {}", track.album);
                    println!(
                        "Progress: {:.1}s / {:.1}s",
                        track.position_secs, track.duration_secs
                    );
                    println!("Source:   {}", track.source);

                    if !no_artwork {
                        let mut resolver = ArtworkResolver::new();
                        let meta = resolver.resolve(&track, true);
                        println!(
                            "Artwork:  {}",
                            meta.artwork_url.as_deref().unwrap_or("(not found)")
                        );
                        println!(
                            "Link:     {}",
                            meta.track_url.as_deref().unwrap_or("(not found)")
                        );
                    }
                }
            }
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
                show_timestamps,
                show_button,
                fetch_artwork,
                status_display,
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
                if let Some(v) = show_timestamps {
                    cfg.show_timestamps = v;
                }
                if let Some(v) = show_button {
                    cfg.show_apple_music_button = v;
                }
                if let Some(v) = fetch_artwork {
                    cfg.fetch_artwork = v;
                }
                if let Some(v) = status_display {
                    cfg.status_display = v.into();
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
            ServiceAction::Uninstall => service::uninstall(),
            ServiceAction::Status => {
                println!("{}", service::status()?);
                Ok(())
            }
        },
    }
}
