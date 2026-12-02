//! `GET /services/star-citizen/events/stream`: server-sent events from the bus.

use crate::AppState;
use axum::body::Body;
use axum::http::Response;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use futures_util::{stream, StreamExt};
use std::convert::Infallible;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;
use tokio::sync::mpsc::error::TrySendError;

pub fn stream(st: &AppState) -> Response<Body> {
    let rx = st.api.subscribe();
    let (tx, arx) = tokio::sync::mpsc::channel(256);
    // Bridge the blocking std receiver; ends when the client goes away.
    tokio::task::spawn_blocking(move || loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(m) => match tx.try_send(m) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {} // lagging client: drop
                Err(TrySendError::Closed(_)) => break,
            },
            Err(RecvTimeoutError::Timeout) => {
                if tx.is_closed() {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    });
    let mut shutdown = st.shutdown.clone();
    let live = bus_events(arx);
    let head = stream::once(async { Ok::<_, Infallible>(Event::default().comment("connected")) });
    let body = head.chain(live).take_until(async move {
        let _ = shutdown.wait_for(|v| *v).await;
    });
    Sse::new(body)
        .keep_alive(KeepAlive::new().interval(st.keep_alive).text("keep-alive"))
        .into_response()
}

fn bus_events(
    rx: tokio::sync::mpsc::Receiver<gc_model::BusMessage>,
) -> impl futures_util::Stream<Item = Result<Event, Infallible>> {
    stream::unfold(rx, |mut rx| async move {
        let m = rx.recv().await?;
        let ev = Event::default().data(serde_json::to_string(&m).unwrap_or_else(|_| "{}".into()));
        Some((Ok(ev), rx))
    })
}
