//! The proxy behind `agents.proxy`: an HTTPS proxy on loopback that lives as long as one
//! `gm run`. For the hosts the policy lists it opens the TLS connection with a certificate of
//! its own, replaces placeholders with values in the request, and masks the values in the
//! answer. Connections to other hosts pass through unopened.
//!
//! What it relies on, since the agent controls the command and its environment:
//! - The certificate authority is made for this run, its key never leaves memory, and it is only
//!   valid for the listed hosts. Nothing is added to the system's trust.
//! - The real server is checked against the system's roots, never against `SSL_CERT_FILE` or
//!   anything else from the environment.
//! - The `Host` header has to be the host connected to: behind a shared CDN another one would
//!   reach somebody else's server.

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::{BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::body::{Body, Frame, Incoming};
use hyper::client::conn::http1::SendRequest;
use hyper::header::{self, HeaderValue};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, TlsConnector};

use super::audit::audit;
use super::protect::{Protected, dns_name};
use super::redact::Redactor;

type Answer = Response<UnsyncBoxBody<Bytes, hyper::Error>>;

/// Told the secret and the host when one goes to the other for the first time.
pub(super) type Log = Box<dyn Fn(&str, &str) + Send + Sync>;

pub(super) struct Proxy {
    env: Vec<(String, String)>,
    dir: PathBuf,
    /// Dropping it stops the proxy.
    _runtime: Option<tokio::runtime::Runtime>,
}

struct Shared {
    secrets: Vec<Protected>,
    redactor: Arc<Redactor>,
    /// The `Proxy-Authorization` this run's commands send.
    auth: String,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
    certs: Mutex<HashMap<String, Arc<rustls::ServerConfig>>>,
    upstream: Arc<rustls::ClientConfig>,
    /// The proxy this machine reaches the internet through, `host:port` and its credentials.
    next: Option<(String, Option<String>)>,
    log: Log,
    seen: Mutex<HashSet<(String, String)>>,
}

impl Proxy {
    pub fn start(root: &Path, agent: &Option<String>, stage: &str, secrets: &[Protected]) -> Result<Proxy> {
        let (root, agent, stage) = (root.to_path_buf(), agent.clone(), stage.to_string());
        let log =
            move |name: &str, host: &str| audit(&root, &agent, "proxy", &stage, &format!("{name} to {host}"), 1, true);
        Self::with(secrets, system_trust()?, Box::new(log))
    }

    pub(super) fn with(secrets: &[Protected], upstream: rustls::ClientConfig, log: Log) -> Result<Proxy> {
        let mut names = Vec::new();
        for t in secrets.iter().flat_map(|s| &s.to) {
            names.push(dns_name(&t.host).map_err(|e| anyhow!(e))?.to_string());
        }
        if names.is_empty() {
            bail!("agents.proxy lists no hosts");
        }
        let (ca_pem, issuer) = authority(names)?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let items = secrets.iter().map(|s| (s.name.clone(), s.item())).collect();
        let shared = Arc::new(Shared {
            secrets: secrets.to_vec(),
            redactor: Arc::new(Redactor::new(&items)),
            auth: format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("gm:{token}"))),
            issuer,
            certs: Mutex::default(),
            upstream: Arc::new(upstream),
            next: next_proxy(),
            log,
            seen: Mutex::default(),
        });
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").context("starting the secrets proxy")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        runtime.spawn(async move {
            let Ok(listener) = TcpListener::from_std(listener) else { return };
            loop {
                match listener.accept().await {
                    Ok((s, _)) => drop(tokio::spawn(connection(shared.clone(), s))),
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        });
        let dir = std::env::temp_dir().join(format!("gm-proxy-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&dir)?;
        let mut p = Proxy { env: Vec::new(), dir, _runtime: Some(runtime) };
        p.env = p.variables(&ca_pem, &format!("http://gm:{token}@127.0.0.1:{port}"))?;
        Ok(p)
    }

    pub fn env(&self) -> impl Iterator<Item = (&str, &str)> {
        self.env.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// What makes a command use the proxy and trust its certificates. Only HTTPS goes through it:
    /// a value never travels in the clear.
    fn variables(&self, ca: &str, url: &str) -> Result<Vec<(String, String)>> {
        let mut all = String::new();
        for c in rustls_native_certs::load_native_certs().certs {
            all.push_str(&pem(&c));
        }
        all.push_str(ca);
        let bundle = self.dir.join("roots.pem");
        std::fs::write(&bundle, all)?;
        // Node adds these to its own roots.
        let before = std::env::var("NODE_EXTRA_CA_CERTS").ok().and_then(|f| std::fs::read_to_string(f).ok());
        let extra = self.dir.join("extra.pem");
        std::fs::write(&extra, format!("{}\n{ca}", before.unwrap_or_default()))?;
        let (bundle, extra) = (bundle.to_string_lossy().to_string(), extra.to_string_lossy().to_string());
        let mut v: Vec<(String, String)> = [
            "SSL_CERT_FILE",
            "CURL_CA_BUNDLE",
            "REQUESTS_CA_BUNDLE",
            "PIP_CERT",
            "GIT_SSL_CAINFO",
            "CARGO_HTTP_CAINFO",
            "AWS_CA_BUNDLE",
            "DENO_CERT",
        ]
        .iter()
        .map(|k| (k.to_string(), bundle.clone()))
        .collect();
        v.push(("NODE_EXTRA_CA_CERTS".into(), extra));
        v.push(("NODE_USE_ENV_PROXY".into(), "1".into()));
        for k in ["HTTPS_PROXY", "https_proxy"] {
            v.push((k.into(), url.into()));
        }
        let kept = env_any(&["NO_PROXY", "no_proxy"]).map(|n| format!("{n},")).unwrap_or_default();
        for k in ["NO_PROXY", "no_proxy"] {
            v.push((k.into(), format!("{kept}localhost,127.0.0.1,::1")));
        }
        // For a `gm run` inside this one, whose proxy goes where this one goes.
        v.push(("GITTEM_NEXT_PROXY".into(), next_proxy_url().unwrap_or_default()));
        Ok(v)
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        if let Some(r) = self._runtime.take() {
            r.shutdown_background();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn env_any(names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()))
}

fn next_proxy_url() -> Option<String> {
    match std::env::var("GITTEM_NEXT_PROXY") {
        Ok(v) => Some(v).filter(|v| !v.is_empty()),
        Err(_) => env_any(&["HTTPS_PROXY", "https_proxy"]),
    }
}

fn next_proxy() -> Option<(String, Option<String>)> {
    let url = next_proxy_url()?;
    let rest = url.strip_prefix("http://").unwrap_or(&url).trim_end_matches('/');
    let (who, at) = rest.rsplit_once('@').map_or((None, rest), |(w, a)| (Some(w), a));
    let at = if at.contains(':') { at.to_string() } else { format!("{at}:80") };
    Some((at, who.map(|w| base64::engine::general_purpose::STANDARD.encode(w))))
}

pub(super) fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Trust for the real servers: the system's, read without looking at the environment.
pub(super) fn system_verifier() -> Result<Arc<dyn ServerCertVerifier>> {
    #[cfg(target_os = "macos")]
    return Ok(Arc::new(rustls_platform_verifier::Verifier::new(provider())?));
    #[cfg(not(target_os = "macos"))]
    {
        let files = [
            "/etc/ssl/certs/ca-certificates.crt",
            "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
            "/etc/pki/tls/certs/ca-bundle.crt",
            "/etc/ssl/ca-bundle.pem",
            "/etc/ssl/cert.pem",
        ];
        let file = files.iter().map(Path::new).find(|f| f.exists()).context("no system certificates found in /etc")?;
        verifier_from(file)
    }
}

/// Trust for the certificates in one file.
pub(super) fn verifier_from(file: &Path) -> Result<Arc<dyn ServerCertVerifier>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_certs_from_paths(Some(file), None).certs);
    Ok(rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider()).build()?)
}

pub(super) fn client_config(v: Arc<dyn ServerCertVerifier>) -> Result<rustls::ClientConfig> {
    let b = rustls::ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions()?;
    Ok(b.dangerous().with_custom_certificate_verifier(v).with_no_client_auth())
}

fn system_trust() -> Result<rustls::ClientConfig> {
    client_config(system_verifier()?)
}

fn pem(der: &[u8]) -> String {
    let b = base64::engine::general_purpose::STANDARD.encode(der);
    let lines: Vec<&str> = b.as_bytes().chunks(64).filter_map(|c| std::str::from_utf8(c).ok()).collect();
    format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
}

/// Valid from yesterday (clocks differ) for a month: longer than any run.
pub(super) fn valid_now(p: &mut rcgen::CertificateParams) {
    let now = Duration::from_millis(crate::sysdetect::now_ms());
    let day = Duration::from_secs(86_400);
    p.not_before = rcgen::date_time_ymd(1970, 1, 1) + (now - day);
    p.not_after = rcgen::date_time_ymd(1970, 1, 1) + (now + day * 30);
}

/// A certificate authority for this run, valid only for `names` and what is under them.
fn authority(names: Vec<String>) -> Result<(String, rcgen::Issuer<'static, rcgen::KeyPair>)> {
    let mut p = rcgen::CertificateParams::new(Vec::new())?;
    p.distinguished_name.push(rcgen::DnType::CommonName, "gm run (this command only)");
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Constrained(0));
    p.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign, rcgen::KeyUsagePurpose::CrlSign];
    p.name_constraints = Some(rcgen::NameConstraints {
        permitted_subtrees: names.into_iter().map(rcgen::GeneralSubtree::DnsName).collect(),
        excluded_subtrees: Vec::new(),
    });
    valid_now(&mut p);
    let key = rcgen::KeyPair::generate()?;
    let cert = p.self_signed(&key)?;
    Ok((pem(cert.der()), rcgen::Issuer::new(p, key)))
}

impl Shared {
    fn server_config(&self, host: &str) -> Result<Arc<rustls::ServerConfig>> {
        let mut certs = self.certs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = certs.get(host) {
            return Ok(c.clone());
        }
        let mut p = rcgen::CertificateParams::new(vec![host.to_string()])?;
        p.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        p.use_authority_key_identifier_extension = true;
        valid_now(&mut p);
        let key = rcgen::KeyPair::generate()?;
        let cert: CertificateDer<'static> = p.signed_by(&key, &self.issuer)?.der().clone();
        let key = PrivateKeyDer::try_from(key.serialize_der()).map_err(|e| anyhow!(e))?;
        let mut c = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)?;
        c.alpn_protocols = vec![b"http/1.1".to_vec()];
        let c = Arc::new(c);
        certs.insert(host.to_string(), c.clone());
        Ok(c)
    }

    async fn dial(&self, host: &str, port: u16) -> Result<TcpStream> {
        let to = format!("{host}:{port}");
        let Some((at, who)) = &self.next else { return Ok(TcpStream::connect(to).await?) };
        let mut s = TcpStream::connect(at).await?;
        let who = who.as_ref().map(|w| format!("Proxy-Authorization: Basic {w}\r\n")).unwrap_or_default();
        s.write_all(format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n{who}\r\n").as_bytes()).await?;
        let head = read_head(&mut s).await?;
        let status = head.split_whitespace().nth(1).unwrap_or("no status").to_string();
        if !status.starts_with('2') {
            bail!("the proxy at {at} answered {status}");
        }
        Ok(s)
    }

    async fn open(&self, host: &str, port: u16) -> Result<SendRequest<Incoming>> {
        let tcp = self.dial(host, port).await?;
        let name = ServerName::try_from(host.to_string())?;
        let tls = TlsConnector::from(self.upstream.clone()).connect(name, tcp).await?;
        let (send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await?;
        tokio::spawn(conn);
        Ok(send)
    }

    /// Put values where the request has placeholders; the names used.
    fn fill(&self, req: &mut Request<Incoming>, host: &str, port: u16) -> Result<Vec<String>> {
        let mut used = Vec::new();
        for s in &self.secrets {
            let Some(target) = s.target(host, port) else { continue };
            let mut hit = false;
            for (name, value) in req.headers_mut().iter_mut() {
                if let Some(real) = s.in_header(name.as_str(), value.as_bytes()) {
                    let mut v = HeaderValue::from_bytes(&real)
                        .map_err(|_| anyhow!("the value of {} can't go into a header", s.name))?;
                    v.set_sensitive(true);
                    *value = v;
                    hit = true;
                }
            }
            if target.url
                && let Some(real) = s.in_url(&req.uri().to_string())
            {
                *req.uri_mut() = real.parse().map_err(|_| anyhow!("the value of {} can't go into a URL", s.name))?;
                hit = true;
            }
            if hit {
                used.push(s.name.clone());
            }
        }
        Ok(used)
    }

    fn note(&self, names: &[String], host: &str) {
        for n in names {
            if self.seen.lock().unwrap_or_else(|e| e.into_inner()).insert((n.clone(), host.to_string())) {
                (self.log)(n, host);
            }
        }
    }
}

/// The head of an HTTP/1 message, read byte by byte so that nothing after it is taken.
async fn read_head(s: &mut TcpStream) -> Result<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 << 10 {
            bail!("the request head is too long");
        }
        head.push(s.read_u8().await?);
    }
    Ok(String::from_utf8(head)?)
}

/// One connection from the command: `CONNECT host:port`, then a tunnel or the opened TLS.
async fn connection(shared: Arc<Shared>, mut s: TcpStream) {
    let Ok(Ok(head)) = tokio::time::timeout(Duration::from_secs(30), read_head(&mut s)).await else { return };
    let refuse = |status: &str, why: &str| {
        format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{why}\n", why.len() + 1)
    };
    let authorized = head
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .any(|(k, v)| k.eq_ignore_ascii_case("proxy-authorization") && v.trim() == shared.auth);
    if !authorized {
        let answer = "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"gm\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let _ = s.write_all(answer.as_bytes()).await;
        return;
    }
    let mut first = head.split_whitespace();
    let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let at = target.rsplit_once(':').and_then(|(h, p)| Some((h.to_lowercase(), p.parse::<u16>().ok()?)));
    let Some((host, port)) = at.filter(|_| method == "CONNECT") else {
        let _ = s.write_all(refuse("405 Method Not Allowed", "gm's secrets proxy only takes HTTPS").as_bytes()).await;
        return;
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']').to_string();
    if shared.secrets.iter().all(|x| x.target(&bare, port).is_none()) {
        match shared.dial(&host, port).await {
            Ok(mut up) => {
                if s.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_ok() {
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
                }
            }
            Err(e) => drop(s.write_all(refuse("502 Bad Gateway", &format!("{host}: {e}")).as_bytes()).await),
        }
        return;
    }
    let config = match shared.server_config(&bare) {
        Ok(c) => c,
        Err(e) => return drop(s.write_all(refuse("502 Bad Gateway", &e.to_string()).as_bytes()).await),
    };
    if s.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_err() {
        return;
    }
    let Ok(tls) = TlsAcceptor::from(config).accept(s).await else { return };
    // HTTP/1 answers one request at a time, so one connection to the server is enough.
    let upstream = Arc::new(tokio::sync::Mutex::new(None));
    let service = service_fn(move |req| {
        let (shared, upstream, host) = (shared.clone(), upstream.clone(), bare.clone());
        async move {
            let r = forward(&shared, &upstream, req, &host, port).await;
            Ok::<_, Infallible>(r.unwrap_or_else(|(status, why)| {
                let mut r = Response::new(
                    Full::new(Bytes::from(format!("gm: {why}\n"))).map_err(|e| match e {}).boxed_unsync(),
                );
                *r.status_mut() = status;
                r
            }))
        }
    });
    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tls), service).await;
}

async fn forward(
    shared: &Shared,
    upstream: &tokio::sync::Mutex<Option<SendRequest<Incoming>>>,
    mut req: Request<Incoming>,
    host: &str,
    port: u16,
) -> Result<Answer, (StatusCode, String)> {
    let named = req.headers().get_all(header::HOST).iter().collect::<Vec<_>>();
    let same = |h: &HeaderValue| {
        let h = h.to_str().unwrap_or("").to_lowercase();
        h == format!("{host}:{port}") || (port == 443 && h == host)
    };
    if named.len() != 1 || !same(named[0]) || req.uri().authority().is_some() {
        return Err((
            StatusCode::MISDIRECTED_REQUEST,
            format!("this connection is to {host}, and the request names another host"),
        ));
    }
    if req.headers().contains_key(header::UPGRADE) {
        return Err((StatusCode::NOT_IMPLEMENTED, "WebSockets don't go through the secrets proxy yet".into()));
    }
    let head_only = req.method() == Method::HEAD;
    for h in ["connection", "keep-alive", "proxy-connection", "proxy-authorization", "te", "expect"] {
        req.headers_mut().remove(h);
    }
    // Answers have to be readable to mask values in them.
    req.headers_mut().insert(header::ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    let used = shared.fill(&mut req, host, port).map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    shared.note(&used, host);

    let unreachable = |e: String| (StatusCode::BAD_GATEWAY, format!("{host}: {e}"));
    let mut up = upstream.lock().await;
    let mut kept = up.take();
    if let Some(s) = &mut kept
        && s.ready().await.is_err()
    {
        kept = None;
    }
    let mut send = match kept {
        Some(s) => s,
        None => shared.open(host, port).await.map_err(|e| unreachable(format!("{e:#}")))?,
    };
    let answer = send.send_request(req).await.map_err(|e| unreachable(e.to_string()))?;
    *up = Some(send);
    drop(up);

    let (mut parts, body) = answer.into_parts();
    for v in parts.headers.values_mut() {
        let clean = shared.redactor.take(&mut v.as_bytes().to_vec(), true);
        if clean != v.as_bytes() {
            *v = HeaderValue::from_bytes(&clean).unwrap_or(HeaderValue::from_static("[secret]"));
        }
    }
    for h in ["connection", "keep-alive", "transfer-encoding"] {
        parts.headers.remove(h);
    }
    if head_only || body.is_end_stream() {
        return Ok(Response::from_parts(parts, body.boxed_unsync()));
    }
    // Masking changes the length.
    parts.headers.remove(header::CONTENT_LENGTH);
    Ok(Response::from_parts(parts, masked(body, shared.redactor.clone())))
}

/// The body as it comes, with values masked. Only a tail that could be the start of a value waits
/// for more, so streamed answers stay live.
fn masked(body: Incoming, redactor: Arc<Redactor>) -> UnsyncBoxBody<Bytes, hyper::Error> {
    let start = (body.into_data_stream(), Vec::new(), false);
    let s = futures_util::stream::unfold(start, move |(mut body, mut pending, done)| {
        let redactor = redactor.clone();
        async move {
            if done {
                return None;
            }
            loop {
                let (out, end) = match body.next().await {
                    Some(Ok(b)) => {
                        pending.extend_from_slice(&b);
                        (redactor.take(&mut pending, false), false)
                    }
                    Some(Err(e)) => return Some((Err(e), (body, pending, true))),
                    None => (redactor.take(&mut pending, true), true),
                };
                if !out.is_empty() {
                    return Some((Ok(Frame::data(Bytes::from(out))), (body, pending, end)));
                }
                if end {
                    return None;
                }
            }
        }
    });
    StreamBody::new(s).boxed_unsync()
}

#[cfg(test)]
mod tests;
