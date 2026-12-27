use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use crate::relays::{Place, parse_places};

/// Coord server data root — separate from the Makepad app (`com.ghalbol`).
/// Keep `com.ghalbol.coord` / `ghalbol_server`: existing installs already use these paths.
pub const DATA_NAMESPACE: &str = "com.ghalbol.coord";

/// Subdirectory under the app data root for coordination server files.
pub const SERVER_DATA_DIR: &str = "ghalbol_server";

const DB_FILE_NAME: &str = "coord.db";

/// `~/.local/share/com.ghalbol.coord/ghalbol_coord/coord.db` on Linux.
pub fn default_database_path() -> PathBuf {
    let mut base = directories::ProjectDirs::from_path(PathBuf::from(DATA_NAMESPACE))
        .map(|d| d.data_local_dir().to_path_buf())
        .unwrap_or_else(fallback_data_root);
    base.push(SERVER_DATA_DIR);
    base.push(DB_FILE_NAME);
    base
}

fn fallback_data_root() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join(".local/share")
        .join(DATA_NAMESPACE)
}

/// Runtime configuration for [`crate::AppState`].
#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub listen: SocketAddr,
    pub database_path: PathBuf,
    /// How long a registration challenge stays valid.
    pub challenge_ttl: Duration,
    /// Peer records older than this (by last heartbeat) are offline / purged.
    pub presence_ttl: Duration,
    /// Background purge interval.
    pub purge_interval: Duration,
    /// Public HTTPS base for bridge connect URLs (e.g. `https://coord.ghalbol.com`).
    pub public_base_url: String,
    /// Refuse presence and bridge-offer requests without a session ([`crate::session`]).
    pub require_session: bool,
    /// UDP ports of the address service ([`crate::addr`]); empty turns it off. The first one also
    /// carries bridged media ([`crate::relay`]).
    pub addr_ports: Vec<u16>,
    /// Other servers that carry bridged calls ([`crate::relays`]), and the secret shared with them.
    pub relays: Vec<Place>,
    pub relay_secret: Option<String>,
    /// Set on such a server: the main server. It then only carries bridges.
    pub relay_of: Option<String>,
    /// Bytes per month that the machine may send and receive ([`crate::traffic`]); 0: no limit.
    pub month_bytes: u64,
    /// What may be paid for beyond that.
    pub extra_bytes: u64,
    /// Network interface to count; `None`: the one of the default route.
    pub net_interface: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen: "0.0.0.0:8765".parse().expect("valid default listen"),
            database_path: default_database_path(),
            challenge_ttl: Duration::from_secs(120),
            presence_ttl: Duration::from_secs(90),
            purge_interval: Duration::from_secs(30),
            public_base_url: "https://coord.ghalbol.com".to_string(),
            require_session: true,
            addr_ports: vec![3478, 3479],
            relays: Vec::new(),
            relay_secret: None,
            relay_of: None,
            month_bytes: 0,
            extra_bytes: 0,
            net_interface: None,
        }
    }
}

impl ServerConfig {
    pub fn relay_udp_port(&self) -> Option<u16> {
        self.addr_ports.first().copied()
    }

    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(s) = std::env::var("GHALBOL_COORD_LISTEN")
            .or_else(|_| std::env::var("GHALBOL_SERVER_LISTEN"))
        {
            if let Ok(addr) = s.parse() {
                cfg.listen = addr;
            } else {
                tracing::warn!(listen = %s, "GHALBOL_COORD_LISTEN invalid; using default");
            }
        }
        if let Ok(s) =
            std::env::var("GHALBOL_COORD_DB").or_else(|_| std::env::var("GHALBOL_SERVER_DB"))
        {
            let t = s.trim();
            if !t.is_empty() {
                let p = PathBuf::from(t);
                cfg.database_path = if p.extension().is_some() || t.ends_with(".db") {
                    p
                } else {
                    // Directory override → place `coord.db` inside (e.g. …/ghalbol_coord).
                    p.join(DB_FILE_NAME)
                };
            }
        }
        if let Ok(s) = std::env::var("GHALBOL_COORD_CHALLENGE_TTL_SECS")
            .or_else(|_| std::env::var("GHALBOL_SERVER_CHALLENGE_TTL_SECS"))
        {
            if let Ok(secs) = s.parse::<u64>() {
                cfg.challenge_ttl = Duration::from_secs(secs);
            }
        }
        if let Ok(s) = std::env::var("GHALBOL_COORD_PRESENCE_TTL_SECS")
            .or_else(|_| std::env::var("GHALBOL_SERVER_PRESENCE_TTL_SECS"))
        {
            if let Ok(secs) = s.parse::<u64>() {
                cfg.presence_ttl = Duration::from_secs(secs);
            }
        }
        if let Ok(s) = std::env::var("GHALBOL_COORD_PURGE_INTERVAL_SECS")
            .or_else(|_| std::env::var("GHALBOL_SERVER_PURGE_INTERVAL_SECS"))
        {
            if let Ok(secs) = s.parse::<u64>() {
                cfg.purge_interval = Duration::from_secs(secs.max(5));
            }
        }
        if let Ok(s) = std::env::var("GHALBOL_COORD_PUBLIC_URL")
            .or_else(|_| std::env::var("GHALBOL_COORD_BASE_URL"))
        {
            let t = s.trim().trim_end_matches('/');
            if !t.is_empty() {
                cfg.public_base_url = t.to_string();
            }
        }
        if let Ok(s) = std::env::var("GHALBOL_COORD_ADDR_PORTS") {
            match parse_ports(&s) {
                Some(ports) => cfg.addr_ports = ports,
                None => tracing::warn!(ports = %s, "GHALBOL_COORD_ADDR_PORTS invalid; using default"),
            }
        }
        if let Ok(s) = std::env::var("GHALBOL_COORD_REQUIRE_SESSION") {
            cfg.require_session = s.trim() != "0";
        }
        let text = |key: &str| {
            std::env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
        };
        cfg.relays = text("GHALBOL_COORD_RELAYS").map(|s| parse_places(&s)).unwrap_or_default();
        cfg.relay_secret = text("GHALBOL_COORD_RELAY_SECRET");
        cfg.relay_of = text("GHALBOL_COORD_RELAY_OF");
        cfg.net_interface = text("GHALBOL_COORD_NET_INTERFACE");
        for (key, bytes) in [
            ("GHALBOL_COORD_MONTH_GB", &mut cfg.month_bytes),
            ("GHALBOL_COORD_EXTRA_GB", &mut cfg.extra_bytes),
        ] {
            match text(key).map(|s| s.parse::<u64>()) {
                Some(Ok(gb)) => *bytes = gb.saturating_mul(1_000_000_000),
                Some(Err(_)) => tracing::warn!("{key} invalid; ignored"),
                None => {}
            }
        }
        cfg
    }
}

/// `3478,3479`; an empty value means none.
fn parse_ports(s: &str) -> Option<Vec<u16>> {
    s.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().ok().filter(|p| *p != 0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::parse_ports;

    #[test]
    fn address_ports_are_read_from_the_environment() {
        assert_eq!(parse_ports("3478, 3479"), Some(vec![3478, 3479]));
        assert_eq!(parse_ports(""), Some(vec![]));
        assert_eq!(parse_ports("0"), None);
        assert_eq!(parse_ports("x"), None);
    }
}
