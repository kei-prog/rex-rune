use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use rexrs::AsyncRexClient;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{collections::HashMap, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::oneshot,
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type Socket = WebSocketStream<tokio_tungstenite::MaybeTlsStream<Box<dyn Io>>>;

pub mod tailnet;
pub use tailnet::{TailnetRelay, TailnetTarget};

pub fn local_endpoint() -> String {
    crate::platform::local::default_endpoint()
}

/// How a host's connections are dialed: directly, or, for a saved tailnet host while the Rex
/// server on this computer offers it, through that server's Tailscale node first.
#[derive(Clone)]
pub struct DialContext {
    relay: tokio::sync::watch::Receiver<Option<TailnetRelay>>,
    /// The host was saved by the person (`workspace.json` or this computer's shared host
    /// list), not named only for this launch with `--endpoint` or `REX_SERVER`.
    saved: bool,
    /// The TLS client the tunnel's handshake uses; tests trust their own root here.
    #[cfg(test)]
    pub(crate) tls: Option<tokio_tungstenite::Connector>,
    /// A data socket dialed ahead for a pane about to open (`predial`), shared with the
    /// host's panes.
    spare: std::sync::Arc<std::sync::Mutex<SpareState>>,
}

struct SpareState {
    current: Option<Spare>,
    /// Bumped by `clear_spare()` so both in-flight dials and a `take_spare()` already awaiting
    /// a dial abort immediately on disconnect or epoch change.
    cancel: tokio::sync::watch::Sender<u64>,
}

impl Default for SpareState {
    fn default() -> Self {
        Self {
            current: None,
            cancel: tokio::sync::watch::channel(0).0,
        }
    }
}

/// A data socket being dialed ahead, owned by one [`DialContext`]. Dropping it aborts its
/// dial/expiry task and closes any unread socket.
struct Spare {
    id: u64,
    endpoint: String,
    started: std::time::Instant,
    ttl: Duration,
    receiver: Option<oneshot::Receiver<Result<Socket>>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Spare {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

static NEXT_SPARE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn clear_spare_id(spare: &std::sync::Arc<std::sync::Mutex<SpareState>>, id: u64) {
    let mut expired = {
        let mut state = spare.lock().expect("spare socket");
        state
            .current
            .as_ref()
            .is_some_and(|s| s.id == id)
            .then(|| state.current.take())
            .flatten()
    };
    if let Some(ref mut s) = expired {
        // Called from the expiring task itself right before it returns.
        s.task = None;
    }
    drop(expired);
}

async fn wait_cancelled(rx: &mut tokio::sync::watch::Receiver<u64>, start: u64) {
    while *rx.borrow_and_update() == start {
        if rx.changed().await.is_err() {
            break;
        }
    }
}

/// How long a socket dialed ahead is offered: long enough for a switch to open its pane,
/// short enough that the server has not given up on a socket that never said HELLO.
const SPARE_FRESH: std::time::Duration = std::time::Duration::from_secs(5);

impl Default for DialContext {
    fn default() -> Self {
        Self::direct()
    }
}

impl std::fmt::Debug for DialContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DialContext")
            .field("relay", &*self.relay.borrow())
            .field("saved", &self.saved)
            .finish()
    }
}

impl DialContext {
    /// Every connection dialed directly: discovery, probes and hosts not saved.
    pub fn direct() -> Self {
        Self {
            relay: tokio::sync::watch::channel(None).1,
            saved: false,
            #[cfg(test)]
            tls: None,
            spare: Default::default(),
        }
    }

    /// The relay to use for `endpoint` now, and where it leads: only for a saved host on a
    /// tailnet address while the local server publishes one.
    pub fn route(&self, endpoint: &str) -> Option<(TailnetRelay, TailnetTarget)> {
        if !self.saved || !crate::platform::local::TAILNET_RELAY {
            return None;
        }
        let target = TailnetTarget::parse(endpoint)?;
        let relay = self.relay.borrow().clone()?;
        Some((relay, target))
    }

    /// Start dialing a data socket now, for a pane about to open, so that its handshake need
    /// not wait for the connection and TLS. Replaces and closes one dialed before and not taken.
    pub fn predial(&self, endpoint: &str, path: &'static str, protocol: &'static str) {
        self.predial_with_ttl(endpoint, path, protocol, SPARE_FRESH);
    }

    #[cfg(test)]
    pub(crate) fn predial_for(
        &self,
        endpoint: &str,
        path: &'static str,
        protocol: &'static str,
        ttl: Duration,
    ) {
        self.predial_with_ttl(endpoint, path, protocol, ttl);
    }

    fn predial_with_ttl(
        &self,
        endpoint: &str,
        path: &'static str,
        protocol: &'static str,
        ttl: Duration,
    ) {
        let id = NEXT_SPARE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (mut sender, receiver) = oneshot::channel();
        let dial = self.clone();
        let target = endpoint.to_owned();
        let started = std::time::Instant::now();
        let spare = self.spare.clone();
        let mut state = self.spare.lock().expect("spare socket");
        let mut cancel_rx = state.cancel.subscribe();
        let start_gen = *cancel_rx.borrow_and_update();
        let task = tokio::spawn(async move {
            let deadline = tokio::time::Instant::from_std(started + ttl);
            let dialed = tokio::select! {
                result = socket_via(&dial, &target, path, protocol) => result,
                _ = sender.closed() => return,
                _ = wait_cancelled(&mut cancel_rx, start_gen) => {
                    clear_spare_id(&spare, id);
                    return;
                }
                _ = tokio::time::sleep_until(deadline) => {
                    clear_spare_id(&spare, id);
                    return;
                }
            };
            if *cancel_rx.borrow_and_update() != start_gen || started.elapsed() > ttl {
                clear_spare_id(&spare, id);
                return;
            }
            if sender.send(dialed).is_err() {
                return;
            }
            // Not taken in time, or cleared: close it rather than hold it open.
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {}
                _ = wait_cancelled(&mut cancel_rx, start_gen) => {}
            }
            clear_spare_id(&spare, id);
        });
        let previous = state.current.replace(Spare {
            id,
            endpoint: endpoint.to_owned(),
            started,
            ttl,
            receiver: Some(receiver),
            task: Some(task),
        });
        drop(state);
        drop(previous);
    }

    /// Drop and abort any unused or in-flight pre-dialed socket immediately (for example on
    /// disconnect, epoch change, or failed navigation).
    pub fn clear_spare(&self) {
        let previous = {
            let mut state = self.spare.lock().expect("spare socket");
            state.cancel.send_modify(|g| *g = g.wrapping_add(1));
            state.current.take()
        };
        drop(previous);
    }

    /// The socket `predial` started for `endpoint`, once connected, if still fresh, dialed,
    /// and not cancelled by a disconnect or epoch change.
    pub async fn take_spare(&self, endpoint: &str) -> Option<Socket> {
        let (mut spare, mut cancel_rx, take_gen) = {
            let mut state = self.spare.lock().expect("spare socket");
            let spare = state.current.take()?;
            let mut cancel_rx = state.cancel.subscribe();
            let take_gen = *cancel_rx.borrow_and_update();
            (spare, cancel_rx, take_gen)
        };
        if spare.endpoint != endpoint || spare.started.elapsed() > spare.ttl {
            return None;
        }
        let receiver = spare.receiver.take()?;
        let _guard = spare.task.take().map(AbortOnDrop);
        let deadline = tokio::time::Instant::from_std(spare.started + spare.ttl);
        let socket = tokio::select! {
            result = receiver => result.ok()?.ok()?,
            _ = wait_cancelled(&mut cancel_rx, take_gen) => return None,
            _ = tokio::time::sleep_until(deadline) => return None,
        };
        // Re-check cancellation, endpoint, and TTL after awaiting the dial.
        if *cancel_rx.borrow_and_update() != take_gen
            || spare.endpoint != endpoint
            || spare.started.elapsed() > spare.ttl
        {
            return None;
        }
        Some(socket)
    }

    /// Whether a relay appearing should end `endpoint`'s reconnect wait.
    pub fn may_relay(&self, endpoint: &str) -> bool {
        self.saved
            && crate::platform::local::TAILNET_RELAY
            && TailnetTarget::parse(endpoint).is_some()
    }

    /// A receiver for relay changes, with the current one already seen.
    pub fn watch(&self) -> tokio::sync::watch::Receiver<Option<TailnetRelay>> {
        let mut relay = self.relay.clone();
        relay.borrow_and_update();
        relay
    }
}

/// The one place the local server's relay is published, for every host's [`DialContext`].
#[derive(Debug)]
pub struct RelayBoard {
    sender: tokio::sync::watch::Sender<Option<TailnetRelay>>,
}

impl Default for RelayBoard {
    fn default() -> Self {
        Self {
            sender: tokio::sync::watch::channel(None).0,
        }
    }
}

impl RelayBoard {
    /// Publish `relay`, or withdraw it with `None`. Returns whether it changed.
    pub fn publish(&self, relay: Option<TailnetRelay>) -> bool {
        self.sender.send_if_modified(|current| {
            if *current == relay {
                return false;
            }
            *current = relay;
            true
        })
    }

    pub fn current(&self) -> Option<TailnetRelay> {
        self.sender.borrow().clone()
    }

    /// The dial context for a host. `saved` says the person saved it.
    pub fn context(&self, saved: bool) -> DialContext {
        DialContext {
            relay: self.sender.subscribe(),
            saved,
            #[cfg(test)]
            tls: None,
            spare: Default::default(),
        }
    }
}

async fn io(endpoint: &str, url: &url::Url) -> Result<Box<dyn Io>> {
    if let Some(path) = endpoint.strip_prefix("unix://") {
        return crate::platform::local::connect(std::path::Path::new(path)).await;
    }
    let host = url.host_str().context("endpoint needs a host")?;
    let port = url
        .port_or_known_default()
        .context("endpoint needs a port")?;
    let tcp = tokio::net::TcpStream::connect((host, port)).await?;
    tcp.set_nodelay(true)?;
    detect_silent_peer(&tcp)?;
    Ok(Box::new(tcp))
}

/// A server that drops this connection while the network is gone (a laptop asleep) never sends
/// a reset, so a client that only listens would wait forever. Probe idle connections, and give
/// up on data the peer never acknowledges, so the pending read fails and the host or terminal
/// reconnects within about 30 seconds of the network returning.
fn detect_silent_peer(tcp: &tokio::net::TcpStream) -> std::io::Result<()> {
    let socket = socket2::SockRef::from(tcp);
    socket.set_tcp_keepalive(
        &socket2::TcpKeepalive::new()
            .with_time(Duration::from_secs(15))
            .with_interval(Duration::from_secs(5))
            .with_retries(3),
    )?;
    crate::platform::net::set_unacknowledged_limit(tcp, Duration::from_secs(30))
}

pub async fn socket(endpoint: &str, path: &str, protocol: &str) -> Result<Socket> {
    socket_with_config(endpoint, path, protocol, None).await
}

/// [`socket`] with the WebSocket limits of `config` (messages, frames) instead of the library's
/// defaults, which allow 64 MiB a message.
pub async fn socket_with_config(
    endpoint: &str,
    path: &str,
    protocol: &str,
    config: Option<WebSocketConfig>,
) -> Result<Socket> {
    socket_with_config_via(&DialContext::direct(), endpoint, path, protocol, config).await
}

/// [`socket`] for a host's own connections: through the local server's Tailscale node when
/// `dial` routes `endpoint` there, else directly.
pub async fn socket_via(
    dial: &DialContext,
    endpoint: &str,
    path: &str,
    protocol: &str,
) -> Result<Socket> {
    socket_with_config_via(dial, endpoint, path, protocol, None).await
}

/// [`socket_with_config`] through `dial`. The relay and any direct attempt after it share one
/// 10 second limit; only a refusal that [`tailnet::DialError::falls_back`] tries the machine's
/// own network.
pub async fn socket_with_config_via(
    dial: &DialContext,
    endpoint: &str,
    path: &str,
    protocol: &str,
    config: Option<WebSocketConfig>,
) -> Result<Socket> {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        if let Some((relay, target)) = dial.route(endpoint) {
            match tailnet::dial(&relay, &target).await {
                Ok(stream) => {
                    #[cfg(test)]
                    let connector = dial.tls.clone();
                    #[cfg(not(test))]
                    let connector = None;
                    let (request, _) = request_for(endpoint, path, protocol)?;
                    return handshake(request, Box::new(stream), protocol, config, connector)
                        .await
                        .context("through this computer's Rex server");
                }
                Err(error) if error.falls_back() => {
                    log::debug!("tailnet relay unavailable, connecting directly: {error}");
                }
                Err(error) => return Err(anyhow::Error::new(error)),
            }
        }
        open_socket(endpoint, path, protocol, config).await
    })
    .await
    .context("Rex WebSocket connection timed out")?
}

async fn open_socket(
    endpoint: &str,
    path: &str,
    protocol: &str,
    config: Option<WebSocketConfig>,
) -> Result<Socket> {
    let (request, request_url) = request_for(endpoint, path, protocol)?;
    let stream = io(endpoint, &request_url).await?;
    handshake(request, stream, protocol, config, None).await
}

/// The WebSocket request for `path` on `endpoint`, and the URL it was made from. The URL keeps
/// the endpoint's own host, so a tunnel carries the same `Host` header and TLS name as a
/// direct connection.
fn request_for(
    endpoint: &str,
    path: &str,
    protocol: &str,
) -> Result<(
    tokio_tungstenite::tungstenite::handshake::client::Request,
    url::Url,
)> {
    let mut request_url = if endpoint.starts_with("unix://") {
        url::Url::parse("ws://localhost")?
    } else {
        let mut url = url::Url::parse(endpoint)?;
        let scheme = match url.scheme() {
            "https" | "wss" => "wss",
            "http" | "ws" => "ws",
            _ => bail!("unsupported endpoint scheme"),
        };
        url.set_scheme(scheme)
            .map_err(|_| anyhow::anyhow!("invalid scheme"))?;
        url
    };
    request_url.set_path(path);
    request_url.set_query(None);
    let mut request = request_url.as_str().into_client_request()?;
    request
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", protocol.parse()?);
    Ok((request, request_url))
}

async fn handshake(
    request: tokio_tungstenite::tungstenite::handshake::client::Request,
    stream: Box<dyn Io>,
    protocol: &str,
    config: Option<WebSocketConfig>,
    connector: Option<tokio_tungstenite::Connector>,
) -> Result<Socket> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let (socket, response) =
        tokio_tungstenite::client_async_tls_with_config(request, stream, config, connector).await?;
    anyhow::ensure!(
        response
            .headers()
            .get("Sec-WebSocket-Protocol")
            .and_then(|h| h.to_str().ok())
            == Some(protocol),
        "Rex did not negotiate {protocol}"
    );
    Ok(socket)
}

pub struct Transport {
    pub socket: Socket,
    /// Requests sent past the client, whose responses go to their receiver instead.
    detached: HashMap<String, oneshot::Sender<String>>,
    next_detached: u64,
    max_message_bytes: usize,
}

impl Transport {
    /// Send a request without waiting for it, so other calls and events keep flowing. Its
    /// response arrives on the receiver as raw text, whichever call is reading the socket.
    /// Dropping the receiver abandons it.
    pub async fn detach(
        &mut self,
        method: &str,
        payload: impl serde::Serialize,
    ) -> rexrs::Result<oneshot::Receiver<String>> {
        self.next_detached += 1;
        // The client numbers its own requests; a prefix keeps these apart.
        let id = format!("detached:{}", self.next_detached);
        let text = serde_json::to_string(&serde_json::json!({
            "type": "request", "id": id, "method": method, "payload": payload,
        }))?;
        if text.len() > self.max_message_bytes {
            return Err(rexrs::Error::RequestTooLarge {
                size: text.len(),
                limit: self.max_message_bytes,
            });
        }
        let (reply, receiver) = oneshot::channel();
        self.detached.retain(|_, reply| !reply.is_closed());
        self.detached.insert(id, reply);
        rexrs::AsyncTransport::send(self, text).await?;
        Ok(receiver)
    }
}

#[derive(Deserialize)]
struct ControlFrame {
    #[serde(rename = "type")]
    kind: String,
    id: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct DetachedEnvelope<'a, E> {
    #[serde(default)]
    pub seq: u64,
    #[serde(borrow)]
    pub payload: Option<&'a RawValue>,
    pub error: Option<E>,
}

/// Decode a response intercepted by `detach` with the same defaults as an SDK call.
pub(crate) fn detached_result<T: serde::de::DeserializeOwned>(text: &str) -> rexrs::Result<T> {
    Ok(detached_result_with_seq(text)?.value)
}

pub(crate) fn detached_result_with_seq<T: serde::de::DeserializeOwned>(
    text: &str,
) -> rexrs::Result<rexrs::Reply<T>> {
    #[derive(serde::Deserialize)]
    struct Response {
        #[serde(default)]
        seq: u64,
        payload: Option<serde_json::Value>,
        error: Option<Error>,
    }
    #[derive(serde::Deserialize)]
    struct Error {
        code: String,
        #[serde(default)]
        status: u16,
        #[serde(default)]
        message: String,
    }
    let reply: Response = serde_json::from_str(text)?;
    if let Some(error) = reply.error {
        return Err(rexrs::ApiError::from_wire(&error.code, error.status, error.message).into());
    }
    Ok(rexrs::Reply {
        seq: reply.seq,
        value: serde_json::from_value(reply.payload.unwrap_or_else(|| serde_json::json!({})))?,
    })
}

impl rexrs::AsyncTransport for Transport {
    async fn send(&mut self, text: String) -> rexrs::Result<()> {
        self.socket
            .send(Message::Text(text.into()))
            .await
            .map_err(rexrs::Error::transport)
    }
    async fn recv(&mut self) -> rexrs::Result<rexrs::transport::Frame> {
        loop {
            match self.socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(frame) = serde_json::from_str::<ControlFrame>(&text)
                        && frame.kind == "response"
                        && let Some(id) =
                            frame.id.as_deref().filter(|id| id.starts_with("detached:"))
                    {
                        // A cancelled or timed-out read still owns its response ID.
                        // Never hand the late payload to the SDK's generic parser.
                        if let Some(reply) = self.detached.remove(id) {
                            let _ = reply.send(text.to_string());
                        }
                        continue;
                    }
                    return Ok(rexrs::transport::Frame::Text(text.to_string()));
                }
                Some(Ok(Message::Close(frame))) => {
                    return Ok(rexrs::transport::Frame::Closed {
                        code: frame.as_ref().map(|f| f.code.into()),
                        reason: frame.map(|f| f.reason.to_string()).unwrap_or_default(),
                    });
                }
                Some(Ok(_)) => self.socket.flush().await.map_err(rexrs::Error::transport)?,
                Some(Err(error)) => return Err(rexrs::Error::transport(error)),
                None => {
                    return Ok(rexrs::transport::Frame::Closed {
                        code: None,
                        reason: "connection ended".into(),
                    });
                }
            }
        }
    }
    async fn close(&mut self) -> rexrs::Result<()> {
        self.socket
            .close(None)
            .await
            .map_err(rexrs::Error::transport)
    }
}

pub type Client = AsyncRexClient<Transport>;
pub const MIN_API_REVISION: u32 = 0;
pub const API_REVISION: u32 = rexrs::api::API_REVISION;
pub async fn control(endpoint: &str, reconnect: Option<&str>) -> Result<Client> {
    control_with_label(endpoint, reconnect, &crate::settings::hostname()).await
}

pub async fn control_with_label(
    endpoint: &str,
    reconnect: Option<&str>,
    label: &str,
) -> Result<Client> {
    control_with_max_revision(endpoint, reconnect, label, API_REVISION).await
}

/// Like [`control_with_label`], but caps the client's offered maximum API revision
/// (clamped to `MIN_API_REVISION..=API_REVISION`). Used by protocol probes to verify
/// lower-revision negotiation behavior.
pub async fn control_with_max_revision(
    endpoint: &str,
    reconnect: Option<&str>,
    label: &str,
    max_api_revision: u32,
) -> Result<Client> {
    control_via(
        &DialContext::direct(),
        endpoint,
        reconnect,
        label,
        max_api_revision,
    )
    .await
}

/// [`control_with_max_revision`] for a host's own control connection, dialed through `dial`.
pub async fn control_via(
    dial: &DialContext,
    endpoint: &str,
    reconnect: Option<&str>,
    label: &str,
    max_api_revision: u32,
) -> Result<Client> {
    // This is an attachment-only client. Server lifetime and listener configuration
    // belong to the existing upstream Rex server, including its Tailscale identity.
    let max_rev = max_api_revision.clamp(MIN_API_REVISION, API_REVISION);
    let socket = socket_via(dial, endpoint, "/api/control", "rex.control.v1").await?;
    connect(
        socket,
        reconnect,
        "Rex Rune",
        label,
        rexrs::ClientKind::App,
        max_rev,
    )
    .await
}

/// Connect a short-lived discovery probe as `ClientKind::Other` so rev 17+ servers never
/// select it as a `rex.ui` prompt target.
pub async fn discovery_from_socket(socket: Socket, name: &str) -> Result<Client> {
    connect(
        socket,
        None,
        name,
        &crate::settings::hostname(),
        rexrs::ClientKind::Other,
        API_REVISION,
    )
    .await
}

async fn connect(
    socket: Socket,
    reconnect: Option<&str>,
    name: &str,
    label: &str,
    kind: rexrs::ClientKind,
    max_api_revision: u32,
) -> Result<Client> {
    let mut builder = AsyncRexClient::builder()
        .label(label)
        .name(name)
        .version(env!("CARGO_PKG_VERSION"))
        .api_revisions(MIN_API_REVISION..=max_api_revision)
        .kind(kind);
    if let Some(token) = reconnect {
        builder = builder.reconnect_token(token);
    }
    let mut client = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        builder.connect_with(Transport {
            socket,
            detached: HashMap::new(),
            next_detached: 0,
            max_message_bytes: 0,
        }),
    )
    .await
    .context("Rex control WELCOME timed out")??;
    anyhow::ensure!(
        (MIN_API_REVISION..=max_api_revision).contains(&client.welcome().api_revision),
        "Rex negotiated API revision {}; this client supports {MIN_API_REVISION}–{max_api_revision}",
        client.welcome().api_revision
    );
    client.transport().max_message_bytes = client.welcome().limits.max_message_bytes;
    Ok(client)
}

// socket2 exposes the keepalive time and interval getters only on Unix.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tcp_connections_are_set_to_notice_a_silent_peer() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tcp = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        detect_silent_peer(&tcp).unwrap();
        let socket = socket2::SockRef::from(&tcp);
        assert!(socket.keepalive().unwrap());
        assert_eq!(
            socket.tcp_keepalive_time().unwrap(),
            Duration::from_secs(15)
        );
        assert_eq!(
            socket.tcp_keepalive_interval().unwrap(),
            Duration::from_secs(5)
        );
        assert_eq!(socket.tcp_keepalive_retries().unwrap(), 3);
        // Linux and macOS have an option for it; elsewhere keepalive is all there is.
        let limit = crate::platform::net::unacknowledged_limit(&tcp).unwrap();
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            assert_eq!(limit, Some(Duration::from_secs(30)));
        } else {
            assert_eq!(limit, None);
        }
    }
}

#[cfg(test)]
mod predial_tests {
    use super::*;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    #[allow(clippy::result_large_err)]
    async fn accept_ws(
        listener: &tokio::net::TcpListener,
    ) -> WebSocketStream<tokio::net::TcpStream> {
        let (tcp, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
            .await
            .unwrap()
            .unwrap();
        tokio_tungstenite::accept_hdr_async(tcp, |req: &Request, mut res: Response| {
            if let Some(proto) = req.headers().get("Sec-WebSocket-Protocol") {
                res.headers_mut()
                    .insert("Sec-WebSocket-Protocol", proto.clone());
            }
            Ok(res)
        })
        .await
        .unwrap()
    }

    async fn wait_closed(ws: &mut WebSocketStream<tokio::net::TcpStream>) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(frame) = ws.next().await {
                if matches!(frame, Ok(Message::Close(_)) | Err(_)) {
                    break;
                }
            }
        })
        .await
        .expect("pre-dialed socket should close promptly");
    }

    #[tokio::test]
    async fn predial_closes_unused_socket_after_ttl() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let dial = DialContext::direct();
        dial.predial_for(
            &endpoint,
            "/api/data",
            "rex.data.v1",
            Duration::from_millis(80),
        );
        let mut server_ws = accept_ws(&listener).await;
        wait_closed(&mut server_ws).await;
        assert!(dial.take_spare(&endpoint).await.is_none());
    }

    #[tokio::test]
    async fn predial_keeps_at_most_one_socket_and_clear_spare_closes_immediately() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let dial = DialContext::direct();

        dial.predial(&endpoint, "/api/data", "rex.data.v1");
        let mut first = accept_ws(&listener).await;

        // A second switch replaces and closes the first unused socket right away.
        dial.predial(&endpoint, "/api/data", "rex.data.v1");
        let mut second = accept_ws(&listener).await;
        wait_closed(&mut first).await;

        // Disconnect / epoch change drops the spare socket immediately without waiting 5 s.
        dial.clear_spare();
        wait_closed(&mut second).await;
        assert!(dial.take_spare(&endpoint).await.is_none());
    }

    #[tokio::test]
    async fn take_spare_rejects_mismatched_endpoint_and_closes_socket() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let dial = DialContext::direct();

        dial.predial(&endpoint, "/api/data", "rex.data.v1");
        let mut server_ws = accept_ws(&listener).await;

        assert!(dial.take_spare("http://127.0.0.1:1").await.is_none());
        wait_closed(&mut server_ws).await;
    }

    #[tokio::test]
    async fn clear_spare_aborts_in_flight_dial_while_take_spare_awaits() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let dial = DialContext::direct();

        dial.predial(&endpoint, "/api/data", "rex.data.v1");
        // Accept TCP without answering the WebSocket upgrade so `socket_via` stays mid-dial.
        let (mut tcp, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let dial_take = dial.clone();
        let ep_take = endpoint.clone();
        let taker = tokio::spawn(async move { dial_take.take_spare(&ep_take).await });
        // Give `take_spare` a moment to pop the slot and start awaiting the dial.
        tokio::time::sleep(Duration::from_millis(30)).await;

        // Disconnect/reconnect during dialing cancels both `take_spare` and the TCP dial.
        dial.clear_spare();
        let taken = tokio::time::timeout(Duration::from_secs(2), taker)
            .await
            .expect("take_spare should return promptly on clear_spare")
            .unwrap();
        assert!(taken.is_none());
        // Drain the client's upgrade bytes and verify the peer closed the TCP stream.
        let mut buf = [0u8; 1024];
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match tcp.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        })
        .await
        .expect("in-flight pre-dial socket should close promptly on clear_spare");
    }
}
