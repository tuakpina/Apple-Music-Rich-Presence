use crate::artwork::ArtworkResolver;
use crate::config::{is_valid_discord_client_id, Config};
use crate::discord::is_discord_running;
use crate::models::TrackInfo;
use crate::player::{create_player, MediaPlayer};
use crate::service;
use crate::stats::StatsTracker;
use anyhow::{Context, Result};
use serde_json::json;
use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Response, Server, StatusCode};
use tracing::{info, warn};

const INDEX_HTML: &str = include_str!("../ui/index.html");
const APPLE_MUSIC_PNG: &[u8] = include_bytes!("../assets/badges/apple-music.png");
const DEFAULT_PORT: u16 = 39420;
const DISCORD_DEV_PORTAL_URL: &str = "https://discord.com/developers/applications";

struct CachedUiArtwork {
    identity_key: String,
    config_revision: u64,
    fetched_at: Instant,
    payload: serde_json::Value,
}

pub fn run_ui_server(port: Option<u16>, open_in_browser: bool) -> Result<()> {
    let target_port = port.unwrap_or(DEFAULT_PORT);
    let default_url = format!("http://127.0.0.1:{target_port}");

    // Single-instance check: if our Control Center UI is already running on target_port,
    // simply open it in the browser instead of spawning a duplicate server.
    if port.is_none() && is_existing_ui_running(target_port) {
        println!("Apple Music RPC Control Center is already running at: {default_url}");
        if open_in_browser {
            open_browser(&default_url);
        }
        return Ok(());
    }

    let bind_addr = format!("127.0.0.1:{target_port}");
    let server = Server::http(&bind_addr)
        .or_else(|_| Server::http("127.0.0.1:0"))
        .map_err(|e| anyhow::anyhow!("Failed to start local Control Center HTTP server: {e}"))?;

    let actual_addr = server
        .server_addr()
        .to_ip()
        .context("Could not determine bound local address")?;
    let url = format!("http://127.0.0.1:{}", actual_addr.port());

    let running = Arc::new(AtomicBool::new(true));
    let running_flag = Arc::clone(&running);
    let _ = ctrlc::set_handler(move || {
        running_flag.store(false, Ordering::SeqCst);
    });

    println!("Apple Music RPC Control Center running at: {url}");
    println!("Closing this UI will NOT stop the background service.");
    println!("Press Ctrl+C to close the UI server.");

    if open_in_browser {
        open_browser(&url);
    }

    let cfg = Config::load().unwrap_or_default();
    let mut player: Box<dyn MediaPlayer> = create_player(cfg.extra_sources.clone());
    let mut resolver = ArtworkResolver::new();
    let mut cached_artwork: Option<CachedUiArtwork> = None;
    let mut config_revision: u64 = 0;

    while running.load(Ordering::SeqCst) {
        let req = match server.recv_timeout(Duration::from_millis(250)) {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(err) => {
                warn!(error = %err, "HTTP server receive error");
                continue;
            }
        };

        let method = req.method().clone();
        let path = req.url().split('?').next().unwrap_or("/").to_string();

        match (method, path.as_str()) {
            (Method::Get, "/api/ping") => {
                let _ = req.respond(json_response(200, &json!({ "app": "apple-music-rpc" })));
            }

            (Method::Get, "/") | (Method::Get, "/index.html") => {
                let resp = Response::from_string(INDEX_HTML)
                    .with_header(header("Content-Type", "text/html; charset=utf-8"))
                    .with_header(header("Cache-Control", "no-store"));
                let _ = req.respond(resp);
            }

            (Method::Get, "/assets/apple-music.png") => {
                let resp = Response::from_data(APPLE_MUSIC_PNG.to_vec())
                    .with_header(header("Content-Type", "image/png"))
                    .with_header(header("Cache-Control", "public, max-age=3600"));
                let _ = req.respond(resp);
            }

            (Method::Get, "/api/state") => {
                let body = build_state_json(
                    &mut *player,
                    &mut resolver,
                    &mut cached_artwork,
                    config_revision,
                );
                let _ = req.respond(json_response(200, &body));
            }

            (Method::Post, "/api/config") => {
                let mut req = req;
                let mut body = String::new();
                if let Err(err) = req.as_reader().read_to_string(&mut body) {
                    let _ = req.respond(json_response(
                        400,
                        &json!({ "error": format!("Geçersiz istek gövdesi: {err}") }),
                    ));
                    continue;
                }

                match serde_json::from_str::<Config>(&body) {
                    Ok(mut new_cfg) => {
                        new_cfg.client_id = new_cfg.client_id.trim().to_string();
                        if !new_cfg.client_id.is_empty()
                            && !is_valid_discord_client_id(&new_cfg.client_id)
                        {
                            let _ = req.respond(json_response(
                                400,
                                &json!({ "error": "Geçersiz Discord Application ID (17-20 haneli sayı olmalı)" }),
                            ));
                            continue;
                        }
                        new_cfg.poll_interval_secs = new_cfg.poll_interval_secs.max(1);

                        if let Err(err) = new_cfg.save() {
                            let _ = req.respond(json_response(
                                500,
                                &json!({ "error": format!("Ayarlar kaydedilemedi: {err}") }),
                            ));
                            continue;
                        }

                        // Invalidate UI artwork cache so preview reflects new config immediately.
                        config_revision += 1;
                        cached_artwork = None;

                        // The background daemon hot-reloads config.toml within ~250ms WITHOUT
                        // stopping or disconnecting from Discord! If the service is installed
                        // but stopped, start it cleanly.
                        let mut live_applied = false;
                        if let Ok(info) = service::status_info() {
                            if info.running {
                                live_applied = true;
                            } else if info.installed && service::restart().is_ok() {
                                live_applied = true;
                            }
                        }

                        info!(
                            live_applied = live_applied,
                            "Saved configuration via Control Center UI"
                        );
                        let _ = req.respond(json_response(
                            200,
                            &json!({ "ok": true, "live_applied": live_applied }),
                        ));
                    }
                    Err(err) => {
                        let _ = req.respond(json_response(
                            400,
                            &json!({ "error": format!("JSON ayrıştırma hatası: {err}") }),
                        ));
                    }
                }
            }

            (Method::Post, "/api/service/install") => match service::install() {
                Ok(()) => {
                    let _ = req.respond(json_response(
                        200,
                        &json!({ "ok": true, "message": "Arka plan servisi kuruldu ve başlatıldı!" }),
                    ));
                }
                Err(err) => {
                    let _ = req.respond(json_response(
                        500,
                        &json!({ "error": format!("Servis başlatılamadı: {err}") }),
                    ));
                }
            },

            (Method::Post, "/api/service/restart") => match service::restart() {
                Ok(()) => {
                    let _ = req.respond(json_response(
                        200,
                        &json!({ "ok": true, "message": "Arka plan servisi yeniden başlatıldı!" }),
                    ));
                }
                Err(err) => {
                    let _ = req.respond(json_response(
                        500,
                        &json!({ "error": format!("Servis yeniden başlatılamadı: {err}") }),
                    ));
                }
            },

            (Method::Post, "/api/service/uninstall") => match service::uninstall() {
                Ok(()) => {
                    let _ = req.respond(json_response(
                        200,
                        &json!({ "ok": true, "message": "Arka plan servisi durduruldu ve kaldırıldı." }),
                    ));
                }
                Err(err) => {
                    let _ = req.respond(json_response(
                        500,
                        &json!({ "error": format!("Servis kaldırılamadı: {err}") }),
                    ));
                }
            },

            (Method::Post, "/api/stats/reset") => match StatsTracker::reset() {
                Ok(()) => {
                    let _ = req.respond(json_response(200, &json!({ "ok": true })));
                }
                Err(err) => {
                    let _ = req.respond(json_response(
                        500,
                        &json!({ "error": format!("İstatistikler sıfırlanamadı: {err}") }),
                    ));
                }
            },

            (Method::Post, "/api/open-portal") => {
                open_browser(DISCORD_DEV_PORTAL_URL);
                let _ = req.respond(json_response(200, &json!({ "ok": true })));
            }

            (Method::Post, "/api/shutdown") => {
                let _ = req.respond(json_response(200, &json!({ "ok": true })));
                running.store(false, Ordering::SeqCst);
            }

            _ => {
                let _ = req.respond(json_response(404, &json!({ "error": "Not found" })));
            }
        }
    }

    println!("Control Center UI closed. Background service (if installed) remains running.");
    Ok(())
}

fn is_existing_ui_running(port: u16) -> bool {
    let client = match reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(400))
        .build()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let url = format!("http://127.0.0.1:{port}/api/ping");
    match client.get(&url).send() {
        Ok(resp) if resp.status().is_success() => resp
            .text()
            .map(|t| t.contains("apple-music-rpc"))
            .unwrap_or(false),
        _ => false,
    }
}

fn resolve_ui_artwork(
    track: &TrackInfo,
    cfg: &Config,
    player: &mut dyn MediaPlayer,
    resolver: &mut ArtworkResolver,
    cached: &mut Option<CachedUiArtwork>,
    config_revision: u64,
) -> serde_json::Value {
    let key = track.identity_key();
    if let Some(entry) = cached.as_ref() {
        if entry.identity_key == key
            && entry.config_revision == config_revision
            && entry.fetched_at.elapsed() < Duration::from_secs(15)
        {
            return entry.payload.clone();
        }
    }

    let local_bytes = if cfg.upload_local_artwork {
        player.current_artwork_bytes().ok().flatten()
    } else {
        None
    };
    let meta = resolver.resolve_with_local(track, local_bytes.as_deref(), cfg);
    let payload = json!({
        "artwork_url": meta.artwork_url,
        "track_url": meta.track_url,
        "artist_url": meta.artist_url,
        "release_year": meta.release_year,
        "genre": meta.genre,
        "is_explicit": meta.is_explicit,
        "dominant_color_hex": meta.dominant_color_hex,
        "dynamic_playing_badge_url": meta.dynamic_playing_badge_url,
        "dynamic_paused_badge_url": meta.dynamic_paused_badge_url,
    });

    *cached = Some(CachedUiArtwork {
        identity_key: key,
        config_revision,
        fetched_at: Instant::now(),
        payload: payload.clone(),
    });
    payload
}

fn build_state_json(
    player: &mut dyn MediaPlayer,
    resolver: &mut ArtworkResolver,
    cached_artwork: &mut Option<CachedUiArtwork>,
    config_revision: u64,
) -> serde_json::Value {
    let cfg = Config::load().unwrap_or_default();
    let svc_info = service::status_info().ok();
    let discord_up = is_discord_running();

    let track = player.current_track().ok().flatten();
    let artwork = track
        .as_ref()
        .map(|t| resolve_ui_artwork(t, &cfg, player, resolver, cached_artwork, config_revision));

    let stats = StatsTracker::load();
    let logs = svc_info
        .as_ref()
        .and_then(|s| s.log_path.as_deref())
        .and_then(read_tail_lines);

    json!({
        "config": cfg,
        "service": svc_info,
        "discord_running": discord_up,
        "track": track,
        "artwork": artwork,
        "stats": stats.data(),
        "logs": logs,
    })
}

fn read_tail_lines(path: &str) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(25);
    Some(lines[start..].join("\n"))
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid static HTTP header")
}

fn json_response(status: u16, value: &serde_json::Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    Response::from_data(body)
        .with_status_code(StatusCode(status))
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();

    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();

    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
}
