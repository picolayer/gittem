//! Postgres for agents without the password (`agents.databases`): the command gets the address
//! of a port gm listens on and a placeholder. gm checks the placeholder, logs in to the real
//! server with the password, and from then on passes everything through unchanged.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use postgres_protocol::authentication::{md5_hash, sasl};
use reqwest::Url;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, TlsConnector};

use super::audit::audit;
use super::copies;
use super::protect::Protected;
use super::proxy::{Log, client_config, provider, system_verifier, valid_now, verifier_from};
use super::store::Item;
use super::{DatabaseRule, Policy};

const SSL_REQUEST: u32 = 80877103;
const GSS_REQUEST: u32 = 80877104;
const CANCEL_REQUEST: u32 = 80877102;

/// How to reach a database, and the variables that tell the command.
#[derive(Clone)]
pub(super) struct Database {
    pub password: Protected,
    host: String,
    port: u16,
    user: String,
    tls: Tls,
    roots: Option<PathBuf>,
    vars: Vars,
}

/// libpq's `sslmode`, as far as it matters here.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tls {
    Off,
    /// If the server has it.
    Prefer,
    Require,
    /// `verify-ca` and `verify-full`: gm always checks the name too.
    Verify,
}

#[derive(Clone)]
enum Vars {
    Url { names: Vec<String>, url: Url },
    Parts { host: String, port: String, password: String },
}

fn plain(v: &str) -> Item {
    // Not redacted: it holds a placeholder and a port of this machine.
    Item { value: v.into(), from: "gm".into(), kind: "value".into() }
}

/// Take the databases the policy names out of `given`. A variable gm can't stand in for is left
/// out with a note, never given as it is.
pub(super) fn plan(
    p: &Policy,
    all: &BTreeMap<String, Item>,
    given: &mut BTreeMap<String, Item>,
) -> (Vec<Database>, Vec<String>) {
    let (mut found, mut notes): (Vec<Database>, Vec<String>) = (Vec::new(), Vec::new());
    let mut leave_out = |given: &mut BTreeMap<String, Item>, n: &str, why: &str| {
        given.remove(n);
        notes.push(format!("{n} is left out: {why}"));
    };
    // What the rules name, under the name it is stored as or the one the command sees.
    let secret: HashSet<String> = given
        .iter()
        .chain(all)
        .filter(|(n, i)| p.is_database(n) && i.kind != "value" && !i.value.is_empty())
        .map(|(_, i)| i.value.clone())
        .collect();
    let named = |given: &BTreeMap<String, Item>, i: &str| given.get(i).map(|i| i.value.clone());
    for r in &p.agents.databases {
        let DatabaseRule::Parts(r) = r else { continue };
        let Some(pass) = named(given, &r.password).filter(|v| secret.contains(v)) else { continue };
        let port = named(given, &r.port).map_or(Ok(5432), |v| v.trim().parse());
        match (named(given, &r.host), named(given, &r.user), port) {
            (Some(host), Some(user), Ok(port)) if one_host(&host) => found.push(Database {
                password: Protected::password(&r.password, &pass),
                host,
                port,
                user,
                tls: Tls::Prefer,
                roots: None,
                vars: Vars::Parts { host: r.host.clone(), port: r.port.clone(), password: r.password.clone() },
            }),
            _ => {
                let why = format!(
                    "agents.databases needs one host in {}, a user in {} and a port number in {}",
                    r.host, r.user, r.port
                );
                leave_out(given, &r.password, &why);
            }
        }
    }
    let urls: Vec<(String, String)> = given
        .iter()
        .filter(|(_, i)| secret.contains(&i.value) && i.value.contains("://"))
        .map(|(n, i)| (n.clone(), i.value.clone()))
        .collect();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (name, text) in urls {
        if let Some(at) = seen.get(&text) {
            if let Vars::Url { names, .. } = &mut found[*at].vars {
                names.push(name);
            }
            continue;
        }
        match from_url(&name, &text) {
            Ok(d) => {
                seen.insert(text, found.len());
                found.push(d);
            }
            Err(e) => leave_out(given, &name, &e.to_string()),
        }
    }
    // A URL rule for something that isn't a URL.
    let stray: Vec<String> = given
        .iter()
        .filter(|(n, i)| secret.contains(&i.value) && !found.iter().any(|d| d.sets(n)))
        .map(|(n, _)| n.clone())
        .collect();
    for n in stray {
        leave_out(given, &n, "agents.databases covers it, and gm can't tell which database it is for");
    }
    // The password elsewhere, as it is or as it was written in the URL.
    for d in &found {
        for i in given.values_mut() {
            for form in d.forms() {
                if let Some(v) = copies::replace(&i.value, &form, &d.password.placeholder) {
                    i.value = v;
                }
            }
        }
    }
    (found, notes)
}

fn one_host(h: &str) -> bool {
    !h.is_empty() && !h.contains([',', '/', ' '])
}

fn from_url(name: &str, text: &str) -> Result<Database> {
    let url = Url::parse(text).map_err(|e| anyhow!("it isn't a URL gm can read ({e})"))?;
    // `postgresql+asyncpg://` and the like name a driver.
    if !matches!(url.scheme().split('+').next(), Some("postgres" | "postgresql")) {
        bail!("only postgres:// URLs work without the password so far");
    }
    let decode = |s: &str| percent_decode(s).context("its user or password isn't percent-encoded UTF-8");
    let host = url.host_str().filter(|h| one_host(h)).context("it names no single host")?;
    let password = url.password().filter(|p| !p.is_empty()).context("it has no password before the host")?;
    let user = decode(url.username())?;
    if user.is_empty() || parameters(&url).any(|(k, _, _)| ["password", "host", "user", "service"].contains(&&*k)) {
        bail!("its user, password and host have to be before the path, not in the query");
    }
    let q = |n: &str| parameters(&url).find(|(k, _, _)| k == n).map(|(_, v, _)| v);
    let tls = match q("sslmode").or(q("ssl")).as_deref() {
        Some("disable" | "false") => Tls::Off,
        Some("require" | "true") => Tls::Require,
        Some("verify-ca" | "verify-full") => Tls::Verify,
        _ => Tls::Prefer,
    };
    Ok(Database {
        password: Protected::password(name, &decode(password)?),
        host: host.trim_matches(['[', ']']).to_string(),
        port: url.port().unwrap_or(5432),
        user,
        tls,
        roots: q("sslrootcert").filter(|r| r != "system").map(PathBuf::from),
        vars: Vars::Url { names: vec![name.into()], url },
    })
}

/// The parameters of a database URL: name, value, and the text of both. As libpq reads them, which
/// is not as a web form: a `+` is a plus, and only `%20` a space.
fn parameters(url: &Url) -> impl Iterator<Item = (String, String, &str)> {
    let decode = |s: &str| percent_decode(s).unwrap_or_else(|| s.into());
    url.query().unwrap_or_default().split('&').filter(|t| !t.is_empty()).map(move |t| {
        let (k, v) = t.split_once('=').unwrap_or((t, ""));
        (decode(k), decode(v), t)
    })
}

fn percent_decode(s: &str) -> Option<String> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

impl Database {
    pub fn name(&self) -> String {
        match &self.vars {
            Vars::Url { names, .. } => names.join(", "),
            Vars::Parts { password, .. } => password.clone(),
        }
    }
    pub fn server(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
    fn sets(&self, var: &str) -> bool {
        match &self.vars {
            Vars::Url { names, .. } => names.iter().any(|n| n == var),
            Vars::Parts { password, .. } => password == var,
        }
    }
    fn forms(&self) -> Vec<String> {
        let mut f = vec![self.password.value().to_string()];
        if let Vars::Url { url, .. } = &self.vars {
            f.extend(url.password().map(String::from));
        }
        f
    }

    /// The command's variables, pointing at `port` of this machine.
    fn variables(&self, port: u16) -> Result<Vec<(String, Item)>> {
        let placeholder = &self.password.placeholder;
        match &self.vars {
            Vars::Parts { host, port: p, password } => Ok(vec![
                (host.clone(), plain("127.0.0.1")),
                (p.clone(), plain(&port.to_string())),
                (password.clone(), plain(placeholder)),
            ]),
            Vars::Url { names, url } => {
                let mut u = url.clone();
                let ok = u.set_host(Some("127.0.0.1")).is_ok()
                    && u.set_port(Some(port)).is_ok()
                    && u.set_password(Some(placeholder)).is_ok();
                if !ok {
                    bail!("{} can't be pointed at gm", self.name());
                }
                // gm checks the server; its own certificate is made for this run.
                let ours = ["sslrootcert", "channel_binding", "sslnegotiation", "sslcert", "sslkey"];
                // The others as they are written: encoding them again would change some.
                let kept: Vec<&str> = parameters(url)
                    .filter(|(k, _, _)| !ours.contains(&k.as_str()))
                    .map(
                        |(k, v, text)| if k == "sslmode" && v.starts_with("verify") { "sslmode=require" } else { text },
                    )
                    .collect();
                u.set_query((!kept.is_empty()).then(|| kept.join("&")).as_deref());
                Ok(names.iter().map(|n| (n.clone(), plain(u.as_str()))).collect())
            }
        }
    }
}

pub(super) struct Databases {
    ports: Vec<u16>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl Databases {
    pub fn start(root: &Path, agent: &Option<String>, stage: &str, list: &[Database]) -> Result<Databases> {
        let (root, agent, stage) = (root.to_path_buf(), agent.clone(), stage.to_string());
        let log = move |name: &str, server: &str| {
            audit(&root, &agent, "database", &stage, &format!("{name} to {server}"), 1, true)
        };
        Self::with(list, Arc::new(Box::new(log)))
    }

    pub(super) fn with(list: &[Database], log: Arc<Log>) -> Result<Databases> {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let acceptor = TlsAcceptor::from(Arc::new(own_certificate()?));
        let mut ports = Vec::new();
        for d in list {
            let l = std::net::TcpListener::bind("127.0.0.1:0").context("listening for database connections")?;
            l.set_nonblocking(true)?;
            ports.push(l.local_addr()?.port());
            let served = Arc::new(Served {
                db: d.clone(),
                log: log.clone(),
                logged: Mutex::new(false),
                acceptor: acceptor.clone(),
            });
            runtime.spawn(async move {
                let Ok(l) = TcpListener::from_std(l) else { return };
                loop {
                    match l.accept().await {
                        Ok((s, _)) => drop(tokio::spawn(client(served.clone(), s))),
                        Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                    }
                }
            });
        }
        Ok(Databases { ports, runtime: Some(runtime) })
    }

    pub fn variables(&self, list: &[Database]) -> Result<Vec<(String, Item)>> {
        let per: Result<Vec<_>> = list.iter().zip(&self.ports).map(|(d, p)| d.variables(*p)).collect();
        Ok(per?.into_iter().flatten().collect())
    }
}

impl Drop for Databases {
    fn drop(&mut self) {
        if let Some(r) = self.runtime.take() {
            r.shutdown_background();
        }
    }
}

struct Served {
    db: Database,
    log: Arc<Log>,
    logged: Mutex<bool>,
    acceptor: TlsAcceptor,
}

/// For programs that insist on TLS. They reach gm over loopback either way.
fn own_certificate() -> Result<rustls::ServerConfig> {
    let mut p = rcgen::CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()])?;
    valid_now(&mut p);
    let key = rcgen::KeyPair::generate()?;
    let cert = p.self_signed(&key)?.der().clone();
    let key = PrivateKeyDer::try_from(key.serialize_der()).map_err(|e| anyhow!(e))?;
    let b = rustls::ServerConfig::builder_with_provider(provider()).with_safe_default_protocol_versions()?;
    Ok(b.with_no_client_auth().with_single_cert(vec![cert], key)?)
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
type Stream = Box<dyn Io>;

/// A length-prefixed body, as every Postgres message has. Only read before login, where nothing
/// is long.
async fn body(s: &mut Stream) -> Result<Vec<u8>> {
    let n = s.read_u32().await? as usize;
    if !(4..=64 << 10).contains(&n) {
        bail!("a message of {n} bytes before login");
    }
    let mut b = vec![0; n - 4];
    s.read_exact(&mut b).await?;
    Ok(b)
}

fn message(kind: Option<u8>, body: &[u8]) -> Vec<u8> {
    let mut m: Vec<u8> = kind.into_iter().collect();
    m.extend((body.len() as u32 + 4).to_be_bytes());
    m.extend(body);
    m
}

async fn send(s: &mut Stream, kind: Option<u8>, body: &[u8]) -> Result<()> {
    s.write_all(&message(kind, body)).await?;
    Ok(s.flush().await?)
}

async fn refuse(s: &mut Stream, code: &str, why: &str) {
    let b = format!("SFATAL\0VFATAL\0C{code}\0Mgm: {why}\0\0");
    let _ = send(s, Some(b'E'), b.as_bytes()).await;
}

async fn client(served: Arc<Served>, tcp: TcpStream) {
    let _ = tcp.set_nodelay(true);
    let login = tokio::time::timeout(Duration::from_secs(60), log_in(&served, Box::new(tcp))).await;
    if let Ok(Ok(Some((mut down, mut up)))) = login {
        let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
    }
}

/// Both ends logged in, or none when there is nothing to pass on.
async fn log_in(served: &Served, mut down: Stream) -> Result<Option<(Stream, Stream)>> {
    let mut encrypted = false;
    let start = loop {
        let b = body(&mut down).await?;
        match b.first_chunk().map(|c| u32::from_be_bytes(*c)) {
            Some(SSL_REQUEST) if !encrypted => {
                down.write_all(b"S").await?;
                down = Box::new(served.acceptor.accept(down).await?);
                encrypted = true;
            }
            Some(SSL_REQUEST | GSS_REQUEST) => down.write_all(b"N").await?,
            Some(CANCEL_REQUEST) => {
                let (mut up, _) = connect(&served.db).await?;
                send(&mut up, None, &b).await?;
                return Ok(None);
            }
            Some(v) if v >> 16 == 3 => break b,
            _ => bail!("not a Postgres connection"),
        }
    };
    // Loopback is open to every program here; this run's placeholder is what lets one in.
    send(&mut down, Some(b'R'), &3u32.to_be_bytes()).await?;
    if down.read_u8().await? != b'p' {
        bail!("no password message");
    }
    let given = body(&mut down).await?;
    if given.strip_suffix(b"\0") != Some(served.db.password.placeholder.as_bytes()) {
        refuse(&mut down, "28P01", "this isn't the password gm gave the command").await;
        return Ok(None);
    }
    match upstream(&served.db, &start, &mut down).await {
        Ok(Some(up)) => {
            if !std::mem::replace(&mut *served.logged.lock().unwrap_or_else(|e| e.into_inner()), true) {
                (served.log)(&served.db.name(), &served.db.server());
            }
            Ok(Some((down, up)))
        }
        Ok(None) => Ok(None),
        Err(e) => {
            refuse(&mut down, "08001", &format!("{}: {e:#}", served.db.server())).await;
            Ok(None)
        }
    }
}

/// Notes whether the certificate was good, and lets it pass if the URL doesn't ask for more
/// (`sslmode=require` doesn't).
#[derive(Debug)]
struct Noted {
    inner: Arc<dyn ServerCertVerifier>,
    strict: bool,
    good: AtomicBool,
}

impl ServerCertVerifier for Noted {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.inner.verify_server_cert(cert, chain, name, ocsp, now) {
            Ok(v) => {
                self.good.store(true, Ordering::Relaxed);
                Ok(v)
            }
            Err(_) if !self.strict => Ok(ServerCertVerified::assertion()),
            Err(e) => Err(e),
        }
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// A connection to the server, and whether it is safe to send a password over as it is: only to
/// one whose certificate the system vouches for. An address of this machine says nothing about who
/// answers there: any program can listen on the port while the server or its tunnel is down.
async fn connect(db: &Database) -> Result<(Stream, bool)> {
    let tcp = TcpStream::connect((db.host.as_str(), db.port)).await?;
    let _ = tcp.set_nodelay(true);
    let mut s: Stream = Box::new(tcp);
    if db.tls == Tls::Off {
        return Ok((s, false));
    }
    send(&mut s, None, &SSL_REQUEST.to_be_bytes()).await?;
    if s.read_u8().await? != b'S' {
        if db.tls == Tls::Prefer {
            return Ok((s, false));
        }
        bail!("the server has no TLS, and the URL requires it");
    }
    let inner = match &db.roots {
        Some(f) => verifier_from(f)?,
        None => system_verifier()?,
    };
    let v = Arc::new(Noted { inner, strict: db.tls == Tls::Verify, good: AtomicBool::new(false) });
    let name = ServerName::try_from(db.host.clone())?;
    let tls = TlsConnector::from(Arc::new(client_config(v.clone())?)).connect(name, s).await?;
    // A file of certificates may be the agent's own.
    let good = v.good.load(Ordering::Relaxed) && db.roots.is_none();
    Ok((Box::new(tls), good))
}

/// The start message with the user the password is for.
fn as_user(start: &[u8], user: &str) -> Vec<u8> {
    let mut out = start[..4].to_vec();
    let mut parts = start[4..].split(|b| *b == 0);
    while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
        if k.is_empty() {
            break;
        }
        out.extend([k, b"\0", if k == b"user" { user.as_bytes() } else { v }, b"\0"].concat());
    }
    out.push(0);
    out
}

/// Log in to the server. What it says up to then goes to the command, errors included.
async fn upstream(db: &Database, start: &[u8], down: &mut Stream) -> Result<Option<Stream>> {
    let (mut up, safe) = connect(db).await?;
    send(&mut up, None, &as_user(start, &db.user)).await?;
    let password = db.password.value().as_bytes();
    let mut scram: Option<sasl::ScramSha256> = None;
    let mut proven = false;
    loop {
        let kind = up.read_u8().await?;
        let b = body(&mut up).await?;
        if kind != b'R' {
            send(down, Some(kind), &b).await?;
            if kind == b'E' {
                return Ok(None);
            }
            continue;
        }
        let (code, rest) = b.split_first_chunk().context("a login message that is too short")?;
        match (u32::from_be_bytes(*code), scram.as_mut()) {
            // With SCRAM the server proves it knows the password too; one that skips that is not it.
            (0, Some(_)) if !proven => bail!("the server didn't prove it knows the password"),
            (0, _) => {}
            (3, _) if safe => send(&mut up, Some(b'p'), &[password, b"\0"].concat()).await?,
            (3, _) => bail!(
                "the server wants the password as it is, over a connection gm can't check, so gm didn't send it (scram-sha-256 on the server avoids that)"
            ),
            (5, _) => {
                let salt = *rest.first_chunk().context("no salt")?;
                let h = md5_hash(db.user.as_bytes(), password, salt);
                send(&mut up, Some(b'p'), &[h.as_bytes(), b"\0"].concat()).await?;
            }
            (10, _) => {
                if !rest.split(|c| *c == 0).any(|m| m == sasl::SCRAM_SHA_256.as_bytes()) {
                    bail!("the server offers no login gm knows");
                }
                let s = sasl::ScramSha256::new(password, sasl::ChannelBinding::unsupported());
                let mut m = [sasl::SCRAM_SHA_256.as_bytes(), b"\0"].concat();
                m.extend((s.message().len() as u32).to_be_bytes());
                m.extend(s.message());
                send(&mut up, Some(b'p'), &m).await?;
                scram = Some(s);
            }
            (11, Some(s)) => {
                s.update(rest)?;
                let m = s.message().to_vec();
                send(&mut up, Some(b'p'), &m).await?;
            }
            (12, Some(s)) => {
                s.finish(rest)?;
                proven = true;
            }
            (n, _) => bail!("the server asks for a login gm doesn't know ({n})"),
        }
        if *code == [0; 4] {
            send(down, Some(b'R'), &b).await?;
            return Ok(Some(up));
        }
    }
}

#[cfg(test)]
mod tests;
