//! The proxy against a TLS server on this machine that answers with what it was sent.

use std::collections::BTreeMap;

use super::super::Policy;
use super::super::protect::protect;
use super::super::store::Item;
use super::*;

const KEY: &str = "sk/live+4242=long";

fn item(v: &str) -> Item {
    Item { value: v.into(), from: "test".into(), kind: "stage".into() }
}

fn policy(rules: &str) -> Policy {
    serde_yaml_ng::from_str(&format!("agents:\n  proxy:\n{rules}")).unwrap()
}

fn protected(rules: &str, vars: &[(&str, &str)]) -> (Vec<Protected>, BTreeMap<String, Item>) {
    let all: BTreeMap<String, Item> = vars.iter().map(|(k, v)| (k.to_string(), item(v))).collect();
    let mut given = all.clone();
    (protect(&policy(rules), &all, &mut given), given)
}

/// Answers each request with its head and body as the server saw them; the head also comes back
/// as separate bytes in hex under `x-seen`, so a test can see through the masking.
async fn echo_server() -> (u16, rustls::ClientConfig) {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap().self_signed(&key).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.der().clone()).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], PrivateKeyDer::try_from(key.serialize_der()).unwrap())
        .unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(s).await else { return };
                let echo = service_fn(|req: Request<Incoming>| async move {
                    let head = format!("{} {:?}", req.uri(), req.headers());
                    let auth = req.headers().get("authorization").cloned().unwrap_or(HeaderValue::from_static("none"));
                    let body = req.into_body().collect().await?.to_bytes();
                    let hex: String = head.bytes().map(|b| format!("{b:02x}.")).collect();
                    let text = format!("{} body={}", auth.to_str().unwrap(), String::from_utf8_lossy(&body));
                    let r = Response::builder().header("x-seen", hex).header("x-auth", auth);
                    Ok::<_, hyper::Error>(r.body(Full::new(Bytes::from(text))).unwrap())
                });
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tls), echo).await;
            });
        }
    });
    let trust = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    (port, trust)
}

fn client(p: &Proxy) -> reqwest::Client {
    let var = |n: &str| p.env().find(|(k, _)| *k == n).unwrap().1.to_string();
    let ca = std::fs::read(var("NODE_EXTRA_CA_CERTS")).unwrap();
    reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(var("HTTPS_PROXY")).unwrap())
        .tls_certs_only([reqwest::Certificate::from_pem(&ca).unwrap()])
        .build()
        .unwrap()
}

fn seen(r: &reqwest::Response) -> String {
    let hex = r.headers()["x-seen"].to_str().unwrap();
    let bytes = hex.split_terminator('.').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
    String::from_utf8(bytes).unwrap()
}

type Used = Arc<Mutex<Vec<String>>>;

fn start(secrets: &[Protected], trust: rustls::ClientConfig) -> (Proxy, Used) {
    let used = Used::default();
    let u = used.clone();
    let log = move |n: &str, h: &str| u.lock().unwrap().push(format!("{n} to {h}"));
    (Proxy::with(secrets, trust, Box::new(log)).unwrap(), used)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_gets_the_value_and_the_command_never_does() {
    let (port, trust) = echo_server().await;
    let (s, given) =
        protected(&format!("    - {{ name: API_KEY, hosts: ['localhost:{port}'], url: true }}\n"), &[("API_KEY", KEY)]);
    let ph = given["API_KEY"].value.clone();
    assert!(!ph.contains(KEY));
    let (p, used) = start(&s, trust);
    let c = client(&p);
    let url = format!("https://localhost:{port}/v1");

    let r = c.get(&url).bearer_auth(&ph).send().await.unwrap();
    assert!(seen(&r).contains(&format!("Bearer {KEY}")), "{}", seen(&r));
    // Sent back in a header and in the body: masked in both.
    assert_eq!(r.headers()["x-auth"], "Bearer [secret:API_KEY]");
    assert_eq!(r.text().await.unwrap(), "Bearer [secret:API_KEY] body=");

    let r = c.get(&url).header("x-api-key", &ph).send().await.unwrap();
    assert!(seen(&r).contains(KEY));
    let r = c.get(format!("{url}?key={ph}")).send().await.unwrap();
    assert!(seen(&r).contains("key=sk%2Flive%2B4242%3Dlong"), "{}", seen(&r));
    let r = c.get(&url).basic_auth("me", Some(&ph)).send().await.unwrap();
    assert!(!r.text().await.unwrap().contains(&base64::engine::general_purpose::STANDARD.encode(format!("me:{KEY}"))));

    // Not credentials: a server could keep these and show them later.
    let r = c.post(&url).header("user-agent", &ph).header("x-note", format!("a {ph}")).body(ph.clone()).send();
    let r = r.await.unwrap();
    assert!(!seen(&r).contains(KEY));
    assert!(r.text().await.unwrap().ends_with(&ph));
    assert_eq!(*used.lock().unwrap(), ["API_KEY to localhost"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_hosts_get_the_placeholder() {
    let (port, trust) = echo_server().await;
    let (s, given) = protected("    - { name: API_KEY, hosts: [api.example.com] }\n", &[("API_KEY", KEY)]);
    let (p, used) = start(&s, trust);
    let var = |n: &str| p.env().find(|(k, _)| *k == n).unwrap().1.to_string();
    // A tunnel to the server itself, whose certificate gm's authority didn't sign.
    let c = reqwest::Client::builder().proxy(reqwest::Proxy::all(var("HTTPS_PROXY")).unwrap());
    let c = c.tls_danger_accept_invalid_certs(true).build().unwrap();
    let r = c.get(format!("https://localhost:{port}/")).bearer_auth(&given["API_KEY"].value).send().await.unwrap();
    assert!(r.text().await.unwrap().contains(&given["API_KEY"].value));
    assert!(used.lock().unwrap().is_empty());
    // Without this run's password the proxy does nothing.
    let bare = format!("http://{}", var("HTTPS_PROXY").rsplit_once('@').unwrap().1);
    let c = reqwest::Client::builder().proxy(reqwest::Proxy::all(bare).unwrap()).build().unwrap();
    assert!(c.get(format!("https://localhost:{port}/")).send().await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_header_cant_name_another_host() {
    let (port, trust) = echo_server().await;
    let rules = format!("    - {{ name: API_KEY, hosts: ['localhost:{port}'] }}\n");
    let (s, given) = protected(&rules, &[("API_KEY", KEY)]);
    let (p, used) = start(&s, trust);
    let r = client(&p).get(format!("https://localhost:{port}/")).header("host", "evil.example.com");
    let r = r.bearer_auth(&given["API_KEY"].value).send().await.unwrap();
    assert_eq!(r.status(), 421);
    assert!(used.lock().unwrap().is_empty());
}

/// The proxy checks the real server: one with a certificate the system doesn't trust gets nothing.
#[tokio::test(flavor = "multi_thread")]
async fn an_untrusted_server_gets_nothing() {
    let (port, _) = echo_server().await;
    let rules = format!("    - {{ name: API_KEY, hosts: ['localhost:{port}'] }}\n");
    let (s, given) = protected(&rules, &[("API_KEY", KEY)]);
    let (p, _) = start(&s, system_trust().unwrap());
    let r = client(&p).get(format!("https://localhost:{port}/")).bearer_auth(&given["API_KEY"].value).send().await;
    let r = r.unwrap();
    assert_eq!(r.status(), 502);
    assert!(!r.text().await.unwrap().contains(KEY));
}

#[test]
fn a_copy_under_another_name_is_a_placeholder_too() {
    let url = format!("https://user:{KEY}@api.example.com");
    let (s, given) = protected(
        "    - { name: 'API_*', hosts: [api.example.com, '*.example.org'] }\n",
        &[("API_KEY", KEY), ("LEGACY_TOKEN", KEY), ("SERVICE_URL", &url), ("OTHER", "plain")],
    );
    assert_eq!(s.len(), 1);
    assert!(given.values().all(|i| !i.value.contains(KEY)));
    assert_eq!(given["API_KEY"].value, given["LEGACY_TOKEN"].value);
    assert_eq!(given["OTHER"].value, "plain");
    // In the command's output the placeholder shows as it is, and the value doesn't.
    let ph = given["API_KEY"].value.clone();
    let red = Redactor::new(&super::super::env::with_values(given.clone(), &s, &[]));
    assert_eq!(red.take(&mut format!("{ph} {KEY}").into_bytes(), true), format!("{ph} [secret:API_KEY]").into_bytes());
    let to = |h: &str, p| s[0].target(h, p).is_some();
    assert!(to("api.example.com", 443) && to("a.example.org", 443) && to("a.b.example.org", 443));
    assert!(!to("api.example.com", 8443) && !to("example.org", 443) && !to("badexample.org", 443));
    assert!(!to("api.example.com.evil.net", 443));
}

#[test]
fn hosts_that_cant_be_listed() {
    for bad in ["*", "*.com", "10.0.0.1", "https://api.example.com", "api.example.com/v1", ""] {
        assert!(dns_name(bad).is_err(), "{bad}");
    }
    assert_eq!(dns_name("*.example.com:8443"), Ok("example.com"));
}

/// Programs find the proxy and trust its certificates from their environment, each in its own
/// way. Those not installed here are left out.
#[tokio::test(flavor = "multi_thread")]
async fn common_programs_use_it() {
    let (port, trust) = echo_server().await;
    let rules = format!("    - {{ name: API_KEY, hosts: ['localhost:{port}'] }}\n");
    let (s, given) = protected(&rules, &[("API_KEY", KEY)]);
    let (p, used) = start(&s, trust);
    let url = format!("https://localhost:{port}/");
    let py = "import os,urllib.request as u;print(u.urlopen(u.Request(os.environ['URL'],headers={'Authorization':'Bearer '+os.environ['API_KEY']})).read().decode())";
    let js = "fetch(process.env.URL,{headers:{authorization:'Bearer '+process.env.API_KEY}}).then(r=>r.text()).then(console.log)";
    let programs = [
        vec!["sh", "-c", "curl -sS -H \"Authorization: Bearer $API_KEY\" $URL"],
        vec!["python3", "-c", py],
        vec!["node", "-e", js],
    ];
    let mut ran = 0;
    for a in programs {
        let mut c = tokio::process::Command::new(a[0]);
        c.args(&a[1..]).envs(p.env()).env("API_KEY", &given["API_KEY"].value).env("URL", &url);
        // The server here is on this machine, which is otherwise left out.
        let Ok(out) = c.env("NO_PROXY", "").env("no_proxy", "").output().await else { continue };
        let (text, err) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(text.contains("Bearer [secret:API_KEY]"), "{}: {text} {err}", a[0]);
        ran += 1;
    }
    assert!(ran > 0);
    assert_eq!(used.lock().unwrap().len(), 1);
}
