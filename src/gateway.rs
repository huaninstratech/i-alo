//! Gateway mode: one machine keeps the Zalo session and relays other devices' traffic.
//!
//! The gateway holds the only `zpw_sek` cookie and the only Zalo WebSocket. Paired devices
//! send HTTP requests through `POST /v1/relay` and receive decoded socket events from
//! `GET /v1/events`. Devices keep the parameter-encryption key, never the cookie (ADR 0004).

use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request as WsRequest;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::session::{SavedSession, Session};
use crate::socket::WsEvent;

/// Default TCP port of the gateway listener.
pub const DEFAULT_GATEWAY_PORT: u16 = 17900;
/// Paired devices (token hashes only), stored in the gateway's data folder.
pub const DEVICES_FILE: &str = "gateway_devices.json";
/// Pending one-time pairing code (hash, expiry, failed attempts) in the gateway's data folder.
pub const PAIRING_FILE: &str = "gateway_pairing.json";
/// Gateway address and device token, stored in the client's data folder.
pub const CLIENT_FILE: &str = "gateway_client.json";
/// Stand-in for `zpw_sek` on a client: marks the session as signed in without holding the cookie.
pub const REMOTE_SESSION_COOKIE: &str = "via-gateway";
/// Seconds a pairing code stays valid.
pub const PAIRING_TTL_SECS: i64 = 600;
/// Wrong codes tolerated before a pairing code is discarded.
pub const PAIRING_MAX_ATTEMPTS: u32 = 5;
/// Largest request body a device may relay (attachments included).
pub const MAX_RELAY_BODY: usize = 64 * 1024 * 1024;

/// `app` value of [`DiscoverInfo`]; a scan ignores answers without it.
pub const DISCOVER_APP: &str = "i-alo";

const MAX_PAIR_BODY: usize = 4 * 1024;
const MAX_CLIENT_FRAME: usize = 1024 * 1024;
const RELAY_HOST_SUFFIXES: &[&str] = &["zalo.me", "zaloapp.com", "zdn.vn", "zadn.vn"];
const HDR_METHOD: &str = "x-ctdoz-method";
const HDR_URL: &str = "x-ctdoz-url";
const HDR_CONTENT_TYPE: &str = "x-ctdoz-content-type";
const HDR_COOKIE_MODE: &str = "x-ctdoz-cookie";
const HDR_STATUS: &str = "x-ctdoz-status";

/// Whether the gateway may listen on `addr`.
///
/// The gateway holds full control of a Zalo account, so it only listens on loopback,
/// private LAN ranges, the Tailscale/Headscale CGNAT range `100.64.0.0/10`, or IPv6 ULA
/// (`fc00::/7`). Unspecified (`0.0.0.0`, `::`) and public addresses are refused.
pub fn is_allowed_listen_addr(addr: &SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || is_cgnat(v4),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

fn is_cgnat(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    o[0] == 100 && (o[1] & 0xc0) == 64
}

/// Whether a device may relay a request to `url`.
///
/// Only `https` URLs on Zalo's own domains pass, by host name (no IP literals, no
/// credentials in the URL, port 443 only), so the gateway cannot be used to reach other
/// sites or to leak the session cookie.
pub fn is_relay_target_allowed(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else {
        return false;
    };
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    if u.port().is_some_and(|p| p != 443) {
        return false;
    }
    let Some(host) = u.domain() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    RELAY_HOST_SUFFIXES
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// Hex SHA-256 of a token or pairing code; only hashes are stored on disk.
pub fn hash_token(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| anyhow!("CSPRNG failed: {e}"))?;
    Ok(buf)
}

fn random_token() -> Result<String> {
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes::<32>()?))
}

fn random_device_id() -> Result<String> {
    Ok(random_bytes::<6>()?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn random_pair_code() -> Result<String> {
    const SPACE: u32 = 100_000_000;
    let limit = u32::MAX - (u32::MAX % SPACE);
    loop {
        let v = u32::from_le_bytes(random_bytes::<4>()?);
        if v < limit {
            return Ok(format!("{:08}", v % SPACE));
        }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A pending pairing code, stored as a hash.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingTicket {
    pub code_sha256: String,
    pub expires_at: i64,
    #[serde(default)]
    pub failed_attempts: u32,
}

/// Create a new one-time pairing code in `dir`, replacing any pending one.
///
/// # Errors
/// Returns an error when the CSPRNG or the file write fails.
pub fn create_pairing_code(dir: &Path, now: i64) -> Result<(String, i64)> {
    let code = random_pair_code()?;
    let ticket = PairingTicket {
        code_sha256: hash_token(&code),
        expires_at: now + PAIRING_TTL_SECS,
        failed_attempts: 0,
    };
    crate::data_dir::write_private_atomic(
        &dir.join(PAIRING_FILE),
        serde_json::to_string_pretty(&ticket)?.as_bytes(),
    )?;
    Ok((code, ticket.expires_at))
}

/// Check `code` against the pending pairing code in `dir`.
///
/// A match consumes the code. A miss counts as a failed attempt; the code is discarded
/// after [`PAIRING_MAX_ATTEMPTS`] misses or once it has expired.
///
/// # Errors
/// Returns an error when the pairing file is unreadable or cannot be updated.
pub fn redeem_pairing_code(dir: &Path, code: &str, now: i64) -> Result<bool> {
    let path = dir.join(PAIRING_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(false);
    };
    let mut ticket: PairingTicket =
        serde_json::from_str(&text).context("gateway_pairing.json hỏng")?;
    if now > ticket.expires_at || ticket.failed_attempts >= PAIRING_MAX_ATTEMPTS {
        let _ = std::fs::remove_file(&path);
        return Ok(false);
    }
    if constant_time_eq(&hash_token(code.trim()), &ticket.code_sha256) {
        std::fs::remove_file(&path)?;
        return Ok(true);
    }
    ticket.failed_attempts += 1;
    if ticket.failed_attempts >= PAIRING_MAX_ATTEMPTS {
        let _ = std::fs::remove_file(&path);
    } else {
        crate::data_dir::write_private_atomic(
            &path,
            serde_json::to_string_pretty(&ticket)?.as_bytes(),
        )?;
    }
    Ok(false)
}

/// Whether a pairing code is waiting in `dir`: not expired and with attempts left.
pub fn is_pairing_open(dir: &Path, now: i64) -> bool {
    std::fs::read_to_string(dir.join(PAIRING_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<PairingTicket>(&text).ok())
        .is_some_and(|t| now <= t.expires_at && t.failed_attempts < PAIRING_MAX_ATTEMPTS)
}

/// What a gateway tells any caller on its private network through `GET /v1/discover`, so a
/// second machine can find it by scanning instead of typing an address.
///
/// It carries no account data. The machine name is what the network already shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverInfo {
    pub app: String,
    /// Name of the gateway machine.
    pub name: String,
    /// Whether a pairing code is waiting, so the device can be paired now.
    pub pairing: bool,
}

/// This machine's name for pairing and discovery, without control characters.
pub fn machine_name() -> String {
    let raw = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    let clean: String = raw.chars().filter(|c| !c.is_control()).take(64).collect();
    if clean.trim().is_empty() {
        "Máy tính".to_string()
    } else {
        clean.trim().to_string()
    }
}

static LISTENING: std::sync::Mutex<Vec<SocketAddr>> = std::sync::Mutex::new(Vec::new());

/// Addresses this process serves the gateway on.
pub fn listening_addrs() -> Vec<SocketAddr> {
    LISTENING.lock().map(|l| l.clone()).unwrap_or_default()
}

/// A device allowed to use the gateway.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub token_sha256: String,
    pub created_at: i64,
}

/// All paired devices of one gateway.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceStore {
    #[serde(default)]
    pub devices: Vec<PairedDevice>,
}

impl DeviceStore {
    /// The device whose token hashes to the stored hash, if any.
    pub fn find_by_token(&self, token: &str) -> Option<&PairedDevice> {
        let hashed = hash_token(token);
        self.devices
            .iter()
            .find(|d| constant_time_eq(&d.token_sha256, &hashed))
    }
}

/// Read the paired devices of the gateway in `dir` (empty when none or unreadable).
pub fn load_devices(dir: &Path) -> DeviceStore {
    std::fs::read_to_string(dir.join(DEVICES_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_devices(dir: &Path, store: &DeviceStore) -> Result<()> {
    crate::data_dir::write_private_atomic(
        &dir.join(DEVICES_FILE),
        serde_json::to_string_pretty(store)?.as_bytes(),
    )
}

/// Add a device and return it with its plaintext token (shown once, stored only as a hash).
///
/// # Errors
/// Returns an error when the CSPRNG or the file write fails.
pub fn register_device(dir: &Path, name: &str, now: i64) -> Result<(PairedDevice, String)> {
    let token = random_token()?;
    let clean_name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
    let device = PairedDevice {
        id: random_device_id()?,
        name: if clean_name.trim().is_empty() {
            "Thiết bị".to_string()
        } else {
            clean_name.trim().to_string()
        },
        token_sha256: hash_token(&token),
        created_at: now,
    };
    let mut store = load_devices(dir);
    store.devices.push(device.clone());
    save_devices(dir, &store)?;
    Ok((device, token))
}

/// Remove the device with `id`; returns whether one was removed.
///
/// # Errors
/// Returns an error when the file write fails.
pub fn revoke_device(dir: &Path, id: &str) -> Result<bool> {
    let mut store = load_devices(dir);
    let before = store.devices.len();
    store.devices.retain(|d| d.id != id);
    if store.devices.len() == before {
        return Ok(false);
    }
    save_devices(dir, &store)?;
    Ok(true)
}

/// The session a paired device receives: everything except the real `zpw_sek` cookie.
pub fn client_session_snapshot(s: &Session) -> SavedSession {
    let mut saved = s.to_saved();
    saved.zpw_sek = Some(REMOTE_SESSION_COOKIE.to_string());
    if let Some(login) = saved.login.as_mut() {
        login.zpw_sek = REMOTE_SESSION_COOKIE.to_string();
    }
    saved.proxy_url = None;
    saved.expired_at = None;
    saved
}

struct GatewayState {
    session: Arc<Mutex<Session>>,
    data_dir: PathBuf,
    pair_lock: Mutex<()>,
}

/// Bind `listen` and serve paired devices until the process exits.
///
/// # Errors
/// Returns an error when `listen` is not a private address (see
/// [`is_allowed_listen_addr`]), when this machine is itself a gateway client, or when
/// the port cannot be bound.
pub async fn run_gateway_server(
    session: Arc<Mutex<Session>>,
    listen: SocketAddr,
    data_dir: PathBuf,
) -> Result<()> {
    let listener = bind_gateway(&session, listen).await?;
    serve_gateway(listener, session, data_dir).await
}

/// Bind `listen` for the gateway; [`serve_gateway`] then serves the returned listener.
///
/// # Errors
/// Returns an error when `listen` is not a private address (see
/// [`is_allowed_listen_addr`]), when this machine is itself a gateway client, when this
/// process already listens there, or when the port cannot be bound.
pub async fn bind_gateway(
    session: &Arc<Mutex<Session>>,
    listen: SocketAddr,
) -> Result<TcpListener> {
    if !is_allowed_listen_addr(&listen) {
        bail!("Máy đại diện chỉ được lắng nghe trên IP nội bộ hoặc tailnet (không dùng {listen})");
    }
    if session.lock().await.remote.is_some() {
        bail!("Máy này đang là client của một máy đại diện khác");
    }
    if listening_addrs().contains(&listen) {
        bail!("Máy đại diện đã lắng nghe tại {listen}");
    }
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("Không mở được cổng máy đại diện {listen}"))?;
    if let Ok(mut addrs) = LISTENING.lock() {
        addrs.push(listen);
    }
    Ok(listener)
}

/// Serve paired devices on an already bound listener.
///
/// # Errors
/// Returns an error when this machine is itself a gateway client.
pub async fn serve_gateway(
    listener: TcpListener,
    session: Arc<Mutex<Session>>,
    data_dir: PathBuf,
) -> Result<()> {
    if session.lock().await.remote.is_some() {
        bail!("Máy này đang là client của một máy đại diện khác");
    }
    let state = Arc::new(GatewayState {
        session,
        data_dir,
        pair_lock: Mutex::new(()),
    });
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                crate::logger::log_error("gateway::accept", &e.to_string());
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let state = state.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| {
                let st = state.clone();
                async move { Ok::<_, Infallible>(handle(st, req).await) }
            });
            let mut builder = hyper::server::conn::http1::Builder::new();
            builder
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(15));
            let _ = builder
                .serve_connection(TokioIo::new(stream), svc)
                .with_upgrades()
                .await;
        });
    }
}

fn json_response(status: StatusCode, body: Value) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(Bytes::from(body.to_string())));
    *resp.status_mut() = status;
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp
}

fn error_response(status: StatusCode, message: &str) -> Response<Full<Bytes>> {
    json_response(status, json!({ "ok": false, "error": message }))
}

fn bearer_token(req: &Request<Incoming>) -> Option<&str> {
    req.headers()
        .get(AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

fn authorize(state: &GatewayState, req: &Request<Incoming>) -> Option<PairedDevice> {
    let token = bearer_token(req)?;
    load_devices(&state.data_dir).find_by_token(token).cloned()
}

fn header_str<'a>(req: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    req.headers().get(name)?.to_str().ok()
}

async fn handle(state: Arc<GatewayState>, req: Request<Incoming>) -> Response<Full<Bytes>> {
    let route = (req.method().clone(), req.uri().path().to_string());
    if route.0 == Method::POST && route.1 == "/v1/pair" {
        return handle_pair(&state, req).await;
    }
    if route.0 == Method::GET && route.1 == "/v1/discover" {
        let info = DiscoverInfo {
            app: DISCOVER_APP.to_string(),
            name: machine_name(),
            pairing: is_pairing_open(&state.data_dir, unix_now()),
        };
        return json_response(
            StatusCode::OK,
            serde_json::to_value(info).unwrap_or(Value::Null),
        );
    }
    let Some(device) = authorize(&state, &req) else {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "Thiết bị chưa ghép đôi hoặc đã bị thu hồi",
        );
    };
    match (route.0, route.1.as_str()) {
        (Method::POST, "/v1/relay") => handle_relay(&state, req).await,
        (Method::GET, "/v1/events") => handle_events(req),
        (Method::GET, "/v1/health") => {
            let s = state.session.lock().await;
            json_response(
                StatusCode::OK,
                json!({
                    "ok": true,
                    "device": device.name,
                    "uin": s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default(),
                    "socket_authed": crate::socket::last_auth_event().is_some(),
                }),
            )
        }
        _ => error_response(StatusCode::NOT_FOUND, "not found"),
    }
}

#[derive(Deserialize)]
struct PairRequest {
    code: String,
    #[serde(default)]
    device_name: String,
}

/// Successful pairing: the device's token and the session it should save.
#[derive(Debug, Serialize, Deserialize)]
pub struct PairResponse {
    pub device_id: String,
    pub token: String,
    pub session: SavedSession,
}

async fn handle_pair(state: &GatewayState, req: Request<Incoming>) -> Response<Full<Bytes>> {
    let body = match Limited::new(req.into_body(), MAX_PAIR_BODY).collect().await {
        Ok(b) => b.to_bytes(),
        Err(_) => return error_response(StatusCode::PAYLOAD_TOO_LARGE, "body too large"),
    };
    let Ok(pair) = serde_json::from_slice::<PairRequest>(&body) else {
        return error_response(StatusCode::BAD_REQUEST, "invalid pairing request");
    };
    let snapshot = {
        let s = state.session.lock().await;
        if s.login.is_none() || s.effective_zpw_sek().is_none() {
            return error_response(StatusCode::CONFLICT, "Máy đại diện chưa đăng nhập Zalo");
        }
        client_session_snapshot(&s)
    };
    let _guard = state.pair_lock.lock().await;
    let now = unix_now();
    match redeem_pairing_code(&state.data_dir, &pair.code, now) {
        Ok(true) => {}
        Ok(false) => {
            return error_response(StatusCode::FORBIDDEN, "Mã ghép đôi sai hoặc đã hết hạn")
        }
        Err(e) => return error_response(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
    match register_device(&state.data_dir, &pair.device_name, now) {
        Ok((device, token)) => json_response(
            StatusCode::OK,
            serde_json::to_value(PairResponse {
                device_id: device.id,
                token,
                session: snapshot,
            })
            .unwrap_or(Value::Null),
        ),
        Err(e) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn handle_relay(state: &GatewayState, req: Request<Incoming>) -> Response<Full<Bytes>> {
    let method = header_str(&req, HDR_METHOD)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let Some(url) = header_str(&req, HDR_URL).map(str::to_string) else {
        return error_response(StatusCode::BAD_REQUEST, "missing x-ctdoz-url");
    };
    if method != "GET" && method != "POST" {
        return error_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "only GET and POST are relayed",
        );
    }
    if !is_relay_target_allowed(&url) {
        return error_response(StatusCode::FORBIDDEN, "relay target is not a Zalo host");
    }
    let content_type = header_str(&req, HDR_CONTENT_TYPE).map(str::to_string);
    let always_cookie = header_str(&req, HDR_COOKIE_MODE) == Some("always");
    let body = match Limited::new(req.into_body(), MAX_RELAY_BODY)
        .collect()
        .await
    {
        Ok(b) => b.to_bytes().to_vec(),
        Err(_) => return error_response(StatusCode::PAYLOAD_TOO_LARGE, "body too large"),
    };
    let session = state.session.lock().await.clone();
    match session
        .relay_upstream(&method, &url, content_type.as_deref(), body, always_cookie)
        .await
    {
        Ok((status, bytes)) => {
            let mut resp = Response::new(Full::new(Bytes::from(bytes)));
            resp.headers_mut()
                .insert(HDR_STATUS, HeaderValue::from(status));
            resp.headers_mut().insert(
                CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            resp
        }
        Err(e) => error_response(StatusCode::BAD_GATEWAY, &format!("upstream: {e}")),
    }
}

fn handle_events(mut req: Request<Incoming>) -> Response<Full<Bytes>> {
    let is_upgrade =
        header_str(&req, "upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let Some(key) = header_str(&req, "sec-websocket-key").map(str::to_string) else {
        return error_response(StatusCode::BAD_REQUEST, "expected a WebSocket upgrade");
    };
    if !is_upgrade {
        return error_response(StatusCode::BAD_REQUEST, "expected a WebSocket upgrade");
    }
    let on_upgrade = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        if let Ok(upgraded) = on_upgrade.await {
            let ws =
                WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
            pump_events(ws).await;
        }
    });
    let mut resp = Response::new(Full::new(Bytes::new()));
    *resp.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let h = resp.headers_mut();
    h.insert("upgrade", HeaderValue::from_static("websocket"));
    h.insert("connection", HeaderValue::from_static("Upgrade"));
    if let Ok(accept) = HeaderValue::from_str(&derive_accept_key(key.as_bytes())) {
        h.insert("sec-websocket-accept", accept);
    }
    resp
}

async fn send_event<S>(ws: &mut WebSocketStream<S>, ev: &WsEvent) -> Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    ws.send(Message::Text(serde_json::to_string(ev)?)).await?;
    Ok(())
}

async fn pump_events<S>(mut ws: WebSocketStream<S>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut rx = crate::socket::subscribe_events();
    if let Some(auth) = crate::socket::last_auth_event() {
        if send_event(&mut ws, &auth).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    if send_event(&mut ws, &ev).await.is_err() {
                        return;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    crate::logger::log_error("gateway::events", &format!("device lagged {n} events"));
                }
                Err(_) => return,
            },
            msg = ws.next() => match msg {
                Some(Ok(Message::Binary(frame))) if frame.len() <= MAX_CLIENT_FRAME => {
                    crate::socket::send_raw_frame(frame);
                }
                Some(Ok(Message::Ping(p))) => {
                    let _ = ws.send(Message::Pong(p)).await;
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// Where a paired device finds its gateway, stored in [`CLIENT_FILE`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientConfig {
    pub url: String,
    pub device_id: String,
    pub token: String,
}

/// A paired gateway as seen from a device: relays requests and opens the event stream.
pub struct RemoteGateway {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl std::fmt::Debug for RemoteGateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteGateway")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl RemoteGateway {
    /// Connect settings for the gateway at `base_url` (`http://host:port`).
    ///
    /// # Errors
    /// Returns an error when the URL is not `http(s)` or the HTTP client cannot be built.
    pub fn new(base_url: &str, token: &str) -> Result<Self> {
        let base = base_url.trim().trim_end_matches('/').to_string();
        let parsed = reqwest::Url::parse(&base).context("Địa chỉ máy đại diện không hợp lệ")?;
        if !matches!(parsed.scheme(), "http" | "https") {
            bail!("Địa chỉ máy đại diện phải bắt đầu bằng http:// hoặc https://");
        }
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(150))
            .build()?;
        Ok(Self {
            base,
            token: token.to_string(),
            http,
        })
    }

    /// The gateway base URL.
    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// Send one request to Zalo through the gateway; returns Zalo's status and raw body.
    ///
    /// `always_cookie` asks the gateway to attach the cookie whatever the Zalo host is
    /// (uploads), instead of only on `zalo.me` / `zaloapp.com` hosts.
    ///
    /// # Errors
    /// Returns an error when the gateway is unreachable or refuses the request.
    pub async fn relay(
        &self,
        method: &str,
        url: &str,
        content_type: Option<&str>,
        body: Vec<u8>,
        always_cookie: bool,
    ) -> Result<(u16, Bytes)> {
        let mut rb = self
            .http
            .post(format!("{}/v1/relay", self.base))
            .bearer_auth(&self.token)
            .header(HDR_METHOD, method)
            .header(HDR_URL, url)
            .body(body);
        if let Some(ct) = content_type {
            rb = rb.header(HDR_CONTENT_TYPE, ct);
        }
        if always_cookie {
            rb = rb.header(HDR_COOKIE_MODE, "always");
        }
        let resp = rb.send().await?;
        let gateway_status = resp.status();
        let upstream_status = resp
            .headers()
            .get(HDR_STATUS)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u16>().ok());
        let bytes = resp.bytes().await?;
        match upstream_status {
            Some(code) if gateway_status.is_success() => Ok((code, bytes)),
            _ => {
                let reason = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                    .unwrap_or_else(|| String::from_utf8_lossy(&bytes).chars().take(200).collect());
                bail!("Máy đại diện trả lỗi {gateway_status}: {reason}")
            }
        }
    }

    /// WebSocket handshake request for the gateway's event stream.
    ///
    /// # Errors
    /// Returns an error when the URL or token cannot form a valid request.
    pub fn events_request(&self) -> Result<WsRequest> {
        let ws_base = if let Some(rest) = self.base.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.base.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            bail!("Địa chỉ máy đại diện không hợp lệ");
        };
        let mut req = format!("{ws_base}/v1/events").into_client_request()?;
        req.headers_mut().insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", self.token))?,
        );
        Ok(req)
    }
}

/// The gateway this data folder is paired with, read from [`CLIENT_FILE`] in the working
/// directory (the data folder once `data_dir::initialize` has run).
pub fn remote_for_current_dir() -> Option<Arc<RemoteGateway>> {
    let cfg = load_client_config(Path::new("."))?;
    RemoteGateway::new(&cfg.url, &cfg.token).ok().map(Arc::new)
}

/// Read the client configuration of the data folder `dir`, if it is paired.
pub fn load_client_config(dir: &Path) -> Option<ClientConfig> {
    std::fs::read_to_string(dir.join(CLIENT_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

/// Pair with the gateway at `base_url` using a one-time `code`.
///
/// # Errors
/// Returns an error when the gateway is unreachable or refuses the code.
pub async fn pair_with_gateway(
    base_url: &str,
    code: &str,
    device_name: &str,
) -> Result<(ClientConfig, SavedSession)> {
    let base = base_url.trim().trim_end_matches('/').to_string();
    let http = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()?;
    let resp = http
        .post(format!("{base}/v1/pair"))
        .json(&json!({ "code": code.trim(), "device_name": device_name }))
        .send()
        .await
        .with_context(|| format!("Không kết nối được máy đại diện {base}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let reason = body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("không rõ lý do");
        bail!("Ghép đôi thất bại ({status}): {reason}");
    }
    let pair: PairResponse = serde_json::from_value(body)?;
    Ok((
        ClientConfig {
            url: base,
            device_id: pair.device_id,
            token: pair.token,
        },
        pair.session,
    ))
}

/// Save a pairing result into the client data folder `dir`.
/// Whether `dir` currently holds an active (unexpired) direct Zalo sign-in of its own.
pub fn dir_has_active_own_session(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join("session.json")) else {
        return false;
    };
    let Ok(existing) = serde_json::from_str::<SavedSession>(&text) else {
        return false;
    };
    if existing.expired_at.is_some() || existing.login.is_none() {
        return false;
    }
    existing
        .zpw_sek
        .as_deref()
        .is_some_and(|sek| !sek.is_empty() && sek != "EXPIRED" && sek != REMOTE_SESSION_COOKIE)
}

/// Persist the paired gateway coordinates and the non-cookie session snapshot.
///
/// Refuses a folder that already holds an active Zalo sign-in, so pairing never replaces a
/// real session; a separate `--data-dir` keeps both.
///
/// # Errors
/// Returns an error for such a folder or when a file write fails.
pub fn save_client_pairing(dir: &Path, cfg: &ClientConfig, session: &SavedSession) -> Result<()> {
    if dir_has_active_own_session(dir) {
        bail!(
            "Thư mục dữ liệu này đang có phiên Zalo riêng. Dùng --data-dir khác cho chế độ client."
        );
    }
    let session_path = dir.join("session.json");
    crate::data_dir::write_private_atomic(
        &session_path,
        serde_json::to_string_pretty(session)?.as_bytes(),
    )?;
    crate::data_dir::write_private_atomic(
        &dir.join(CLIENT_FILE),
        serde_json::to_string_pretty(cfg)?.as_bytes(),
    )
}

/// Forget the gateway pairing of data folder `dir` (keeps local history).
///
/// # Errors
/// Returns an error when a file cannot be removed.
pub fn leave_gateway(dir: &Path) -> Result<()> {
    let session_path = dir.join("session.json");
    let is_remote_session = std::fs::read_to_string(&session_path)
        .ok()
        .and_then(|t| serde_json::from_str::<SavedSession>(&t).ok())
        .and_then(|s| s.zpw_sek)
        .is_some_and(|sek| sek == REMOTE_SESSION_COOKIE);
    if is_remote_session {
        std::fs::remove_file(&session_path)?;
    }
    match std::fs::remove_file(dir.join(CLIENT_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Current Unix time in seconds, for the CLI helpers.
pub fn now_secs() -> i64 {
    unix_now()
}
