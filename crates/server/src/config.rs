use std::{net::SocketAddr, path::PathBuf, str::FromStr, time::Duration};

use anyhow::Context;
use clap::Parser;
use url::{Host, Url};

use crate::{ai, services};

#[derive(Parser)]
#[command(version, about)]
pub struct Config {
    /// Address and port to listen on
    #[arg(long, env = "PIGGY_LISTEN", default_value = "127.0.0.1:4747")]
    pub listen: SocketAddr,

    /// Directory for the database and the uploaded files [default: ~/.piggy]
    #[arg(long, env = "PIGGY_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Address you open in the browser: https, or http on localhost [default: http://localhost:<port>]
    #[arg(long, env = "PIGGY_PUBLIC_URL")]
    pub public_url: Option<PublicUrl>,

    /// For tests with a fake Buffer
    #[arg(
        long,
        env = "PIGGY_BUFFER_API",
        default_value = "https://api.buffer.com",
        hide = true
    )]
    buffer_api: Url,

    /// For tests with a fake Buffer
    #[arg(
        long,
        env = "PIGGY_BUFFER_UPLOADS",
        default_value = "https://uploads.buffer.com",
        hide = true
    )]
    buffer_uploads: Url,

    /// For tests with a fake Bluesky
    #[arg(
        long,
        env = "PIGGY_BLUESKY_API",
        default_value = "https://public.api.bsky.app",
        hide = true
    )]
    bluesky_api: Url,

    /// For tests with a fake Bluesky
    #[arg(
        long,
        env = "PIGGY_BLUESKY_DIRECTORY",
        default_value = "https://plc.directory",
        hide = true
    )]
    bluesky_directory: Url,

    /// For tests with a fake Bluesky
    #[arg(
        long,
        env = "PIGGY_BLUESKY_VIDEO",
        default_value = "https://video.bsky.app",
        hide = true
    )]
    bluesky_video: Url,

    /// For tests with a fake Telegram
    #[arg(
        long,
        env = "PIGGY_TELEGRAM_API",
        default_value = "https://api.telegram.org",
        hide = true
    )]
    telegram_api: Url,

    /// For tests with a fake Discord
    #[arg(
        long,
        env = "PIGGY_DISCORD_API",
        default_value = "https://discord.com/api/v10",
        hide = true
    )]
    discord_api: Url,

    /// For tests with a fake Dev.to
    #[arg(
        long,
        env = "PIGGY_DEVTO_API",
        default_value = "https://dev.to",
        hide = true
    )]
    devto_api: Url,

    #[command(flatten)]
    pub ai: ai::Options,
}

impl Config {
    pub fn services(&self) -> services::Options {
        services::Options {
            buffer_api: self.buffer_api.clone(),
            buffer_uploads: self.buffer_uploads.clone(),
            bluesky_api: self.bluesky_api.clone(),
            bluesky_directory: self.bluesky_directory.clone(),
            bluesky_video: self.bluesky_video.clone(),
            telegram_api: self.telegram_api.clone(),
            discord_api: self.discord_api.clone(),
            devto_api: self.devto_api.clone(),
            answer_timeout: Duration::from_secs(90),
            login_answer_timeout: Duration::from_secs(20),
            // The web app waits 90 seconds. Postiz needs a request for each channel.
            login_timeout: Duration::from_secs(75),
            upload_part: 48 * 1024 * 1024,
            upload_retry: Duration::from_secs(3),
            // It takes one in a second.
            devto_pause: Duration::from_millis(1_100),
            lookup_delay: 30,
            retry_delay: 60,
            message_pause: Duration::from_secs(1),
            notice_delay: Duration::from_secs(3),
        }
    }

    pub fn data_dir(&self) -> anyhow::Result<PathBuf> {
        if let Some(data_dir) = &self.data_dir {
            return Ok(data_dir.clone());
        }
        let home = std::env::home_dir().context("no home directory found, set --data-dir")?;
        Ok(home.join(".piggy"))
    }
}

/// The origin at which browsers reach Piggy, written the way they send it in the `Origin` header.
#[derive(Clone, Debug, PartialEq)]
pub struct PublicUrl(String);

impl PublicUrl {
    pub fn localhost(port: u16) -> Self {
        format!("http://localhost:{port}")
            .parse()
            .expect("the URL is valid")
    }

    pub fn origin(&self) -> &str {
        &self.0
    }

    pub fn is_https(&self) -> bool {
        self.0.starts_with("https:")
    }
}

/// Whether nobody on the way can read what goes to this address: it uses https, or it is on this computer.
pub fn is_secure(url: &Url) -> bool {
    let is_loopback = match url.host() {
        Some(Host::Domain(domain)) => domain == "localhost" || domain.ends_with(".localhost"),
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    };
    url.scheme() == "https" || (url.scheme() == "http" && is_loopback)
}

impl FromStr for PublicUrl {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let url = Url::parse(value).map_err(|error| error.to_string())?;
        if !is_secure(&url) {
            return Err("it must start with https://, or with http:// on localhost".into());
        }
        let origin = url.origin().ascii_serialization();
        if url.as_str() != format!("{origin}/") {
            return Err("it must not have a user name, path, query or fragment".into());
        }
        Ok(Self(origin))
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, FromArgMatches};

    use super::*;

    #[test]
    fn public_url_becomes_the_origin_that_browsers_send() {
        for (value, origin) in [
            (
                "https://Piggy.Example.com:443/",
                "https://piggy.example.com",
            ),
            ("https://example.com:8443", "https://example.com:8443"),
            ("http://localhost:4747", "http://localhost:4747"),
            ("http://127.0.0.1", "http://127.0.0.1"),
            ("http://[::1]:80", "http://[::1]"),
        ] {
            assert_eq!(value.parse(), Ok(PublicUrl(origin.into())), "{value}");
        }
    }

    #[test]
    fn unsafe_or_ambiguous_public_urls_are_rejected() {
        for value in [
            "",
            "example.com",
            "http://example.com",
            "http://192.168.1.10:4747",
            "http://localhost.example.com",
            "ftp://localhost",
            "https://example.com/piggy",
            "https://example.com/?a",
            "https://user@example.com",
        ] {
            assert!(value.parse::<PublicUrl>().is_err(), "{value}");
        }
    }

    #[test]
    fn default_public_url_leaves_out_the_default_port() {
        assert_eq!(PublicUrl::localhost(4747).origin(), "http://localhost:4747");
        assert_eq!(PublicUrl::localhost(80).origin(), "http://localhost");
    }

    #[test]
    fn options_have_defaults() {
        // Without the PIGGY_* variables, which may be set where the tests run.
        let command = Config::command().mut_args(|arg| arg.env(None));
        let config = Config::from_arg_matches(&command.get_matches_from(["piggy"])).unwrap();
        assert_eq!(config.listen, "127.0.0.1:4747".parse().unwrap());
        assert!(config.data_dir().unwrap().ends_with(".piggy"));
        assert_eq!(config.public_url, None);
    }
}
