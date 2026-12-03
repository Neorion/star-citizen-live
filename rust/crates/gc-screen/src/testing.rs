//! Fakes for screen tests (`features = ["testing"]`).

use crate::remote::{Method, Remote, Transport};
use crate::{Action, Cx, Gates, Prefs};
use gc_model::{ApiError, ApiResult, BusMessage, LocalApi};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

/// A canned sidecar. Answers by `"METHOD path"` (exact, query included) or
/// by `"METHOD path-without-query"`; anything else is a 404. Records every
/// request it gets.
#[derive(Default)]
pub struct FakeTransport {
    routes: Mutex<BTreeMap<String, (u16, Value)>>,
    log: Mutex<Vec<(String, String, Option<Value>)>>,
}

impl FakeTransport {
    pub fn new() -> Arc<Self> {
        Arc::new(FakeTransport::default())
    }
    /// `on("GET /services/star-citizen/groups", 200, json!({...}))`.
    pub fn on(&self, key: &str, status: u16, body: Value) -> &Self {
        self.routes
            .lock()
            .unwrap()
            .insert(key.to_string(), (status, body));
        self
    }
    /// Every request so far as `(method, path, body)`.
    pub fn requests(&self) -> Vec<(String, String, Option<Value>)> {
        self.log.lock().unwrap().clone()
    }
    /// A [`Remote`] over this fake with one worker.
    pub fn remote(self: &Arc<Self>) -> Remote {
        Remote::new(Arc::clone(self) as Arc<dyn Transport>, 1)
    }
}

impl Transport for FakeTransport {
    fn send(&self, m: Method, path: &str, body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
        let body_v = body.and_then(|b| serde_json::from_slice(b).ok());
        self.log
            .lock()
            .unwrap()
            .push((m.as_str().into(), path.into(), body_v));
        let routes = self.routes.lock().unwrap();
        let exact = format!("{} {}", m.as_str(), path);
        let bare = format!("{} {}", m.as_str(), path.split('?').next().unwrap_or(path));
        match routes.get(&exact).or_else(|| routes.get(&bare)) {
            Some((s, v)) => Ok((*s, serde_json::to_vec(v).unwrap())),
            None => Ok((404, br#"{"error":"Not found"}"#.to_vec())),
        }
    }
}

/// A canned [`LocalApi`]: every method answers from a map keyed by method
/// name (`"monitor"`, `"analytics"`, `"collection:players"`, ...), else 404.
#[derive(Default)]
pub struct FakeLocal {
    pub answers: Mutex<BTreeMap<String, Value>>,
    subs: Mutex<Vec<mpsc::Sender<BusMessage>>>,
}

impl FakeLocal {
    pub fn new() -> Arc<Self> {
        Arc::new(FakeLocal::default())
    }
    pub fn set(&self, key: &str, v: Value) {
        self.answers.lock().unwrap().insert(key.into(), v);
    }
    /// Send a bus message to every subscriber.
    pub fn emit(&self, msg: BusMessage) {
        self.subs
            .lock()
            .unwrap()
            .retain(|s| s.send(msg.clone()).is_ok());
    }
    fn ans(&self, key: &str) -> ApiResult {
        self.answers
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| ApiError::new(404, "Not found"))
    }
}

impl LocalApi for FakeLocal {
    fn status(&self) -> ApiResult {
        self.ans("status")
    }
    fn monitor(&self, _l: Option<usize>) -> ApiResult {
        self.ans("monitor")
    }
    fn feed(&self, _l: Option<usize>) -> ApiResult {
        self.ans("feed")
    }
    fn rules(&self) -> ApiResult {
        self.ans("rules")
    }
    fn mission_groups(&self) -> ApiResult {
        self.ans("mission_groups")
    }
    fn combat(&self) -> ApiResult {
        self.ans("combat")
    }
    fn analytics(&self) -> ApiResult {
        self.ans("analytics")
    }
    fn corpus(&self) -> ApiResult {
        self.ans("corpus")
    }
    fn corpus_sync(&self) -> ApiResult {
        self.ans("corpus_sync")
    }
    fn corpus_import(&self, _b: &Value) -> ApiResult {
        self.ans("corpus_import")
    }
    fn corpus_remove(&self, _b: &Value) -> ApiResult {
        self.ans("corpus_remove")
    }
    fn fs_list(&self, _p: &str) -> ApiResult {
        self.ans("fs_list")
    }
    fn activity_tree(&self) -> ApiResult {
        self.ans("activity_tree")
    }
    fn log_info(&self) -> ApiResult {
        self.ans("log_info")
    }
    fn log_slice(&self, _s: Option<u64>, _b: Option<u64>) -> ApiResult {
        self.ans("log_slice")
    }
    fn reparse_start(&self) -> ApiResult {
        self.ans("reparse_start")
    }
    fn reparse_status(&self) -> ApiResult {
        self.ans("reparse_status")
    }
    fn collection(&self, name: &str) -> Option<ApiResult> {
        Some(self.ans(&format!("collection:{name}")))
    }
    fn subscribe(&self) -> mpsc::Receiver<BusMessage> {
        let (tx, rx) = mpsc::channel();
        self.subs.lock().unwrap().push(tx);
        rx
    }
}

/// Owns everything a [`Cx`] borrows, for tests.
pub struct TestEnv {
    pub local: Arc<dyn LocalApi>,
    pub remote: Remote,
    pub gates: Gates,
    pub prefs: Prefs,
    pub actions: Vec<Action>,
    /// Becomes [`Cx::active_tab`]; empty by default.
    pub active_tab: String,
}

impl TestEnv {
    pub fn new(local: Arc<dyn LocalApi>, remote: Remote) -> Self {
        TestEnv {
            local,
            remote,
            gates: Gates::default(),
            prefs: Prefs::default(),
            actions: Vec::new(),
            active_tab: String::new(),
        }
    }
    pub fn cx(&mut self) -> Cx<'_> {
        Cx {
            local: &self.local,
            remote: &self.remote,
            gates: &self.gates,
            prefs: &mut self.prefs,
            actions: &mut self.actions,
            now: Instant::now(),
            active_tab: &self.active_tab,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn fake_remote_answers_and_records() {
        let f = FakeTransport::new();
        f.on(
            "GET /settings",
            200,
            serde_json::json!({"offlineMode": false}),
        );
        let r = f.remote();
        let mut p = r.get("/settings");
        let got = p.wait(Duration::from_secs(5)).cloned().unwrap().unwrap();
        assert_eq!(got["offlineMode"], false);
        let mut miss = r.get("/nope");
        assert_eq!(
            miss.wait(Duration::from_secs(5))
                .unwrap()
                .as_ref()
                .unwrap_err()
                .status,
            404
        );
        assert_eq!(f.requests().len(), 2);
    }

    #[test]
    fn offline_remote_fails_fast() {
        let mut p = Remote::offline().get("/settings");
        assert_eq!(p.poll().unwrap().as_ref().unwrap_err().status, 503);
    }

    #[test]
    fn poller_only_sends_when_due() {
        let f = FakeTransport::new();
        f.on("GET /x", 200, serde_json::json!(1));
        let r = f.remote();
        let mut p = crate::Poller::new("/x", Duration::from_secs(60));
        let ctx = egui::Context::default();
        let t0 = Instant::now();
        p.tick(&ctx, &r, t0);
        std::thread::sleep(Duration::from_millis(200));
        assert!(p.tick(&ctx, &r, t0 + Duration::from_millis(200)));
        assert_eq!(p.value(), Some(&serde_json::json!(1)));
        p.tick(&ctx, &r, t0 + Duration::from_secs(1));
        assert_eq!(f.requests().len(), 1);
    }

    /// Review finding 17 (screens report item 7): an answer to a request
    /// sent for the old path, arriving after the path changed, is dropped,
    /// and the old path's answer is not shown under the new one.
    #[test]
    fn poller_ignores_an_answer_for_the_old_path() {
        let f = FakeTransport::new();
        f.on("GET /addr?index=0", 200, serde_json::json!("old"));
        f.on("GET /addr?index=1", 200, serde_json::json!("new"));
        let r = f.remote();
        let mut p = crate::Poller::new("/addr?index=0", Duration::from_secs(60));
        let ctx = egui::Context::default();
        let t0 = Instant::now();
        p.tick(&ctx, &r, t0);
        // The old answer is back in the channel, not yet collected.
        let deadline = Instant::now() + Duration::from_secs(5);
        while f.requests().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50));
        p.set_path("/addr?index=1");
        assert_eq!(p.value(), None, "nothing shown for the new path yet");
        assert!(!p.tick(&ctx, &r, t0), "the old answer is not news");
        assert_eq!(p.value(), None, "the old answer is ignored");
        // The new path is asked for at once, not after the old answer.
        let mut got = None;
        for _ in 0..400 {
            if p.tick(&ctx, &r, t0) {
                got = p.value().cloned();
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, Some(serde_json::json!("new")));
        let paths: Vec<String> = f.requests().into_iter().map(|r| r.1).collect();
        assert_eq!(paths, vec!["/addr?index=0", "/addr?index=1"]);
    }

    /// Repaint delay egui asks for after one pass that runs `f`.
    fn delay_after(ctx: &egui::Context, f: impl FnMut(&mut egui::Ui)) -> Duration {
        let mut out = ctx.run_ui(egui::RawInput::default(), f);
        out.textures_delta.clear();
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }

    /// Review finding 7: a shown poller schedules the redraw at which it
    /// is next due, so it refreshes while nobody touches the window, and
    /// never sooner than its interval.
    #[test]
    fn poller_schedules_its_next_redraw() {
        let f = FakeTransport::new();
        f.on("GET /x", 200, serde_json::json!(1));
        let r = f.remote();
        let every = Duration::from_secs(10);
        let mut p = crate::Poller::new("/x", every);
        let ctx = egui::Context::default();
        for _ in 0..3 {
            delay_after(&ctx, |_| {});
        }
        let t0 = Instant::now();
        delay_after(&ctx, |ui| {
            p.tick(ui.ctx(), &r, t0);
        });
        std::thread::sleep(Duration::from_millis(200));
        let t1 = t0 + Duration::from_millis(200);
        let d = delay_after(&ctx, |ui| {
            assert!(p.tick(ui.ctx(), &r, t1), "answer collected");
        });
        assert!(d <= every, "next redraw scheduled, got {d:?}");
        assert!(d >= every - Duration::from_secs(1), "not sooner: {d:?}");

        // Nothing drew the poller: no redraw of its own is asked for.
        let d = delay_after(&ctx, |_| {});
        assert_eq!(d, Duration::MAX, "idle without a shown poller");
    }
}
