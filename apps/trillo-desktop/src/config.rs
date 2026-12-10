//! Command-line options, mostly for development. Normal starts use the
//! settings saved by the first-start window (see `settings.rs`).

use anyhow::{Context, bail};

pub const USAGE: &str = "Uso:
  trillo                                   chiamata con le impostazioni salvate (al primo avvio le chiede)
  trillo --setup                           cambia le impostazioni
  trillo --demo                            demo senza server
  trillo --server URL --secret CODICE --room STANZA --name \"Nome Cognome\" [--key FRASE]
  trillo --livekit URL --token TOKEN [--key FRASE]
Opzioni: --dark (tema scuro)";

/// How to start the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Demo,
    Server { url: String, secret: String },
    Direct { url: String, token: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub mode: Mode,
    pub room: String,
    pub name: String,
    /// Passphrase for end-to-end encryption of the call (prototype mode).
    pub key: Option<String>,
    /// Ready frame key, from the chat's MLS group (calls started from a chat).
    pub call_key: Option<[u8; 32]>,
    /// Shown at the top of the call; the room name when absent.
    pub title: Option<String>,
    /// Start with the camera on.
    pub camera: bool,
    pub dark: bool,
}

impl Config {
    /// The key that encrypts the call's frames, if any.
    pub fn frame_key(&self) -> Option<Vec<u8>> {
        match (&self.call_key, &self.key) {
            (Some(k), _) => Some(k.to_vec()),
            (None, Some(passphrase)) => {
                Some(trillo_crypto::derive_call_key(passphrase.as_bytes(), &self.room).to_vec())
            }
            (None, None) => None,
        }
    }
}

impl Config {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> anyhow::Result<Self> {
        let mut server = None;
        let mut secret = std::env::var("TRILLO_TEAM_SECRET").ok();
        let mut livekit = None;
        let mut token = None;
        let mut room = "team".to_string();
        let mut name = None;
        let mut key = None;
        let mut dark = false;
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            let mut value = |what: &str| {
                it.next()
                    .with_context(|| format!("manca il valore di {what}"))
            };
            match arg.as_str() {
                "--server" => server = Some(value("--server")?),
                "--secret" => secret = Some(value("--secret")?),
                "--livekit" => livekit = Some(value("--livekit")?),
                "--token" => token = Some(value("--token")?),
                "--room" => room = value("--room")?,
                "--name" => name = Some(value("--name")?),
                "--key" => key = Some(value("--key")?),
                "--dark" => dark = true,
                "--demo" => {}
                "-h" | "--help" => bail!("Trillo, prototipo della videochiamata"),
                other => bail!("opzione sconosciuta: {other}"),
            }
        }
        let mode = match (server, livekit) {
            (Some(_), Some(_)) => bail!("usa --server oppure --livekit, non entrambi"),
            (Some(url), None) => Mode::Server {
                url: url.trim_end_matches('/').to_string(),
                secret: secret
                    .context("con --server serve anche --secret (o TRILLO_TEAM_SECRET)")?,
            },
            (None, Some(url)) => Mode::Direct {
                url,
                token: token.context("con --livekit serve anche --token")?,
            },
            (None, None) => Mode::Demo,
        };
        let name = name.unwrap_or_else(default_name);
        Ok(Self {
            mode,
            room,
            name,
            key,
            call_key: None,
            title: None,
            camera: true,
            dark,
        })
    }
}

pub fn default_name() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "Ospite".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> anyhow::Result<Config> {
        Config::from_args(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn no_arguments_means_demo() {
        assert_eq!(parse(&[]).unwrap().mode, Mode::Demo);
    }

    #[test]
    fn server_mode_needs_a_secret() {
        // SAFETY: tests in this module do not read this variable concurrently.
        unsafe { std::env::remove_var("TRILLO_TEAM_SECRET") };
        assert!(parse(&["--server", "http://x:8080"]).is_err());
        let c = parse(&[
            "--server",
            "http://x:8080/",
            "--secret",
            "s",
            "--name",
            "Luca",
            "--dark",
        ])
        .unwrap();
        assert_eq!(
            c.mode,
            Mode::Server {
                url: "http://x:8080".into(),
                secret: "s".into()
            }
        );
        assert_eq!(c.name, "Luca");
        assert!(c.dark);
    }

    #[test]
    fn unknown_option_is_an_error() {
        assert!(parse(&["--boh"]).is_err());
    }
}
