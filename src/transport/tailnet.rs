//! Connecting to a saved tailnet host through the Rex server on this computer (API 32+):
//! Rex's local-only `GET /api/tailnet/dial` route, which its built-in Tailscale node answers
//! while `outbound` is on.
//!
//! Trust boundary. The route runs with the node's tailnet identity, so this client asks it
//! only for a destination it can name exactly: an `https://` or `wss://` saved endpoint on a
//! MagicDNS name or a Tailscale address ([`TailnetTarget::parse`], strict and fail-closed).
//! The request carries fixed headers and nothing else: no cookie, token, ticket or person's
//! header, and never `tls=1`. TLS stays end to end: this client completes TLS with the
//! destination over the upgraded stream, verifying its certificate for the saved name, so the
//! local server only ever relays ciphertext. Rex itself dials only the addresses of hosts in
//! its own host list.
//!
//! What a refusal means decides what happens next ([`DialError::falls_back`]): Tailscale or
//! `outbound` being off (409), an older server (404, `not_supported`) and a local socket that
//! does not answer let the caller use the machine's own network. A destination outside the
//! server's host list (403 `refused`), an unreachable device (502), a malformed answer, a
//! redirect and a timeout do not, so a broken relay never silently becomes a direct path.
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    path::PathBuf,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

/// The first revision with `/api/tailnet/dial`.
pub const MIN_API_REVISION: u32 = 32;
/// The first revision whose route upgrades to `rex.bytes.v1`.
pub const BYTES_API_REVISION: u32 = 34;
/// Longest response head read before the answer counts as malformed.
pub const MAX_HEAD: usize = 8 * 1024;
/// Longest error body read for its `code`.
const MAX_BODY: usize = 4 * 1024;

/// A saved endpoint this client may reach through the local server's Tailscale node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TailnetTarget {
    /// A lower-case MagicDNS name, or an IP address without brackets.
    pub host: String,
    pub port: u16,
}

impl TailnetTarget {
    /// The target `endpoint` names, if it is one: `https://` or `wss://`, a MagicDNS name
    /// (`<machine>.<tailnet>.ts.net`) or a Tailscale address (`100.64.0.0/10` or
    /// `fd7a:115c:a1e0::/48`, without the Tailscale DNS addresses), no user, query, fragment
    /// or path beyond `/`, and nothing hidden.
    pub fn parse(endpoint: &str) -> Option<Self> {
        if endpoint.is_empty()
            || endpoint.len() > 512
            || endpoint
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || !c.is_ascii())
        {
            return None;
        }
        // What the URL parser would quietly drop or normalize: an empty user (`https://@host`),
        // a backslash, or a path such as `/foo/..` that resolves to `/`.
        let (_, rest) = endpoint.split_once("://")?;
        if rest.contains(['@', '\\']) || rest.find('/').is_some_and(|slash| &rest[slash..] != "/") {
            return None;
        }
        let url = url::Url::parse(endpoint).ok()?;
        if !matches!(url.scheme(), "https" | "wss")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !matches!(url.path(), "" | "/")
        {
            return None;
        }
        let host = match url.host()? {
            url::Host::Domain(name) => magic_dns(name)?,
            url::Host::Ipv4(ip) => tailscale_v4(ip).then(|| ip.to_string())?,
            url::Host::Ipv6(ip) => tailscale_v6(ip).then(|| ip.to_string())?,
        };
        let port = url.port_or_known_default().filter(|&p| p != 0)?;
        Some(Self { host, port })
    }

    /// The request path and query.
    fn path(&self) -> String {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("host", &self.host)
            .append_pair("port", &self.port.to_string())
            .finish();
        format!("/api/tailnet/dial?{query}")
    }
}

/// A MagicDNS name: `<machine>.<tailnet>.ts.net`, every label a plain DNS label.
fn magic_dns(name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    if name.len() > 253 || name.ends_with('.') {
        return None;
    }
    let labels: Vec<&str> = name.split('.').collect();
    let n = labels.len();
    // The suffix is whole labels, so `evil-ts.net` and `ts.net.evil` are not it.
    if n < 4 || labels[n - 2] != "ts" || labels[n - 1] != "net" {
        return None;
    }
    let label = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    labels.iter().all(label).then_some(name)
}

/// `100.64.0.0/10`, Tailscale's CGNAT range, apart from its DNS resolver `100.100.100.100`.
fn tailscale_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..=127).contains(&b) && ip != Ipv4Addr::new(100, 100, 100, 100)
}

/// `fd7a:115c:a1e0::/48`, Tailscale's ULA range, apart from its DNS resolver
/// `fd7a:115c:a1e0::53`. An IPv4-mapped address is never in it.
fn tailscale_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    s[..3] == [0xfd7a, 0x115c, 0xa1e0]
        && ip != Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0x53)
}

/// The Rex server on this computer, while it may connect out through its Tailscale node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TailnetRelay {
    /// Its own Unix socket.
    pub socket_path: PathBuf,
    /// The API revision it negotiated, which names the upgrade protocol.
    pub api_revision: u32,
    /// The connection it was published for; a new connection publishes it again.
    pub epoch: u64,
}

impl TailnetRelay {
    /// The protocol the route upgrades to on this revision, or none before the route.
    pub fn protocol(&self) -> Option<&'static str> {
        match self.api_revision {
            r if r >= BYTES_API_REVISION => Some("rex.bytes.v1"),
            r if r >= MIN_API_REVISION => Some("rex.tailnet.tcp.v1"),
            _ => None,
        }
    }
}

/// Why a dial through the local server did not connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialError {
    /// The route is not available now: built-in Tailscale or `outbound` is off, the server is
    /// too old for it, or its socket does not answer. The machine's own network may be used.
    Unavailable(String),
    /// The local server dials only hosts in its own host list, and this is not one.
    NotInHostList { host: String, port: u16 },
    /// Anything else. Never followed by a direct attempt.
    Failed(String),
}

impl DialError {
    /// Whether the caller may try the machine's own network instead.
    pub fn falls_back(&self) -> bool {
        matches!(self, Self::Unavailable(_))
    }
}

impl std::fmt::Display for DialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(why) => write!(
                f,
                "this computer's Rex server cannot connect out through its Tailscale now ({why})"
            ),
            Self::NotInHostList { host, port } => write!(
                f,
                "this computer's Rex server connects through its Tailscale only to hosts in its own host list, and {host}:{port} is not one. Share this host from Settings > Remote Hosts, or turn off Connect through this server's Tailscale in Settings > Server"
            ),
            Self::Failed(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for DialError {}

/// Ask the server on `relay`'s socket for a stream to `target`. On success, every byte of the
/// returned stream belongs to the destination's connection.
pub async fn dial(
    relay: &TailnetRelay,
    target: &TailnetTarget,
) -> Result<PrefixedStream<Box<dyn crate::transport::Io>>, DialError> {
    if !crate::platform::local::TAILNET_RELAY {
        return Err(DialError::Unavailable("not on this platform".into()));
    }
    let Some(protocol) = relay.protocol() else {
        return Err(DialError::Unavailable("server older than API 32".into()));
    };
    let stream = crate::platform::local::connect(&relay.socket_path)
        .await
        .map_err(|e| DialError::Unavailable(format!("local socket: {}", io_kind(&e))))?;
    upgrade(stream, target, protocol).await
}

/// The kind of a connection error, without a path or anything else it may name.
fn io_kind(error: &anyhow::Error) -> String {
    error
        .downcast_ref::<std::io::Error>()
        .map_or_else(|| "unavailable".into(), |e| e.kind().to_string())
}

/// The upgrade request: fixed headers, the destination in the query, nothing else.
pub fn request(target: &TailnetTarget, protocol: &str) -> String {
    format!(
        "GET {} HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: {protocol}\r\n\r\n",
        target.path()
    )
}

/// Send the upgrade request on `stream` and read the answer.
pub async fn upgrade<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    target: &TailnetTarget,
    protocol: &str,
) -> Result<PrefixedStream<S>, DialError> {
    let lost = |e: std::io::Error| {
        DialError::Failed(format!("the tailnet dial was cut off ({})", e.kind()))
    };
    stream
        .write_all(request(target, protocol).as_bytes())
        .await
        .map_err(lost)?;
    stream.flush().await.map_err(lost)?;
    let mut buffer = Vec::with_capacity(1024);
    let end = loop {
        if let Some(end) = find(&buffer, b"\r\n\r\n") {
            break end;
        }
        if buffer.len() >= MAX_HEAD {
            return Err(malformed("too long"));
        }
        let mut chunk = [0u8; 1024];
        let room = (MAX_HEAD + 4 - buffer.len()).min(chunk.len());
        let n = stream.read(&mut chunk[..room]).await.map_err(lost)?;
        if n == 0 {
            return Err(malformed("it ended early"));
        }
        buffer.extend_from_slice(&chunk[..n]);
    };
    if end > MAX_HEAD {
        return Err(malformed("too long"));
    }
    let head = Head::parse(&buffer[..end])?;
    let rest = buffer.split_off(end + 4);
    if head.status == 101 {
        if head.version != "HTTP/1.1" {
            return Err(malformed("a switch outside HTTP/1.1"));
        }
        let connection = head.values("connection");
        let upgrade = head.values("upgrade");
        let upgraded = connection
            .iter()
            .flat_map(|v| v.split(','))
            .any(|t| t.trim().eq_ignore_ascii_case("upgrade"));
        let named = upgrade.len() == 1 && upgrade[0].trim().eq_ignore_ascii_case(protocol);
        if !upgraded || !named {
            return Err(malformed("it did not switch to the protocol asked for"));
        }
        return Ok(PrefixedStream::new(rest, stream));
    }
    let code = match head.status {
        400 | 403 => error_code(&head, rest, &mut stream).await,
        _ => None,
    };
    Err(classify(head.status, code.as_deref(), target))
}

/// What a refusal means. `code` is the error body's `code`, when it has one.
pub fn classify(status: u16, code: Option<&str>, target: &TailnetTarget) -> DialError {
    match (status, code) {
        (404, _) => DialError::Unavailable("a server too old for the route".into()),
        (409, _) => DialError::Unavailable("its Tailscale or outbound is off".into()),
        (400, Some("not_supported")) => {
            DialError::Unavailable("it cannot run built-in Tailscale".into())
        }
        (403, Some("refused")) => DialError::NotInHostList {
            host: target.host.clone(),
            port: target.port,
        },
        (400, Some("bad_request")) => DialError::Failed(format!(
            "this computer's Rex server does not take {} as a tailnet name or address",
            target.host
        )),
        (502, _) => DialError::Failed(format!(
            "this computer's Rex server could not reach {}:{} over its Tailscale",
            target.host, target.port
        )),
        (300..=399, _) => DialError::Failed(
            "this computer's Rex server answered the tailnet dial with a redirect, which is never followed".into(),
        ),
        (status, _) => DialError::Failed(format!(
            "this computer's Rex server refused the tailnet dial (status {status})"
        )),
    }
}

fn malformed(why: &str) -> DialError {
    DialError::Failed(format!(
        "this computer's Rex server answered the tailnet dial in a form this client does not accept: {why}"
    ))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// A response's status line and headers.
#[derive(Debug)]
struct Head {
    version: &'static str,
    status: u16,
    headers: Vec<(String, String)>,
}

impl Head {
    fn parse(bytes: &[u8]) -> Result<Self, DialError> {
        let text = std::str::from_utf8(bytes).map_err(|_| malformed("not text"))?;
        let mut lines = text.split("\r\n");
        let status_line = lines.next().unwrap_or_default();
        let mut parts = status_line.splitn(3, ' ');
        let version = match parts.next().unwrap_or_default() {
            "HTTP/1.1" => "HTTP/1.1",
            "HTTP/1.0" => "HTTP/1.0",
            _ => return Err(malformed("no status line")),
        };
        let code = parts.next().unwrap_or_default();
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(malformed("no status line"));
        }
        let status = code.parse().map_err(|_| malformed("no status line"))?;
        // A bare line feed or another control character in the reason is not HTTP/1.1.
        if parts
            .next()
            .is_some_and(|reason| reason.chars().any(|c| c.is_control() && c != '\t'))
        {
            return Err(malformed("a status line with a control character"));
        }
        let mut headers = Vec::new();
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                return Err(malformed("a header without a name"));
            };
            let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
            if name.is_empty() || !name.bytes().all(token) {
                return Err(malformed("a header with a bad name"));
            }
            if value.chars().any(|c| c.is_control() && c != '\t') {
                return Err(malformed("a header with a control character"));
            }
            // Only HTTP's own whitespace around a value, never other Unicode spaces.
            let value = value.trim_matches([' ', '\t']);
            headers.push((name.to_ascii_lowercase(), value.to_owned()));
        }
        let head = Self {
            version,
            status,
            headers,
        };
        // One length, all digits: two lengths, even equal ones, or a length beside a transfer
        // coding frame the body two ways.
        match head.values("content-length")[..] {
            [] => {}
            [_] if !head.values("transfer-encoding").is_empty() => {
                return Err(malformed("both a Content-Length and a Transfer-Encoding"));
            }
            [length] if !length.is_empty() && length.bytes().all(|b| b.is_ascii_digit()) => {}
            _ => return Err(malformed("an unclear Content-Length")),
        }
        Ok(head)
    }

    fn values(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }
}

/// The `code` of a refusal's JSON body (`{"error": "...", "code": "..."}`), read within
/// [`MAX_BODY`]. Only the code is kept; the message is the server's and is never shown.
async fn error_code<S: AsyncRead + Unpin>(
    head: &Head,
    mut body: Vec<u8>,
    stream: &mut S,
) -> Option<String> {
    let length: usize = head.values("content-length").first()?.parse().ok()?;
    if length > MAX_BODY {
        return None;
    }
    while body.len() < length {
        let mut chunk = [0u8; 1024];
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    let value: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let code = value.get("code")?.as_str()?;
    (code.len() <= 64 && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .then(|| code.to_owned())
}

/// A stream that first yields the bytes read past the response head, then its own.
pub struct PrefixedStream<S> {
    prefix: Vec<u8>,
    at: usize,
    inner: S,
}

impl<S> PrefixedStream<S> {
    pub fn new(prefix: Vec<u8>, inner: S) -> Self {
        Self {
            prefix,
            at: 0,
            inner,
        }
    }

    /// The bytes not yet read from the prefix.
    pub fn pending(&self) -> &[u8] {
        &self.prefix[self.at..]
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for PrefixedStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = &mut *self;
        if this.at < this.prefix.len() {
            let n = buf.remaining().min(this.prefix.len() - this.at);
            buf.put_slice(&this.prefix[this.at..this.at + n]);
            this.at += n;
            if this.at == this.prefix.len() {
                this.prefix = Vec::new();
                this.at = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for PrefixedStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests;
