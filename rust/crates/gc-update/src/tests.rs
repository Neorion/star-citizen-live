//! End-to-end checks against a fake release server on 127.0.0.1 (loopback
//! only; plain http is allowed for loopback in test builds only).

use crate::net::Policy;
use crate::sign::{public_key_of, sign_digest};
use crate::*;
use semver::Version;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SEED: [u8; 32] = [0x42; 32];
const MSI: &[u8] = b"not really an MSI, but bytes all the same";

#[derive(Clone)]
enum Reply {
    /// 200 with Content-Length.
    Body(Vec<u8>),
    /// 200 with no Content-Length; the body ends when the connection closes.
    Unsized(Vec<u8>),
    /// 302 to this location.
    Redirect(String),
}

#[derive(Clone)]
struct Fake {
    addr: SocketAddr,
    routes: Arc<Mutex<HashMap<String, Reply>>>,
    hits: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn start() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let fake = Fake {
            addr: listener.local_addr().unwrap(),
            routes: Arc::default(),
            hits: Arc::default(),
        };
        let f = fake.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let f = f.clone();
                std::thread::spawn(move || f.serve(stream));
            }
        });
        fake
    }

    fn serve(&self, mut s: TcpStream) {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match s.read(&mut byte) {
                Ok(1) => head.push(byte[0]),
                _ => return,
            }
        }
        let text = String::from_utf8_lossy(&head);
        let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
        self.hits.lock().unwrap().push(path.clone());
        let reply = self.routes.lock().unwrap().get(&path).cloned();
        let _ = match reply {
            Some(Reply::Body(b)) => {
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    b.len()
                );
                s.write_all(&b)
            }
            Some(Reply::Unsized(b)) => {
                let _ = write!(s, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
                s.write_all(&b)
            }
            Some(Reply::Redirect(to)) => write!(
                s,
                "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            None => write!(
                s,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        };
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
    /// The same server under the name `localhost` (a different host).
    fn other_host_url(&self, path: &str) -> String {
        format!("http://localhost:{}{path}", self.addr.port())
    }
    fn route(&self, path: &str, r: Reply) {
        self.routes.lock().unwrap().insert(path.into(), r);
    }
    fn hits(&self, path: &str) -> usize {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .filter(|p| *p == path)
            .count()
    }

    /// Publish `version` with an MSI and a `.sig` signed by `seed` over `signed_bytes`.
    fn publish(&self, version: &str, msi: &[u8], signed_bytes: &[u8], seed: &[u8; 32]) {
        let v = parse_version(version).unwrap();
        let sig = sign_digest(seed, &v, &Sha256::digest(signed_bytes).into());
        self.route("/dl/app.msi", Reply::Body(msi.to_vec()));
        self.route(
            "/dl/app.msi.sig",
            Reply::Body(hex::encode(sig).into_bytes()),
        );
        self.feed(version, &self.url("/dl/app.msi"), msi.len() as u64);
    }

    fn feed(&self, version: &str, msi_url: &str, size: u64) {
        let sig_url = self.url("/dl/app.msi.sig");
        let doc = serde_json::json!({
            "tag_name": version,
            "draft": false,
            "prerelease": false,
            "assets": [
                {"name": "app.msi", "size": size, "browser_download_url": msi_url},
                {"name": "app.msi.sig", "size": 129, "browser_download_url": sig_url},
                {"name": "notes.txt", "size": 1, "browser_download_url": self.url("/dl/notes.txt")}
            ]
        });
        self.route(
            "/releases/latest",
            Reply::Body(serde_json::to_vec(&doc).unwrap()),
        );
    }
}

fn test_policy() -> Policy {
    Policy {
        loopback_http: true,
        env_proxy: false,
        connect_timeout: Duration::from_secs(5),
        response_timeout: Duration::from_secs(5),
        download_timeout: Duration::from_secs(10),
        cdn_hosts: Vec::new(),
        ..Policy::default()
    }
}

fn checker(fake: &Fake, dir: &Path) -> Check {
    Check {
        feed_url: fake.url("/releases/latest"),
        current: Version::new(0, 1, 0),
        dir: dir.to_path_buf(),
        public_key: public_key_of(&SEED),
        policy: test_policy(),
        cancel: None,
    }
}

fn run(c: &Check) -> Result<Outcome, UpdateError> {
    check(c, &mut |_| {})
}

fn refused(r: Result<Outcome, UpdateError>) -> Refusal {
    match r {
        Err(UpdateError::Refused(r)) => r,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn newer_version_with_good_signature_is_ready() {
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &SEED);
    let dir = tempfile::tempdir().unwrap();
    let c = checker(&fake, dir.path());
    let mut downloading = Vec::new();
    let out = check(&c, &mut |v| downloading.push(v.to_string())).unwrap();
    let Outcome::Ready(r) = out else {
        panic!("not ready: {out:?}")
    };
    assert_eq!(r.version, Version::new(0, 2, 0));
    assert_eq!(downloading, ["0.2.0"]);
    assert_eq!(std::fs::read(&r.msi).unwrap(), MSI);
    assert_eq!(
        names(dir.path()),
        ["GoonCitizen-rs-0.2.0.msi", "GoonCitizen-rs-0.2.0.msi.sig"]
    );
    assert_eq!(verify_ready(&r, &c.public_key), Ok(()));
    assert_eq!(fake.hits("/dl/notes.txt"), 0);

    // A second check reuses the verified file instead of downloading again.
    let again = run(&c).unwrap();
    assert_eq!(again, Outcome::Ready(r.clone()));
    assert_eq!(fake.hits("/dl/app.msi"), 1);

    // A later launch finds it on disk; this build's own version does not.
    assert_eq!(
        restore_ready(dir.path(), &Version::new(0, 1, 0), &c.public_key),
        Some(r.clone())
    );
    assert_eq!(
        restore_ready(dir.path(), &Version::new(0, 2, 0), &c.public_key),
        None
    );
    assert!(names(dir.path()).is_empty(), "installed version cleaned up");
}

#[test]
fn same_version_is_up_to_date() {
    let fake = Fake::start();
    fake.publish("v0.1.0", MSI, MSI, &SEED);
    let dir = tempfile::tempdir().unwrap();
    let out = run(&checker(&fake, dir.path())).unwrap();
    assert_eq!(
        out,
        Outcome::UpToDate {
            latest: Version::new(0, 1, 0)
        }
    );
    assert_eq!(fake.hits("/dl/app.msi"), 0);
}

#[test]
fn bad_signature_is_refused_and_nothing_is_kept() {
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, b"some other installer", &SEED);
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        refused(run(&checker(&fake, dir.path()))),
        Refusal::BadSignature
    );
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));

    // Signed by another key: refused too.
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &[0x11; 32]);
    assert_eq!(
        refused(run(&checker(&fake, dir.path()))),
        Refusal::BadSignature
    );

    // Garbage in the .sig file.
    fake.route("/dl/app.msi.sig", Reply::Body(b"not hex".to_vec()));
    assert!(matches!(
        refused(run(&checker(&fake, dir.path()))),
        Refusal::BadRelease(_)
    ));
}

#[test]
fn signature_for_another_version_is_refused() {
    // A validly signed 0.2.0 MSI re-labelled as 0.3.0.
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &SEED);
    fake.feed("v0.3.0", &fake.url("/dl/app.msi"), MSI.len() as u64);
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        refused(run(&checker(&fake, dir.path()))),
        Refusal::BadSignature
    );
}

#[test]
fn downgrade_is_refused_before_downloading() {
    let fake = Fake::start();
    fake.publish("v0.0.9", MSI, MSI, &SEED);
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        refused(run(&checker(&fake, dir.path()))),
        Refusal::Downgrade {
            offered: "0.0.9".into(),
            current: "0.1.0".into()
        }
    );
    assert_eq!(fake.hits("/dl/app.msi") + fake.hits("/dl/app.msi.sig"), 0);
}

#[test]
fn wrong_host_asset_is_refused() {
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &SEED);
    fake.feed(
        "v0.2.0",
        &fake.other_host_url("/dl/app.msi"),
        MSI.len() as u64,
    );
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        refused(run(&checker(&fake, dir.path()))),
        Refusal::WrongHost("localhost".into())
    );
    assert_eq!(fake.hits("/dl/app.msi"), 0);
}

#[test]
fn redirects_only_to_the_same_host_or_the_cdn() {
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &SEED);
    fake.route("/dl/app.msi", Reply::Body(MSI.to_vec()));
    fake.route("/cdn/app.msi", Reply::Body(MSI.to_vec()));
    fake.feed("v0.2.0", &fake.url("/go/app.msi"), MSI.len() as u64);
    let dir = tempfile::tempdir().unwrap();

    // To another host that is not a CDN host: refused.
    fake.route(
        "/go/app.msi",
        Reply::Redirect(fake.other_host_url("/cdn/app.msi")),
    );
    let mut c = checker(&fake, dir.path());
    assert_eq!(refused(run(&c)), Refusal::WrongHost("localhost".into()));
    assert_eq!(fake.hits("/cdn/app.msi"), 0);

    // The same host (path-absolute Location): followed.
    fake.route("/go/app.msi", Reply::Redirect("/dl/app.msi".into()));
    assert!(matches!(run(&c), Ok(Outcome::Ready(_))));
    let _ = std::fs::remove_dir_all(dir.path());

    // A CDN host from the policy: followed.
    fake.route(
        "/go/app.msi",
        Reply::Redirect(fake.other_host_url("/cdn/app.msi")),
    );
    c.policy.cdn_hosts = vec!["localhost".into()];
    assert!(matches!(run(&c), Ok(Outcome::Ready(_))));
    assert_eq!(fake.hits("/cdn/app.msi"), 1);

    // A redirect loop ends.
    fake.route("/go/app.msi", Reply::Redirect("/go/app.msi".into()));
    let _ = std::fs::remove_dir_all(dir.path());
    assert_eq!(refused(run(&c)), Refusal::TooManyRedirects);
}

#[test]
fn oversize_is_refused() {
    let fake = Fake::start();
    let big = vec![7u8; 4096];
    fake.publish("v0.2.0", &big, &big, &SEED);
    let dir = tempfile::tempdir().unwrap();
    let mut c = checker(&fake, dir.path());
    c.policy.max_msi_bytes = 1024;
    let too_large = Refusal::TooLarge {
        what: "MSI",
        limit: 1024,
    };

    // Declared too large in the feed: nothing downloaded.
    assert_eq!(refused(run(&c)), too_large);
    assert_eq!(fake.hits("/dl/app.msi"), 0);

    // Declared small, but the server sends more (with a Content-Length).
    fake.feed("v0.2.0", &fake.url("/dl/app.msi"), 10);
    assert_eq!(refused(run(&c)), too_large);
    // ... and with no Content-Length at all: cut off while streaming.
    fake.route("/dl/app.msi", Reply::Unsized(big.clone()));
    assert_eq!(refused(run(&c)), too_large);
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));

    // An oversized feed document.
    let mut c = checker(&fake, dir.path());
    c.policy.max_feed_bytes = 16;
    assert!(matches!(
        refused(run(&c)),
        Refusal::TooLarge {
            what: "release feed",
            ..
        }
    ));
}

#[test]
fn placeholder_key_is_refused_without_downloading() {
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &SEED);
    let dir = tempfile::tempdir().unwrap();
    let mut c = checker(&fake, dir.path());
    c.public_key = PLACEHOLDER_PUBLIC_KEY;
    assert_eq!(refused(run(&c)), Refusal::NoSigningKey);
    assert_eq!(fake.hits("/dl/app.msi") + fake.hits("/dl/app.msi.sig"), 0);

    // A verified download from a keyed build does not pass a placeholder build.
    c.public_key = public_key_of(&SEED);
    let Ok(Outcome::Ready(r)) = run(&c) else {
        panic!()
    };
    assert_eq!(
        verify_ready(&r, &PLACEHOLDER_PUBLIC_KEY),
        Err(UpdateError::Refused(Refusal::NoSigningKey))
    );
    assert_eq!(
        restore_ready(dir.path(), &Version::new(0, 1, 0), &PLACEHOLDER_PUBLIC_KEY),
        None
    );
}

#[test]
fn shipped_key_is_still_the_placeholder() {
    // Flip this test when the real key is set (DECISIONS.md open item).
    assert!(is_placeholder(&RELEASE_PUBLIC_KEY));
    let cfg = UpdaterConfig::new(
        "x".into(),
        Version::new(0, 1, 0),
        false,
        DEFAULT_FEED_URL.into(),
    );
    assert!(is_placeholder(&cfg.public_key));
}

#[test]
fn plain_http_is_refused_outside_tests() {
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &SEED);
    let dir = tempfile::tempdir().unwrap();
    let mut c = checker(&fake, dir.path());
    c.policy = Policy {
        env_proxy: false,
        ..Policy::default()
    };
    assert!(matches!(refused(run(&c)), Refusal::NotHttps(_)));
    assert_eq!(fake.hits("/releases/latest"), 0, "no request made");
}

#[test]
fn tampered_file_fails_the_install_check() {
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &SEED);
    let dir = tempfile::tempdir().unwrap();
    let c = checker(&fake, dir.path());
    let Ok(Outcome::Ready(r)) = run(&c) else {
        panic!()
    };
    std::fs::write(&r.msi, b"swapped").unwrap();
    assert_eq!(
        verify_ready(&r, &c.public_key),
        Err(UpdateError::Refused(Refusal::BadSignature))
    );
}

fn updater(
    fake: &Fake,
    dir: &Path,
    enabled: bool,
    busy: bool,
) -> (Updater, mpsc::Receiver<Status>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let cfg = UpdaterConfig {
        dir: dir.to_path_buf(),
        current: Version::new(0, 1, 0),
        enabled,
        feed_url: fake.url("/releases/latest"),
        public_key: public_key_of(&SEED),
        policy: test_policy(),
        initial_delay: Duration::ZERO,
        interval: Duration::from_secs(3600),
        busy_retry: Duration::from_secs(3600),
    };
    let u = Updater::spawn(
        cfg,
        Box::new(move || busy),
        Box::new(move |s| {
            let _ = tx.lock().unwrap().send(s);
        }),
    )
    .unwrap();
    (u, rx)
}

fn until_settled(rx: &mpsc::Receiver<Status>) -> Vec<Status> {
    let mut out = Vec::new();
    while let Ok(s) = rx.recv_timeout(Duration::from_secs(10)) {
        let done = !matches!(s, Status::Checking | Status::Downloading { .. });
        out.push(s);
        if done {
            break;
        }
    }
    out
}

#[test]
fn updater_checks_when_due_and_once_per_interval() {
    let fake = Fake::start();
    fake.publish("v0.2.0", MSI, MSI, &SEED);
    let dir = tempfile::tempdir().unwrap();
    let (u, rx) = updater(&fake, dir.path(), true, false);
    assert_eq!(
        until_settled(&rx),
        [
            Status::Checking,
            Status::Downloading {
                version: "0.2.0".into()
            },
            Status::Ready {
                version: "0.2.0".into()
            }
        ]
    );
    assert_eq!(u.ready().unwrap().version, Version::new(0, 2, 0));
    let path = u.prepare_install().unwrap();
    assert!(path.ends_with("GoonCitizen-rs-0.2.0.msi"));
    // Not due again for an hour; nothing more happens.
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(fake.hits("/releases/latest"), 1);
    drop(u);

    // A new run within the interval (state.json) waits, but restores the
    // ready download on "Check now".
    let (u, rx) = updater(&fake, dir.path(), true, false);
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    u.check_now();
    let seen = until_settled(&rx);
    assert_eq!(
        seen.first(),
        Some(&Status::Ready {
            version: "0.2.0".into()
        })
    );
    assert_eq!(fake.hits("/dl/app.msi"), 1, "reused, not downloaded again");
}

#[test]
fn updater_is_off_by_setting_and_waits_while_busy() {
    let fake = Fake::start();
    fake.publish("v0.1.0", MSI, MSI, &SEED);
    let dir = tempfile::tempdir().unwrap();

    // Off: nothing runs on its own.
    let (u, rx) = updater(&fake, dir.path(), false, false);
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(fake.hits("/releases/latest"), 0);
    // "Check now" works while off.
    u.check_now();
    assert_eq!(
        until_settled(&rx),
        [
            Status::Checking,
            Status::UpToDate {
                version: "0.1.0".into()
            }
        ]
    );
    drop(u);

    // On, but the game is busy: the automatic check waits.
    let dir = tempfile::tempdir().unwrap();
    let (u, rx) = updater(&fake, dir.path(), true, true);
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(fake.hits("/releases/latest"), 1, "only the manual one");
    u.configure(false, fake.url("/releases/latest"));
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Status::Off));
    assert!(u.prepare_install().is_err(), "nothing ready");
}
