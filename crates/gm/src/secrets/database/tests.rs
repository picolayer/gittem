//! Planning which variables gm stands in for, and logging in to a real Postgres that the test
//! starts for itself (skipped where Postgres isn't installed).

use std::process::Command;

use super::*;

const PASS: &str = "p@ss/word+42";

fn vars(v: &[(&str, &str)]) -> BTreeMap<String, Item> {
    let item = |v: &str| Item { value: v.into(), from: "test".into(), kind: "stage".into() };
    v.iter().map(|(k, v)| (k.to_string(), item(v))).collect()
}

fn planned(rules: &str, v: &[(&str, &str)]) -> (Vec<Database>, Vec<String>, BTreeMap<String, Item>) {
    let p: Policy = serde_yaml_ng::from_str(&format!("agents:\n  databases:\n{rules}")).unwrap();
    let all = vars(v);
    let mut given = all.clone();
    let (d, n) = plan(&p, &all, &mut given);
    (d, n, given)
}

const PARTS: &str = "    - { password: DB_PASSWORD, host: DB_HOST, port: DB_PORT, user: DB_USER }\n";

#[test]
fn urls_point_at_gm() {
    let url = "postgresql+asyncpg://app:p%40ss%2Fword%2B42@db.example.com/shop?sslmode=verify-full&sslrootcert=x.pem&application_name=a";
    let (d, notes, given) =
        planned("    - { url: '*_URL' }\n", &[("MAIN_URL", url), ("SAME_URL", url), ("PLAIN", PASS), ("OTHER", "x")]);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!((d.len(), d[0].server().as_str(), d[0].user.as_str()), (1, "db.example.com:5432", "app"));
    assert!(d[0].tls == Tls::Verify && d[0].password.value() == PASS);
    let ph = &d[0].password.placeholder;
    let v = d[0].variables(6000).unwrap();
    let want = format!("postgresql+asyncpg://app:{ph}@127.0.0.1:6000/shop?sslmode=require&application_name=a");
    assert_eq!(
        v.iter().map(|(n, i)| (n.as_str(), i.value.as_str())).collect::<Vec<_>>(),
        [("MAIN_URL", want.as_str()), ("SAME_URL", want.as_str())]
    );
    assert_eq!((&given["PLAIN"].value, given["OTHER"].value.as_str()), (ph, "x"));
}

/// libpq takes `%20` for a space and `+` for a plus, so neither may become the other.
#[test]
fn the_other_parameters_stay_as_written() {
    let kept = "options=-c%20search_path%3Dbooks&application_name=a+b%2Bc&connect_timeout=3&flag";
    let url = format!("postgres://app:p%40ss@db.example.com/shop?sslmode=verify-ca&{kept}&sslrootcert=/a+b/c%20d.pem");
    let (found, _, _) = planned("    - { url: DATABASE_URL }\n", &[("DATABASE_URL", &url)]);
    let given = found[0].variables(6000).unwrap().remove(0).1.value;
    assert_eq!(given.split_once('?').unwrap().1, format!("sslmode=require&{kept}"));
    assert_eq!(found[0].roots.as_deref(), Some(Path::new("/a+b/c d.pem")));
    // A password in the query is refused, however its name is written.
    let (found, notes, given) = planned(
        "    - { url: DATABASE_URL }\n",
        &[("DATABASE_URL", "postgres://app:p@db.example.com/shop?pass%77ord=x")],
    );
    assert!(found.is_empty() && given.is_empty() && notes.len() == 1, "{notes:?}");
}

#[test]
fn what_gm_cant_stand_in_for_is_left_out() {
    let bad = [
        "mysql://a:secretpw1@h/d",
        "postgres://a:secretpw1@h1,h2/d",
        "postgres://h/d?user=a&password=secretpw1",
        "postgres://a:secretpw1@/d?host=/tmp",
        "host=h user=a password=secretpw1",
    ];
    for b in bad {
        let (d, notes, given) = planned("    - { url: DB_URL }\n", &[("DB_URL", b)]);
        assert!(d.is_empty() && notes.len() == 1 && given.is_empty(), "{b}: {notes:?} {:?}", given.keys());
        assert!(!notes[0].contains("secretpw1"));
    }
    let (d, notes, given) = planned(PARTS, &[("DB_PASSWORD", PASS), ("DB_HOST", "h")]);
    assert!(d.is_empty() && notes.len() == 1 && !given.contains_key("DB_PASSWORD"));
}

#[test]
fn the_user_is_the_one_the_password_is_for() {
    let start = [&196608u32.to_be_bytes()[..], b"user\0root\0database\0shop\0\0"].concat();
    assert_eq!(&as_user(&start, "app")[4..], b"user\0app\0database\0shop\0\0");
}

/// Any program can listen on a port of this machine and say it is the database.
#[test]
fn the_password_itself_never_goes_to_a_server_gm_cant_check() {
    use std::io::{Read, Write};
    let fake = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let real = format!("postgres://app:p%40ss%2Fword%2B42@{}/shop?sslmode=disable", fake.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut s, _) = fake.accept().unwrap();
        let mut start = [0; 1024];
        let _ = s.read(&mut start).unwrap();
        s.write_all(b"R\0\0\0\x08\0\0\0\x03").unwrap();
        let mut got = Vec::new();
        let _ = s.read_to_end(&mut got);
        got
    });
    let (d, _, _) = planned("    - { url: DB_URL }\n", &[("DB_URL", &real)]);
    let gm = Databases::with(&d, Arc::new(Box::new(|_: &str, _: &str| {}))).unwrap();
    let mut c = std::net::TcpStream::connect(("127.0.0.1", gm.ports[0])).unwrap();
    c.write_all(&message(None, &[&196608u32.to_be_bytes()[..], b"user\0app\0\0"].concat())).unwrap();
    let mut ask = [0; 9];
    c.read_exact(&mut ask).unwrap();
    c.write_all(&message(Some(b'p'), format!("{}\0", d[0].password.placeholder).as_bytes())).unwrap();
    let mut said = Vec::new();
    let _ = c.read_to_end(&mut said);
    assert!(String::from_utf8_lossy(&said).contains("gm didn't send it"), "{}", said.escape_ascii());
    assert_eq!(server.join().unwrap(), b"", "what the listener got");
}

fn bin(name: &str) -> Option<PathBuf> {
    let dirs = std::env::split_paths(&std::env::var_os("PATH")?).collect::<Vec<_>>();
    let packaged =
        std::fs::read_dir("/usr/lib/postgresql").into_iter().flatten().flatten().map(|e| e.path().join("bin"));
    dirs.into_iter().chain(packaged).map(|d| d.join(name)).find(|f| f.is_file())
}

/// A server of the test's own, in a folder of its own; stopped and removed at the end.
struct Server {
    dir: PathBuf,
    port: u16,
    child: std::process::Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        // SAFETY: a signal to the child started here. SIGINT is Postgres's fast shutdown.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGINT) };
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn server(auth: &str, tls: bool) -> Option<Server> {
    let (initdb, postgres) = (bin("initdb")?, bin("postgres")?);
    let dir = std::env::temp_dir().join(format!("gm-pg-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("pw"), PASS).unwrap();
    let data = dir.join("data");
    let made = Command::new(initdb)
        .args(["-U", "app", "--no-sync", "--no-locale", "-E", "UTF8", "-A", auth, "--pwfile"])
        .arg(dir.join("pw"))
        .arg("-D")
        .arg(&data)
        .output()
        .unwrap();
    if !made.status.success() {
        eprintln!("skipped, initdb: {}", String::from_utf8_lossy(&made.stderr));
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }
    if tls {
        use std::os::unix::fs::PermissionsExt;
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).unwrap().self_signed(&key).unwrap();
        std::fs::write(data.join("server.crt"), cert.pem()).unwrap();
        std::fs::write(data.join("server.key"), key.serialize_pem()).unwrap();
        std::fs::set_permissions(data.join("server.key"), PermissionsExt::from_mode(0o600)).unwrap();
        // Without TLS nobody gets in, so a login shows that gm used it.
        std::fs::write(data.join("pg_hba.conf"), format!("hostssl all all all {auth}\n")).unwrap();
        std::fs::write(data.join("postgresql.auto.conf"), "ssl = on\n").unwrap();
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(postgres)
        .args(["-F", "-h", "127.0.0.1", "-k", "", "-p", &port.to_string(), "-D"])
        .arg(&data)
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create(dir.join("log")).unwrap())
        .spawn()
        .unwrap();
    let s = Server { dir, port, child };
    for _ in 0..200 {
        if std::fs::read_to_string(s.dir.join("log")).unwrap_or_default().contains("ready to accept") {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("Postgres didn't start: {}", std::fs::read_to_string(s.dir.join("log")).unwrap_or_default());
}

fn psql_command(url: &str, sql: &str) -> Command {
    let mut c = Command::new(bin("psql").unwrap());
    c.args(["-X", "-At", "-c", sql, url]).env("PGCONNECT_TIMEOUT", "10");
    c
}

fn psql(url: &str, sql: &str) -> (bool, String) {
    let o = psql_command(url, sql).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).trim().to_string())
}

#[test]
fn a_command_works_without_the_password() {
    if bin("psql").is_none() {
        return;
    }
    for auth in ["scram-sha-256", "md5"] {
        let Some(s) = server(auth, false) else { return };
        let real = format!("postgres://app:p%40ss%2Fword%2B42@127.0.0.1:{}/postgres", s.port);
        let (d, notes, _) = planned("    - { url: DB_URL }\n", &[("DB_URL", &real)]);
        assert!(notes.is_empty());
        let used: Arc<Mutex<Vec<String>>> = Arc::default();
        let u = used.clone();
        let log: Log = Box::new(move |n, h| u.lock().unwrap().push(format!("{n} to {h}")));
        let gm = Databases::with(&d, Arc::new(log)).unwrap();
        let url = gm.variables(&d).unwrap()[0].1.value.clone();
        assert!(!url.contains("word"));

        assert_eq!(psql(&url, "select current_user, 6*7"), (true, "app|42".into()), "{auth}");
        // Encrypted up to gm, for a program that insists.
        assert_eq!(psql(&format!("{url}?sslmode=require"), "select 1"), (true, "1".into()));
        // More than one message's worth, both ways.
        let (ok, big) = psql(&url, "select repeat('x', 3000000)");
        assert!(ok && big.len() == 3_000_000);
        // Asking for another user gets the one the password is for.
        assert_eq!(psql(&url.replace("//app:", "//other:"), "select current_user"), (true, "app".into()));

        let (ok, why) = psql(&url.replace("gmsecret", "wrong"), "select 1");
        assert!(!ok && why.contains("isn't the password gm gave"), "{why}");
        let (ok, why) = psql(&url.replace("/postgres", "/nowhere"), "select 1");
        assert!(!ok && why.contains("\"nowhere\" does not exist"), "{why}");
        assert_eq!(*used.lock().unwrap(), [format!("DB_URL to 127.0.0.1:{}", s.port)]);
        // Ctrl-C in psql sends a cancel request, on a connection of its own.
        let t = std::time::Instant::now();
        let c = psql_command(&url, "select pg_sleep(20)").stderr(std::process::Stdio::piped()).spawn().unwrap();
        // On a busy machine psql takes a while to get that far.
        let running = "select count(*) from pg_stat_activity where state = 'active' and query = 'select pg_sleep(20)'";
        while psql(&url, running).1 != "1" && t.elapsed().as_secs() < 8 {
            std::thread::sleep(Duration::from_millis(50));
        }
        let t = std::time::Instant::now();
        // SAFETY: a signal to the psql started here.
        unsafe { libc::kill(c.id() as i32, libc::SIGINT) };
        let why = String::from_utf8_lossy(&c.wait_with_output().unwrap().stderr).to_string();
        assert!(why.contains("canceling statement") && t.elapsed().as_secs() < 10, "{why}");
    }
}

#[test]
fn the_server_is_reached_over_tls_and_checked_when_the_url_says_so() {
    if bin("psql").is_none() {
        return;
    }
    let Some(s) = server("scram-sha-256", true) else { return };
    let ask = |query: &str| {
        let real = format!("postgres://app:p%40ss%2Fword%2B42@127.0.0.1:{}/postgres{query}", s.port);
        let (d, _, _) = planned("    - { url: DB_URL }\n", &[("DB_URL", &real)]);
        let gm = Databases::with(&d, Arc::new(Box::new(|_: &str, _: &str| {}))).unwrap();
        psql(&gm.variables(&d).unwrap()[0].1.value, "select ssl from pg_stat_ssl where pid = pg_backend_pid()")
    };
    assert_eq!(ask("?sslmode=require"), (true, "t".into()));
    assert_eq!(ask(""), (true, "t".into()));
    // Its certificate is its own: not one the system vouches for.
    let (ok, why) = ask("?sslmode=verify-full");
    assert!(!ok && why.contains("certificate"), "{why}");
    let roots = s.dir.join("data/server.crt");
    assert_eq!(ask(&format!("?sslmode=verify-full&sslrootcert={}", roots.display())), (true, "t".into()));
}
