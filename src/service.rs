use anyhow::{Context, Result};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatusInfo {
    pub platform: &'static str,
    pub installed: bool,
    pub running: bool,
    pub detail: String,
    pub log_path: Option<String>,
}

#[cfg(target_os = "macos")]
pub const SERVICE_LABEL: &str = "com.tuakpina.apple-music-rpc";

#[cfg(target_os = "linux")]
pub const SERVICE_NAME: &str = "apple-music-rpc";

pub fn install() -> Result<()> {
    let exe = std::env::current_exe().context("Could not determine current executable path")?;
    install_for_os(&exe)
}

pub fn restart() -> Result<()> {
    restart_for_os()
}

pub fn uninstall() -> Result<()> {
    uninstall_for_os()
}

pub fn status() -> Result<String> {
    let info = status_info()?;
    Ok(info.detail)
}

pub fn status_info() -> Result<ServiceStatusInfo> {
    status_info_for_os()
}

#[cfg(target_os = "macos")]
fn plist_path() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not determine home directory")?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{SERVICE_LABEL}.plist")))
}

#[cfg(target_os = "macos")]
fn log_path() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not determine home directory")?;
    Ok(home
        .join("Library")
        .join("Logs")
        .join("apple-music-rpc.log"))
}

#[cfg(target_os = "macos")]
fn macos_gui_domain() -> String {
    use std::process::Command;
    let uid = Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "501".to_string());
    format!("gui/{uid}")
}

#[cfg(target_os = "macos")]
fn install_for_os(exe: &std::path::Path) -> Result<()> {
    use std::fs;
    use std::process::Command;
    use std::thread;
    use std::time::Duration;

    let plist = plist_path()?;
    let log = log_path()?;
    if let Some(parent) = plist.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent)?;
    }

    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{SERVICE_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
        <string>run</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
    <key>ProcessType</key>
    <string>Background</string>
</dict>
</plist>
"#,
        exe = xml_escape(&exe.display().to_string()),
        log = xml_escape(&log.display().to_string()),
    );

    fs::write(&plist, content)
        .with_context(|| format!("Failed to write LaunchAgent plist to {}", plist.display()))?;

    let domain = macos_gui_domain();
    let service_target = format!("{domain}/{SERVICE_LABEL}");

    // Ensure service isn't marked disabled from legacy `unload -w` calls.
    let _ = Command::new("launchctl")
        .args(["enable", &service_target])
        .output();

    // Cleanly bootout any previous registration and wait briefly for launchd to release it.
    let bootout = Command::new("launchctl")
        .args(["bootout", &domain])
        .arg(&plist)
        .output();
    if bootout.map(|o| o.status.success()).unwrap_or(false) {
        thread::sleep(Duration::from_millis(300));
    }

    let out = Command::new("launchctl")
        .args(["bootstrap", &domain])
        .arg(&plist)
        .output()
        .context("Failed to execute launchctl bootstrap")?;

    if !out.status.success() {
        let legacy = Command::new("launchctl")
            .args(["load", "-w"])
            .arg(&plist)
            .output()
            .context("Failed to execute launchctl load")?;
        if !legacy.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            anyhow::bail!("launchctl bootstrap failed: {}", stderr.trim());
        }
    }

    let _ = Command::new("launchctl")
        .args(["kickstart", "-k", &service_target])
        .output();

    println!(
        "Installed and started macOS LaunchAgent: {}",
        plist.display()
    );
    println!("Logs: {}", log.display());
    Ok(())
}

#[cfg(target_os = "macos")]
fn restart_for_os() -> Result<()> {
    use std::process::Command;

    let domain = macos_gui_domain();
    let service_target = format!("{domain}/{SERVICE_LABEL}");
    let _ = Command::new("launchctl")
        .args(["enable", &service_target])
        .output();

    let out = Command::new("launchctl")
        .args(["kickstart", "-k", &service_target])
        .output()
        .context("Failed to execute launchctl kickstart")?;

    if out.status.success() {
        println!("Restarted macOS LaunchAgent: {SERVICE_LABEL}");
        return Ok(());
    }

    install()
}

#[cfg(target_os = "macos")]
fn uninstall_for_os() -> Result<()> {
    use std::fs;
    use std::process::Command;

    let plist = plist_path()?;
    if plist.exists() {
        let domain = macos_gui_domain();
        let _ = Command::new("launchctl")
            .args(["bootout", &domain])
            .arg(&plist)
            .output();
        let _ = Command::new("launchctl")
            .args(["unload", "-w"])
            .arg(&plist)
            .output();
        fs::remove_file(&plist).with_context(|| format!("Failed to remove {}", plist.display()))?;
        println!("Stopped and removed macOS LaunchAgent: {}", plist.display());
    } else {
        println!("macOS LaunchAgent is not installed.");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn status_info_for_os() -> Result<ServiceStatusInfo> {
    use std::process::Command;

    let plist = plist_path()?;
    let log = log_path()?;
    let installed = plist.exists();
    let out = Command::new("launchctl")
        .args(["list", SERVICE_LABEL])
        .output();
    let running = out.map(|o| o.status.success()).unwrap_or(false);

    let detail = format!(
        "Platform: macOS (launchd)\nPlist: {} ({})\nStatus: {}",
        plist.display(),
        if installed {
            "installed"
        } else {
            "not installed"
        },
        if running {
            "loaded / running"
        } else {
            "stopped"
        }
    );

    Ok(ServiceStatusInfo {
        platform: "macOS (launchd)",
        installed,
        running,
        detail,
        log_path: Some(log.display().to_string()),
    })
}

#[cfg(target_os = "macos")]
fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "linux")]
fn unit_path() -> Result<PathBuf> {
    let config = dirs::config_dir().context("Could not determine XDG config directory")?;
    Ok(config
        .join("systemd")
        .join("user")
        .join(format!("{SERVICE_NAME}.service")))
}

#[cfg(target_os = "linux")]
fn install_for_os(exe: &std::path::Path) -> Result<()> {
    use std::fs;
    use std::process::Command;

    let unit = unit_path()?;
    if let Some(parent) = unit.parent() {
        fs::create_dir_all(parent)?;
    }

    let content = format!(
        r#"[Unit]
Description=Apple Music Discord Rich Presence
After=graphical-session.target

[Service]
Type=simple
ExecStart="{exe}" run
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
"#,
        exe = exe.display()
    );

    fs::write(&unit, content)
        .with_context(|| format!("Failed to write systemd user unit to {}", unit.display()))?;

    let reload = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status()
        .context("Failed to execute systemctl --user daemon-reload")?;
    if !reload.success() {
        anyhow::bail!("systemctl --user daemon-reload failed");
    }

    let enable = Command::new("systemctl")
        .args([
            "--user",
            "enable",
            "--now",
            &format!("{SERVICE_NAME}.service"),
        ])
        .status()
        .context("Failed to execute systemctl --user enable --now")?;
    if !enable.success() {
        anyhow::bail!("systemctl --user enable --now failed");
    }

    println!(
        "Installed and started systemd user service: {}",
        unit.display()
    );
    println!("View logs with: journalctl --user -u {SERVICE_NAME}.service -f");
    Ok(())
}

#[cfg(target_os = "linux")]
fn restart_for_os() -> Result<()> {
    use std::process::Command;

    let out = Command::new("systemctl")
        .args(["--user", "restart", &format!("{SERVICE_NAME}.service")])
        .output()
        .context("Failed to execute systemctl --user restart")?;

    if out.status.success() {
        println!("Restarted systemd user service: {SERVICE_NAME}.service");
        return Ok(());
    }
    install()
}

#[cfg(target_os = "linux")]
fn uninstall_for_os() -> Result<()> {
    use std::fs;
    use std::process::Command;

    let unit = unit_path()?;
    let _ = Command::new("systemctl")
        .args([
            "--user",
            "disable",
            "--now",
            &format!("{SERVICE_NAME}.service"),
        ])
        .status();

    if unit.exists() {
        fs::remove_file(&unit)?;
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status();
        println!(
            "Stopped and removed systemd user service: {}",
            unit.display()
        );
    } else {
        println!("systemd user service is not installed.");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn status_info_for_os() -> Result<ServiceStatusInfo> {
    use std::process::Command;

    let unit = unit_path()?;
    let installed = unit.exists();
    let out = Command::new("systemctl")
        .args(["--user", "is-active", &format!("{SERVICE_NAME}.service")])
        .output();
    let state = match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => "unknown".to_string(),
    };
    let running = state == "active";

    let detail = format!(
        "Platform: Linux (systemd --user)\nUnit: {} ({})\nStatus: {}",
        unit.display(),
        if installed {
            "installed"
        } else {
            "not installed"
        },
        if state.is_empty() { "inactive" } else { &state }
    );

    Ok(ServiceStatusInfo {
        platform: "Linux (systemd --user)",
        installed,
        running,
        detail,
        log_path: None,
    })
}

#[cfg(target_os = "windows")]
fn launcher_vbs_path() -> Result<PathBuf> {
    let base = dirs::data_local_dir().context("Could not determine LOCALAPPDATA directory")?;
    Ok(base
        .join("apple-music-rpc")
        .join("apple-music-rpc-launcher.vbs"))
}

#[cfg(target_os = "windows")]
fn install_for_os(exe: &std::path::Path) -> Result<()> {
    use std::fs;
    use std::process::Command;
    use winreg::enums::*;
    use winreg::RegKey;

    let vbs_path = launcher_vbs_path()?;
    if let Some(parent) = vbs_path.parent() {
        fs::create_dir_all(parent)?;
    }

    // Hidden VBScript wrapper prevents a console window from staying open on login.
    let exe_escaped = exe.display().to_string().replace('"', "\"\"");
    let vbs_content = format!(
        "Set WshShell = CreateObject(\"WScript.Shell\")\r\n\
         WshShell.Run \"\"\"{exe_escaped}\"\" run\", 0, False\r\n"
    );
    fs::write(&vbs_path, vbs_content)
        .with_context(|| format!("Failed to write startup launcher to {}", vbs_path.display()))?;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (run_key, _) = hkcu
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .context("Failed to open Windows Startup registry key")?;

    let command = format!("wscript.exe //B \"{}\"", vbs_path.display());
    run_key
        .set_value("AppleMusicRichPresence", &command)
        .context("Failed to write Startup registry value")?;

    // Start immediately in background.
    let _ = Command::new("wscript.exe")
        .args(["//B"])
        .arg(&vbs_path)
        .spawn();

    println!("Installed Windows Startup entry (HKCU\\...\\Run -> AppleMusicRichPresence)");
    println!("Launcher: {}", vbs_path.display());
    Ok(())
}

#[cfg(target_os = "windows")]
fn restart_for_os() -> Result<()> {
    install()
}

#[cfg(target_os = "windows")]
fn uninstall_for_os() -> Result<()> {
    use std::fs;
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(run_key) =
        hkcu.open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_WRITE)
    {
        let _ = run_key.delete_value("AppleMusicRichPresence");
    }

    let vbs_path = launcher_vbs_path()?;
    if vbs_path.exists() {
        let _ = fs::remove_file(&vbs_path);
    }

    println!("Removed Windows Startup entry.");
    Ok(())
}

#[cfg(target_os = "windows")]
fn status_info_for_os() -> Result<ServiceStatusInfo> {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let installed = hkcu
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .and_then(|k| k.get_value::<String, _>("AppleMusicRichPresence"))
        .is_ok();

    let vbs_path = launcher_vbs_path()?;
    let detail = format!(
        "Platform: Windows (Registry Run)\nLauncher: {}\nAutostart: {}",
        vbs_path.display(),
        if installed {
            "installed"
        } else {
            "not installed"
        }
    );

    Ok(ServiceStatusInfo {
        platform: "Windows (Startup)",
        installed,
        running: installed,
        detail,
        log_path: None,
    })
}
