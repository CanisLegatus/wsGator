use futures::{SinkExt, StreamExt};
use std::{
    fmt,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpStream, lookup_host},
    time::{Instant, timeout_at},
};
use tokio_tungstenite::{
    MaybeTlsStream, client_async_with_config,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};
use url::{Host, Url};

const TOTAL_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_MESSAGE_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeReport {
    pub tcp_latency: Duration,
    pub tls_latency: Option<Duration>,
    pub upgrade_latency: Duration,
    /// Time from sending Ping to receiving the corresponding Pong.
    pub heartbeat_latency: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeError {
    InvalidUrl,
    PlaintextRequiresLoopback,
    Resolve,
    Connect,
    Tls,
    Upgrade,
    Heartbeat,
    Close,
    Deadline(&'static str),
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidUrl => {
                "expected an explicit ws:// or wss:// URL without credentials, query or fragment"
            }
            Self::PlaintextRequiresLoopback => "ws:// is available only for a loopback IP address",
            Self::Resolve => "could not resolve the host",
            Self::Connect => "could not establish the TCP connection",
            Self::Tls => "TLS validation or negotiation failed",
            Self::Upgrade => "WebSocket Upgrade was not accepted",
            Self::Heartbeat => "WebSocket heartbeat failed",
            Self::Close => "could not send WebSocket Close",
            Self::Deadline(_) => "five-second probe deadline exceeded",
        })
    }
}

impl ProbeError {
    pub fn stage(self) -> &'static str {
        match self {
            Self::InvalidUrl | Self::PlaintextRequiresLoopback => "input",
            Self::Resolve => "dns",
            Self::Connect => "tcp",
            Self::Tls => "tls",
            Self::Upgrade => "upgrade",
            Self::Heartbeat => "pong",
            Self::Close => "close",
            Self::Deadline(stage) => stage,
        }
    }
}

fn connector(roots: rustls::RootCertStore) -> Result<tokio_rustls::TlsConnector, ProbeError> {
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| ProbeError::Tls)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(tokio_rustls::TlsConnector::from(Arc::new(config)))
}

/// Check a single WebSocket endpoint that the caller is authorized to probe.
pub async fn probe(raw_url: &str) -> Result<ProbeReport, ProbeError> {
    probe_with(raw_url, None).await
}

async fn probe_with(
    raw_url: &str,
    fixture_roots: Option<rustls::RootCertStore>,
) -> Result<ProbeReport, ProbeError> {
    probe_once(raw_url, Instant::now() + TOTAL_TIMEOUT, fixture_roots).await
}

async fn within<T>(
    deadline: Instant,
    stage: &'static str,
    future: impl std::future::Future<Output = T>,
) -> Result<T, ProbeError> {
    if Instant::now() >= deadline {
        return Err(ProbeError::Deadline(stage));
    }
    let value = timeout_at(deadline, future)
        .await
        .map_err(|_| ProbeError::Deadline(stage))?;
    if Instant::now() >= deadline {
        Err(ProbeError::Deadline(stage))
    } else {
        Ok(value)
    }
}

async fn probe_once(
    raw_url: &str,
    deadline: Instant,
    fixture_roots: Option<rustls::RootCertStore>,
) -> Result<ProbeReport, ProbeError> {
    let (scheme, remainder) = raw_url.split_once("://").ok_or(ProbeError::InvalidUrl)?;
    let authority = remainder.split(['/', '?', '#']).next().unwrap_or_default();
    if !matches!(scheme, "ws" | "wss")
        || authority.is_empty()
        || authority.contains('@')
        || raw_url
            .bytes()
            .any(|byte| byte.is_ascii_control() || matches!(byte, b' ' | b'\\'))
    {
        return Err(ProbeError::InvalidUrl);
    }
    let url = Url::parse(raw_url).map_err(|_| ProbeError::InvalidUrl)?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(ProbeError::InvalidUrl);
    }
    let host = url.host().ok_or(ProbeError::InvalidUrl)?;
    let port = url.port_or_known_default().ok_or(ProbeError::InvalidUrl)?;
    let request = url
        .as_str()
        .into_client_request()
        .map_err(|_| ProbeError::InvalidUrl)?;
    let ip = match host {
        Host::Ipv4(ip) => Some(IpAddr::V4(ip)),
        Host::Ipv6(ip) => Some(IpAddr::V6(ip)),
        Host::Domain(_) => None,
    };
    if scheme == "ws" && !ip.is_some_and(|ip| ip.is_loopback()) {
        return Err(ProbeError::PlaintextRequiresLoopback);
    }
    let addr = match ip {
        Some(ip) => SocketAddr::new(ip, port),
        None => within(
            deadline,
            "dns",
            lookup_host((url.host_str().ok_or(ProbeError::InvalidUrl)?, port)),
        )
        .await?
        .map_err(|_| ProbeError::Resolve)?
        .next()
        .ok_or(ProbeError::Resolve)?,
    };
    let tcp_start = Instant::now();
    let tcp = within(deadline, "tcp", TcpStream::connect(addr))
        .await?
        .map_err(|_| ProbeError::Connect)?;
    let tcp_latency = tcp_start.elapsed();
    let (stream, tls_latency) = if scheme == "wss" {
        use rustls::pki_types::ServerName;
        let name = match ip {
            Some(ip) => ServerName::IpAddress(ip.into()),
            None => ServerName::try_from(url.host_str().ok_or(ProbeError::InvalidUrl)?.to_owned())
                .map_err(|_| ProbeError::InvalidUrl)?,
        };
        let roots = fixture_roots.unwrap_or_else(|| {
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
        });
        let tls_start = Instant::now();
        let tls = within(deadline, "tls", connector(roots)?.connect(name, tcp))
            .await?
            .map_err(|_| ProbeError::Tls)?;
        (MaybeTlsStream::Rustls(tls), Some(tls_start.elapsed()))
    } else {
        (MaybeTlsStream::Plain(tcp), None)
    };
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_SIZE))
        .max_frame_size(Some(MAX_MESSAGE_SIZE));
    let upgrade_start = Instant::now();
    let (mut socket, _) = within(
        deadline,
        "upgrade",
        client_async_with_config(request, stream, Some(config)),
    )
    .await?
    .map_err(|_| ProbeError::Upgrade)?;
    let upgrade_latency = upgrade_start.elapsed();

    // A fresh, fixed-size token distinguishes the reply from unsolicited Pongs.
    let mut ping_payload = [0u8; 16];
    rustls::crypto::ring::default_provider()
        .secure_random
        .fill(&mut ping_payload)
        .map_err(|_| ProbeError::Heartbeat)?;
    let heartbeat_start = Instant::now();
    within(
        deadline,
        "pong",
        socket.send(Message::Ping(ping_payload.to_vec().into())),
    )
    .await?
    .map_err(|_| ProbeError::Heartbeat)?;
    let heartbeat_latency = loop {
        match within(deadline, "pong", socket.next()).await? {
            Some(Ok(Message::Pong(payload))) if payload.as_ref() == ping_payload => {
                break heartbeat_start.elapsed();
            }
            Some(Ok(Message::Pong(_) | Message::Text(_) | Message::Binary(_))) => {}
            // Reading again after an incoming Ping would flush tungstenite's automatic Pong.
            _ => return Err(ProbeError::Heartbeat),
        }
    };

    within(deadline, "close", socket.send(Message::Close(None)))
        .await?
        .map_err(|_| ProbeError::Close)?;
    Ok(ProbeReport {
        tcp_latency,
        tls_latency,
        upgrade_latency,
        heartbeat_latency,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    async fn serve<S>(stream: S)
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let mut ws = accept_async(stream).await.unwrap();
        let first = ws.next().await.unwrap().unwrap();
        assert!(matches!(first, Message::Ping(ref data) if data.len() == 16));
        ws.flush().await.unwrap();
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(_)))));
        let _ = ws.flush().await;
    }

    async fn tls_fixture(
        names: Vec<String>,
        handshake_succeeds: bool,
    ) -> (String, rustls::RootCertStore, tokio::task::JoinHandle<()>) {
        let generated = rcgen::generate_simple_self_signed(names).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(generated.cert.der().clone()).unwrap();
        let key =
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()));
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![generated.cert.der().clone()], key)
        .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/probe", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(stream).await;
            if handshake_succeeds {
                serve(tls.unwrap()).await;
            } else {
                assert!(tls.is_err());
            }
        });
        (url, roots, task)
    }

    #[tokio::test]
    async fn performs_one_ping_and_close_on_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/probe", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { serve(listener.accept().await.unwrap().0).await });
        let output = probe(&url).await.unwrap();
        assert_eq!(output.tls_latency, None);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn validates_tls_and_reports_upgrade_separately() {
        let (url, roots, task) = tls_fixture(vec!["127.0.0.1".into()], true).await;
        assert!(
            probe_with(&url, Some(roots))
                .await
                .unwrap()
                .tls_latency
                .is_some()
        );
        task.await.unwrap();

        let (url, roots, task) = tls_fixture(vec!["localhost".into()], false).await;
        assert_eq!(
            probe_with(&url, Some(roots)).await.unwrap_err(),
            ProbeError::Tls
        );
        task.await.unwrap();

        let (url, _, task) = tls_fixture(vec!["127.0.0.1".into()], false).await;
        assert_eq!(probe(&url).await.unwrap_err(), ProbeError::Tls);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn rejects_external_plaintext_and_unwanted_uri_parts_before_io() {
        for url in [
            "http://127.0.0.1",
            "ws://127.0.0.1/?secret=value",
            "ws://user@127.0.0.1",
            "ws://127.0.0.1/#fragment",
        ] {
            assert_eq!(probe(url).await.unwrap_err(), ProbeError::InvalidUrl);
        }
        assert_eq!(
            probe("ws://example.invalid").await.unwrap_err(),
            ProbeError::PlaintextRequiresLoopback
        );
    }

    #[tokio::test]
    async fn timeout_preserves_the_active_stage() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            assert!(matches!(socket.next().await, Some(Ok(Message::Ping(_)))));
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let result = probe_once(
            &format!("ws://{addr}/probe"),
            Instant::now() + Duration::from_millis(750),
            None,
        )
        .await;
        assert_eq!(result.unwrap_err(), ProbeError::Deadline("pong"));
        task.abort();
    }

    #[tokio::test]
    async fn does_not_follow_a_redirect() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0_u8; 2048];
            assert!(stream.read(&mut buf).await.unwrap() > 0);
            let detail = format!(
                "HTTP/1.1 302 Found\r\nLocation: ws://{addr}/next\r\nContent-Length: 0\r\n\r\n"
            );
            let _ = stream.write_all(detail.as_bytes()).await;
            assert!(
                tokio::time::timeout(Duration::from_millis(150), listener.accept())
                    .await
                    .is_err()
            );
        });
        assert_eq!(
            probe(&format!("ws://{addr}/first")).await.unwrap_err(),
            ProbeError::Upgrade
        );
        task.await.unwrap();
    }
}
