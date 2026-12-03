//! Requests to the sidecar that never block the UI thread.
//!
//! The shell builds one [`Remote`] over a [`Transport`] (in the app: the
//! gc-bridge `SidecarClient`, which adds the per-launch token). Two worker
//! threads send the requests, and large uploads go on a lane of their own;
//! each answer wakes the UI through the repaint callback. With no sidecar, [`Remote::offline`] answers every request
//! with a 503 at once.

use gc_model::{ApiError, ApiResult};
use serde_json::Value;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }
}

/// Sends one request and returns `(status, body)`. Transport errors (no
/// connection, timeout) are `Err` with a short message.
pub trait Transport: Send + Sync + 'static {
    fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), String>;
}

struct Job {
    method: Method,
    path: String,
    body: Option<Vec<u8>>,
    reply: Sender<ApiResult>,
}

type Repaint = Arc<dyn Fn() + Send + Sync>;

/// A request body at least this big is an upload (the same line gc-bridge
/// draws for its longer upload timeout).
pub const UPLOAD_LANE_BYTES: usize = 256 * 1024;
/// Uploads sent at once, on their own lane.
pub const UPLOAD_LANES: usize = 1;

/// Cheap to clone; all clones share the worker threads.
///
/// Uploads (a body of [`UPLOAD_LANE_BYTES`] or more) go on a lane of their
/// own, [`UPLOAD_LANES`] at a time, so a few large file uploads that take
/// minutes never hold up the small requests every other screen makes. The
/// lane's thread starts with the first upload, so a Remote that never
/// uploads costs nothing more.
#[derive(Clone)]
pub struct Remote {
    jobs: Option<Sender<Job>>,
    uploads: Option<Arc<UploadLane>>,
    repaint: Arc<Mutex<Option<Repaint>>>,
}

struct UploadLane {
    transport: Arc<dyn Transport>,
    repaint: Arc<Mutex<Option<Repaint>>>,
    jobs: OnceLock<Sender<Job>>,
}

impl UploadLane {
    fn sender(&self) -> &Sender<Job> {
        self.jobs.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            spawn_workers(
                "gc-remote-upload",
                UPLOAD_LANES,
                rx,
                &self.transport,
                &self.repaint,
            );
            tx
        })
    }
}

/// Start `n` threads (at least 1) sending the jobs from `rx`.
fn spawn_workers(
    name: &str,
    n: usize,
    rx: Receiver<Job>,
    transport: &Arc<dyn Transport>,
    repaint: &Arc<Mutex<Option<Repaint>>>,
) {
    let rx = Arc::new(Mutex::new(rx));
    for i in 0..n.max(1) {
        let rx = Arc::clone(&rx);
        let t = Arc::clone(transport);
        let rp = Arc::clone(repaint);
        std::thread::Builder::new()
            .name(format!("{name}-{i}"))
            .spawn(move || loop {
                let job = match rx.lock() {
                    Ok(r) => match r.recv() {
                        Ok(j) => j,
                        Err(_) => return,
                    },
                    Err(_) => return,
                };
                let res = decode(t.send(job.method, &job.path, job.body.as_deref()));
                let _ = job.reply.send(res);
                if let Some(f) = rp.lock().ok().and_then(|g| g.clone()) {
                    f();
                }
            })
            .expect("spawn remote worker");
    }
}

impl Remote {
    /// A handle whose every request fails with 503 "sidecar not running".
    pub fn offline() -> Self {
        Remote {
            jobs: None,
            uploads: None,
            repaint: Arc::new(Mutex::new(None)),
        }
    }

    /// Start `workers` threads (at least 1) sending over `transport`;
    /// uploads get their own lane (see [`Remote`]).
    pub fn new(transport: Arc<dyn Transport>, workers: usize) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let repaint: Arc<Mutex<Option<Repaint>>> = Arc::new(Mutex::new(None));
        spawn_workers("gc-remote", workers, rx, &transport, &repaint);
        Remote {
            jobs: Some(tx),
            uploads: Some(Arc::new(UploadLane {
                transport,
                repaint: Arc::clone(&repaint),
                jobs: OnceLock::new(),
            })),
            repaint,
        }
    }

    /// Called after every answer (the shell passes `ctx.request_repaint`).
    pub fn set_repaint(&self, f: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut g) = self.repaint.lock() {
            *g = Some(Arc::new(f));
        }
    }

    pub fn is_offline(&self) -> bool {
        self.jobs.is_none()
    }

    /// Queue a request. `path` is absolute (`/services/star-citizen/...` or
    /// a root alias like `/settings`).
    pub fn request(&self, method: Method, path: &str, body: Option<&Value>) -> Pending {
        let (tx, rx) = mpsc::channel();
        match &self.jobs {
            None => {
                let _ = tx.send(Err(ApiError::new(503, "sidecar not running")));
            }
            Some(jobs) => {
                let body = body.map(|b| serde_json::to_vec(b).unwrap_or_default());
                let lane = match (&self.uploads, &body) {
                    (Some(u), Some(b)) if b.len() >= UPLOAD_LANE_BYTES => u.sender(),
                    _ => jobs,
                };
                let job = Job {
                    method,
                    path: path.to_string(),
                    body,
                    reply: tx.clone(),
                };
                if lane.send(job).is_err() {
                    let _ = tx.send(Err(ApiError::new(503, "sidecar client stopped")));
                }
            }
        }
        Pending { rx, done: None }
    }

    pub fn get(&self, path: &str) -> Pending {
        self.request(Method::Get, path, None)
    }
    pub fn post(&self, path: &str, body: &Value) -> Pending {
        self.request(Method::Post, path, Some(body))
    }
    pub fn put(&self, path: &str, body: &Value) -> Pending {
        self.request(Method::Put, path, Some(body))
    }
    pub fn delete(&self, path: &str) -> Pending {
        self.request(Method::Delete, path, None)
    }
}

fn decode(r: Result<(u16, Vec<u8>), String>) -> ApiResult {
    match r {
        Err(e) => Err(ApiError::new(503, &e)),
        Ok((status, body)) => {
            let v: Value = if body.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&body)
                    .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into()))
            };
            if (200..300).contains(&status) {
                Ok(v)
            } else {
                let body = if v.get("error").is_some() {
                    v
                } else {
                    serde_json::json!({ "error": format!("HTTP {status}") })
                };
                Err(ApiError { status, body })
            }
        }
    }
}

/// One request in flight. Poll it from `show`; it never blocks.
pub struct Pending {
    rx: Receiver<ApiResult>,
    done: Option<ApiResult>,
}

impl Pending {
    /// The answer once it has arrived (kept, so later calls see it too).
    pub fn poll(&mut self) -> Option<&ApiResult> {
        if self.done.is_none() {
            match self.rx.try_recv() {
                Ok(r) => self.done = Some(r),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.done = Some(Err(ApiError::new(503, "request dropped")))
                }
            }
        }
        self.done.as_ref()
    }

    /// Take the answer out once it has arrived.
    pub fn take(&mut self) -> Option<ApiResult> {
        self.poll();
        self.done.take()
    }

    /// Wait up to `timeout` (tests only; never call from the UI thread).
    pub fn wait(&mut self, timeout: Duration) -> Option<&ApiResult> {
        if self.done.is_none() {
            if let Ok(r) = self.rx.recv_timeout(timeout) {
                self.done = Some(r);
            }
        }
        self.done.as_ref()
    }
}

/// Shortest wait a [`Poller`] schedules a redraw for, whatever its interval.
const MIN_WAKE: Duration = Duration::from_millis(250);

/// Re-fetches one GET route every `every` while it is being shown, and
/// keeps the last good answer. Call [`Poller::tick`] from `show` only.
///
/// Each tick schedules one redraw for when the poller is next due, so a
/// shown screen keeps refreshing while nobody touches the window; once the
/// screen is no longer drawn, nothing more is scheduled.
pub struct Poller {
    path: String,
    every: Duration,
    last_sent: Option<Instant>,
    /// Bumped on every path change; a request remembers the generation it
    /// was sent for, and an answer for an older one is dropped.
    generation: u64,
    inflight: Option<(u64, Pending)>,
    value: Option<Value>,
    error: Option<ApiError>,
    updated: Option<Instant>,
}

impl Poller {
    pub fn new(path: impl Into<String>, every: Duration) -> Self {
        Poller {
            path: path.into(),
            every,
            last_sent: None,
            generation: 0,
            inflight: None,
            value: None,
            error: None,
            updated: None,
        }
    }

    /// Change the route (a filter changed); fetches again on the next
    /// tick. The old route's answer is no longer shown, and a request still
    /// out for it is dropped when it comes back, so an old filter's answer
    /// never shows under the new one.
    pub fn set_path(&mut self, path: impl Into<String>) {
        let p = path.into();
        if p != self.path {
            self.path = p;
            self.generation = self.generation.wrapping_add(1);
            self.value = None;
            self.error = None;
            self.updated = None;
            self.refresh();
        }
    }

    /// Fetch on the next tick regardless of the interval.
    pub fn refresh(&mut self) {
        self.last_sent = None;
    }

    /// Send when due, collect the answer if it arrived, and schedule a
    /// redraw for when the next fetch is due (the answer itself wakes the
    /// window through [`Remote::set_repaint`]). Returns true when a new
    /// answer (good or bad) came in on this tick.
    pub fn tick(&mut self, ctx: &egui::Context, remote: &Remote, now: Instant) -> bool {
        let mut changed = false;
        if self
            .inflight
            .as_ref()
            .is_some_and(|(g, _)| *g != self.generation)
        {
            // Sent for a path we no longer show: ignore its answer.
            self.inflight = None;
        }
        if let Some((_, p)) = self.inflight.as_mut() {
            if let Some(r) = p.take() {
                self.inflight = None;
                self.updated = Some(now);
                changed = true;
                match r {
                    Ok(v) => {
                        self.value = Some(v);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
        let due = self
            .last_sent
            .is_none_or(|t| now.duration_since(t) >= self.every);
        if self.inflight.is_none() && due {
            self.inflight = Some((self.generation, remote.get(&self.path)));
            self.last_sent = Some(now);
        }
        // While a request is out its answer wakes the window; a redraw one
        // interval on is only a fallback. egui keeps the soonest request.
        let wait = match (&self.inflight, self.last_sent) {
            (None, Some(t)) => self.every.saturating_sub(now.saturating_duration_since(t)),
            _ => self.every,
        };
        ctx.request_repaint_after(wait.max(MIN_WAKE));
        changed
    }

    /// Last good answer.
    pub fn value(&self) -> Option<&Value> {
        self.value.as_ref()
    }
    /// Error from the last answer, if it failed.
    pub fn error(&self) -> Option<&ApiError> {
        self.error.as_ref()
    }
    pub fn updated(&self) -> Option<Instant> {
        self.updated
    }
    pub fn loading(&self) -> bool {
        self.value.is_none() && self.error.is_none()
    }
    pub fn path(&self) -> &str {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Condvar, Mutex};

    /// A sidecar whose large uploads hang until released; anything else
    /// answers at once.
    #[derive(Default)]
    struct SlowUploads {
        released: Mutex<bool>,
        cv: Condvar,
        uploads_started: Mutex<usize>,
    }

    impl SlowUploads {
        fn release(&self) {
            *self.released.lock().unwrap() = true;
            self.cv.notify_all();
        }
    }

    impl Transport for SlowUploads {
        fn send(
            &self,
            _m: Method,
            _path: &str,
            body: Option<&[u8]>,
        ) -> Result<(u16, Vec<u8>), String> {
            if body.is_some_and(|b| b.len() >= 1024 * 1024) {
                *self.uploads_started.lock().unwrap() += 1;
                let mut done = self.released.lock().unwrap();
                while !*done {
                    done = self.cv.wait(done).unwrap();
                }
            }
            Ok((200, b"{}".to_vec()))
        }
    }

    /// Review finding 17 (screens report item 8): two large uploads in
    /// flight do not hold up the small requests every other screen makes.
    #[test]
    fn two_large_uploads_do_not_stall_other_requests() {
        let t = Arc::new(SlowUploads::default());
        // The app's main Remote has two workers.
        let r = Remote::new(Arc::clone(&t) as Arc<dyn Transport>, 2);
        let big = Value::String("x".repeat(2 * 1024 * 1024));
        let mut up1 = r.post("/documents", &big);
        let mut up2 = r.post("/documents", &big);
        let mut small = r.get("/settings");
        let got = small.wait(Duration::from_secs(3)).cloned();
        let started = *t.uploads_started.lock().unwrap();
        t.release();
        assert!(got.is_some(), "a small request waited behind two uploads");
        assert!(got.unwrap().is_ok());
        assert!(started >= 1, "an upload was being sent meanwhile");
        // Both uploads still finish.
        assert!(up1.wait(Duration::from_secs(5)).is_some_and(|r| r.is_ok()));
        assert!(up2.wait(Duration::from_secs(5)).is_some_and(|r| r.is_ok()));
    }

    /// Uploads share their own lane, one at a time: a third upload waits
    /// for the lane, not for the small-request workers.
    #[test]
    fn uploads_go_one_at_a_time_on_their_own_lane() {
        let t = Arc::new(SlowUploads::default());
        let r = Remote::new(Arc::clone(&t) as Arc<dyn Transport>, 2);
        let big = Value::String("x".repeat(2 * 1024 * 1024));
        let mut ups: Vec<Pending> = (0..3).map(|_| r.post("/documents", &big)).collect();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(*t.uploads_started.lock().unwrap(), UPLOAD_LANES);
        let mut small = r.get("/settings");
        assert!(small.wait(Duration::from_secs(3)).is_some());
        t.release();
        for u in &mut ups {
            assert!(u.wait(Duration::from_secs(5)).is_some_and(|r| r.is_ok()));
        }
    }
}
