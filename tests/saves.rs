//! End-to-end loopback tests for the cloud saves Rust API and C ABI.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use arcane_sdk::{ArcaneClient, SaveSyncState};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::json;
use tempfile::TempDir;

const KID: &str = "test-signing-key";
const PRIVATE_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgSLMeeFfBzO3gTkgm
MRRokxGE4otJKfAV1KkC/+VN0UChRANCAATBUnxtU5F3q1nKibTMC7FzNXJ/vi2n
k/rKqhYBgk+LxyHx9OlwZnXGNs+Ew+eGZUatvFi0TdCSkcb6an0Z5ZPD
-----END PRIVATE KEY-----";
const PUBLIC_X: &str = "wVJ8bVORd6tZyom0zAuxczVyf74tp5P6yqoWAYJPi8c";
const PUBLIC_Y: &str = "IfH06XBmdcY2z4TD54ZlRq28WLRN0JKRxvpqfRnlk8M";

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn write_signed_drm_off(root: &std::path::Path, user_id: &str, game_id: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64;
    let claims = json!({
        "sub": user_id,
        "gid": game_id,
        "own": false,
        "drm": false,
        "iat": now - 60,
        "nbf": now - 60,
        "exp": now + 3600,
        "jti": "saves-drm-off",
        "ver": 1,
        "iss": "arcane-drm",
        "aud": "arcane-game-sdk",
    });
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(KID.into());
    let key = EncodingKey::from_ec_pem(PRIVATE_KEY_PEM.as_bytes()).expect("signing key");
    let jwt = jsonwebtoken::encode(&header, &claims, &key).expect("sign drm-off ticket");

    fs::write(
        root.join("jwks.json"),
        json!({
            "keys": [{
                "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig",
                "kid": KID, "x": PUBLIC_X, "y": PUBLIC_Y,
            }]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("session.json"),
        format!(r#"{{"user_id":"{user_id}","updated_at":1}}"#),
    )
    .unwrap();
    let ticket_dir = root.join("tickets").join(user_id);
    fs::create_dir_all(&ticket_dir).unwrap();
    fs::write(
        ticket_dir.join(format!("{game_id}.ticket")),
        json!({
            "ticket": jwt,
            "cached_at": "2026-01-01T00:00:00Z",
            "expires_at": "2027-01-01T00:00:00Z",
            "game_id": game_id,
            "user_id": user_id,
            "device_hash": "",
            "drm_enabled": false,
        })
        .to_string(),
    )
    .unwrap();
}

struct MockSavesServer {
    port: u16,
    slots: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    flushed: Arc<Mutex<u32>>,
    status_value: Arc<Mutex<String>>,
}

impl MockSavesServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let slots: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let flushed = Arc::new(Mutex::new(0u32));
        let status_value = Arc::new(Mutex::new("synced".to_string()));

        let s_slots = slots.clone();
        let s_flushed = flushed.clone();
        let s_status = status_value.clone();

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut header_end = None;
                let mut content_len: usize = 0;

                loop {
                    let Ok(n) = stream.read(&mut chunk) else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let head = String::from_utf8_lossy(&buf[..pos]);
                            for line in head.lines() {
                                if let Some(val) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                                    content_len = val.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        if buf.len() >= end + content_len {
                            break;
                        }
                    }
                }

                let Some(end) = header_end else { continue };
                let head = String::from_utf8_lossy(&buf[..end]).into_owned();
                let body = &buf[end..end + content_len];
                let first_line = head.lines().next().unwrap_or_default();
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");

                let (status, content_type, resp_body): (&str, &str, Vec<u8>) = match (method, path) {
                    ("GET", "/v1/health") => (
                        "200 OK",
                        "application/json",
                        br#"{"ok":true,"authenticated":true,"user_id":"user-1"}"#.to_vec(),
                    ),
                    ("POST", p) if p.ends_with("/ownership/refresh") => (
                        "200 OK",
                        "application/json",
                        br#"{"ok":true,"drm_enabled":false,"user_id":"user-1"}"#.to_vec(),
                    ),
                    ("POST", p) if p.ends_with("/session/start") => (
                        "200 OK",
                        "application/json",
                        br#"{"session_id":"sess-1","share_performance_data":false}"#.to_vec(),
                    ),
                    ("POST", p) if p.ends_with("/session/end") => (
                        "200 OK",
                        "application/json",
                        br#"{"ok":true}"#.to_vec(),
                    ),
                    ("GET", p) if p.ends_with("/saves") => {
                        let map = s_slots.lock().unwrap();
                        let entries: Vec<serde_json::Value> = map
                            .iter()
                            .map(|(k, v)| {
                                serde_json::json!({
                                    "slot": k,
                                    "size_bytes": v.len(),
                                    "updated_at": "2026-11-30T00:00:00.000Z"
                                })
                            })
                            .collect();
                        (
                            "200 OK",
                            "application/json",
                            serde_json::json!({ "slots": entries }).to_string().into_bytes(),
                        )
                    }
                    ("GET", p) if p.ends_with("/saves/status") => {
                        let st = s_status.lock().unwrap().clone();
                        (
                            "200 OK",
                            "application/json",
                            serde_json::json!({
                                "status": st,
                                "cloud_enabled": true,
                                "message": null
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    }
                    ("POST", p) if p.ends_with("/saves/flush") => {
                        *s_flushed.lock().unwrap() += 1;
                        (
                            "200 OK",
                            "application/json",
                            br#"{"queued":true,"status":"syncing","cloud_enabled":true}"#.to_vec(),
                        )
                    }
                    ("PUT", p) if p.contains("/saves/") => {
                        let slot = p.rsplit('/').next().unwrap().to_string();
                        let mut map = s_slots.lock().unwrap();
                        if !map.contains_key(&slot) && map.len() >= 8 {
                            (
                                "409 Conflict",
                                "application/json",
                                br#"{"error":"too_many_slots","message":"max 8 slots"}"#.to_vec(),
                            )
                        } else {
                            map.insert(slot.clone(), body.to_vec());
                            (
                                "200 OK",
                                "application/json",
                                serde_json::json!({
                                    "slot": slot,
                                    "size_bytes": body.len(),
                                    "updated_at": "2026-11-30T00:00:00.000Z"
                                })
                                .to_string()
                                .into_bytes(),
                            )
                        }
                    }
                    ("GET", p) if p.contains("/saves/") => {
                        let slot = p.rsplit('/').next().unwrap();
                        let map = s_slots.lock().unwrap();
                        match map.get(slot) {
                            Some(data) => ("200 OK", "application/octet-stream", data.clone()),
                            None => (
                                "404 Not Found",
                                "application/json",
                                br#"{"error":"slot_not_found","message":"missing"}"#.to_vec(),
                            ),
                        }
                    }
                    ("DELETE", p) if p.contains("/saves/") => {
                        let slot = p.rsplit('/').next().unwrap();
                        let deleted = s_slots.lock().unwrap().remove(slot).is_some();
                        (
                            "200 OK",
                            "application/json",
                            serde_json::json!({ "slot": slot, "deleted": deleted })
                                .to_string()
                                .into_bytes(),
                        )
                    }
                    _ => (
                        "404 Not Found",
                        "application/json",
                        br#"{"error":"not_found","message":"unknown"}"#.to_vec(),
                    ),
                };

                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    resp_body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&resp_body);
                let _ = stream.flush();
            }
        });

        Self {
            port,
            slots,
            flushed,
            status_value,
        }
    }
}

#[test]
fn saves_round_trip_list_read_write_delete_status_flush() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = TempDir::new().unwrap();
    write_signed_drm_off(dir.path(), "user-1", "test-saves-game");
    let server = MockSavesServer::start();

    std::env::set_var("ARCANE_DRM_ROOT", dir.path());
    std::env::set_var("ARCANE_GAME_ID", "test-saves-game");
    std::env::set_var("ARCANE_USER_ID", "user-1");
    std::env::set_var("ARCANE_SDK_TOKEN", "tok-saves");
    std::env::set_var("ARCANE_SDK_PORT", server.port.to_string());
    std::env::remove_var("ARCANE_OFFLINE_ONLY");

    let client = ArcaneClient::init().expect("init against mock loopback");
    let saves = client.saves();

    // Missing slot returns Ok(None)
    assert_eq!(saves.read("slot-1").unwrap(), None);
    assert!(saves.list().unwrap().is_empty());

    // Write + read + list
    let written = saves.write("slot-1", b"hello arcane saves").unwrap();
    assert_eq!(written.slot, "slot-1");
    assert_eq!(written.size_bytes, 18);
    assert_eq!(saves.read("slot-1").unwrap().as_deref(), Some(&b"hello arcane saves"[..]));
    assert_eq!(saves.list().unwrap().len(), 1);

    // Status + flush
    let st = saves.status().unwrap();
    assert_eq!(st.status, SaveSyncState::Synced);
    assert!(st.cloud_enabled);

    *server.status_value.lock().unwrap() = "conflict".to_string();
    assert_eq!(saves.status().unwrap().status, SaveSyncState::Conflict);

    let flush = saves.flush().unwrap();
    assert!(flush.queued);
    assert_eq!(*server.flushed.lock().unwrap(), 1);

    // Delete
    assert!(saves.delete("slot-1").unwrap());
    assert!(!saves.delete("slot-1").unwrap());
    assert_eq!(saves.read("slot-1").unwrap(), None);

    // Verify 8-slot limit error mapping
    for i in 1..=8 {
        saves.write(&format!("slot-{i}"), b"x").unwrap();
    }
    let err = saves.write("slot-9", b"x").unwrap_err();
    assert_eq!(err.code(), "too_many_slots");

    client.shutdown();
    assert_eq!(server.slots.lock().unwrap().len(), 8);
    for var in [
        "ARCANE_DRM_ROOT",
        "ARCANE_GAME_ID",
        "ARCANE_USER_ID",
        "ARCANE_SDK_TOKEN",
        "ARCANE_SDK_PORT",
    ] {
        std::env::remove_var(var);
    }
}
