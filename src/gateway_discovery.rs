//! Finding gateways on the private network, so a second machine can be paired without typing
//! an address (ADR 0004).
//!
//! A scan asks every candidate address for `GET /v1/discover` on the gateway port. Candidates
//! are the `/24` around each private address of this machine and, when the Tailscale CLI is
//! installed, the peers it lists. Only private and tailnet addresses are ever probed.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::Value;

use crate::gateway::{DiscoverInfo, DISCOVER_APP};

/// Most addresses one scan probes.
pub const MAX_SCAN_HOSTS: usize = 1024;
/// Probes running at the same time.
const SCAN_CONCURRENCY: usize = 64;
/// Longest wait for one address to accept the connection.
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_millis(700);
/// Longest wait for one address to answer.
const PROBE_TIMEOUT: Duration = Duration::from_millis(1800);
/// Longest wait for the Tailscale CLI.
const TAILSCALE_TIMEOUT: Duration = Duration::from_secs(3);

/// A gateway that answered a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundGateway {
    /// Base URL to pair with, `http://ip:port`.
    pub url: String,
    /// Name of the gateway machine, as it reports it.
    pub name: String,
    /// Whether a pairing code is waiting on that machine.
    pub is_pairing: bool,
}

/// A gateway base URL from what the user typed: `192.168.1.10`, `192.168.1.10:17900` or a
/// full `http(s)://` URL. A missing port becomes the gateway port (443 for `https`).
/// Returns `None` for anything else, including URLs that carry credentials.
pub fn normalize_gateway_url(input: &str) -> Option<String> {
    let raw = input.trim().trim_end_matches('/');
    if raw.is_empty() || raw.chars().any(char::is_whitespace) {
        return None;
    }
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    let url = reqwest::Url::parse(&with_scheme).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str().filter(|h| !h.is_empty())?;
    let default_port = if url.scheme() == "https" {
        443
    } else {
        crate::gateway::DEFAULT_GATEWAY_PORT
    };
    Some(format!(
        "{}://{host}:{}",
        url.scheme(),
        url.port().unwrap_or(default_port)
    ))
}

/// Whether a scan may probe `ip`: private LAN ranges and the tailnet range `100.64.0.0/10`.
pub fn is_scannable(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private() || (o[0] == 100 && (o[1] & 0xc0) == 64)
}

/// Private and tailnet IPv4 addresses of this machine, sorted.
///
/// Best effort without OS-specific calls: the addresses the machine's own name resolves to
/// (all adapters on Windows) plus the source address of the default route.
pub fn local_ipv4_addrs() -> Vec<Ipv4Addr> {
    let mut found = BTreeSet::new();
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    if !host.trim().is_empty() {
        if let Ok(addrs) = (host.trim(), 0u16).to_socket_addrs() {
            for addr in addrs {
                if let IpAddr::V4(v4) = addr.ip() {
                    found.insert(v4);
                }
            }
        }
    }
    // Connecting a UDP socket sends nothing; it only asks the OS which source address the
    // route to that destination would use.
    for target in ["192.168.255.254:9", "10.255.255.254:9", "100.100.100.100:9"] {
        let via_route = UdpSocket::bind("0.0.0.0:0").and_then(|socket| {
            socket.connect(target)?;
            socket.local_addr()
        });
        if let Ok(std::net::SocketAddr::V4(local)) = via_route {
            found.insert(*local.ip());
        }
    }
    found.into_iter().filter(|ip| is_scannable(*ip)).collect()
}

/// Addresses to probe for the local addresses `local`: every host of each `/24`, without
/// duplicates, [`MAX_SCAN_HOSTS`] at most. Addresses outside the private ranges add nothing.
pub fn subnet_hosts(local: &[Ipv4Addr]) -> Vec<Ipv4Addr> {
    let mut hosts = Vec::new();
    let mut seen = BTreeSet::new();
    for ip in local.iter().filter(|ip| is_scannable(**ip)) {
        let [a, b, c, _] = ip.octets();
        if !seen.insert([a, b, c]) {
            continue;
        }
        for last in 1..=254u8 {
            if hosts.len() >= MAX_SCAN_HOSTS {
                return hosts;
            }
            hosts.push(Ipv4Addr::new(a, b, c, last));
        }
    }
    hosts
}

/// Distinct `/24` subnet labels (e.g. `192.168.1.0/24`) covered by `local`.
pub fn subnet_labels(local: &[Ipv4Addr]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for ip in local.iter().filter(|ip| is_scannable(**ip)) {
        let [a, b, c, _] = ip.octets();
        if seen.insert([a, b, c]) {
            out.push(format!("{a}.{b}.{c}.0/24"));
        }
    }
    out
}

/// Tailnet IPv4 addresses of the peers in the output of `tailscale status --json`.
pub fn tailscale_peers_from_json(text: &str) -> Vec<Ipv4Addr> {
    let Ok(status) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut peers = BTreeSet::new();
    if let Some(map) = status.get("Peer").and_then(Value::as_object) {
        for peer in map.values() {
            let ips = peer.get("TailscaleIPs").and_then(Value::as_array);
            for ip in ips.into_iter().flatten().filter_map(Value::as_str) {
                if let Ok(v4) = ip.parse::<Ipv4Addr>() {
                    if is_scannable(v4) {
                        peers.insert(v4);
                    }
                }
            }
        }
    }
    peers.into_iter().collect()
}

/// Peers the Tailscale CLI lists; empty when it is not installed or does not answer.
fn tailscale_peer_ips() -> Vec<Ipv4Addr> {
    let mut cmd = std::process::Command::new("tailscale");
    cmd.args(["status", "--json"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// `CREATE_NO_WINDOW`: no console window flashes up.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => {
            tailscale_peers_from_json(&String::from_utf8_lossy(&out.stdout))
        }
        _ => Vec::new(),
    }
}

/// Ask `ip:port` whether it is a gateway.
pub async fn probe(http: &reqwest::Client, ip: Ipv4Addr, port: u16) -> Option<FoundGateway> {
    let url = format!("http://{ip}:{port}");
    let resp = http.get(format!("{url}/v1/discover")).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let info: DiscoverInfo = resp.json().await.ok()?;
    if info.app != DISCOVER_APP {
        return None;
    }
    let name: String = info
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    Some(FoundGateway {
        url,
        name,
        is_pairing: info.pairing,
    })
}

/// HTTP client for probes: short timeouts, no proxy, no redirects.
///
/// # Errors
/// Returns an error when the client cannot be built.
pub fn probe_client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(PROBE_CONNECT_TIMEOUT)
        .timeout(PROBE_TIMEOUT)
        .build()
}

/// Probe `hosts` on `port`; gateways waiting for a pairing come first, then by address.
pub async fn probe_all(hosts: Vec<Ipv4Addr>, port: u16) -> Vec<FoundGateway> {
    let Ok(http) = probe_client() else {
        return Vec::new();
    };
    let mut found: Vec<FoundGateway> = futures_util::stream::iter(hosts)
        .map(|ip| {
            let http = http.clone();
            async move { probe(&http, ip, port).await }
        })
        .buffer_unordered(SCAN_CONCURRENCY)
        .filter_map(|hit| async move { hit })
        .collect()
        .await;
    found.sort_by(|a, b| (!a.is_pairing, &a.url).cmp(&(!b.is_pairing, &b.url)));
    found.dedup_by(|a, b| a.url == b.url);
    found
}

/// Scan this machine's private networks and tailnet peers for gateways on `port`.
pub async fn scan(port: u16) -> Vec<FoundGateway> {
    let local = tokio::task::spawn_blocking(local_ipv4_addrs)
        .await
        .unwrap_or_default();
    let peers = tokio::time::timeout(
        TAILSCALE_TIMEOUT,
        tokio::task::spawn_blocking(tailscale_peer_ips),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let mut hosts = subnet_hosts(&local);
    for peer in peers {
        if hosts.len() < MAX_SCAN_HOSTS && !hosts.contains(&peer) {
            hosts.push(peer);
        }
    }
    probe_all(hosts, port).await
}
