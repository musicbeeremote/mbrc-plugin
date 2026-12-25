//! Rust-canonical runtime settings, read from `core_settings.json` in the
//! storage directory handed to `mbrc_initialize`.
//!
//! The single source of truth for runtime config: the C# `Configure()` UI edits
//! this file and signals a reload, and there is no parallel C# settings store.
//!
//! Preferences only. What the updater has already *done* - when it last checked,
//! the cached ETag, a version the user skipped - is machine-written state and
//! lives in `update_state.json` (`mbrc_release::UpdateState`) instead. Mixing the
//! two would mean a save from the settings panel could quietly un-skip a release.

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The release channel the update check follows. The manifest's own `channel`
/// type, so the setting and the thing it is compared against cannot drift.
pub use mbrc_release::Channel as UpdateChannel;

fn default_port() -> u16 {
    3000
}

fn default_last_octet_max() -> u32 {
    254
}

/// Which clients may connect, mirroring the shipped plugin's three modes.
///
/// The server checks each inbound peer against the active mode (loopback is
/// always allowed). Serialized lowercase to match the panel/JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FilterMode {
    /// Allow every client (the default).
    #[default]
    All,
    /// Allow a contiguous last-octet range on one /24 (`base_ip` .. `.last_octet_max`).
    Range,
    /// Allow only the exact addresses in `allowed_addresses`.
    Specific,
}

/// How verbose the core's log is.
///
/// Serialized lowercase to match the settings JSON and the panel's select. The
/// host maps this to a tracing filter directive and pushes it via
/// `mbrc_set_log_level`; the core also reads it directly to gate its most
/// verbose per-item traces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Info and above (the default, "Normal" in the panel).
    #[default]
    Info,
    /// Adds the core's debug logs (frame trace, etc.).
    Debug,
    /// Everything, including per-item traces like per-cover build timing.
    Trace,
}

impl LogLevel {
    /// Whether the most verbose per-item traces (e.g. the per-cover cover-build
    /// timing) should emit. Reserved for `Trace` so `Debug` stays readable.
    pub fn is_trace(self) -> bool {
        matches!(self, LogLevel::Trace)
    }
}

/// Listens on every interface. Clients are phones elsewhere on the LAN.
fn default_bind_address() -> String {
    "0.0.0.0".to_string()
}

fn default_ping_interval_secs() -> u64 {
    15
}

fn default_unhandshaked_timeout_secs() -> u64 {
    60
}

fn default_max_conns_per_client() -> usize {
    20
}

fn default_max_conns_per_ip() -> usize {
    40
}

fn default_aux_idle_timeout_secs() -> u64 {
    300
}

fn default_tcp_keepalive_secs() -> u64 {
    45
}

/// On. The custom UDP responder already multicasts, so this adds a standard way
/// to be found rather than a new kind of chatter, and being findable is the
/// point of a remote-control plugin.
fn default_mdns_enabled() -> bool {
    true
}

/// On. A browser is the only client some platforms have, and the server rides
/// the port and firewall rule that are already open, so being on costs a user
/// with no browser client nothing but the sniff on the first four bytes.
fn default_web_enabled() -> bool {
    true
}

/// Off. Pairing is built and ready, but the web remote lives behind the same LAN
/// the JSON protocols already trust, and defaulting it on would lock out every
/// browser until the user found the panel.
fn default_web_auth_required() -> bool {
    false
}

/// On. V4/V5 clients cannot pair at all, so refusing them would cut off every shipped
/// app the moment a user, or the setup wizard on a Public network, turned pairing on.
fn default_allow_unpaired_legacy_clients() -> bool {
    true
}

/// Off. An automatic check is an unprompted outbound request to github.com, so
/// it is the user's call to make, not ours to assume. The panel's "Check now"
/// works whatever this says - never being able to ask would be the other way to
/// get this wrong.
fn default_update_check_enabled() -> bool {
    false
}

fn default_update_check_interval_hours() -> u64 {
    24
}

fn default_artist_images_budget_mb() -> u64 {
    crate::cover::artists::DEFAULT_BUDGET_MB
}

/// The disk budget for artist pictures the settings accept, in MiB.
pub const ARTIST_IMAGES_BUDGET_MB: std::ops::RangeInclusive<u64> = 10..=10_240;

/// `mb` moved into [`ARTIST_IMAGES_BUDGET_MB`], so a hand-edited file cannot
/// make every later settings write fail validation.
fn budget_in_range(mb: u64) -> u64 {
    mb.clamp(
        *ARTIST_IMAGES_BUDGET_MB.start(),
        *ARTIST_IMAGES_BUDGET_MB.end(),
    )
}

fn default_artist_image_source() -> bool {
    true
}

/// The core's runtime configuration. Every field has a default so a missing or
/// partial `core_settings.json` still yields a usable config.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    /// TCP port the command server listens on.
    pub port: u16,
    /// Local address the command server binds to.
    ///
    /// `0.0.0.0` in production, since the plugin exists to accept connections
    /// from phones. Tests bind loopback instead, which is not cosmetic: a
    /// `0.0.0.0` listener raises the Windows Firewall prompt per program path,
    /// and cargo re-hashes every test binary, so each rebuild left a stale rule.
    /// An unparseable value falls back rather than refusing to start.
    pub bind_address: String,
    /// The client-address filtering mode (`all` / `range` / `specific`).
    pub filter_mode: FilterMode,
    /// Range mode: the base IPv4 whose first three octets bound the /24; its
    /// last octet is the low end of the allowed range.
    pub base_ip: String,
    /// Range mode: the inclusive high end of the allowed last octet.
    pub last_octet_max: u32,
    /// Specific mode: the exact client addresses allowed to connect.
    pub allowed_addresses: Vec<String>,
    /// Whether the host adds a Windows firewall rule on save (host-facing
    /// preference; persisted here, acted on C#-side by launching mbrc-helper).
    pub update_firewall: bool,
    #[serde(default)]
    pub firewall_public: bool,
    /// How verbose the core log is (`info` / `debug` / `trace`).
    pub log_level: LogLevel,
    /// How often the server sends a keepalive `ping` to each broadcast
    /// subscriber (the main socket), in seconds. Auxiliary request/response
    /// sockets are never pinged (matching the shipped C# plugin).
    #[serde(default = "default_ping_interval_secs")]
    pub ping_interval_secs: u64,
    /// Close a connection that connected but never completed the handshake after
    /// this many seconds (HTTP `client_header_timeout`) - bounds sockets that
    /// negotiate nothing.
    #[serde(default = "default_unhandshaked_timeout_secs")]
    pub unhandshaked_timeout_secs: u64,
    /// Max concurrent connections a single `client_id` may hold; the newest over
    /// the cap is rejected. A leak backstop for grouped clients (Android v4).
    #[serde(default = "default_max_conns_per_client")]
    pub max_conns_per_client: usize,
    /// Max concurrent connections from a single source IP (loopback exempt). At
    /// the cap the least recently active non-subscriber from that IP is evicted
    /// to admit the newcomer, and only a peer with nothing evictable is refused.
    /// Bounds ungrouped clients (iOS, old Android) and, on a LAN, is effectively
    /// a per-device leak bound.
    #[serde(default = "default_max_conns_per_ip")]
    pub max_conns_per_ip: usize,
    /// How long a handshaked non-subscriber (`no_broadcast`) socket may sit idle
    /// before it is closed; `0` disables the reap. Broadcast subscribers are
    /// never reaped at any value. Shipped iOS clients open one of these per user
    /// action and never close it, so this drains the leak on a long session.
    /// Generous by design: a short window here is the regime that broke library
    /// syncs, and the per-IP eviction path is what actually bounds the leak.
    #[serde(default = "default_aux_idle_timeout_secs")]
    pub aux_idle_timeout_secs: u64,
    /// OS-level TCP keepalive idle time (seconds) set on each accepted socket so
    /// the kernel detects and drops dead half-open connections.
    #[serde(default = "default_tcp_keepalive_secs")]
    pub tcp_keepalive_secs: u64,
    /// Whether to advertise over mDNS / DNS-SD as well as the custom UDP
    /// responder. Additive: turning it off leaves every shipped client working,
    /// which is why it can be a preference at all.
    #[serde(default = "default_mdns_enabled")]
    pub mdns_enabled: bool,

    /// Whether the command port also serves the embedded web remote over
    /// HTTP/WebSocket. Off means nothing answers an HTTP request line; the JSON
    /// protocols are unaffected either way.
    #[serde(default = "default_web_enabled")]
    pub web_enabled: bool,

    /// Whether a client must pair before it can do anything: browsers and V6 sockets
    /// alike. Off admits every client that can reach the port.
    #[serde(default = "default_web_auth_required")]
    pub web_auth_required: bool,
    /// With pairing on, whether V4/V5 clients may still connect unpaired. They have
    /// no way to pair, so off refuses them outright.
    #[serde(default = "default_allow_unpaired_legacy_clients")]
    pub allow_unpaired_legacy_clients: bool,
    /// Whether Party Mode is on at startup. The panel switches it live; this is
    /// what that switch persists.
    #[serde(default)]
    pub party_mode_enabled: bool,
    /// Whether the core checks for plugin updates *on its own*. A check is a
    /// request to github.com, so it is opt-in: this defaults to off, and the
    /// panel's "Check now" runs regardless of it.
    #[serde(default = "default_update_check_enabled")]
    pub update_check_enabled: bool,
    /// Which release channel to follow: `stable`, or `testing` to also be
    /// offered pre-releases.
    #[serde(default)]
    pub update_channel: UpdateChannel,
    /// Hours between automatic checks. The panel's "Check now" ignores it.
    #[serde(default = "default_update_check_interval_hours")]
    pub update_check_interval_hours: u64,
    /// A proxy to use instead of the one Windows detects, as
    /// `http://host:port`. Empty means automatic detection, which is right
    /// almost everywhere; this is the escape hatch for the networks where WinHTTP
    /// guesses wrong and the user would otherwise have no recourse.
    #[serde(default)]
    pub proxy_override: String,
    /// The setup wizard version this install last finished or skipped. Below
    /// [`crate::setup::CURRENT_SETUP_VERSION`], the host opens the wizard.
    #[serde(default)]
    pub setup_version: u32,
    /// Whether the core downloads artist pictures (#116). Off by default: it
    /// has MusicBee download its thumbnails, and sends the names it has none of
    /// to MusicBrainz and Wikimedia.
    #[serde(default)]
    pub artist_images_enabled: bool,
    /// The disk the stored artist pictures may use before the fetcher stops,
    /// in MiB.
    #[serde(default = "default_artist_images_budget_mb")]
    pub artist_images_budget_mb: u64,
    /// Whether MusicBee is asked for its own artist thumbnail.
    #[serde(default = "default_artist_image_source")]
    pub artist_images_musicbee: bool,
    /// Whether the backdrops MusicBee cached in `InternalCache\ArtistBackdrops`
    /// are read from disk when it has no thumbnail.
    ///
    /// Off by default: MusicBee's backdrop lookup can match a different artist
    /// sharing part of the name, and nothing here checks it.
    #[serde(default)]
    pub artist_images_backdrops: bool,
    /// Whether the names no local source has a picture of are looked up on
    /// MusicBrainz and Wikimedia.
    #[serde(default = "default_artist_image_source")]
    pub artist_images_web: bool,
    /// The storage directory handed to `mbrc_initialize` (not read from JSON;
    /// set by [`Config::load`]). Roots the on-disk cover cache. Empty in unit
    /// tests that build a `Config` literal - the cover build is skipped then.
    #[serde(skip)]
    pub storage_path: String,
}

impl Config {
    /// A config for integration tests: defaults, but bound to loopback.
    ///
    /// Tests must not bind `0.0.0.0`: it prompts Windows Firewall per test
    /// binary, and cargo re-hashes those every rebuild, so each one leaves a
    /// stale rule. Loopback never prompts and the tests connect there anyway.
    /// It lives here so reaching for the obvious constructor is enough.
    pub fn for_test(port: u16) -> Self {
        Self {
            port,
            bind_address: "127.0.0.1".to_string(),
            ..Self::default()
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: default_port(),
            bind_address: default_bind_address(),
            filter_mode: FilterMode::default(),
            base_ip: String::new(),
            last_octet_max: default_last_octet_max(),
            allowed_addresses: Vec::new(),
            update_firewall: false,
            firewall_public: false,
            log_level: LogLevel::default(),
            ping_interval_secs: default_ping_interval_secs(),
            unhandshaked_timeout_secs: default_unhandshaked_timeout_secs(),
            max_conns_per_client: default_max_conns_per_client(),
            max_conns_per_ip: default_max_conns_per_ip(),
            aux_idle_timeout_secs: default_aux_idle_timeout_secs(),
            tcp_keepalive_secs: default_tcp_keepalive_secs(),
            mdns_enabled: default_mdns_enabled(),
            web_enabled: default_web_enabled(),
            web_auth_required: default_web_auth_required(),
            allow_unpaired_legacy_clients: default_allow_unpaired_legacy_clients(),
            party_mode_enabled: false,
            update_check_enabled: default_update_check_enabled(),
            update_channel: UpdateChannel::default(),
            update_check_interval_hours: default_update_check_interval_hours(),
            proxy_override: String::new(),
            setup_version: 0,
            artist_images_enabled: false,
            artist_images_budget_mb: default_artist_images_budget_mb(),
            artist_images_musicbee: true,
            artist_images_backdrops: false,
            artist_images_web: true,
            storage_path: String::new(),
        }
    }
}

/// The settings a running core applies as they change.
///
/// Every other field is read when networking starts, so a change to it needs a
/// restart. Listing the live ones rather than the restart ones means a new
/// setting is restarted for until someone makes it live.
const LIVE_FIELDS: &[&str] = &[
    "log_level",
    "update_firewall",
    "firewall_public",
    "party_mode_enabled",
    "setup_version",
    "artist_images_enabled",
    "artist_images_budget_mb",
    "artist_images_musicbee",
    "artist_images_backdrops",
    "artist_images_web",
];

impl Config {
    /// Whether `saved` differs from these settings, the ones networking started
    /// with, in a field that is read only when networking starts.
    pub fn needs_restart_for(&self, saved: &Config) -> bool {
        let (Ok(serde_json::Value::Object(running)), Ok(serde_json::Value::Object(saved))) =
            (serde_json::to_value(self), serde_json::to_value(saved))
        else {
            return true;
        };
        running.iter().any(|(key, value)| {
            !LIVE_FIELDS.contains(&key.as_str()) && saved.get(key) != Some(value)
        })
    }

    fn local_only_defaults() -> Self {
        Self {
            bind_address: Ipv4Addr::LOCALHOST.to_string(),
            filter_mode: FilterMode::Specific,
            allowed_addresses: vec![Ipv4Addr::LOCALHOST.to_string()],
            ..Self::default()
        }
    }

    fn parsed_bind_address(&self) -> Result<IpAddr, String> {
        self.bind_address
            .parse()
            .map_err(|_| "bind_address must be an IPv4 or IPv6 address".into())
    }

    pub(crate) fn listener_ip(&self) -> IpAddr {
        self.parsed_bind_address()
            .unwrap_or(Ipv4Addr::LOCALHOST.into())
    }

    pub fn load(storage_path: &str) -> Self {
        let path = Path::new(storage_path).join("core_settings.json");
        let mut config = match std::fs::read_to_string(&path) {
            Ok(contents) => {
                let mut config: Self = serde_json::from_str(&contents).unwrap_or_else(|e| {
                    let kept = path.with_extension("json.invalid");
                    let copied = std::fs::copy(&path, &kept).is_ok();
                    tracing::warn!(
                        error = %e,
                        kept = %kept.display(),
                        copied,
                        "core_settings.json is invalid; allowing loopback only"
                    );
                    Self::local_only_defaults()
                });
                if config.log_level == LogLevel::Info
                    && let Ok(v) = serde_json::from_str::<serde_json::Value>(&contents)
                    && v.get("log_level").is_none()
                    && v.get("debug").and_then(serde_json::Value::as_bool) == Some(true)
                {
                    config.log_level = LogLevel::Debug;
                }
                config
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                tracing::info!("no core_settings.json found; using default config");
                Self::default()
            }
            Err(error) => {
                tracing::error!(%error, "cannot read core_settings.json, allowing loopback only");
                Self::local_only_defaults()
            }
        };
        if let Err(error) = config.parsed_bind_address() {
            tracing::error!(%error, "invalid listener address in core_settings.json, binding to loopback only");
            config.bind_address = Ipv4Addr::LOCALHOST.to_string();
        }
        if let Err(error) = ClientFilter::try_from(&config) {
            tracing::error!(%error, "invalid client filter in core_settings.json, allowing loopback only");
        }
        config.artist_images_budget_mb = budget_in_range(config.artist_images_budget_mb);
        config.storage_path = storage_path.to_string();
        config
    }

    /// Rejects settings the core can't safely run with, so a typo in the panel
    /// can't persist a file that bricks the listener on the next init. Called by
    /// the write-settings FFI before anything is written to disk.
    pub fn validate(&self) -> Result<(), String> {
        if self.port == 0 {
            return Err("port must be between 1 and 65535".into());
        }
        self.parsed_bind_address()?;
        ClientFilter::try_from(self)?;
        if !ARTIST_IMAGES_BUDGET_MB.contains(&self.artist_images_budget_mb) {
            return Err(format!(
                "artist_images_budget_mb must be between {} and {}",
                ARTIST_IMAGES_BUDGET_MB.start(),
                ARTIST_IMAGES_BUDGET_MB.end()
            ));
        }
        Ok(())
    }
}

pub(crate) struct ClientFilter(Filter);

enum Filter {
    All,
    Range { net: [u8; 3], low: u8, high: u8 },
    Specific(Vec<Address>),
    LocalOnly,
}

enum Address {
    Exact(IpAddr),
    Subnet { network: u32, mask: u32 },
}

impl Address {
    fn parse(entry: &str) -> Option<Self> {
        let Some((network, prefix)) = entry.split_once('/') else {
            return entry.trim().parse().ok().map(Self::Exact);
        };
        let network = u32::from(network.trim().parse::<Ipv4Addr>().ok()?);
        let prefix = prefix.trim().parse::<u32>().ok()?;
        let mask = u32::MAX
            .checked_shl(32u32.checked_sub(prefix)?)
            .unwrap_or(0);
        Some(Self::Subnet {
            network: network & mask,
            mask,
        })
    }

    fn matches(&self, ip: IpAddr) -> bool {
        match self {
            Self::Exact(address) => *address == ip,
            Self::Subnet { network, mask } => {
                matches!(ip, IpAddr::V4(v4) if u32::from(v4) & mask == *network)
            }
        }
    }
}

impl TryFrom<&Config> for ClientFilter {
    type Error = String;

    fn try_from(config: &Config) -> Result<Self, Self::Error> {
        let high = u8::try_from(config.last_octet_max)
            .map_err(|_| "last_octet_max must be between 0 and 255")?;
        Ok(Self(match config.filter_mode {
            FilterMode::All => Filter::All,
            FilterMode::Range => {
                let base = config.base_ip.parse::<Ipv4Addr>().map_err(|_| {
                    format!(
                        "range mode requires a valid base IPv4 address (got '{}')",
                        config.base_ip
                    )
                })?;
                let [a, b, c, low] = base.octets();
                if low > high {
                    return Err("last_octet_max must be at least the last octet of base_ip".into());
                }
                Filter::Range {
                    net: [a, b, c],
                    low,
                    high,
                }
            }
            FilterMode::Specific => {
                if config.allowed_addresses.is_empty() {
                    return Err("specific mode requires at least one allowed address".into());
                }
                Filter::Specific(
                    config
                        .allowed_addresses
                        .iter()
                        .map(|entry| {
                            Address::parse(entry)
                                .ok_or_else(|| format!("invalid allowed address '{entry}'"))
                        })
                        .collect::<Result<_, _>>()?,
                )
            }
        }))
    }
}

impl ClientFilter {
    pub(crate) fn for_listener(config: &Config) -> Self {
        Self::try_from(config).unwrap_or(Self(Filter::LocalOnly))
    }

    pub(crate) fn allows(&self, ip: IpAddr) -> bool {
        if ip.is_loopback() {
            return true;
        }
        match &self.0 {
            Filter::All => true,
            Filter::LocalOnly => false,
            Filter::Specific(entries) => entries.iter().any(|entry| entry.matches(ip)),
            Filter::Range { net, low, high } => {
                let IpAddr::V4(ip) = ip else { return false };
                let [a, b, c, last] = ip.octets();
                [a, b, c] == *net && (*low..=*high).contains(&last)
            }
        }
    }
}

/// Writes `contents` beside `path`, flushes it to disk and renames it into
/// place, so a crash mid-write leaves the old file or the new one, never a torn one.
///
/// # Errors
/// The staged file could not be written, flushed or renamed.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let staged = path.with_extension("tmp");
    let mut file = std::fs::File::create(&staged)?;
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&staged, path)
}

/// One-time migration of the shipped plugin's `settings.xml` to the Rust-owned
/// `core_settings.json`.
///
/// Runs when the new file is absent but the legacy file is present in the same
/// storage dir (`mb_remote/`). Best-effort: any failure leaves the core to
/// start with defaults (logged, never fatal). Settings are Rust-owned, so the
/// core owns this migration too.
pub fn migrate_legacy_settings(storage_path: &str) {
    let dir = Path::new(storage_path);
    let new_path = dir.join("core_settings.json");
    if new_path.exists() {
        return; // already migrated / configured by the core
    }
    let Ok(xml) = std::fs::read_to_string(dir.join("settings.xml")) else {
        return; // no legacy settings to migrate
    };

    let config = config_from_legacy_xml(&xml);
    match serde_json::to_string_pretty(&config) {
        Ok(json) => match write_atomic(&new_path, json.as_bytes()) {
            Ok(()) => tracing::info!("migrated legacy settings.xml -> core_settings.json"),
            Err(e) => tracing::warn!(error = %e, "settings migration: write failed"),
        },
        Err(e) => tracing::warn!(error = %e, "settings migration: serialize failed"),
    }
}

/// Builds a [`Config`] from the flat legacy `<mbremote>` XML. Missing/unknown
/// nodes fall back to defaults. The legacy format is our own (flat, ASCII
/// values, no attributes or entities), so a targeted tag extractor suffices.
fn config_from_legacy_xml(xml: &str) -> Config {
    let mut config = Config::default();

    if let Some(port) = xml_tag(xml, "port").and_then(|v| v.parse::<u16>().ok()) {
        config.port = port;
    }
    config.filter_mode = match xml_tag(xml, "selection") {
        Some("Range") => FilterMode::Range,
        Some("Specific") => FilterMode::Specific,
        _ => FilterMode::All,
    };
    // `values` is selection-dependent: Range = "baseIp,lastOctet"; Specific =
    // "addr1,addr2,...," (trailing comma). All ignores it.
    if let Some(values) = xml_tag(xml, "values") {
        match config.filter_mode {
            FilterMode::Range => {
                let mut parts = values.split(',');
                if let Some(base) = parts.next() {
                    config.base_ip = base.trim().to_string();
                }
                if let Some(max) = parts.next().and_then(|v| v.trim().parse::<u32>().ok()) {
                    config.last_octet_max = max;
                }
            }
            FilterMode::Specific => {
                config.allowed_addresses = values
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
            }
            FilterMode::All => {}
        }
    }
    config.log_level = if xml_bool(xml, "logs_enabled") {
        LogLevel::Debug
    } else {
        LogLevel::Info
    };
    config.update_firewall = xml_bool(xml, "update_firewall");

    config
}

/// Inner text of the first `<tag>...</tag>` in a flat XML doc, trimmed.
fn xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim())
}

/// A legacy boolean node (`true`/`false`, case-insensitive per C# `bool.ToString`);
/// missing = false.
fn xml_bool(xml: &str, tag: &str) -> bool {
    xml_tag(xml, tag).is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_read_at_start_needs_a_restart_and_a_live_one_does_not() {
        let running = Config::default();
        let restart = [
            Config {
                port: 3001,
                ..Config::default()
            },
            Config {
                bind_address: "127.0.0.1".into(),
                ..Config::default()
            },
            Config {
                proxy_override: "http://proxy:8080".into(),
                ..Config::default()
            },
            Config {
                update_check_enabled: !running.update_check_enabled,
                ..Config::default()
            },
            Config {
                allowed_addresses: vec!["10.0.0.2".into()],
                ..Config::default()
            },
        ];
        for saved in &restart {
            assert!(running.needs_restart_for(saved), "{saved:?}");
        }
        let live = Config {
            log_level: LogLevel::Trace,
            party_mode_enabled: true,
            setup_version: 9,
            artist_images_web: !running.artist_images_web,
            ..Config::default()
        };
        assert!(!running.needs_restart_for(&live));
        assert!(!running.needs_restart_for(&Config::default()));
    }

    #[test]
    fn every_live_field_is_a_real_setting() {
        let serde_json::Value::Object(fields) = serde_json::to_value(Config::default()).unwrap()
        else {
            panic!("settings serialize as an object");
        };
        for field in LIVE_FIELDS {
            assert!(fields.contains_key(*field), "{field}");
        }
    }

    #[test]
    fn empty_json_yields_defaults() {
        let c: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c.port, 3000);
        assert!(c.allowed_addresses.is_empty());
        assert_eq!(c.log_level, LogLevel::Info);
    }

    #[test]
    fn partial_json_overrides_only_present_fields() {
        let c: Config = serde_json::from_str(r#"{"port":5000,"log_level":"trace"}"#).unwrap();
        assert_eq!(c.port, 5000);
        assert_eq!(c.log_level, LogLevel::Trace);
        assert!(c.log_level.is_trace());
        assert!(c.allowed_addresses.is_empty());
    }

    #[test]
    fn legacy_debug_bool_migrates_to_debug_level() {
        // An old file with `debug:true` and no `log_level`: load() maps it to
        // Debug, and the loaded config no longer carries the legacy key.
        let dir = crate::test_dir::TestDir::new("cfg-legacy-debug");
        std::fs::write(
            dir.join("core_settings.json"),
            r#"{"port":3000,"debug":true}"#,
        )
        .unwrap();
        let c = Config::load(dir.to_str().unwrap());
        assert_eq!(c.log_level, LogLevel::Debug);
        // An explicit log_level always wins over a stray legacy debug.
        std::fs::write(
            dir.join("core_settings.json"),
            r#"{"debug":true,"log_level":"info"}"#,
        )
        .unwrap();
        assert_eq!(
            Config::load(dir.to_str().unwrap()).log_level,
            LogLevel::Info
        );
    }

    #[test]
    fn an_invalid_file_is_kept_aside_before_defaults_are_used() {
        let dir = crate::test_dir::TestDir::new("cfg-invalid-kept");
        let broken = r#"{"port":4567,"bind_address":"#;
        std::fs::write(dir.join("core_settings.json"), broken).unwrap();

        let c = Config::load(dir.to_str().unwrap());
        assert_eq!(c.port, Config::default().port);
        assert!(c.listener_ip().is_loopback());
        assert!(!ClientFilter::for_listener(&c).allows(ip("10.0.0.1")));
        assert_eq!(
            std::fs::read_to_string(dir.join("core_settings.json.invalid")).unwrap(),
            broken
        );
    }

    #[test]
    fn an_atomic_write_replaces_the_file_and_leaves_nothing_staged() {
        let dir = crate::test_dir::TestDir::new("cfg-atomic");
        let path = dir.join("core_settings.json");
        std::fs::write(&path, "old").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(!dir.join("core_settings.tmp").exists());
    }

    #[test]
    fn a_file_with_the_retired_search_source_still_loads() {
        let dir = crate::test_dir::TestDir::new("cfg-retired-search-source");
        std::fs::write(
            dir.join("core_settings.json"),
            r#"{"port":3456,"search_source":2,"log_level":"debug"}"#,
        )
        .unwrap();
        let c = Config::load(dir.to_str().unwrap());
        assert_eq!(c.port, 3456);
        assert_eq!(c.log_level, LogLevel::Debug);
        let saved = serde_json::to_value(&c).unwrap();
        assert!(saved.get("search_source").is_none());
    }

    #[test]
    fn a_file_from_before_the_source_switches_keeps_its_sources_and_leaves_backdrops_off() {
        let c: Config = serde_json::from_str(r#"{"artist_images_enabled":true}"#).unwrap();
        assert!(c.artist_images_musicbee && c.artist_images_web);
        assert!(!c.artist_images_backdrops);
        assert!(!Config::default().artist_images_backdrops);
        assert_eq!(c.artist_images_budget_mb, 100);
    }

    #[test]
    fn the_artist_picture_budget_is_bounded() {
        let with = |mb| Config {
            artist_images_budget_mb: mb,
            ..Config::default()
        };
        assert!(with(10).validate().is_ok());
        assert!(with(10_240).validate().is_ok());
        assert!(with(0).validate().is_err());
        assert!(with(10_241).validate().is_err());
    }

    #[test]
    fn a_saved_budget_out_of_range_loads_clamped_so_later_writes_validate() {
        let dir = crate::test_dir::TestDir::new("cfg-budget-clamp");
        let load = |mb: u64| {
            std::fs::write(
                dir.join("core_settings.json"),
                format!(r#"{{"artist_images_budget_mb":{mb}}}"#),
            )
            .unwrap();
            Config::load(dir.to_str().unwrap())
        };
        assert_eq!(load(5).artist_images_budget_mb, 10);
        assert_eq!(load(50_000).artist_images_budget_mb, 10_240);
        assert!(load(0).validate().is_ok());
    }

    #[test]
    fn missing_file_falls_back_to_defaults() {
        let c = Config::load("/no/such/dir/definitely/missing");
        assert_eq!(c.port, 3000);
    }

    #[test]
    fn invalid_bind_addresses_fail_validation_and_never_expand_listener_scope() {
        for address in [
            "",
            "localhost",
            "192.168.1.3:3000",
            "10.0.0.256",
            " 0.0.0.0",
        ] {
            let config = Config {
                bind_address: address.into(),
                ..Config::default()
            };
            assert!(config.validate().unwrap_err().contains("bind_address"));
            assert_eq!(config.listener_ip(), ip("127.0.0.1"));
        }
    }

    #[test]
    fn a_bad_saved_bind_address_preserves_other_settings_and_the_original_file() {
        let dir = crate::test_dir::TestDir::new("listener-address");
        let path = dir.join("core_settings.json");
        let original = r#"{"port":4567,"bind_address":"bad"}"#;
        std::fs::write(&path, original).unwrap();
        let config = Config::load(dir.to_str().unwrap());
        assert_eq!(config.port, 4567);
        assert!(config.listener_ip().is_loopback());
        assert!(config.validate().is_ok());
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn explicit_addresses_and_the_default_listener_keep_their_scope() {
        assert_eq!(Config::default().listener_ip(), ip("0.0.0.0"));
        for address in ["0.0.0.0", "10.0.0.2", "::1", "::", "2001:db8::1"] {
            let config = Config {
                bind_address: address.into(),
                ..Config::default()
            };
            config.validate().unwrap();
            assert_eq!(config.listener_ip(), ip(address));
        }
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn invalid_saved_filters_reject_writes_and_restrict_the_listener_to_loopback() {
        let dir = crate::test_dir::TestDir::new("invalid-client-filter");
        for json in [
            r#"{"filter_mode":"range","base_ip":"10.0.0.9","last_octet_max":8}"#,
            r#"{"filter_mode":"specific","allowed_addresses":[]}"#,
            r#"{"filter_mode":"specific","allowed_addresses":["10.0.0.1","bad"]}"#,
        ] {
            std::fs::write(dir.join("core_settings.json"), json).unwrap();
            let config = Config::load(dir.to_str().unwrap());
            assert!(config.validate().is_err());
            let filter = ClientFilter::for_listener(&config);
            assert!(!filter.allows(ip("10.0.0.1")));
            assert!(filter.allows(ip("::1")));
        }
    }

    #[test]
    fn loopback_is_always_allowed_regardless_of_mode() {
        let c = Config {
            filter_mode: FilterMode::Specific,
            allowed_addresses: vec![],
            ..Config::default()
        };
        let filter = ClientFilter::for_listener(&c);
        assert!(filter.allows(ip("127.0.0.1")));
        assert!(filter.allows(ip("::1")));
    }

    #[test]
    fn all_mode_allows_everyone() {
        let c = Config::default();
        let filter = ClientFilter::for_listener(&c);
        assert!(filter.allows(ip("10.1.2.3")));
    }

    #[test]
    fn specific_mode_matches_exact_addresses() {
        let c = Config {
            filter_mode: FilterMode::Specific,
            allowed_addresses: vec!["192.168.1.50".into(), "192.168.1.51".into()],
            ..Config::default()
        };
        let filter = ClientFilter::for_listener(&c);
        assert!(filter.allows(ip("192.168.1.50")));
        assert!(!filter.allows(ip("192.168.1.52")));
    }

    #[test]
    fn specific_mode_matches_cidr_entries() {
        // The allow-list mixes an exact IP and two subnets.
        let c = Config {
            filter_mode: FilterMode::Specific,
            allowed_addresses: vec![
                "10.0.0.5".into(),
                "192.168.1.0/24".into(),
                "172.16.0.0/16".into(),
            ],
            ..Config::default()
        };
        let filter = ClientFilter::for_listener(&c);
        assert!(filter.allows(ip("10.0.0.5")));
        assert!(filter.allows(ip("192.168.1.200")));
        assert!(!filter.allows(ip("192.168.2.1")));
        assert!(filter.allows(ip("172.16.99.99")));
        assert!(!filter.allows(ip("172.17.0.1")));
        assert!(!filter.allows(ip("10.0.0.6")));
    }

    #[test]
    fn cidr_prefix_boundaries_and_ipv6_addresses_are_distinct() {
        let c = Config {
            filter_mode: FilterMode::Specific,
            allowed_addresses: vec!["10.0.0.1/32".into(), "2001:db8::1".into()],
            ..Config::default()
        };
        let filter = ClientFilter::try_from(&c).unwrap();
        assert!(filter.allows(ip("10.0.0.1")));
        assert!(!filter.allows(ip("10.0.0.2")));
        assert!(filter.allows(ip("2001:db8::1")));
        let all_v4 = Address::parse("0.0.0.0/0").unwrap();
        assert!(all_v4.matches(ip("10.0.0.2")));
        assert!(!all_v4.matches(ip("2001:db8::1")));
    }

    #[test]
    fn cidr_rejects_bad_prefix_and_non_ipv4() {
        let c = Config {
            filter_mode: FilterMode::Specific,
            allowed_addresses: vec!["192.168.1.0/33".into(), "192.168.1.0/notanum".into()],
            ..Config::default()
        };
        let filter = ClientFilter::for_listener(&c);
        assert!(!filter.allows(ip("192.168.1.5")));
    }

    #[test]
    fn range_mode_matches_csharp_semantics() {
        // Allow 192.168.1.10 .. 192.168.1.100 (first 3 octets fixed).
        let c = Config {
            filter_mode: FilterMode::Range,
            base_ip: "192.168.1.10".into(),
            last_octet_max: 100,
            ..Config::default()
        };
        let filter = ClientFilter::for_listener(&c);
        assert!(!filter.allows(ip("192.168.1.9")));
        assert!(filter.allows(ip("192.168.1.10")));
        assert!(filter.allows(ip("192.168.1.100")));
        assert!(!filter.allows(ip("192.168.1.101")));
        assert!(!filter.allows(ip("192.168.2.50")));
    }

    #[test]
    fn range_mode_denies_non_ipv4_and_bad_base() {
        let c = Config {
            filter_mode: FilterMode::Range,
            base_ip: "not-an-ip".into(),
            last_octet_max: 254,
            ..Config::default()
        };
        let filter = ClientFilter::for_listener(&c);
        assert!(!filter.allows(ip("192.168.1.5")));
    }

    #[test]
    fn legacy_xml_migrates_to_config() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<mbremote>
  <port>3456</port>
  <selection>Specific</selection>
  <values>192.168.1.10,192.168.1.11,</values>
  <source>2</source>
  <logs_enabled>True</logs_enabled>
  <update_firewall>True</update_firewall>
  <lastrunversion>1.4.1.0</lastrunversion>
</mbremote>"#;
        let c = config_from_legacy_xml(xml);
        assert_eq!(c.port, 3456);
        assert_eq!(c.filter_mode, FilterMode::Specific);
        assert_eq!(c.allowed_addresses, vec!["192.168.1.10", "192.168.1.11"]);
        assert_eq!(c.log_level, LogLevel::Debug);
        assert!(c.update_firewall);
    }

    #[test]
    fn legacy_xml_range_selection_parses_base_and_octet() {
        let xml =
            "<mbremote><selection>Range</selection><values>192.168.1.5,120</values></mbremote>";
        let c = config_from_legacy_xml(xml);
        assert_eq!(c.filter_mode, FilterMode::Range);
        assert_eq!(c.base_ip, "192.168.1.5");
        assert_eq!(c.last_octet_max, 120);
    }

    #[test]
    fn update_settings_default_and_round_trip() {
        // Defaults: automatic checking OFF (opt-in), stable, daily, no proxy
        // override.
        let c = Config::default();
        assert!(!c.update_check_enabled);
        assert_eq!(c.update_channel, UpdateChannel::Stable);
        assert_eq!(c.update_check_interval_hours, 24);
        assert!(c.proxy_override.is_empty());

        // Non-default values throughout, so the round-trip proves the fields are
        // carried rather than re-defaulted.
        let json = serde_json::to_string(&Config {
            update_check_enabled: true,
            update_channel: UpdateChannel::Testing,
            update_check_interval_hours: 6,
            proxy_override: "http://proxy.local:8080".into(),
            ..Config::default()
        })
        .unwrap();
        assert!(json.contains("\"update_channel\":\"testing\""), "{json}");

        let back: Config = serde_json::from_str(&json).unwrap();
        assert!(back.update_check_enabled);
        assert_eq!(back.update_channel, UpdateChannel::Testing);
        assert_eq!(back.update_check_interval_hours, 6);
        assert_eq!(back.proxy_override, "http://proxy.local:8080");

        // Nothing the updater writes for itself belongs in here; that state
        // lives in update_state.json.
        assert!(!json.contains("last_check"), "{json}");
        assert!(!json.contains("skipped_version"), "{json}");
        assert!(!json.contains("etag"), "{json}");
    }

    #[test]
    fn an_older_settings_file_gains_the_update_defaults() {
        // An upgrade is not consent: a file written before these fields existed
        // must not start checking for updates on its own.
        let c: Config = serde_json::from_str(r#"{"port":3000}"#).unwrap();
        assert!(!c.update_check_enabled);
        assert_eq!(c.update_channel, UpdateChannel::Stable);
    }

    #[test]
    fn config_serializes_new_fields() {
        let json = serde_json::to_string(&Config::default()).unwrap();
        assert!(json.contains("\"filter_mode\":\"all\""));
        assert!(json.contains("\"last_octet_max\":254"));
        assert!(json.contains("\"log_level\":\"info\""));
        // storage_path is skipped (not part of the on-disk settings), and the
        // legacy debug bool is never written back.
        assert!(!json.contains("storage_path"));
        assert!(!json.contains("debug"));
    }
}
