//! RUSTSEC-2026-0459: bundled SQLite before 3.54 can return stale memory
//! when it opens a database with a mismatched `-wal` file. The store uses
//! WAL, so the bundled SQLite must be 3.54 or newer.

/// 3.54.0 in SQLite's `SQLITE_VERSION_NUMBER` form.
const MIN: i32 = 3_054_000;

#[test]
fn bundled_sqlite_is_at_least_3_54() {
    assert!(
        rusqlite::version_number() >= MIN,
        "linked SQLite {} is older than 3.54.0",
        rusqlite::version()
    );
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let v: String = conn
        .query_row("SELECT sqlite_version()", [], |r| r.get(0))
        .unwrap();
    let mut parts = v.split('.').map(|p| p.parse::<i32>().unwrap());
    let (major, minor) = (parts.next().unwrap(), parts.next().unwrap());
    assert!(
        (major, minor) >= (3, 54),
        "SELECT sqlite_version() reports {v}, older than 3.54"
    );
}
