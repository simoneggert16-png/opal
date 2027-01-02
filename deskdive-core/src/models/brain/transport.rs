//! Shared transport for model streams. Dropping a stream drops its producer and socket.
use std::{future::Future, io, net::SocketAddr, time::Duration};

use futures::{
    FutureExt, SinkExt, StreamExt, TryStreamExt,
    io::{AsyncBufReadExt, AsyncReadExt},
    stream,
};
use reqwest::{
    Client, RequestBuilder,
    header::{CONTENT_TYPE, HeaderMap, HeaderValue},
};
use serde_json::Value;
use tokio::{
    net::TcpStream,
    sync::mpsc,
    time::{Instant, sleep_until},
};

const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 10;
const DEFAULT_HTTP_HEADER_TIMEOUT_SECS: u64 = 15;
const DEFAULT_STREAM_IDLE_TIMEOUT_SECS: u64 = 20;
const DEFAULT_STREAM_TOTAL_TIMEOUT_SECS: u64 = 120;
const MAX_RETRY_AFTER_SECS: u64 = 3;

fn timeout_from_env(name: &str, default_secs: u64) -> Duration {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .map(Duration::from_secs)
        .unwrap_or_else(|| Duration::from_secs(default_secs))
}

fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let raw = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let secs = raw.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS)))
}

fn is_transient_send_error(err: &reqwest::Error) -> bool {
    if err.is_timeout() || err.is_connect() {
        return true;
    }
    let mut source = std::error::Error::source(err);
    while let Some(curr) = source {
        if let Some(io_err) = curr.downcast_ref::<io::Error>()
            && matches!(
                io_err.kind(),
                io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::BrokenPipe
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::UnexpectedEof
            )
        {
            return true;
        }
        source = curr.source();
    }
    false
}
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls,
    tungstenite::{
        Error as WsError, Message, client::IntoClientRequest, error::ProtocolError,
        protocol::frame::coding::CloseCode,
    },
};
use url::Url;

use crate::models::{Ctx, ModelError, Output};

pub struct Events<T>(mpsc::Sender<Result<T, ModelError>>);

impl<T> Events<T> {
    pub async fn emit(&self, event: T) -> Result<(), ModelError> {
        self.0
            .send(Ok(event))
            .await
            .map_err(|_| ModelError::Cancelled)
    }
}

async fn scoped<T>(
    ctx: &Ctx,
    task: impl Future<Output = Result<T, ModelError>>,
) -> Result<T, ModelError> {
    tokio::select! {
        biased;
        _ = ctx.cancellation_token.cancelled() => Err(ModelError::Cancelled),
        _ = sleep_until(ctx.deadline) => Err(ModelError::DeadlineExceeded),
        result = task => result,
    }
}

pub fn output<T: Send + 'static, F>(ctx: Ctx, run: impl FnOnce(Events<T>) -> F) -> Output<T>
where
    F: Future<Output = Result<(), ModelError>> + Send + 'static,
{
    let (tx, rx) = mpsc::channel(8);
    let work = run(Events(tx.clone()));
    let driver = async move {
        if let Err(error) = work.await {
            let _ = tx.send(Err(error)).await;
        }
    }
    .fuse()
    .boxed();
    stream::try_unfold((ctx, rx, driver), |(ctx, mut rx, mut driver)| async move {
        let next = scoped(&ctx, async {
            tokio::select! {
                biased;
                item = rx.recv() => item,
                () = &mut driver => rx.recv().await,
            }
            .transpose()
        })
        .await?;
        Ok(next.map(|value| (value, (ctx, rx, driver))))
    })
    .boxed()
}

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(in crate::models) async fn connect_tcp(url: &Url) -> io::Result<TcpStream> {
    let (preferred, other) = resolve_tcp(url).await?;
    connect_addresses(&preferred, &other).await
}

async fn resolve_tcp(url: &Url) -> io::Result<(Vec<SocketAddr>, Vec<SocketAddr>)> {
    let host = url
        .host_str()
        .ok_or(io::ErrorKind::InvalidInput)?
        .trim_matches(['[', ']']);
    let port = url
        .port_or_known_default()
        .ok_or(io::ErrorKind::InvalidInput)?;
    let mut addrs = tokio::net::lookup_host((host, port)).await?.peekable();
    let first = addrs
        .peek()
        .ok_or(io::ErrorKind::AddrNotAvailable)?
        .is_ipv4();
    Ok(addrs.partition(|addr| addr.is_ipv4() == first))
}

/// Don't wait for every IPv6 address to time out before trying IPv4, or vice versa.
async fn connect_addresses(
    preferred: &[SocketAddr],
    other: &[SocketAddr],
) -> io::Result<TcpStream> {
    let connect = TcpStream::connect(preferred);
    if other.is_empty() {
        return connect.await;
    }
    tokio::pin!(connect);
    tokio::select! {
        result = &mut connect => match result {
            Ok(socket) => Ok(socket),
            Err(_) => TcpStream::connect(other).await,
        },
        _ = tokio::time::sleep(Duration::from_millis(200)) => {
            let fallback = TcpStream::connect(other);
            tokio::pin!(fallback);
            futures::future::select_ok([connect, fallback]).await.map(|(socket, _)| socket)
        }
    }
}

#[derive(Clone, Debug)]
pub struct Transport {
    client: Client,
    base: Url,
    headers: HeaderMap,
}

pub fn parse_endpoint(endpoint: &str) -> Result<Url, ModelError> {
    let base =
        Url::parse(endpoint).map_err(|_| ModelError::Config("Invalid model endpoint".into()))?;
    if !matches!(base.scheme(), "http" | "https" | "ws" | "wss")
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(ModelError::Config(
            "Expected an HTTP or WebSocket base URL without credentials, query or fragment".into(),
        ));
    }
    Ok(base)
}

fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

impl Transport {
    pub fn new(
        endpoint: &str,
        key: Option<&str>,
        header: &'static str,
    ) -> Result<Self, ModelError> {
        let base = parse_endpoint(endpoint)?;
        if key.is_some()
            && matches!(base.scheme(), "http" | "ws")
            && !is_loopback_host(&base)
        {
            return Err(ModelError::Config(
                "Refusing to send API credentials over unencrypted non-loopback HTTP/WS endpoint. Use https:// or wss://."
                    .into(),
            ));
        }
        let mut headers = HeaderMap::new();
        if let Some(key) = key {
            let raw = if header == "authorization" {
                format!("Bearer {key}")
            } else {
                key.to_owned()
            };
            let mut value = HeaderValue::from_str(&raw)
                .map_err(|_| ModelError::Config("Invalid API key format".into()))?;
            value.set_sensitive(true);
            headers.insert(header, value);
        }
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            .tcp_nodelay(true)
            .tcp_keepalive(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(120))
            .build()
            .map_err(|_| ModelError::Transport("Cannot initialize HTTP client".into()))?;
        Ok(Self {
            client,
            base,
            headers,
        })
    }

    pub fn websocket(&self) -> bool {
        matches!(self.base.scheme(), "ws" | "wss")
    }

    fn url(&self, path: &str) -> String {
        let base = self.base.as_str().trim_end_matches('/');
        if path.is_empty() || self.base.path().trim_end_matches('/').ends_with(path) {
            base.to_owned()
        } else {
            format!("{base}{path}")
        }
    }

    pub fn post(&self, path: &str) -> RequestBuilder {
        self.client
            .post(self.url(path))
            .headers(self.headers.clone())
    }

    /// Pre-establish TCP + TLS + HTTP/2 connection in the background so the first executor
    /// request pays 0 ms handshake latency.
    pub fn warmup_background(&self) {
        if self.websocket() {
            return;
        }
        let client = self.client.clone();
        let url = self.base.as_str().to_owned();
        tokio::spawn(async move {
            let _ = client
                .head(&url)
                .timeout(Duration::from_secs(4))
                .send()
                .await;
        });
    }

    #[allow(dead_code)]
    pub async fn connect(&self, path: &str) -> Result<Socket, ModelError> {
        self.connect_with_retry(path, false).await
    }

    pub(in crate::models) async fn connect_with_retry(
        &self,
        path: &str,
        retry_once: bool,
    ) -> Result<Socket, ModelError> {
        let url = self.url(path);
        let mut retry = retry_once;
        loop {
            let mut request = url
                .as_str()
                .into_client_request()
                .map_err(|_| ModelError::Config("Invalid WebSocket endpoint".into()))?;
            request.headers_mut().extend(self.headers.clone());
            let (preferred, other) = resolve_tcp(&self.base).await.map_err(|_| {
                ModelError::Transport("DNS lookup failed for WebSocket endpoint".into())
            })?;
            let socket = connect_addresses(&preferred, &other)
                .await
                .map_err(|_| ModelError::Transport("Cannot reach WebSocket endpoint".into()))?;
            let _ = socket.set_nodelay(true);
            let error = match client_async_tls(request, socket).await {
                Ok((socket, _)) => return Ok(socket),
                Err(error) => error,
            };
            let (message, retryable) = handshake_error(error);
            if !retry || !retryable {
                return Err(ModelError::Transport(message));
            }
            retry = false;
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }
}

fn handshake_error(error: WsError) -> (String, bool) {
    if let WsError::Http(response) = error {
        let code = response.status().as_u16();
        let message = match code {
            401 | 403 => format!("WebSocket handshake rejected (HTTP {code}). Check your API key."),
            _ => format!("WebSocket handshake failed (HTTP {code})"),
        };
        return (message, code == 503);
    }
    let reset = match error {
        WsError::Io(error) => matches!(
            error.kind(),
            io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::UnexpectedEof
        ),
        WsError::ConnectionClosed
        | WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => true,
        _ => false,
    };
    let message = if reset {
        "WebSocket connection was reset before handshake completed"
    } else {
        "WebSocket handshake failed"
    };
    (message.into(), reset)
}

pub fn invalid_response() -> ModelError {
    ModelError::Protocol("Malformed model event".into())
}

// Treat even the provider's code and type as untrusted. Reject the entire
// field instead of truncating a credential or URL into a plausible label.
fn error_label(value: &Value) -> Option<String> {
    if value.is_i64() || value.is_u64() {
        return Some(value.to_string());
    }
    let label = value.as_str()?;
    if label.len() > 48
        || label == "error"
        || !label.starts_with(|c: char| c.is_ascii_alphabetic())
        || !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
        || (label.len() >= 16 && label.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return None;
    }
    let lower = label.to_ascii_lowercase();
    if [
        "token",
        "key",
        "secret",
        "bearer",
        "password",
        "credential",
        "auth",
        "sk_",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return None;
    }
    Some(label.to_owned())
}

pub(super) fn provider_message(prefix: &str, error: &Value) -> String {
    match error_label(&error["code"]).or_else(|| error_label(&error["type"])) {
        Some(label) => format!("{prefix} ({label})"),
        None => prefix.to_owned(),
    }
}

fn check_error(value: &Value, prefix: &str) -> Result<(), ModelError> {
    let error = if !value["error"].is_null() {
        &value["error"]
    } else if value["type"] == "error" {
        value
    } else {
        return Ok(());
    };
    Err(ModelError::Protocol(provider_message(prefix, error)))
}

async fn http_error(response: reqwest::Response) -> ModelError {
    let code = response.status().as_u16();
    let status = format!("HTTP {code}");
    // The transcription streaming probe matches these exact strings to retry.
    if matches!(code, 400 | 422 | 501) && response.url().path().ends_with("/audio/transcriptions") {
        return ModelError::Transport(status);
    }
    let mut body = Vec::new();
    let mut reader = response
        .bytes_stream()
        .map_err(io::Error::other)
        .into_async_read()
        .take(4096);
    if reader.read_to_end(&mut body).await.is_ok()
        && let Ok(value) = serde_json::from_slice::<Value>(&body)
    {
        return ModelError::Transport(provider_message(&status, &value["error"]));
    }
    ModelError::Transport(status)
}

fn ws_error(_: WsError) -> ModelError {
    ModelError::Transport("WebSocket connection failed".into())
}

pub async fn send(socket: &mut Socket, value: Value) -> Result<(), ModelError> {
    socket
        .send(Message::text(value.to_string()))
        .await
        .map_err(ws_error)
}

pub async fn receive(socket: &mut Socket) -> Result<Option<Value>, ModelError> {
    while let Some(message) = socket.next().await {
        match message.map_err(ws_error)? {
            Message::Close(Some(frame)) if frame.code != CloseCode::Normal => {
                let code = u16::from(frame.code);
                return Err(ModelError::Transport(format!(
                    "WebSocket closed with code {code}"
                )));
            }
            Message::Close(_) => return Ok(None),
            Message::Ping(_) => socket.flush().await.map_err(ws_error)?,
            msg if msg.is_text() || msg.is_binary() => {
                let value: Value =
                    serde_json::from_slice(&msg.into_data()).map_err(|_| invalid_response())?;
                check_error(&value, "Provider rejected the request")?;
                return Ok(Some(value));
            }
            _ => {}
        }
    }
    Ok(None)
}

/// SSE data records, newline-delimited JSON or a single JSON response. The UTF-8
/// decoder sees complete lines even when a network chunk splits a code point.
pub struct Records {
    lines: stream::BoxStream<'static, io::Result<String>>,
    single: bool,
    idle_timeout: Duration,
    deadline: Instant,
    pub done: bool,
}

impl Records {
    pub async fn send(request: RequestBuilder) -> Result<Self, ModelError> {
        let header_timeout = timeout_from_env(
            "DESKDIVE_HTTP_HEADER_TIMEOUT_SECS",
            DEFAULT_HTTP_HEADER_TIMEOUT_SECS,
        );
        let idle_timeout = timeout_from_env(
            "DESKDIVE_STREAM_IDLE_TIMEOUT_SECS",
            DEFAULT_STREAM_IDLE_TIMEOUT_SECS,
        );
        let total_timeout = timeout_from_env(
            "DESKDIVE_STREAM_TOTAL_TIMEOUT_SECS",
            DEFAULT_STREAM_TOTAL_TIMEOUT_SECS,
        );
        Self::send_with_timeouts(request, header_timeout, idle_timeout, total_timeout).await
    }

    pub(crate) async fn send_with_timeouts(
        request: RequestBuilder,
        header_timeout: Duration,
        idle_timeout: Duration,
        total_timeout: Duration,
    ) -> Result<Self, ModelError> {
        let backoffs = [Duration::from_millis(300), Duration::from_millis(850)];
        let mut attempt = 0usize;
        let response = loop {
            let cloned = request.try_clone();
            let req = match cloned {
                Some(c) => c,
                None => {
                    // Non-cloneable stream body: send directly without retry.
                    let resp = tokio::time::timeout(header_timeout, request.send())
                        .await
                        .map_err(|_| ModelError::Transport("HTTP response timed out".into()))?
                        .map_err(|_| ModelError::Transport("HTTP request failed".into()))?;
                    if !resp.status().is_success() {
                        return Err(http_error(resp).await);
                    }
                    break resp;
                }
            };
            match tokio::time::timeout(header_timeout, req.send()).await {
                Ok(Ok(resp)) if resp.status().is_success() => break resp,
                Ok(Ok(resp)) => {
                    let code = resp.status().as_u16();
                    let retry_after = matches!(code, 429 | 503)
                        .then(|| parse_retry_after(resp.headers()))
                        .flatten();
                    let is_transcription = resp.url().path().ends_with("/audio/transcriptions");
                    let retryable = !is_transcription
                        && (retry_after.is_some()
                            || (matches!(code, 429 | 500 | 502 | 503 | 504)
                                && !is_loopback_host(resp.url())));
                    if retryable && attempt < backoffs.len() {
                        let delay = retry_after.unwrap_or(backoffs[attempt]);
                        tokio::time::sleep(delay).await;
                        attempt += 1;
                        continue;
                    }
                    return Err(http_error(resp).await);
                }
                Ok(Err(err)) if is_transient_send_error(&err) && attempt < backoffs.len() => {
                    tokio::time::sleep(backoffs[attempt]).await;
                    attempt += 1;
                    continue;
                }
                Ok(Err(_)) => return Err(ModelError::Transport("HTTP request failed".into())),
                Err(_) if attempt < backoffs.len() => {
                    tokio::time::sleep(backoffs[attempt]).await;
                    attempt += 1;
                    continue;
                }
                Err(_) => return Err(ModelError::Transport("HTTP response timed out".into())),
            }
        };
        let single = response
            .headers()
            .get(CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
        let reader = response
            .bytes_stream()
            .map_err(io::Error::other)
            .into_async_read();
        let lines = futures::io::BufReader::new(reader).lines().boxed();
        Ok(Self {
            lines,
            single,
            idle_timeout,
            deadline: Instant::now() + total_timeout,
            done: false,
        })
    }

    pub async fn next(&mut self) -> Result<Option<Value>, ModelError> {
        if self.done {
            return Ok(None);
        }
        let mut data = String::new();
        loop {
            let now = Instant::now();
            if now >= self.deadline {
                return Err(ModelError::Transport(
                    "HTTP stream exceeded total timeout".into(),
                ));
            }
            let remaining = self.deadline.saturating_duration_since(now);
            let step_timeout = self.idle_timeout.min(remaining);
            let maybe_line = match tokio::time::timeout(step_timeout, self.lines.next()).await {
                Ok(item) => item,
                Err(_) => {
                    let msg = if remaining <= self.idle_timeout {
                        "HTTP stream exceeded total timeout"
                    } else {
                        "HTTP stream stalled (idle timeout)"
                    };
                    return Err(ModelError::Transport(msg.into()));
                }
            };
            let Some(line) = maybe_line else {
                break;
            };
            let line = line.map_err(|_| ModelError::Transport("HTTP stream interrupted".into()))?;
            if self.single {
                data.push_str(&line);
                data.push('\n');
            } else if line.is_empty() {
                if !data.trim().is_empty() {
                    break;
                }
                data.clear();
            } else if let Some(field) = line.strip_prefix("data:") {
                data.push_str(field.trim_start());
                data.push('\n');
            } else if line.starts_with([':', ' '])
                || line.starts_with("event:")
                || line.starts_with("id:")
                || line.starts_with("retry:")
            {
                continue;
            } else {
                data = line;
                break;
            }
        }
        let data = data.trim();
        if data == "[DONE]" {
            self.done = true;
            return Ok(None);
        }
        if data.is_empty() {
            return Ok(None);
        }
        let value: Value = serde_json::from_str(data).map_err(|_| invalid_response())?;
        check_error(&value, "Provider reported an error")?;
        Ok(Some(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_http_and_websocket_headers() {
        for header in ["authorization", "x-goog-api-key", "x-api-key"] {
            let client = Transport::new(
                "https://example.test",
                Some("not-a-real-credential"),
                header,
            )
            .unwrap();
            assert!(!format!("{client:?}").contains("not-a-real-credential"));
        }
    }

    #[test]
    fn pentest_blocks_cleartext_credentials_on_remote_http_and_ws() {
        for remote in [
            "http://api.example.com/v1",
            "http://192.168.1.50:8080/v1",
            "ws://evil.example.com/ws",
        ] {
            assert!(
                Transport::new(remote, Some("secret-token"), "authorization").is_err(),
                "must refuse sending API key over cleartext remote endpoint: {remote}"
            );
            // Without credentials, LAN/local compatible servers remain allowed
            assert!(Transport::new(remote, None, "authorization").is_ok());
        }
        // Loopback HTTP/WS and remote HTTPS/WSS with credentials remain allowed
        for allowed in [
            "http://127.0.0.1:8080/v1",
            "http://localhost:11434/v1",
            "ws://[::1]:8765/ws",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "wss://generativelanguage.googleapis.com",
        ] {
            assert!(
                Transport::new(allowed, Some("secret-token"), "x-goog-api-key").is_ok(),
                "expected allowed endpoint: {allowed}"
            );
        }
    }

    #[test]
    fn retry_after_clamps_to_three_seconds() {
        let mut h = HeaderMap::new();
        h.insert(reqwest::header::RETRY_AFTER, HeaderValue::from_static("2"));
        assert_eq!(parse_retry_after(&h), Some(Duration::from_secs(2)));
        h.insert(reqwest::header::RETRY_AFTER, HeaderValue::from_static("60"));
        assert_eq!(parse_retry_after(&h), Some(Duration::from_secs(3)));
        h.insert(
            reqwest::header::RETRY_AFTER,
            HeaderValue::from_static("invalid"),
        );
        assert_eq!(parse_retry_after(&h), None);
    }

    #[tokio::test]
    async fn stalled_sse_stream_fails_fast_on_idle_timeout() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                )
                .await;
            tokio::time::sleep(Duration::from_millis(800)).await;
        });

        let transport = Transport::new(&format!("http://{addr}"), None, "authorization").unwrap();
        let mut records = Records::send_with_timeouts(
            transport.post("/stream"),
            Duration::from_secs(2),
            Duration::from_millis(120),
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let err = records.next().await.unwrap_err();
        assert!(
            matches!(err, ModelError::Transport(ref msg) if msg.contains("idle timeout")),
            "expected idle timeout error, got {err:?}"
        );
        server.abort();
    }

    #[tokio::test]
    async fn chunked_stream_within_idle_timeout_succeeds_past_idle_duration() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
            for i in 0..4 {
                tokio::time::sleep(Duration::from_millis(55)).await;
                let chunk = format!("data: {{\"n\":{i}}}\n\n");
                sock.write_all(chunk.as_bytes()).await.unwrap();
                sock.flush().await.unwrap();
            }
            sock.write_all(b"data: [DONE]\n\n").await.unwrap();
        });

        let transport = Transport::new(&format!("http://{addr}"), None, "authorization").unwrap();
        // Total stream time ~220ms > 120ms idle timeout, but each chunk arrives in 55ms < 120ms.
        let mut records = Records::send_with_timeouts(
            transport.post("/stream"),
            Duration::from_secs(2),
            Duration::from_millis(120),
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let mut seen = Vec::new();
        while let Some(v) = records.next().await.unwrap() {
            seen.push(v["n"].as_i64().unwrap());
        }
        assert_eq!(seen, vec![0, 1, 2, 3]);
        assert!(records.done);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn trickle_stream_exceeding_total_cap_fails_cleanly() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                )
                .await;
            for i in 0..20 {
                tokio::time::sleep(Duration::from_millis(45)).await;
                let chunk = format!("data: {{\"n\":{i}}}\n\n");
                if sock.write_all(chunk.as_bytes()).await.is_err() {
                    break;
                }
            }
        });

        let transport = Transport::new(&format!("http://{addr}"), None, "authorization").unwrap();
        let mut records = Records::send_with_timeouts(
            transport.post("/stream"),
            Duration::from_secs(2),
            Duration::from_millis(200),
            Duration::from_millis(180),
        )
        .await
        .unwrap();
        let mut hit_total_timeout = false;
        loop {
            match records.next().await {
                Ok(Some(_)) => continue,
                Ok(None) => break,
                Err(ModelError::Transport(msg)) if msg.contains("total timeout") => {
                    hit_total_timeout = true;
                    break;
                }
                Err(other) => panic!("unexpected error: {other:?}"),
            }
        }
        assert!(hit_total_timeout);
        server.abort();
    }

    #[tokio::test]
    async fn retry_after_header_is_respected_on_429() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for attempt in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let resp = if attempt == 0 {
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}"
                };
                sock.write_all(resp.as_bytes()).await.unwrap();
                let _ = sock.shutdown().await;
            }
        });

        let start = Instant::now();
        let transport = Transport::new(&format!("http://{addr}"), None, "authorization").unwrap();
        let mut records = Records::send_with_timeouts(
            transport.post("/test"),
            Duration::from_secs(2),
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        let value = records.next().await.unwrap().unwrap();
        assert_eq!(value["ok"], true);
        assert!(
            start.elapsed() >= Duration::from_millis(900),
            "expected Retry-After delay, elapsed {:?}",
            start.elapsed()
        );
        server.await.unwrap();
    }
}
