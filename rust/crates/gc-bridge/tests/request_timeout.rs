//! The request timeout follows the body size: a slow answer to a small
//! request times out, the same answer to an upload-sized body arrives.
//! A fake sidecar on 127.0.0.1 reads the whole request, then waits before
//! answering (as the sidecar does while it stores an uploaded file).

use gc_bridge::{SidecarClient, SidecarToken, UPLOAD_THRESHOLD_BYTES};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

const ANSWER_DELAY: Duration = Duration::from_millis(700);

fn serve(mut s: TcpStream) {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).unwrap_or(0) == 0 {
            return;
        }
        head.push(b[0]);
    }
    let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
    let len: usize = text
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    if s.read_exact(&mut body).is_err() {
        return;
    }
    std::thread::sleep(ANSWER_DELAY);
    let reply = format!("{{\"got\":{len}}}");
    let _ = write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    );
}

#[test]
fn uploads_get_a_longer_timeout_than_small_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            std::thread::spawn(move || serve(s));
        }
    });
    let client = SidecarClient::new(port, SidecarToken::from_string("0".repeat(64)))
        .with_timeout(Duration::from_millis(250))
        .with_upload_time_per_mib(Duration::from_secs(3));

    // Small request: the 250 ms base timeout is shorter than the answer delay.
    let small = client.raw("POST", "/services/star-citizen/files", Some(b"{}"));
    assert!(small.is_err(), "small request should time out: {small:?}");

    // Upload-sized body: base + 3 s per MiB, so the answer arrives.
    let upload = vec![b'A'; UPLOAD_THRESHOLD_BYTES + 10];
    let (status, body) = client
        .raw("POST", "/services/star-citizen/files", Some(&upload))
        .unwrap();
    assert_eq!(status, 200);
    assert_eq!(
        String::from_utf8(body).unwrap(),
        format!("{{\"got\":{}}}", upload.len())
    );

    // An explicit per-request timeout wins.
    let explicit = client.raw_with_timeout(
        "GET",
        "/services/star-citizen/files",
        None,
        Duration::from_secs(5),
    );
    assert_eq!(explicit.unwrap().0, 200);
}
