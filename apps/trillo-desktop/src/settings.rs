//! Settings saved on first start, so Trillo opens straight into the call.
//!
//! Stored as TOML in the user's config folder:
//! `%APPDATA%\Trillo\impostazioni.toml` on Windows,
//! `~/.config/trillo/impostazioni.toml` on Linux.
//!
//! The team code and the personal key for Google's image models (stickers)
//! are stored in clear in the user's own profile, where only they can read
//! them (on Linux the file is made private; on Windows the profile already
//! is).

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::config::{Config, Mode};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub name: String,
    pub server: String,
    pub team_secret: String,
    /// Passphrase for end-to-end encryption of calls; empty means none.
    #[serde(default)]
    pub call_key: String,
    #[serde(default = "default_room")]
    pub room: String,
    #[serde(default)]
    pub dark: bool,
    /// This person's own key for the Gemini API, with which stickers are
    /// made (empty: none). It goes to Google only, never to the Trillo
    /// server, and what is generated is charged to their Google account.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gemini_key: String,
    /// The image model stickers are made with (empty: the usual one).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sticker_model: String,
    /// The sound of a trillo and of a reminder (empty: "chip").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notification_sound: String,
    /// The ringtone of an incoming call (empty: "chip").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ringtone: String,
    /// Whether the chat list shows the "Archiviate" row at its top. When it
    /// is hidden, archived chats are still found with the search.
    #[serde(default = "yes")]
    pub archived_row: bool,
    /// What opens a PDF, a text file, another document someone sent
    /// (see `opener.rs`): "" Trillo (reader, or save), "sistema" the
    /// computer's program, or the path of a program.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_pdf: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_other: String,
    /// The widgets of the right-hand column, in order, by name (see
    /// `widgets::NAMES`).
    #[serde(default = "crate::widgets::default_names")]
    pub widgets: Vec<String>,
    /// How large the whole window is drawn, in percent (Ctrl + wheel; see
    /// `zoom.rs`).
    #[serde(default = "hundred")]
    pub zoom: i32,
    /// Closing the window leaves Trillo running in the icon next to the
    /// clock, where messages, trilli and calls still arrive (see `tray.rs`).
    #[serde(default = "yes")]
    pub keep_running: bool,
    /// The note saying that Trillo is still there was shown once already.
    #[serde(default)]
    pub tray_told: bool,
    /// What AI agents may do through the local MCP server (Impostazioni >
    /// Agenti), with the secret they connect with.
    #[serde(default)]
    pub agenti: trillo_mcp::Policy,
    /// The folder where Trillo writes, each month, an archive of the files
    /// of this person's chats, still encrypted (empty: no backup). A
    /// folder of Google Drive, OneDrive or MEGA puts it in the cloud too.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backup_dir: String,
    /// The key of the chats' backup, made from the password chosen (hex;
    /// empty: the chats are not backed up). The password is not kept.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chat_backup_key: String,
    /// The day the chats were last saved in the backup folder.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chat_backup_at: String,
}

fn hundred() -> i32 {
    100
}

fn yes() -> bool {
    true
}

fn default_room() -> String {
    "team".into()
}

impl Settings {
    /// The folder of the monthly backup of files, if one was chosen.
    pub fn backup_folder(&self) -> Option<PathBuf> {
        (!self.backup_dir.trim().is_empty()).then(|| self.backup_dir.trim().into())
    }

    /// The key of the chats' backup, if a password was chosen.
    pub fn chat_key(&self) -> Option<trillo_core::chat_backup::BackupKey> {
        trillo_core::chat_backup::BackupKey::from_hex(&self.chat_backup_key)
    }

    /// Empty fields, with the name taken from the operating system.
    pub fn first_start(dark: bool) -> Self {
        Self {
            name: crate::config::default_name(),
            server: String::new(),
            team_secret: String::new(),
            call_key: String::new(),
            room: default_room(),
            dark,
            gemini_key: String::new(),
            notification_sound: String::new(),
            ringtone: String::new(),
            sticker_model: String::new(),
            archived_row: true,
            open_pdf: String::new(),
            open_text: String::new(),
            open_other: String::new(),
            widgets: crate::widgets::default_names(),
            zoom: 100,
            keep_running: true,
            tray_told: false,
            agenti: trillo_mcp::Policy::default(),
            backup_dir: String::new(),
            chat_backup_key: String::new(),
            chat_backup_at: String::new(),
        }
    }

    /// Settings matching a running call, so they can be edited.
    pub fn from_config(config: &Config) -> Self {
        let mut s = load().unwrap_or_else(|| Self::first_start(config.dark));
        if let Mode::Server { url, secret } = &config.mode {
            s.server = url.clone();
            s.team_secret = secret.clone();
            s.name = config.name.clone();
            s.room = config.room.clone();
            s.call_key = config.key.clone().unwrap_or_default();
        }
        s.dark = config.dark;
        s
    }

    /// Trims what the user typed; `https://` is added when missing.
    pub fn normalized(mut self) -> Self {
        self.name = self.name.trim().to_string();
        self.team_secret = self.team_secret.trim().to_string();
        let server = self.server.trim().trim_end_matches('/');
        self.server = if server.is_empty() || server.contains("://") {
            server.to_string()
        } else {
            format!("https://{server}")
        };
        if self.room.trim().is_empty() {
            self.room = default_room();
        }
        self
    }

    pub fn to_config(&self) -> Config {
        Config {
            mode: Mode::Server {
                url: self.server.clone(),
                secret: self.team_secret.clone(),
            },
            room: self.room.clone(),
            name: self.name.clone(),
            key: (!self.call_key.is_empty()).then(|| self.call_key.clone()),
            call_key: None,
            title: None,
            camera: true,
            dark: self.dark,
        }
    }
}

/// Where the chat archive and the MLS keys live (private to the user):
/// `%LOCALAPPDATA%\Trillo` on Windows, `~/.local/share/trillo` on Linux.
/// `TRILLO_DATA_DIR` overrides it, to run two copies on one computer.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TRILLO_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let name = if cfg!(windows) { "Trillo" } else { "trillo" };
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(name)
}

/// This computer's name, shown to the team next to the device.
pub fn device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Computer".into())
}

fn path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TRILLO_CONFIG_DIR") {
        return Some(PathBuf::from(dir).join("impostazioni.toml"));
    }
    let dir = if cfg!(windows) { "Trillo" } else { "trillo" };
    Some(dirs::config_dir()?.join(dir).join("impostazioni.toml"))
}

/// The saved settings, or `None` on first start (or if the file is unreadable).
pub fn load() -> Option<Settings> {
    let path = path()?;
    let text = std::fs::read_to_string(&path).ok()?;
    match toml::from_str(&text) {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!("impostazioni illeggibili in {}: {e}", path.display());
            None
        }
    }
}

pub fn save(settings: &Settings) -> anyhow::Result<()> {
    let path = path().context("cartella delle impostazioni non trovata")?;
    write_to(&path, settings)
}

fn write_to(path: &Path, settings: &Settings) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("impossibile creare {}", dir.display()))?;
    }
    let text = toml::to_string_pretty(settings)?;
    std::fs::write(path, text)
        .with_context(|| format!("impossibile scrivere {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Settings {
        Settings {
            name: " Luca Moretti ".into(),
            server: "trillo.esempio.workers.dev/".into(),
            team_secret: " codice ".into(),
            call_key: "frase".into(),
            room: "".into(),
            dark: true,
            gemini_key: "chiave-di-prova".into(),
            sticker_model: String::new(),
            notification_sound: String::new(),
            ringtone: String::new(),
            archived_row: false,
            open_pdf: "sistema".into(),
            open_text: String::new(),
            open_other: "/usr/bin/libreoffice".into(),
            widgets: vec!["team".into()],
            zoom: 125,
            keep_running: false,
            tray_told: true,
            agenti: trillo_mcp::Policy {
                enabled: true,
                token: "abc".into(),
                chats: trillo_mcp::Access::Scelte,
                chosen: vec!["c1".into()],
                ..trillo_mcp::Policy::default()
            },
            backup_dir: "/home/luca/Google Drive/Trillo".into(),
            chat_backup_key: "ab".repeat(32),
            chat_backup_at: "30/11/2026".into(),
        }
    }

    #[test]
    fn normalizing_trims_and_adds_https() {
        let s = sample().normalized();
        assert_eq!(s.name, "Luca Moretti");
        assert_eq!(s.server, "https://trillo.esempio.workers.dev");
        assert_eq!(s.team_secret, "codice");
        assert_eq!(s.room, "team");
        let local = Settings {
            server: "http://192.168.1.10:8080".into(),
            ..sample()
        };
        assert_eq!(local.normalized().server, "http://192.168.1.10:8080");
    }

    #[test]
    fn settings_round_trip_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trillo").join("impostazioni.toml");
        let s = sample().normalized();
        write_to(&path, &s).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.gemini_key, "chiave-di-prova");
        // A file written before stickers existed still reads.
        let old: Settings = toml::from_str(&text.replace("gemini_key", "#")).unwrap();
        assert!(old.gemini_key.is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only the owner may read the file");
        }
    }

    #[test]
    fn config_uses_the_key_only_when_set() {
        let mut s = sample().normalized();
        assert_eq!(s.to_config().key.as_deref(), Some("frase"));
        s.call_key.clear();
        assert_eq!(s.to_config().key, None);
    }
}
