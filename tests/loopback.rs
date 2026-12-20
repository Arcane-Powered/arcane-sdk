//! The desktop loopback path, against a stub HTTP server on `ARCANE_SDK_PORT`.
//!
//! Ownership tests write no ticket, so `init` always falls through to the
//! refresh branch — which is exactly the path under test. Session tests drive
//! the `arcane-session` thread with a short `ARCANE_SESSION_TICK_MS`.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use std::os::raw::{c_char, c_int};

use arcane_sdk::ffi;
use arcane_sdk::{
    ArcaneClient, FriendEvent, HostLeave, LobbyEvent, LobbyOptions, LobbyQuery, OwnershipStatus, TrackingState, Visibility,
};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::json;
use tempfile::TempDir;

const GAME_ID: &str = "7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34";
const KID: &str = "test-signing-key";
const PRIVATE_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgSLMeeFfBzO3gTkgm
MRRokxGE4otJKfAV1KkC/+VN0UChRANCAATBUnxtU5F3q1nKibTMC7FzNXJ/vi2n
k/rKqhYBgk+LxyHx9OlwZnXGNs+Ew+eGZUatvFi0TdCSkcb6an0Z5ZPD
-----END PRIVATE KEY-----";
const PUBLIC_X: &str = "wVJ8bVORd6tZyom0zAuxczVyf74tp5P6yqoWAYJPi8c";
const PUBLIC_Y: &str = "IfH06XBmdcY2z4TD54ZlRq28WLRN0JKRxvpqfRnlk8M";
const WAIT_TIMEOUT: Duration = Duration::from_secs(10);

/// `ARCANE_GAME_ID`, `ARCANE_SDK_PORT` and `ARCANE_DRM_ROOT` are process-global.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn sign_drm_off_jwt(user_id: &str, game_id: &str) -> String {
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
        "jti": "loopback-drm-off",
        "ver": 1,
        "iss": "arcane-drm",
        "aud": "arcane-game-sdk",
    });
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(KID.into());
    let key = EncodingKey::from_ec_pem(PRIVATE_KEY_PEM.as_bytes()).expect("signing key");
    jsonwebtoken::encode(&header, &claims, &key).expect("sign drm-off ticket")
}

fn write_signed_drm_off_ticket(drm_root: &Path, user_id: &str, game_id: &str) {
    write_file(
        &drm_root.join("jwks.json"),
        &json!({
            "keys": [{
                "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig",
                "kid": KID, "x": PUBLIC_X, "y": PUBLIC_Y,
            }]
        })
        .to_string(),
    );
    write_file(
        &drm_root.join("session.json"),
        &format!(r#"{{"user_id":"{user_id}","updated_at":1}}"#),
    );
    let jwt = sign_drm_off_jwt(user_id, game_id);
    write_file(
        &drm_root
            .join("tickets")
            .join(user_id)
            .join(format!("{game_id}.ticket")),
        &json!({
            "ticket": jwt,
            "cached_at": "2026-01-01T00:00:00Z",
            "expires_at": "2027-01-01T00:00:00Z",
            "game_id": "game-canonical-id",
            "user_id": user_id,
            "device_hash": "",
            "drm_enabled": false,
        })
        .to_string(),
    );
}

#[derive(Clone, Copy)]
struct Reply {
    status: &'static str,
    body: &'static str,
}

#[derive(Clone, Debug)]
struct Request {
    line: String,
    headers: Vec<String>,
    body: String,
}

impl Request {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("request body is json")
    }
}

struct Stub {
    dir: TempDir,
    _guard: MutexGuard<'static, ()>,
    log: Arc<Mutex<Vec<Request>>>,
}

impl Stub {
    /// Serve `health` on `GET /v1/health` and `refresh` on everything else.
    fn start(health: Reply, refresh: Reply) -> Self {
        Self::start_with(move |request| {
            if request.line.contains("/v1/health") {
                health
            } else {
                refresh
            }
        })
    }

    fn start_with<F>(handler: F) -> Self
    where
        F: Fn(&Request) -> Reply + Send + Sync + 'static,
    {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDir::new().expect("temp dir");

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("addr").port();

        std::env::set_var("ARCANE_DRM_ROOT", dir.path());
        std::env::set_var("ARCANE_SDK_PORT", port.to_string());
        std::env::set_var("ARCANE_GAME_ID", GAME_ID);
        std::env::remove_var("ARCANE_USER_ID");
        std::env::remove_var("ARCANE_OFFLINE_ONLY");
        std::env::remove_var("ARCANE_SESSION_TICK_MS");

        write_signed_drm_off_ticket(dir.path(), "user-from-health", GAME_ID);

        let log = Arc::new(Mutex::new(Vec::new()));
        let served = Arc::clone(&log);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &handler, &served);
            }
        });

        Self {
            dir,
            _guard: guard,
            log,
        }
    }

    fn drm_root(&self) -> &Path {
        self.dir.path()
    }

    fn requests(&self) -> Vec<Request> {
        self.log.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn matching(&self, fragment: &str) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| request.line.contains(fragment))
            .collect()
    }

    fn wait_for(&self, fragment: &str, count: usize) -> Vec<Request> {
        let deadline = Instant::now() + WAIT_TIMEOUT;
        loop {
            let matching = self.matching(fragment);
            if matching.len() >= count {
                return matching;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {count} × {fragment}, saw {:?}",
                self.requests()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn write_drm_off_ticket(&self, user_id: &str) {
        write_signed_drm_off_ticket(self.drm_root(), user_id, GAME_ID);
    }

    fn clear_tickets(&self) {
        let _ = fs::remove_dir_all(self.drm_root().join("tickets"));
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        std::env::remove_var("ARCANE_OFFLINE_ONLY");
        std::env::remove_var("ARCANE_DRM_ROOT");
        std::env::remove_var("ARCANE_SDK_PORT");
        std::env::remove_var("ARCANE_GAME_ID");
        std::env::remove_var("ARCANE_USER_ID");
        std::env::remove_var("ARCANE_SESSION_TICK_MS");
        std::env::remove_var("ARCANE_SDK_TOKEN");
    }
}

/// Read a NUL-terminated string a C ABI getter wrote.
fn read_c_string(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect();
    String::from_utf8(bytes).expect("the C ABI writes utf-8")
}

fn write_file(path: &PathBuf, body: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create dirs");
    fs::write(path, body).expect("write file");
}

fn serve<F>(mut stream: TcpStream, handler: &F, log: &Arc<Mutex<Vec<Request>>>)
where
    F: Fn(&Request) -> Reply,
{
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }

    let mut content_length = 0usize;
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) if line == "\r\n" || line == "\n" => break,
            Ok(_) => {
                let lowered = line.to_ascii_lowercase();
                headers.push(lowered.trim_end().to_string());
                if let Some(value) = lowered.strip_prefix("content-length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            Err(_) => return,
        }
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }

    let request = Request {
        line: request_line,
        headers,
        body: String::from_utf8_lossy(&body).to_string(),
    };
    let reply = handler(&request);
    log.lock().unwrap_or_else(|e| e.into_inner()).push(request);

    let response = format!(
        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        reply.status,
        reply.body.len(),
        reply.body
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

const HEALTHY: Reply = Reply {
    status: "200 OK",
    body: r#"{"ok":true,"authenticated":true,"user_id":"user-from-health"}"#,
};

const DRM_OFF: Reply = Reply {
    status: "200 OK",
    body: r#"{"ok":true,"drm_enabled":false,"game_id":"game-canonical-id"}"#,
};

#[test]
fn a_refresh_that_reports_drm_off_without_a_signed_ticket_fails() {
    let stub = Stub::start(
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"authenticated":true,"user_id":"user-from-health"}"#,
        },
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"drm_enabled":false,"game_id":"game-canonical-id"}"#,
        },
    );
    stub.clear_tickets();

    let err = ArcaneClient::init().expect_err("unsigned drm_enabled=false must not pass");
    assert_eq!(err.code(), "ticket_missing");
}

#[test]
fn an_unsigned_refresh_user_id_cannot_override_the_signed_ticket_sub() {
    let _stub = Stub::start(
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"authenticated":true,"user_id":"user-from-health"}"#,
        },
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"drm_enabled":false,"user_id":"user-from-refresh"}"#,
        },
    );

    let client = ArcaneClient::init().expect("init");

    assert_eq!(client.ownership(), OwnershipStatus::DrmDisabled);
    assert_eq!(client.user_id(), Some("user-from-health"));
    assert_eq!(client.game_id(), GAME_ID);
}

#[test]
fn the_c_abi_reports_the_game_id_init_was_given_before_any_refresh() {
    let _stub = Stub::start(HEALTHY, DRM_OFF);

    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);

    let mut buf = [0 as c_char; 128];
    let written = unsafe { ffi::arcane_sdk_game_id(buf.as_mut_ptr(), buf.len()) };

    assert_eq!(written, GAME_ID.len() as c_int);
    assert_eq!(
        read_c_string(&buf),
        GAME_ID,
        "the getter answers the init value, not the one the desktop echoed"
    );

    ffi::arcane_sdk_shutdown();
}

#[test]
fn a_desktop_error_body_maps_to_its_sdk_code() {
    let _stub = Stub::start(
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"authenticated":true}"#,
        },
        Reply {
            status: "403 Forbidden",
            body: r#"{"error":"not_owned","message":"This account does not own the game."}"#,
        },
    );

    let err = ArcaneClient::init().expect_err("not owned");

    assert_eq!(err.code(), "not_owned");
    assert!(!err.is_retryable());
    assert!(err.hint().expect("hint").contains("Arcane Store"));
}

#[test]
fn a_signed_out_desktop_is_reported_before_the_refresh_call() {
    let _stub = Stub::start(
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"authenticated":false}"#,
        },
        Reply {
            status: "500 Internal Server Error",
            body: r#"{"error":"internal","message":"should never be reached"}"#,
        },
    );

    let err = ArcaneClient::init().expect_err("signed out");

    assert_eq!(err.code(), "not_authenticated");
    assert!(err.is_retryable());
}

#[test]
fn an_unhealthy_desktop_is_reported_as_unavailable() {
    let _stub = Stub::start(
        Reply {
            status: "200 OK",
            body: r#"{"ok":false,"authenticated":true}"#,
        },
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"drm_enabled":false}"#,
        },
    );

    let err = ArcaneClient::init().expect_err("unhealthy");

    assert_eq!(err.code(), "arcane_unavailable");
}

#[test]
fn an_unknown_desktop_error_code_keeps_the_original_in_context() {
    let _stub = Stub::start(
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"authenticated":true}"#,
        },
        Reply {
            status: "451 Unavailable For Legal Reasons",
            body: r#"{"error":"region_locked","message":"not available in your region"}"#,
        },
    );

    let err = ArcaneClient::init().expect_err("region locked");

    assert_eq!(err.code(), "ticket_invalid");
    assert!(err
        .context()
        .iter()
        .any(|(k, v)| k == "desktop_error" && v == "region_locked"));
    assert!(err.hint().expect("hint").contains("update arcane-sdk"));
}

#[test]
fn an_unreadable_error_body_still_names_the_status_and_url() {
    let _stub = Stub::start(
        Reply {
            status: "200 OK",
            body: r#"{"ok":true,"authenticated":true}"#,
        },
        Reply {
            status: "502 Bad Gateway",
            body: "<html>proxy exploded</html>",
        },
    );

    let err = ArcaneClient::init().expect_err("bad gateway");

    let keys: Vec<&str> = err.context().iter().map(|(k, _)| k.as_str()).collect();
    assert!(keys.contains(&"http_status"));
    assert!(keys.contains(&"url"));
    assert!(keys.contains(&"body"));
}

#[test]
fn a_session_that_cannot_start_never_fails_init() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/session/start") {
            Reply {
                status: "500 Internal Server Error",
                body: r#"{"error":"internal","message":"session store down"}"#,
            }
        } else {
            DRM_OFF
        }
    });

    let client = ArcaneClient::init().expect("init succeeds on ownership alone");
    stub.wait_for("/session/start", 1);

    let session = client.session();
    assert_eq!(session.tracking, TrackingState::Pending);
    assert_eq!(session.session_id, None);
    assert!(!session.fps_sampling);
    assert_eq!(session.samples_taken, 0);
}

#[test]
fn a_desktop_without_the_session_routes_leaves_init_alone() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/session/") {
            Reply {
                status: "404 Not Found",
                body: "Not Found",
            }
        } else {
            DRM_OFF
        }
    });

    let client = ArcaneClient::init().expect("init");
    stub.wait_for("/session/start", 1);

    assert_eq!(client.session().tracking, TrackingState::Pending);
}

#[test]
fn a_started_session_reports_active_and_the_player_sampling_setting() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/session/start") {
            Reply {
                status: "200 OK",
                body: r#"{"session_id":"session-1","user_id":"user-from-health","game_id":"game-canonical-id","fps_sampling":true}"#,
            }
        } else {
            DRM_OFF
        }
    });

    let client = ArcaneClient::init().expect("init");
    stub.wait_for("/session/start", 1);
    let session = await_active(&client);

    assert_eq!(session.session_id.as_deref(), Some("session-1"));
    assert!(session.fps_sampling);

    client.frame();
    client.set_graphics("2560x1440", "high");
    assert_eq!(client.session().samples_taken, 0);
}

#[test]
fn an_unknown_session_triggers_a_new_start() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/session/start") {
            Reply {
                status: "200 OK",
                body: r#"{"session_id":"session-1","fps_sampling":false}"#,
            }
        } else if request.line.contains("/session/heartbeat") {
            Reply {
                status: "404 Not Found",
                body: r#"{"error":"unknown_session","message":"the desktop expired it"}"#,
            }
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    let client = ArcaneClient::init().expect("init");
    stub.wait_for("/session/heartbeat", 1);
    let starts = stub.wait_for("/session/start", 2);

    assert!(starts.len() >= 2);
    assert_eq!(client.session().session_id.as_deref(), Some("session-1"));
}

#[test]
fn shutdown_ends_the_session_with_the_cumulative_seconds() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/session/start") {
            Reply {
                status: "200 OK",
                body: r#"{"session_id":"session-1","fps_sampling":false}"#,
            }
        } else if request.line.contains("/session/heartbeat") {
            Reply {
                status: "200 OK",
                body: r#"{"ok":true,"fps_sampling":false}"#,
            }
        } else if request.line.contains("/session/end") {
            Reply {
                status: "200 OK",
                body: r#"{"ok":true}"#,
            }
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    let client = ArcaneClient::init().expect("init");
    stub.wait_for("/session/heartbeat", 1);

    let heartbeat = stub.matching("/session/heartbeat")[0].json();
    assert_eq!(heartbeat["session_id"], "session-1");
    assert_eq!(heartbeat["samples"], serde_json::json!([]));

    thread::sleep(Duration::from_millis(1_100));
    client.shutdown();

    let ends = stub.matching("/session/end");
    assert_eq!(ends.len(), 1, "shutdown sends exactly one end");
    let body = ends[0].json();
    assert_eq!(body["session_id"], "session-1");
    assert!(
        body["seconds"].as_u64().expect("seconds") >= 1,
        "end carries the cumulative seconds, got {}",
        body["seconds"]
    );
}

/// A launch always re-mints. The cached ticket is not a shortcut past the
/// desktop app — it is the offline fallback, and the desktop is reachable here.
#[test]
fn a_cached_ticket_does_not_spare_the_desktop_a_refresh_at_launch() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/session/start") {
            Reply {
                status: "200 OK",
                body: r#"{"session_id":"session-1","fps_sampling":false}"#,
            }
        } else if request.line.contains("ownership/refresh") {
            Reply {
                status: "200 OK",
                body: r#"{"ok":true,"drm_enabled":false,"user_id":"user-a"}"#,
            }
        } else {
            HEALTHY
        }
    });
    stub.write_drm_off_ticket("user-a");

    let client = ArcaneClient::init().expect("the desktop confirmed DRM is off");

    assert_eq!(client.ownership(), OwnershipStatus::DrmDisabled);
    assert_eq!(client.user_id(), Some("user-a"));
    assert_eq!(
        client.game_id(),
        GAME_ID,
        "game_id is the init value, not the one cached in the ticket file"
    );

    assert!(
        !stub.matching("ownership/refresh").is_empty(),
        "a launch asks the desktop even when a usable ticket is already cached"
    );
    stub.wait_for("/session/start", 1);
    await_active(&client);
}

/// The offline case, and the only one the cache answers: the desktop is up and
/// says it cannot reach the cloud.
#[test]
fn an_offline_desktop_falls_back_to_the_cached_ticket() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/session/start") {
            Reply {
                status: "200 OK",
                body: r#"{"session_id":"session-1","fps_sampling":false}"#,
            }
        } else if request.line.contains("ownership/refresh") {
            Reply {
                status: "503 Service Unavailable",
                body: r#"{"error":"offline","message":"the cloud is unreachable"}"#,
            }
        } else {
            HEALTHY
        }
    });
    stub.write_drm_off_ticket("user-a");

    let client = ArcaneClient::init().expect("the cached ticket answers for an offline desktop");

    assert_eq!(client.ownership(), OwnershipStatus::DrmDisabled);
    assert_eq!(client.user_id(), Some("user-a"));
}

/// `not_owned` is an answer, not a gap. A cached ticket must not paper over it.
#[test]
fn a_refused_refresh_is_not_rescued_by_the_cache() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("ownership/refresh") {
            Reply {
                status: "403 Forbidden",
                body: r#"{"error":"not_owned","message":"this account does not own the title"}"#,
            }
        } else {
            HEALTHY
        }
    });
    stub.write_drm_off_ticket("user-a");

    let err = ArcaneClient::init().expect_err("the cloud said no");

    assert_eq!(err.code(), "not_owned");
}

fn await_active(client: &ArcaneClient) -> arcane_sdk::SessionSnapshot {
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        let session = client.session();
        if session.tracking == TrackingState::Active {
            return session;
        }
        assert!(
            Instant::now() < deadline,
            "session never became active: {session:?}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

const ACHIEVEMENTS: Reply = Reply {
    status: "200 OK",
    body: r#"{"achievements":[
        {"key":"first-blood","title":"First blood","description":"Win a duel.",
         "icon_url":"https://cdn.arcane/first.png","hidden":false,
         "unlocked_at":"2026-05-01T12:34:56Z"},
        {"key":"boss-01","title":"The gatekeeper","description":"Beat the first boss.",
         "icon_url":null,"hidden":true,"unlocked_at":null}
    ]}"#,
};

/// Serve the achievement routes; everything else follows the ownership path.
fn achievement_stub(unlock: Reply, list: Reply) -> Stub {
    Stub::start_with(move |request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/unlock") {
            unlock
        } else if request.line.contains("/achievements") {
            list
        } else {
            DRM_OFF
        }
    })
}

const UNLOCK_OK: Reply = Reply {
    status: "200 OK",
    body: r#"{"key":"first-blood","unlocked_at":"2026-05-01T12:34:56Z",
              "already_unlocked":false,"queued":false}"#,
};

#[test]
fn listing_achievements_fills_the_cache_that_is_unlocked_reads() {
    let stub = achievement_stub(UNLOCK_OK, ACHIEVEMENTS);

    let client = ArcaneClient::init().expect("init");
    assert_eq!(
        client.achievements().is_unlocked("first-blood"),
        None,
        "nothing is known before list()"
    );

    let list = client.achievements().list().expect("list");

    assert_eq!(list.len(), 2);
    assert_eq!(list[0].key, "first-blood");
    assert_eq!(list[0].title, "First blood");
    assert_eq!(
        list[0].icon_url.as_deref(),
        Some("https://cdn.arcane/first.png")
    );
    assert_eq!(list[0].unlocked_at, Some(1_777_638_896));
    assert!(list[1].hidden);
    assert_eq!(list[1].unlocked_at, None);

    assert_eq!(client.achievements().is_unlocked("first-blood"), Some(true));
    assert_eq!(client.achievements().is_unlocked("boss-01"), Some(false));
    assert_eq!(client.achievements().is_unlocked("never_defined"), None);
    assert_eq!(
        client.clone().achievements().is_unlocked("first-blood"),
        Some(true),
        "clones share the cache"
    );

    let listed = stub.matching("/achievements");
    assert_eq!(listed.len(), 1);
    assert!(listed[0]
        .line
        .starts_with("GET /v1/games/7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34/achievements"));
}

#[test]
fn unlocking_reports_an_already_unlocked_achievement_as_a_success() {
    let stub = achievement_stub(
        Reply {
            status: "200 OK",
            body: r#"{"key":"first-blood","unlocked_at":"2026-05-01T12:34:56Z",
                      "already_unlocked":true,"queued":false}"#,
        },
        ACHIEVEMENTS,
    );

    let client = ArcaneClient::init().expect("init");
    let unlock = client.achievements().unlock("first-blood").expect("unlock");

    assert_eq!(unlock.key, "first-blood");
    assert_eq!(unlock.unlocked_at, 1_777_638_896);
    assert!(unlock.already_unlocked);
    assert!(!unlock.queued);

    let posted = stub.matching("/unlock");
    assert_eq!(posted.len(), 1);
    assert!(posted[0].line.starts_with(
        "POST /v1/games/7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34/achievements/first-blood/unlock"
    ));
}

#[test]
fn a_queued_unlock_is_a_success_and_updates_the_cache() {
    let _stub = achievement_stub(
        Reply {
            status: "200 OK",
            body: r#"{"key":"boss-01","unlocked_at":"2026-05-01T12:34:56Z",
                      "already_unlocked":false,"queued":true}"#,
        },
        ACHIEVEMENTS,
    );

    let client = ArcaneClient::init().expect("init");
    client.achievements().list().expect("list");
    assert_eq!(client.achievements().is_unlocked("boss-01"), Some(false));

    let unlock = client
        .achievements()
        .unlock("boss-01")
        .expect("queued unlock");

    assert!(unlock.queued);
    assert!(!unlock.already_unlocked);
    assert_eq!(unlock.unlocked_at, 1_777_638_896);
    assert_eq!(client.achievements().is_unlocked("boss-01"), Some(true));
}

#[test]
fn an_unknown_achievement_is_its_own_error_code() {
    let _stub = achievement_stub(
        Reply {
            status: "404 Not Found",
            body: r#"{"error":"unknown_achievement","message":"no such key for this title"}"#,
        },
        ACHIEVEMENTS,
    );

    let client = ArcaneClient::init().expect("init");
    let err = client
        .achievements()
        .unlock("not-in-the-portal")
        .expect_err("unknown achievement");

    assert_eq!(err.code(), "unknown_achievement");
    assert!(!err.is_retryable());
    assert!(err
        .context()
        .iter()
        .any(|(k, v)| k == "achievement_key" && v == "not-in-the-portal"));
}

#[test]
fn a_desktop_without_the_achievement_routes_degrades_to_feature_unavailable() {
    let bare_404 = Reply {
        status: "404 Not Found",
        body: "Not Found",
    };
    let _stub = achievement_stub(bare_404, bare_404);

    let client = ArcaneClient::init().expect("init");

    let listed = client.achievements().list().expect_err("no route");
    assert_eq!(listed.code(), "feature_unavailable");
    assert_eq!(client.achievements().is_unlocked("first-blood"), None);

    let unlocked = client
        .achievements()
        .unlock("first-blood")
        .expect_err("no route");
    assert_eq!(unlocked.code(), "feature_unavailable");
    assert!(unlocked.hint().expect("hint").contains("Update"));
}

#[test]
fn an_invalid_key_fails_before_any_request_is_sent() {
    let stub = achievement_stub(UNLOCK_OK, ACHIEVEMENTS);

    let client = ArcaneClient::init().expect("init");
    let too_long = "a".repeat(65);
    for key in [
        "",
        "first blood",
        "first/../blood",
        "First_Blood",
        ".",
        "..",
        too_long.as_str(),
    ] {
        let err = client.achievements().unlock(key).expect_err("invalid key");
        assert_eq!(err.code(), "invalid_argument", "accepted {key:?}");
    }

    assert!(
        stub.matching("/achievements").is_empty(),
        "an invalid key must not reach the desktop: {:?}",
        stub.requests()
    );
}

#[test]
fn a_json_404_with_a_code_this_sdk_does_not_know_is_still_feature_unavailable() {
    let not_found = Reply {
        status: "404 Not Found",
        body: r#"{"error":"not_found","message":"no such route"}"#,
    };
    let _stub = achievement_stub(not_found, not_found);

    let client = ArcaneClient::init().expect("init");

    assert_eq!(
        client.achievements().list().expect_err("no route").code(),
        "feature_unavailable"
    );
    assert_eq!(
        client
            .achievements()
            .unlock("first-blood")
            .expect_err("no route")
            .code(),
        "feature_unavailable"
    );
}

#[test]
fn offline_only_mode_refuses_both_achievement_calls_without_a_request() {
    let stub = achievement_stub(UNLOCK_OK, ACHIEVEMENTS);
    let client = ArcaneClient::init().expect("init");

    std::env::set_var("ARCANE_OFFLINE_ONLY", "1");

    let listed = client.achievements().list().expect_err("offline only");
    assert_eq!(listed.code(), "network_required");
    assert!(listed.is_retryable());

    let unlocked = client
        .achievements()
        .unlock("first-blood")
        .expect_err("offline only");
    assert_eq!(unlocked.code(), "network_required");
    assert!(unlocked
        .context()
        .iter()
        .any(|(k, v)| k == "env" && v == "ARCANE_OFFLINE_ONLY"));

    assert!(
        stub.matching("/achievements").is_empty(),
        "offline-only mode must not reach the desktop: {:?}",
        stub.requests()
    );

    std::env::remove_var("ARCANE_OFFLINE_ONLY");
}

#[test]
fn the_c_abi_singleton_sees_the_cache_filled_through_its_clone() {
    let _stub = achievement_stub(
        Reply {
            status: "200 OK",
            body: r#"{"key":"boss-01","unlocked_at":"2026-05-01T12:34:56Z",
                      "already_unlocked":false,"queued":false}"#,
        },
        ACHIEVEMENTS,
    );

    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);
    assert_eq!(
        unsafe { ffi::arcane_sdk_achievement_is_unlocked(c"first-blood".as_ptr()) },
        -4,
        "nothing is known before the list is loaded"
    );

    let mut buf = [0 as c_char; 1024];
    assert!(unsafe { ffi::arcane_sdk_achievements_json(buf.as_mut_ptr(), buf.len()) } > 0);

    assert_eq!(
        unsafe { ffi::arcane_sdk_achievement_is_unlocked(c"first-blood".as_ptr()) },
        1
    );
    assert_eq!(
        unsafe { ffi::arcane_sdk_achievement_is_unlocked(c"boss-01".as_ptr()) },
        0
    );
    assert_eq!(
        unsafe { ffi::arcane_sdk_achievement_unlock(c"boss-01".as_ptr(), std::ptr::null_mut(), 0) },
        0
    );
    assert_eq!(
        unsafe { ffi::arcane_sdk_achievement_is_unlocked(c"boss-01".as_ptr()) },
        1,
        "the unlock landed on the singleton's cache, not on a detached clone"
    );

    ffi::arcane_sdk_shutdown();
}

#[test]
fn a_key_the_desktop_rejects_is_reported_as_an_invalid_argument() {
    let _stub = achievement_stub(
        Reply {
            status: "400 Bad Request",
            body: r#"{"error":"invalid_key","message":"achievement keys are lowercase"}"#,
        },
        ACHIEVEMENTS,
    );

    let client = ArcaneClient::init().expect("init");
    let err = client
        .achievements()
        .unlock("first-blood")
        .expect_err("rejected key");

    assert_eq!(err.code(), "invalid_argument");
    assert!(!err.is_retryable());
    assert!(err.hint().expect("hint").contains("kebab-case"));
}

const FRIENDS: Reply = Reply {
    status: "200 OK",
    body: r#"{"friends":[
        {"user_id":"user-a","pseudo":"Ada","online":true,
         "playing_game_id":"7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34"},
        {"user_id":"user-b","pseudo":"Bo","online":true,
         "playing_game_id":"another-game"},
        {"user_id":"user-c","pseudo":"Cy","online":false,"playing_game_id":null}
    ],"stale":false}"#,
};

/// Serve `GET /v1/friends`; everything else follows the ownership path.
fn friends_stub(friends: Reply) -> Stub {
    Stub::start_with(move |request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/v1/friends") {
            friends
        } else {
            DRM_OFF
        }
    })
}

#[test]
fn listing_friends_marks_the_ones_playing_this_title() {
    let stub = friends_stub(FRIENDS);

    let client = ArcaneClient::init().expect("init");
    assert_eq!(client.game_id(), GAME_ID);

    let list = client.friends().list().expect("list");

    assert!(!list.stale);
    assert_eq!(list.friends.len(), 3);

    assert_eq!(list.friends[0].user_id, "user-a");
    assert_eq!(list.friends[0].pseudo, "Ada");
    assert!(list.friends[0].online);
    assert!(list.friends[0].in_game);

    assert!(list.friends[1].online);
    assert!(!list.friends[1].in_game, "another title is not this one");

    assert!(!list.friends[2].online);
    assert!(!list.friends[2].in_game);

    let listed = stub.matching("/v1/friends");
    assert_eq!(listed.len(), 1);
    assert!(listed[0].line.starts_with("GET /v1/friends"));
}

#[test]
fn a_stale_friend_list_is_a_success_that_says_so() {
    let _stub = friends_stub(Reply {
        status: "200 OK",
        body: r#"{"friends":[{"user_id":"user-a","pseudo":"Ada","online":true,
                  "playing_game_id":"7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34"}],"stale":true}"#,
    });

    let list = ArcaneClient::init()
        .expect("init")
        .friends()
        .list()
        .expect("a stale list is still Ok");

    assert!(list.stale);
    assert!(list.friends[0].in_game);
}

#[test]
fn friends_playing_another_title_are_never_in_game() {
    let _stub = friends_stub(Reply {
        status: "200 OK",
        body: r#"{"friends":[{"user_id":"user-b","pseudo":"Bo","online":true,
                  "playing_game_id":"another-game"}],"stale":false}"#,
    });

    let client = ArcaneClient::init().expect("init");
    assert_eq!(client.game_id(), GAME_ID);

    let list = client.friends().list().expect("list");

    assert!(list.friends.iter().all(|friend| !friend.in_game));
    assert!(list.friends[0].online, "presence still comes through");
}

#[test]
fn a_signed_out_desktop_fails_the_friend_list_with_not_authenticated() {
    let _stub = friends_stub(Reply {
        status: "401 Unauthorized",
        body: r#"{"error":"not_authenticated","message":"nobody is signed in"}"#,
    });

    let err = ArcaneClient::init()
        .expect("init")
        .friends()
        .list()
        .expect_err("signed out");

    assert_eq!(err.code(), "not_authenticated");
    assert!(err.is_retryable());
}

#[test]
fn a_desktop_without_the_friends_route_degrades_to_feature_unavailable() {
    let _stub = friends_stub(Reply {
        status: "404 Not Found",
        body: "Not Found",
    });

    let err = ArcaneClient::init()
        .expect("init")
        .friends()
        .list()
        .expect_err("no route");

    assert_eq!(err.code(), "feature_unavailable");
    assert!(err.hint().expect("hint").contains("Update"));
}

#[test]
fn offline_only_mode_refuses_the_friend_list_without_a_request() {
    let stub = friends_stub(FRIENDS);
    let client = ArcaneClient::init().expect("init");

    std::env::set_var("ARCANE_OFFLINE_ONLY", "1");

    let err = client.friends().list().expect_err("offline only");

    assert_eq!(err.code(), "network_required");
    assert!(err.is_retryable());
    assert!(err
        .context()
        .iter()
        .any(|(k, v)| k == "env" && v == "ARCANE_OFFLINE_ONLY"));
    assert!(
        stub.matching("/v1/friends").is_empty(),
        "offline-only mode must not reach the desktop: {:?}",
        stub.requests()
    );

    std::env::remove_var("ARCANE_OFFLINE_ONLY");
}

#[test]
fn the_c_abi_writes_the_friend_list_as_json() {
    let _stub = friends_stub(FRIENDS);

    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);

    let mut buf = [0 as c_char; 2048];
    let written = unsafe { ffi::arcane_sdk_friends_json(buf.as_mut_ptr(), buf.len()) };
    assert!(written > 0);

    let json: Vec<u8> = buf
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect();
    let parsed: serde_json::Value =
        serde_json::from_slice(&json).expect("the C ABI writes valid json");

    assert_eq!(parsed["stale"], false);
    assert_eq!(parsed["friends"][0]["user_id"], "user-a");
    assert_eq!(parsed["friends"][0]["pseudo"], "Ada");
    assert_eq!(parsed["friends"][0]["online"], true);
    assert_eq!(parsed["friends"][0]["in_game"], true);
    assert_eq!(parsed["friends"][1]["in_game"], false);

    ffi::arcane_sdk_shutdown();
}

#[test]
fn two_list_calls_make_two_requests_because_the_sdk_caches_nothing() {
    let stub = friends_stub(FRIENDS);
    let client = ArcaneClient::init().expect("init");

    let first = client.friends().list().expect("first list");
    let second = client.friends().list().expect("second list");

    assert_eq!(first, second);
    assert_eq!(
        stub.matching("/v1/friends").len(),
        2,
        "the desktop app owns the cache, the SDK holds no list of its own"
    );
}

/// A pseudo carrying every character class that has to survive JSON escaping on
/// the way through the C buffer: a quote, a backslash, a newline, an escaped
/// NUL, CJK and an emoji.
const AWKWARD_PSEUDO: &str = "A\"B\\C\nD\u{0}E 日本語 🎮";

const AWKWARD_FRIEND: Reply = Reply {
    status: "200 OK",
    body: "{\"friends\":[{\"user_id\":\"user-a\",\
           \"pseudo\":\"A\\\"B\\\\C\\nD\\u0000E 日本語 🎮\",\"online\":true,\
           \"playing_game_id\":\"7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34\"}],\"stale\":false}",
};

#[test]
fn the_c_abi_escapes_a_pseudo_that_carries_json_metacharacters() {
    let _stub = friends_stub(AWKWARD_FRIEND);

    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);

    let mut buf = [0 as c_char; 2048];
    assert!(unsafe { ffi::arcane_sdk_friends_json(buf.as_mut_ptr(), buf.len()) } > 0);

    let json: Vec<u8> = buf
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect();
    let rendered = String::from_utf8(json).expect("the C ABI writes utf-8");

    assert!(
        rendered.starts_with("{\"friends\":[{\"user_id\":\"user-a\",\"pseudo\":"),
        "field order drifted from the header and the docs: {rendered}"
    );

    let parsed: serde_json::Value =
        serde_json::from_str(&rendered).expect("the C ABI writes valid json");
    assert_eq!(parsed["friends"][0]["pseudo"], AWKWARD_PSEUDO);
    assert_eq!(parsed["friends"][0]["in_game"], true);

    ffi::arcane_sdk_shutdown();
}

const NO_EVENTS: Reply = Reply {
    status: "200 OK",
    body: r#"{"events":[],"cursor":null}"#,
};

const NO_LAUNCH_CODE: Reply = Reply {
    status: "200 OK",
    body: r#"{"join_code":null}"#,
};

/// `udp://10.0.0.1:7777`, base64 — what the stub hands back as a payload.
const HOST_PAYLOAD_B64: &str = "dWRwOi8vMTAuMC4wLjE6Nzc3Nw==";
const HOST_PAYLOAD: &[u8] = b"udp://10.0.0.1:7777";

const LOBBY: Reply = Reply {
    status: "200 OK",
    body: r#"{"lobby_id":"lobby-1","join_code":"K7P3QX","host_user_id":"user-host",
              "host_payload":"dWRwOi8vMTAuMC4wLjE6Nzc3Nw==","visibility":"friends_and_code",
              "max_players":4,"expires_at":"2026-05-01T12:34:56Z",
              "members":[{"user_id":"user-host","pseudo":"Ada",
                          "payload":"dWRwOi8vMTAuMC4wLjE6Nzc3Nw=="},
                         {"user_id":"user-b","pseudo":"Bo","payload":null}]}"#,
};

/// Lobby calls the game made, without the event polling the session thread does
/// on its own once `p2p()` armed it.
fn lobby_calls(stub: &Stub) -> Vec<Request> {
    stub.requests()
        .into_iter()
        .filter(|request| {
            request.line.contains("/lobbies") && !request.line.contains("/lobbies/events")
        })
        .collect()
}

/// Serve every lobby route with `lobby`, and the polled routes with an empty
/// answer so the session thread never disarms itself mid-test.
fn lobby_stub(lobby: Reply) -> Stub {
    Stub::start_with(move |request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/events") {
            NO_EVENTS
        } else if request.line.contains("/launch-context") {
            NO_LAUNCH_CODE
        } else if request.line.contains("/lobbies") {
            lobby
        } else {
            DRM_OFF
        }
    })
}

#[test]
fn creating_a_lobby_returns_the_object_with_its_join_code() {
    let stub = lobby_stub(LOBBY);
    let client = ArcaneClient::init().expect("init");

    let lobby = client
        .p2p()
        .create_lobby(4, Visibility::FriendsAndCode, HOST_PAYLOAD)
        .expect("create");

    assert_eq!(lobby.lobby_id, "lobby-1");
    assert_eq!(lobby.join_code.as_deref(), Some("K7P3QX"));
    assert_eq!(lobby.host_user_id, "user-host");
    assert_eq!(lobby.host_payload, HOST_PAYLOAD);
    assert_eq!(lobby.max_players, 4);
    assert_eq!(lobby.members.len(), 2);
    assert_eq!(lobby.members[0].pseudo, "Ada");
    assert_eq!(lobby.members[0].payload, HOST_PAYLOAD);
    assert!(lobby.members[1].payload.is_empty());

    let created = stub.matching("/lobbies ");
    assert_eq!(created.len(), 1);
    assert!(created[0]
        .line
        .starts_with("POST /v1/games/7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34/lobbies "));
    let body = created[0].json();
    assert_eq!(body["max_players"], 4);
    assert_eq!(body["visibility"], "friends_and_code");
    assert_eq!(body["payload"], HOST_PAYLOAD_B64);
}

#[test]
fn joining_by_code_uppercases_it_and_decodes_the_host_payload() {
    let stub = lobby_stub(LOBBY);
    let client = ArcaneClient::init().expect("init");

    let lobby = client
        .p2p()
        .join_by_code("k7p3qx", b"udp://10.0.0.2:7777")
        .expect("join by code");

    assert_eq!(lobby.host_payload, HOST_PAYLOAD);
    assert_eq!(lobby.join_code.as_deref(), Some("K7P3QX"));

    let joined = stub.matching("/lobbies/join");
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].json()["join_code"], "K7P3QX");
    assert_eq!(joined[0].json()["payload"], "dWRwOi8vMTAuMC4wLjI6Nzc3Nw==");
}

#[test]
fn joining_by_id_inviting_leaving_and_closing_hit_their_routes() {
    let stub = lobby_stub(Reply {
        status: "200 OK",
        body: r#"{"lobby_id":"lobby-1","join_code":null,"host_user_id":"user-host",
                  "host_payload":"dWRwOi8vMTAuMC4wLjE6Nzc3Nw==","max_players":4,"members":[]}"#,
    });
    let client = ArcaneClient::init().expect("init");

    let lobby = client.p2p().join("lobby-1", b"me").expect("join by id");
    assert_eq!(
        lobby.join_code, None,
        "a friends lobby has no code for a member"
    );

    client.p2p().invite("lobby-1", "user-b").expect("invite");
    client.p2p().leave("lobby-1").expect("leave");
    client.p2p().close("lobby-1").expect("close");

    let joined = stub.matching("/lobbies/lobby-1/join");
    assert_eq!(joined.len(), 1);
    assert!(joined[0].line.starts_with("POST "));
    assert_eq!(joined[0].json()["payload"], "bWU=");

    let invited = stub.matching("/lobbies/lobby-1/invite");
    assert_eq!(invited.len(), 1);
    assert_eq!(invited[0].json()["to_user_id"], "user-b");

    assert_eq!(stub.matching("/lobbies/lobby-1/leave").len(), 1);

    let closed =
        stub.matching("DELETE /v1/games/7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34/lobbies/lobby-1 ");
    assert_eq!(closed.len(), 1, "close is a DELETE: {:?}", stub.requests());
}

const LOBBY_NOT_FOUND: Reply = Reply {
    status: "404 Not Found",
    body: r#"{"error":"lobby_not_found","message":"no such lobby"}"#,
};

const LOBBY_FULL: Reply = Reply {
    status: "409 Conflict",
    body: r#"{"error":"lobby_full","message":"it is full"}"#,
};

const LOBBY_GONE: Reply = Reply {
    status: "410 Gone",
    body: r#"{"error":"lobby_closed","message":"the host closed it"}"#,
};

const NOT_FRIENDS: Reply = Reply {
    status: "403 Forbidden",
    body: r#"{"error":"not_friends","message":"friends only"}"#,
};

#[test]
fn the_lobby_error_codes_map_from_their_desktop_bodies() {
    for (reply, code) in [
        (LOBBY_NOT_FOUND, "lobby_not_found"),
        (LOBBY_FULL, "lobby_full"),
        (LOBBY_GONE, "lobby_closed"),
        (NOT_FRIENDS, "not_friends"),
    ] {
        let _stub = lobby_stub(reply);

        let err = ArcaneClient::init()
            .expect("init")
            .p2p()
            .join_by_code("K7P3QX", b"me")
            .expect_err("the desktop refused");

        assert_eq!(err.code(), code);
        assert!(!err.is_retryable());
        assert!(err.hint().is_some());
        assert!(err
            .context()
            .iter()
            .any(|(k, v)| k == "join_code" && v == "K7P3QX"));
    }
}

#[test]
fn a_desktop_without_the_lobby_routes_degrades_to_feature_unavailable() {
    let _stub = lobby_stub(Reply {
        status: "404 Not Found",
        body: "Not Found",
    });

    let err = ArcaneClient::init()
        .expect("init")
        .p2p()
        .create_lobby(4, Visibility::Code, b"me")
        .expect_err("no route");

    assert_eq!(err.code(), "feature_unavailable");
    assert!(err.hint().expect("hint").contains("Update"));
}

#[test]
fn a_malformed_join_code_or_an_oversized_payload_fails_before_any_request() {
    let stub = lobby_stub(LOBBY);
    let client = ArcaneClient::init().expect("init");

    for code in [
        "",
        "K7P3Q",
        "K7P3Q0",
        "K7P3QIO",
        "https://arcane.gg/join/K7P3QX",
    ] {
        let err = client
            .p2p()
            .join_by_code(code, b"me")
            .expect_err("accepted a bad code");
        assert_eq!(err.code(), "invalid_argument", "accepted {code:?}");
    }

    let too_big = vec![7u8; 4097];
    let err = client
        .p2p()
        .create_lobby(4, Visibility::Code, &too_big)
        .expect_err("accepted an oversized payload");
    assert_eq!(err.code(), "invalid_argument");

    let err = client
        .p2p()
        .invite("lobby/../evil", "user-b")
        .expect_err("accepted a bad id");
    assert_eq!(err.code(), "invalid_argument");

    assert!(
        lobby_calls(&stub).is_empty(),
        "a rejected argument must never leave the process: {:?}",
        stub.requests()
    );
}

#[test]
fn offline_only_mode_refuses_the_lobby_calls_without_a_request() {
    let stub = lobby_stub(LOBBY);
    let client = ArcaneClient::init().expect("init");

    std::env::set_var("ARCANE_OFFLINE_ONLY", "1");

    let err = client
        .p2p()
        .create_lobby(4, Visibility::Code, b"me")
        .expect_err("offline only");
    assert_eq!(err.code(), "network_required");
    assert!(err
        .context()
        .iter()
        .any(|(k, v)| k == "env" && v == "ARCANE_OFFLINE_ONLY"));

    for code in [
        client.p2p().join_by_code("K7P3QX", b"me").err(),
        client.p2p().join("lobby-1", b"me").err(),
        client.p2p().invite("lobby-1", "user-b").err(),
        client.p2p().leave("lobby-1").err(),
        client.p2p().close("lobby-1").err(),
    ] {
        assert_eq!(code.expect("offline only").code(), "network_required");
    }
    assert_eq!(client.p2p().launch_join_code(), None);

    assert!(
        lobby_calls(&stub).is_empty() && stub.matching("/launch-context").is_empty(),
        "offline-only mode must not reach the desktop: {:?}",
        stub.requests()
    );

    std::env::remove_var("ARCANE_OFFLINE_ONLY");
}

#[test]
fn the_launch_join_code_is_read_once_and_then_cached() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/events") {
            NO_EVENTS
        } else if request.line.contains("/launch-context") {
            Reply {
                status: "200 OK",
                body: r#"{"join_code":"k7p3qx"}"#,
            }
        } else {
            DRM_OFF
        }
    });
    let client = ArcaneClient::init().expect("init");

    assert_eq!(
        client.p2p().launch_join_code().as_deref(),
        Some("K7P3QX"),
        "the launch code is normalised like any other"
    );
    assert_eq!(client.p2p().launch_join_code().as_deref(), Some("K7P3QX"));
    assert_eq!(
        client.clone().p2p().launch_join_code().as_deref(),
        Some("K7P3QX")
    );

    let read = stub.matching("/launch-context");
    assert_eq!(
        read.len(),
        1,
        "the desktop clears it once served, so the SDK must read it once: {:?}",
        stub.requests()
    );
    assert!(read[0]
        .line
        .starts_with("GET /v1/games/7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34/launch-context"));
}

#[test]
fn no_launch_context_is_not_a_failure() {
    let _stub = lobby_stub(LOBBY);
    let client = ArcaneClient::init().expect("init");

    assert_eq!(client.p2p().launch_join_code(), None);
}

#[test]
fn lobby_events_are_polled_with_a_cursor_and_delivered_once() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("after=c-1") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[
                    {"id":"3","type":"member_left","lobby_id":"lobby-1","user_id":"user-b"},
                    {"id":"5","type":"host_changed","lobby_id":"lobby-1","user_id":"user-c"},
                    {"id":"4","type":"lobby_closed","lobby_id":"lobby-1"}
                ],"cursor":"c-2"}"#,
            }
        } else if request.line.contains("after=c-2") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[],"cursor":"c-2"}"#,
            }
        } else if request.line.contains("/lobbies/events") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[
                    {"id":"1","type":"invite","lobby_id":"lobby-1","join_code":"K7P3QX",
                     "from_user_id":"user-a","pseudo":"Ada"},
                    {"id":"2","type":"member_joined","lobby_id":"lobby-1","user_id":"user-b",
                     "pseudo":"Bo","payload":"dWRwOi8vMTAuMC4wLjI6Nzc3Nw=="}
                ],"cursor":"c-1"}"#,
            }
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    let client = ArcaneClient::init().expect("init");
    assert!(
        client.p2p().poll_events().is_empty(),
        "nothing has been polled yet"
    );

    let collected = drain_events(&client, 5);
    stub.wait_for("after=c-2", 1);

    assert_eq!(
        collected,
        vec![
            LobbyEvent::Invite {
                lobby_id: "lobby-1".into(),
                join_code: Some("K7P3QX".into()),
                from_user_id: "user-a".into(),
                pseudo: "Ada".into(),
            },
            LobbyEvent::MemberJoined {
                lobby_id: "lobby-1".into(),
                user_id: "user-b".into(),
                pseudo: "Bo".into(),
                payload: b"udp://10.0.0.2:7777".to_vec(),
            },
            LobbyEvent::MemberLeft {
                lobby_id: "lobby-1".into(),
                user_id: "user-b".into(),
            },
            LobbyEvent::HostChanged {
                lobby_id: "lobby-1".into(),
                user_id: "user-c".into(),
            },
            LobbyEvent::LobbyClosed {
                lobby_id: "lobby-1".into(),
            },
        ]
    );

    let first = stub.matching("/lobbies/events");
    assert!(
        first[0].line.contains("/lobbies/events HTTP"),
        "the first poll carries no cursor: {}",
        first[0].line
    );
    assert_eq!(
        client.session().lobby_events,
        arcane_sdk::LobbyPollingState::Active
    );

    thread::sleep(Duration::from_millis(400));
    assert!(
        client.p2p().poll_events().is_empty(),
        "every event is delivered exactly once"
    );
}

#[test]
fn friend_presence_is_live_once_subscribed_and_survives_a_desktop_restart() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("after=500") {
            // The desktop app went away while the game was running.
            Reply {
                status: "503 Service Unavailable",
                body: r#"{"error":"unavailable","message":"restarting"}"#,
            }
        } else if request.line.contains("after=1 ") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[],"cursor":1,"dropped":false}"#,
            }
        } else if request.line.contains("/v1/friends/events") {
            static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            if CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Reply {
                    status: "200 OK",
                    body: r#"{"events":[{"id":500,"type":"presence","user_id":"user-a","online":true,
                        "playing_game_id":null,"joinable":false,"lobby_id":null}],
                        "cursor":500,"dropped":false}"#,
                }
            } else {
                Reply {
                    status: "200 OK",
                    body: r#"{"events":[{"id":1,"type":"presence","user_id":"user-a","online":false,
                        "playing_game_id":null,"joinable":false,"lobby_id":null}],
                        "cursor":1,"dropped":false}"#,
                }
            }
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    let client = ArcaneClient::init().expect("init");
    thread::sleep(Duration::from_millis(400));
    assert!(
        stub.matching("/v1/friends/events").is_empty(),
        "nothing is asked before subscribe"
    );

    client.friends().subscribe();
    stub.wait_for("after=1 ", 1);

    let presence = |online| FriendEvent::PresenceChanged {
        user_id: "user-a".into(),
        online,
        playing_game_id: None,
        in_game: false,
        joinable: false,
        lobby_id: None,
    };
    assert_eq!(
        client.friends().poll_events(),
        vec![presence(true), FriendEvent::Resync, presence(false)]
    );
    assert_eq!(
        client.session().friend_events,
        arcane_sdk::PresencePollingState::Active
    );
}

#[test]
fn friend_presence_keeps_flowing_after_an_ownership_refresh() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("after=7 ") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[],"cursor":7,"dropped":false}"#,
            }
        } else if request.line.contains("/v1/friends/events") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[{"id":7,"type":"presence","user_id":"user-a","online":true,
                    "playing_game_id":null,"joinable":false,"lobby_id":null}],
                    "cursor":7,"dropped":false}"#,
            }
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    let mut client = ArcaneClient::init().expect("init");
    client.refresh().expect("refresh");
    client.friends().subscribe();
    stub.wait_for("after=7 ", 1);
    client.refresh().expect("second refresh");

    assert_eq!(client.friends().poll_events().len(), 1);
    assert_eq!(
        client.session().friend_events,
        arcane_sdk::PresencePollingState::Active
    );
}

#[test]
fn subscribing_through_the_c_abi_follows_the_action_return_convention() {
    let _stub = friends_stub(FRIENDS);

    arcane_sdk::ffi::arcane_sdk_shutdown();
    assert_eq!(arcane_sdk::ffi::arcane_sdk_friends_subscribe(), 1);
}

#[test]
fn a_desktop_without_the_presence_route_retires_the_feed_silently() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/v1/friends/events") {
            Reply {
                status: "404 Not Found",
                body: "",
            }
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    let client = ArcaneClient::init().expect("init");
    client.friends().subscribe();
    stub.wait_for("/v1/friends/events", 1);
    thread::sleep(Duration::from_millis(500));

    assert_eq!(stub.matching("/v1/friends/events").len(), 1);
    assert_eq!(
        client.session().friend_events,
        arcane_sdk::PresencePollingState::Unavailable
    );
    assert!(client.friends().poll_events().is_empty());
}

/// Drain `poll_events` until `count` events have arrived, or give up.
fn drain_events(client: &ArcaneClient, count: usize) -> Vec<LobbyEvent> {
    let deadline = Instant::now() + WAIT_TIMEOUT;
    let mut collected = Vec::new();
    while collected.len() < count {
        collected.extend(client.p2p().poll_events());
        assert!(
            Instant::now() < deadline,
            "only {} of {count} events arrived: {collected:?}",
            collected.len()
        );
        thread::sleep(Duration::from_millis(20));
    }
    collected
}

#[test]
fn a_desktop_without_the_events_route_stops_polling_silently() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/events") {
            Reply {
                status: "404 Not Found",
                body: "Not Found",
            }
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    let client = ArcaneClient::init().expect("init");
    assert_eq!(
        client.session().lobby_events,
        arcane_sdk::LobbyPollingState::Off
    );

    client.p2p().poll_events();
    stub.wait_for("/lobbies/events", 1);

    let deadline = Instant::now() + WAIT_TIMEOUT;
    while client.session().lobby_events != arcane_sdk::LobbyPollingState::Unavailable {
        assert!(
            Instant::now() < deadline,
            "polling never reported itself off"
        );
        thread::sleep(Duration::from_millis(20));
    }

    let polled = stub.matching("/lobbies/events").len();
    thread::sleep(Duration::from_millis(600));
    assert_eq!(
        stub.matching("/lobbies/events").len(),
        polled,
        "a bare 404 retires polling for good: {:?}",
        stub.requests()
    );
    assert!(
        client.p2p().poll_events().is_empty(),
        "and a later p2p() call does not restart it"
    );
    assert_eq!(
        client.session().lobby_events,
        arcane_sdk::LobbyPollingState::Unavailable
    );
}

#[test]
fn arming_wakes_the_session_thread_rather_than_waiting_out_its_tick() {
    let stub = lobby_stub(LOBBY);

    let client = ArcaneClient::init().expect("init");
    assert!(
        stub.matching("/lobbies/events").is_empty(),
        "a game that never calls p2p() never polls: {:?}",
        stub.requests()
    );

    // The default tick is 60 s and the thread is already asleep on it.
    client.p2p().poll_events();
    stub.wait_for("/lobbies/events", 1);
}

#[test]
fn the_c_abi_writes_a_lobby_as_json() {
    let _stub = lobby_stub(LOBBY);

    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);

    let mut buf = [0 as c_char; 4096];
    let written = unsafe {
        ffi::arcane_sdk_lobby_create(
            4,
            ffi::ARCANE_LOBBY_FRIENDS_AND_CODE,
            c"dWRwOi8vMTAuMC4wLjE6Nzc3Nw==".as_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
        )
    };
    assert!(written > 0);

    let rendered = read_c_string(&buf);
    assert!(
        rendered.starts_with(
            r#"{"lobby_id":"lobby-1","join_code":"K7P3QX","host_user_id":"user-host""#
        ),
        "field order drifted from the header and the docs: {rendered}"
    );
    let parsed: serde_json::Value =
        serde_json::from_str(&rendered).expect("the C ABI writes valid json");
    assert_eq!(parsed["host_payload"], HOST_PAYLOAD_B64);
    assert_eq!(parsed["max_players"], 4);
    assert_eq!(parsed["members"][0]["pseudo"], "Ada");
    assert_eq!(parsed["members"][1]["payload"], "");

    let mut err = [0 as c_char; 512];
    assert_eq!(
        unsafe {
            ffi::arcane_sdk_lobby_invite(
                c"lobby-1".as_ptr(),
                c"user-b".as_ptr(),
                err.as_mut_ptr(),
                err.len(),
            )
        },
        0
    );

    assert_eq!(
        unsafe {
            ffi::arcane_sdk_lobby_create(4, 7, std::ptr::null(), buf.as_mut_ptr(), buf.len())
        },
        -2,
        "an unknown visibility is a bad argument"
    );
    assert_eq!(
        unsafe {
            ffi::arcane_sdk_lobby_create(
                4,
                ffi::ARCANE_LOBBY_CODE,
                c"not base64!!".as_ptr(),
                buf.as_mut_ptr(),
                buf.len(),
            )
        },
        -2
    );

    ffi::arcane_sdk_shutdown();
}

#[test]
fn the_c_abi_keeps_the_events_queued_when_the_buffer_is_too_small() {
    let _stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/events") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[{"id":"1","type":"member_joined","lobby_id":"lobby-1",
                          "user_id":"user-b","pseudo":"Bo",
                          "payload":"dWRwOi8vMTAuMC4wLjI6Nzc3Nw=="}],"cursor":"c-1"}"#,
            }
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);

    // Exactly the size of an empty queue: `{"events":[]}` plus its NUL.
    let mut tiny = [0 as c_char; 14];
    let empty = unsafe { ffi::arcane_sdk_lobby_events_json(tiny.as_mut_ptr(), tiny.len()) };
    assert_eq!(empty, 13, "the empty queue fits and reads as an empty list");
    assert_eq!(read_c_string(&tiny), r#"{"events":[]}"#);

    let deadline = Instant::now() + WAIT_TIMEOUT;
    while unsafe { ffi::arcane_sdk_lobby_events_json(tiny.as_mut_ptr(), tiny.len()) } != -3 {
        assert!(Instant::now() < deadline, "no event ever arrived");
        thread::sleep(Duration::from_millis(20));
    }

    let mut buf = [0 as c_char; 1024];
    let written = unsafe { ffi::arcane_sdk_lobby_events_json(buf.as_mut_ptr(), buf.len()) };
    assert!(written > 0, "a -3 must not have drained the queue");

    let parsed: serde_json::Value =
        serde_json::from_str(&read_c_string(&buf)).expect("the C ABI writes valid json");
    assert_eq!(parsed["events"][0]["type"], "member_joined");
    assert_eq!(parsed["events"][0]["lobby_id"], "lobby-1");
    assert_eq!(parsed["events"][0]["user_id"], "user-b");
    assert_eq!(
        parsed["events"][0]["payload"],
        "dWRwOi8vMTAuMC4wLjI6Nzc3Nw=="
    );

    let drained = unsafe { ffi::arcane_sdk_lobby_events_json(buf.as_mut_ptr(), buf.len()) };
    assert!(drained > 0);
    assert_eq!(read_c_string(&buf), r#"{"events":[]}"#);

    ffi::arcane_sdk_shutdown();
}

#[test]
fn the_lobby_entry_points_are_safe_before_init() {
    ffi::arcane_sdk_shutdown();
    let mut buf = [0 as c_char; 256];

    assert_eq!(
        unsafe {
            ffi::arcane_sdk_lobby_create(
                4,
                ffi::ARCANE_LOBBY_CODE,
                std::ptr::null(),
                buf.as_mut_ptr(),
                buf.len(),
            )
        },
        -1
    );
    assert_eq!(
        unsafe { ffi::arcane_sdk_lobby_events_json(buf.as_mut_ptr(), buf.len()) },
        -1
    );
    assert_eq!(
        unsafe { ffi::arcane_sdk_launch_join_code(buf.as_mut_ptr(), buf.len()) },
        -1
    );
    assert_eq!(
        unsafe { ffi::arcane_sdk_lobby_get(c"lobby-1".as_ptr(), buf.as_mut_ptr(), buf.len()) },
        -1
    );
    assert_eq!(
        unsafe { ffi::arcane_sdk_lobby_leave(c"lobby-1".as_ptr(), buf.as_mut_ptr(), buf.len()) },
        1
    );
    assert_eq!(
        unsafe {
            ffi::arcane_sdk_lobby_invite(
                std::ptr::null(),
                std::ptr::null(),
                buf.as_mut_ptr(),
                buf.len(),
            )
        },
        1
    );
}

#[test]
fn a_transport_failure_does_not_cache_the_launch_join_code_away() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/events") {
            NO_EVENTS
        } else if request.line.contains("/launch-context") {
            Reply {
                status: "200 OK",
                body: r#"{"join_code":"K7P3QX"}"#,
            }
        } else {
            DRM_OFF
        }
    });
    let client = ArcaneClient::init().expect("init");

    // Point the SDK at a port nothing listens on, so the read fails outright.
    let live_port = std::env::var("ARCANE_SDK_PORT").expect("port");
    let dead = TcpListener::bind("127.0.0.1:0").expect("bind");
    let dead_port = dead.local_addr().expect("addr").port();
    drop(dead);
    std::env::set_var("ARCANE_SDK_PORT", dead_port.to_string());

    assert_eq!(
        client.p2p().launch_join_code(),
        None,
        "a call that never got through has no answer to cache"
    );

    std::env::set_var("ARCANE_SDK_PORT", &live_port);

    assert_eq!(
        client.p2p().launch_join_code().as_deref(),
        Some("K7P3QX"),
        "the next call asks again rather than repeating a failure"
    );
    assert_eq!(stub.matching("/launch-context").len(), 1);
}

#[test]
fn a_desktop_without_the_launch_context_route_is_asked_once() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/events") {
            NO_EVENTS
        } else if request.line.contains("/launch-context") {
            Reply {
                status: "404 Not Found",
                body: "Not Found",
            }
        } else {
            DRM_OFF
        }
    });
    let client = ArcaneClient::init().expect("init");

    assert_eq!(client.p2p().launch_join_code(), None);
    assert_eq!(client.p2p().launch_join_code(), None);

    assert_eq!(
        stub.matching("/launch-context").len(),
        1,
        "an older desktop app has no code to hold, and that answer is final"
    );
}

#[test]
fn reading_a_lobby_maps_the_object_without_joining_it() {
    let stub = lobby_stub(LOBBY);
    let client = ArcaneClient::init().expect("init");

    let lobby = client.p2p().get_lobby("lobby-1").expect("get");

    assert_eq!(lobby.lobby_id, "lobby-1");
    assert_eq!(lobby.host_payload, HOST_PAYLOAD);
    assert_eq!(lobby.members.len(), 2);

    let read = stub.matching("/lobbies/lobby-1");
    assert_eq!(read.len(), 1);
    assert!(read[0]
        .line
        .starts_with("GET /v1/games/7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34/lobbies/lobby-1 "));

    let err = client.p2p().get_lobby("lobby/../evil").expect_err("bad id");
    assert_eq!(err.code(), "invalid_argument");
}

#[test]
fn reading_a_lobby_maps_the_error_codes_too() {
    for (reply, code) in [
        (LOBBY_NOT_FOUND, "lobby_not_found"),
        (LOBBY_GONE, "lobby_closed"),
        (NOT_FRIENDS, "not_friends"),
    ] {
        let _stub = lobby_stub(reply);

        let err = ArcaneClient::init()
            .expect("init")
            .p2p()
            .get_lobby("lobby-1")
            .expect_err("the desktop refused");

        assert_eq!(err.code(), code);
        assert!(err
            .context()
            .iter()
            .any(|(k, v)| k == "lobby_id" && v == "lobby-1"));
    }
}

#[test]
fn a_dropped_answer_delivers_one_resync_the_game_can_act_on() {
    let stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("after=c-1") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[],"cursor":"c-1"}"#,
            }
        } else if request.line.contains("/lobbies/events") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[{"id":"9","type":"lobby_closed","lobby_id":"lobby-1"}],
                          "cursor":"c-1","dropped":true}"#,
            }
        } else if request.line.contains("/lobbies") {
            LOBBY
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    let client = ArcaneClient::init().expect("init");
    let collected = drain_events(&client, 2);

    assert_eq!(
        collected,
        vec![
            LobbyEvent::Resync,
            LobbyEvent::LobbyClosed {
                lobby_id: "lobby-1".into(),
            },
        ],
        "the resync comes first, so the game knows the rest may have holes"
    );
    assert_eq!(collected[0].lobby_id(), None);

    stub.wait_for("after=c-1", 1);
    thread::sleep(Duration::from_millis(400));
    assert!(
        client.p2p().poll_events().is_empty(),
        "a lobby the SDK already saw is not delivered again"
    );

    // The game's answer to a resync: ask Arcane what the lobby looks like now.
    let lobby = client.p2p().get_lobby("lobby-1").expect("get");
    assert_eq!(lobby.lobby_id, "lobby-1");
}

#[test]
fn the_c_abi_reads_a_lobby_and_renders_a_resync() {
    let _stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/events") {
            Reply {
                status: "200 OK",
                body: r#"{"events":[],"cursor":"c-1","dropped":true}"#,
            }
        } else if request.line.contains("/lobbies") {
            LOBBY
        } else {
            DRM_OFF
        }
    });
    std::env::set_var("ARCANE_SESSION_TICK_MS", "150");

    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);

    let mut buf = [0 as c_char; 4096];
    let written =
        unsafe { ffi::arcane_sdk_lobby_get(c"lobby-1".as_ptr(), buf.as_mut_ptr(), buf.len()) };
    assert!(written > 0);
    let parsed: serde_json::Value =
        serde_json::from_str(&read_c_string(&buf)).expect("the C ABI writes valid json");
    assert_eq!(parsed["lobby_id"], "lobby-1");
    assert_eq!(parsed["join_code"], "K7P3QX");

    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        let written = unsafe { ffi::arcane_sdk_lobby_events_json(buf.as_mut_ptr(), buf.len()) };
        assert!(written > 0);
        let rendered = read_c_string(&buf);
        if rendered.contains("resync") {
            assert_eq!(rendered, r#"{"events":[{"type":"resync"}]}"#);
            break;
        }
        assert!(Instant::now() < deadline, "no resync arrived: {rendered}");
        thread::sleep(Duration::from_millis(20));
    }

    assert_eq!(
        unsafe { ffi::arcane_sdk_lobby_get(std::ptr::null(), buf.as_mut_ptr(), buf.len()) },
        -2
    );

    ffi::arcane_sdk_shutdown();
}

const BAD_GAME_ID: &str = "game/../../etc/passwd";

fn context_of(err: &arcane_sdk::SdkError, key: &str) -> Option<String> {
    err.context()
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
}

#[test]
fn init_without_the_game_id_env_never_reaches_the_desktop() {
    let stub = Stub::start(HEALTHY, DRM_OFF);
    std::env::remove_var("ARCANE_GAME_ID");

    let err = ArcaneClient::init().expect_err("nothing named a title");

    assert_eq!(err.code(), "missing_game_id");
    assert!(!err.is_retryable());
    assert_eq!(context_of(&err, "env").as_deref(), Some("ARCANE_GAME_ID"));
    assert!(err.hint().expect("hint").contains("ARCANE_GAME_ID"));
    assert!(
        stub.requests().is_empty(),
        "nothing should be asked of the desktop: {:?}",
        stub.requests()
    );
}

#[test]
fn an_invalid_game_id_env_is_reported_as_invalid() {
    let stub = Stub::start(HEALTHY, DRM_OFF);
    std::env::set_var("ARCANE_GAME_ID", BAD_GAME_ID);

    let err = ArcaneClient::init().expect_err("the env holds a path");

    assert_eq!(err.code(), "invalid_game_id");
    assert!(err.hint().is_some());
    assert!(stub.requests().is_empty());
}

#[test]
fn the_c_abi_reports_a_missing_game_id_env() {
    let _stub = Stub::start(HEALTHY, DRM_OFF);
    std::env::remove_var("ARCANE_GAME_ID");
    ffi::arcane_sdk_shutdown();

    let mut err = [0 as c_char; 512];
    let rc = unsafe { ffi::arcane_sdk_init(err.as_mut_ptr(), err.len()) };

    assert_eq!(rc, 2);
    assert!(
        read_c_string(&err).starts_with("missing_game_id:"),
        "err_buf carries the code first: {}",
        read_c_string(&err)
    );
    assert_eq!(ffi::arcane_sdk_is_initialized(), 0);
}

#[test]
fn the_c_abi_reports_an_invalid_game_id_env() {
    let _stub = Stub::start(HEALTHY, DRM_OFF);
    std::env::set_var("ARCANE_GAME_ID", BAD_GAME_ID);
    ffi::arcane_sdk_shutdown();

    let mut err = [0 as c_char; 512];
    let rc = unsafe { ffi::arcane_sdk_init(err.as_mut_ptr(), err.len()) };

    assert_eq!(rc, 2);
    assert!(read_c_string(&err).starts_with("invalid_game_id:"));
    assert_eq!(ffi::arcane_sdk_is_initialized(), 0);
}

const SEARCH: Reply = Reply {
    status: "200 OK",
    body: r#"{"lobbies":[{"lobby_id":"lobby-2","host_user_id":"user-c","host_pseudo":"Cy",
              "members":1,"max_players":4,"metadata":{"mode":"coop"},"host_is_friend":true}]}"#,
};

const NOT_HOST: Reply = Reply {
    status: "403 Forbidden",
    body: r#"{"error":"not_host","message":"only the host"}"#,
};

const SEARCH_RATE_LIMITED: Reply = Reply {
    status: "429 Too Many Requests",
    body: r#"{"error":"rate_limited","message":"slow down"}"#,
};

fn public_lobby_stub(search: Reply, metadata: Reply) -> Stub {
    Stub::start_with(move |request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/events") {
            NO_EVENTS
        } else if request.line.contains("/launch-context") {
            NO_LAUNCH_CODE
        } else if request.line.contains("/lobbies/search") {
            search
        } else if request.line.contains("/metadata") {
            metadata
        } else if request.line.contains("/lobbies") {
            LOBBY
        } else {
            DRM_OFF
        }
    })
}

#[test]
fn a_public_lobby_is_created_with_its_metadata() {
    let stub = public_lobby_stub(SEARCH, LOBBY);
    let client = ArcaneClient::init().expect("init");

    client
        .p2p()
        .create(LobbyOptions {
            max_players: 4,
            visibility: Visibility::Public,
            payload: HOST_PAYLOAD,
            metadata: &[("mode", "coop")],
            host_leave: HostLeave::Transfer,
        })
        .expect("create");

    let created = stub.matching("/lobbies ");
    assert_eq!(created.len(), 1);
    let body = created[0].json();
    assert_eq!(body["visibility"], "public");
    assert_eq!(body["metadata"]["mode"], "coop");
    assert_eq!(body["host_leave"], "transfer");
}

#[test]
fn create_lobby_asks_for_close_and_a_lobby_without_the_field_reads_as_close() {
    let stub = public_lobby_stub(SEARCH, LOBBY);
    let client = ArcaneClient::init().expect("init");

    let lobby = client
        .p2p()
        .create_lobby(4, Visibility::FriendsAndCode, HOST_PAYLOAD)
        .expect("create");

    assert_eq!(lobby.host_leave, HostLeave::Close);
    let created = stub.matching("/lobbies ");
    assert_eq!(created[0].json()["host_leave"], "close");
}

#[test]
fn searching_sends_the_filters_and_maps_the_summaries() {
    let stub = public_lobby_stub(SEARCH, LOBBY);
    let client = ArcaneClient::init().expect("init");

    let found = client
        .p2p()
        .search(&LobbyQuery {
            filters: vec![("mode".into(), "coop".into())],
            ..LobbyQuery::default()
        })
        .expect("search");

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].lobby_id, "lobby-2");
    assert_eq!(found[0].host_pseudo, "Cy");
    assert!(found[0].host_is_friend);
    assert_eq!(
        found[0].metadata.get("mode").map(String::as_str),
        Some("coop")
    );

    let searched = stub.matching("/lobbies/search");
    assert_eq!(searched.len(), 1);
    assert!(searched[0]
        .line
        .contains("/lobbies/search?has_free_slot=true&limit=20&meta.mode=coop "));
}

#[test]
fn a_bad_filter_or_limit_never_reaches_the_desktop() {
    let stub = public_lobby_stub(SEARCH, LOBBY);
    let client = ArcaneClient::init().expect("init");

    let bad_key = client.p2p().search(&LobbyQuery {
        filters: vec![("Mode".into(), "coop".into())],
        ..LobbyQuery::default()
    });
    assert_eq!(bad_key.expect_err("bad key").code(), "invalid_argument");

    let bad_limit = client.p2p().search(&LobbyQuery {
        limit: 0,
        ..LobbyQuery::default()
    });
    assert_eq!(bad_limit.expect_err("bad limit").code(), "invalid_argument");

    assert!(stub.matching("/lobbies/search").is_empty());
}

#[test]
fn a_search_past_the_rate_limit_is_its_own_code() {
    let _stub = public_lobby_stub(SEARCH_RATE_LIMITED, LOBBY);
    let client = ArcaneClient::init().expect("init");

    let err = client
        .p2p()
        .search(&LobbyQuery::default())
        .expect_err("limited");
    assert_eq!(err.code(), "rate_limited");
    assert!(err.is_retryable());
}

#[test]
fn setting_metadata_patches_the_lobby_and_maps_not_host() {
    let stub = public_lobby_stub(SEARCH, LOBBY);
    let client = ArcaneClient::init().expect("init");

    client
        .p2p()
        .set_metadata("lobby-1", &[("map", "docks")])
        .expect("set metadata");

    let patched = stub.matching("/metadata");
    assert_eq!(patched.len(), 1);
    assert!(patched[0].line.starts_with(
        "PATCH /v1/games/7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34/lobbies/lobby-1/metadata "
    ));
    assert_eq!(patched[0].json()["metadata"]["map"], "docks");
    drop(client);
    drop(stub);

    let _stub = public_lobby_stub(SEARCH, NOT_HOST);
    let client = ArcaneClient::init().expect("init");
    let err = client
        .p2p()
        .set_metadata("lobby-1", &[("map", "docks")])
        .expect_err("not the host");
    assert_eq!(err.code(), "not_host");
}

#[test]
fn every_call_carries_the_launch_token_and_bodyless_posts_are_json() {
    let stub = lobby_stub(Reply {
        status: "200 OK",
        body: r#"{"lobby_id":"lobby-1","join_code":null,"host_user_id":"user-host",
                  "host_payload":"dWRwOi8vMTAuMC4wLjE6Nzc3Nw==","max_players":4,"members":[]}"#,
    });
    std::env::set_var("ARCANE_SDK_TOKEN", " launch-secret ");
    let client = ArcaneClient::init().expect("init");
    client.p2p().get_lobby("lobby-1").expect("get");
    client.p2p().leave("lobby-1").expect("leave");

    let requests = stub.matching("/lobbies/lobby-1");
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert!(
            request
                .headers
                .iter()
                .any(|h| h == "authorization: bearer launch-secret"),
            "no token on {}",
            request.line.trim_end()
        );
    }

    let left = stub.matching("/lobbies/lobby-1/leave");
    assert_eq!(left.len(), 1);
    assert!(left[0]
        .headers
        .iter()
        .any(|h| h == "content-type: application/json"));
}

#[test]
fn a_refused_launch_token_reads_as_arcane_unavailable() {
    let _stub = Stub::start_with(|request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/lobbies/") {
            Reply {
                status: "401 Unauthorized",
                body: r#"{"error":"sdk_token_required","message":"Send Authorization."}"#,
            }
        } else {
            DRM_OFF
        }
    });
    let client = ArcaneClient::init().expect("init");
    let err = client.p2p().get_lobby("lobby-1").expect_err("refused");
    assert_eq!(err.code(), "arcane_unavailable");
}

const NET_KEY_HEX: &str = "00112233445566778899aabbccddeeff";

fn net_frame(kind: u8, peer: u16, data: &[u8]) -> Vec<u8> {
    let mut out = vec![1, kind];
    out.extend_from_slice(&peer.to_be_bytes());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    out
}

fn read_net_frame(stream: &mut TcpStream) -> (u8, u16, Vec<u8>) {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header).expect("frame header");
    assert_eq!(header[0], 1, "frame version");
    let len = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let mut data = vec![0u8; len];
    stream.read_exact(&mut data).expect("frame body");
    (header[1], u16::from_be_bytes([header[2], header[3]]), data)
}

struct FakeNet {
    tcp: TcpListener,
    udp: std::net::UdpSocket,
}

impl FakeNet {
    fn bind() -> Self {
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind udp");
        udp.set_read_timeout(Some(WAIT_TIMEOUT)).expect("udp timeout");
        Self {
            tcp: TcpListener::bind("127.0.0.1:0").expect("bind tcp"),
            udp,
        }
    }

    fn opened(&self) -> Reply {
        let body = format!(
            r#"{{"udp_port":{},"tcp_port":{},"session_key":"{NET_KEY_HEX}"}}"#,
            self.udp.local_addr().expect("udp addr").port(),
            self.tcp.local_addr().expect("tcp addr").port(),
        );
        Reply {
            status: "200 OK",
            body: Box::leak(body.into_boxed_str()),
        }
    }
}

fn net_stub(open: Reply) -> Stub {
    Stub::start_with(move |request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/net/open") {
            open
        } else if request.line.contains("/net/close") {
            Reply {
                status: "200 OK",
                body: r#"{"ok":true}"#,
            }
        } else {
            DRM_OFF
        }
    })
}

fn wait_for_message(client: &ArcaneClient) -> arcane_sdk::NetMessage {
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        if let Some(message) = client.net().receive() {
            return message;
        }
        assert!(Instant::now() < deadline, "timed out waiting for a message");
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_net_event(client: &ArcaneClient) -> arcane_sdk::NetEvent {
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        if let Some(event) = client.net().poll_events().into_iter().next() {
            return event;
        }
        assert!(Instant::now() < deadline, "timed out waiting for a net event");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_coop_network_attaches_and_carries_both_channels() {
    use arcane_sdk::{Channel, NetEvent, NetOptions, Peer, Route};

    let fake = FakeNet::bind();
    let stub = net_stub(fake.opened());
    let client = ArcaneClient::init().expect("init");

    client
        .net()
        .open("lobby-1", NetOptions { allow_relay: false })
        .expect("open");
    assert!(client.net().is_open());

    let opened = stub.matching("/net/open");
    assert_eq!(opened.len(), 1);
    assert!(opened[0]
        .line
        .starts_with("POST /v1/games/7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34/net/open "));
    assert_eq!(opened[0].json()["lobby_id"], "lobby-1");
    assert_eq!(opened[0].json()["allow_relay"], false);

    let (mut tcp, _) = fake.tcp.accept().expect("accept");
    let (kind, _, key) = read_net_frame(&mut tcp);
    assert_eq!(kind, 1);
    assert_eq!(hex_of(&key), NET_KEY_HEX);

    let mut datagram = [0u8; 2048];
    let (len, game_udp) = fake.udp.recv_from(&mut datagram).expect("udp hello");
    assert_eq!(&datagram[..len], &net_frame(1, 0, &key)[..]);

    tcp.write_all(&net_frame(
        17,
        3,
        br#"{"user_id":"user-b","route":"relayed","is_host":true}"#,
    ))
    .expect("peer connected");
    tcp.write_all(&net_frame(16, 3, b"hello reliable"))
        .expect("reliable message");
    fake.udp
        .send_to(&net_frame(16, 3, b"pos 1 2"), game_udp)
        .expect("unreliable message");

    assert_eq!(
        wait_for_net_event(&client),
        NetEvent::PeerConnected {
            peer: 3,
            user_id: "user-b".into(),
            route: Route::Relayed,
            is_host: true,
        }
    );
    let mut received = [wait_for_message(&client), wait_for_message(&client)];
    received.sort_by_key(|message| message.channel == Channel::Unreliable);
    assert_eq!(received[0].peer, 3);
    assert_eq!(received[0].channel, Channel::Reliable);
    assert_eq!(received[0].data, b"hello reliable");
    assert_eq!(received[1].channel, Channel::Unreliable);
    assert_eq!(received[1].data, b"pos 1 2");

    client
        .net()
        .send(Peer::Host, Channel::Reliable, b"ready")
        .expect("send reliable");
    let (kind, peer, data) = read_net_frame(&mut tcp);
    assert_eq!((kind, peer, data.as_slice()), (2, 0xFFFE, &b"ready"[..]));

    client
        .net()
        .send(Peer::Index(3), Channel::Unreliable, b"input")
        .expect("send unreliable");
    loop {
        let (len, _) = fake.udp.recv_from(&mut datagram).expect("udp send");
        if datagram[1] == 2 {
            assert_eq!(&datagram[..len], &net_frame(2, 3, b"input")[..]);
            break;
        }
    }

    drop(tcp);
    assert_eq!(
        wait_for_net_event(&client),
        NetEvent::Closed {
            reason: "desktop_closed".into()
        }
    );
    assert!(!client.net().is_open());
    let err = client
        .net()
        .send(Peer::Host, Channel::Reliable, b"late")
        .expect_err("closed");
    assert_eq!(err.code(), "lobby_closed");
}

#[test]
fn the_network_closes_with_the_reason_the_desktop_app_gives() {
    use arcane_sdk::{NetEvent, NetOptions};

    let fake = FakeNet::bind();
    let _stub = net_stub(fake.opened());
    let client = ArcaneClient::init().expect("init");
    client
        .net()
        .open("lobby-1", NetOptions::default())
        .expect("open");
    let (mut tcp, _) = fake.tcp.accept().expect("accept");
    read_net_frame(&mut tcp);

    tcp.write_all(&net_frame(21, 0, br#"{"reason":"host_changed"}"#))
        .expect("closed");
    drop(tcp);

    assert_eq!(
        wait_for_net_event(&client),
        NetEvent::Closed {
            reason: "host_changed".into()
        }
    );
    assert!(client.net().poll_events().is_empty(), "closed once");
    assert!(!client.net().is_open());
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn an_oversized_message_is_refused_before_it_leaves_the_game() {
    use arcane_sdk::{Channel, Peer, MAX_UNRELIABLE_MESSAGE};

    let _stub = net_stub(DRM_OFF);
    let client = ArcaneClient::init().expect("init");

    let err = client
        .net()
        .send(Peer::Host, Channel::Unreliable, &vec![0u8; MAX_UNRELIABLE_MESSAGE + 1])
        .expect_err("too large");
    assert_eq!(err.code(), "invalid_argument");
    assert!(client.net().receive().is_none());
    assert!(client.net().poll_events().is_empty());
}

#[test]
fn the_net_error_codes_map_from_their_desktop_bodies() {
    use arcane_sdk::NetOptions;

    for (status, body, code) in [
        ("403 Forbidden", r#"{"error":"not_in_lobby","message":"no"}"#, "not_in_lobby"),
        ("409 Conflict", r#"{"error":"no_open_session","message":"no"}"#, "no_open_session"),
        ("502 Bad Gateway", r#"{"error":"offline","message":"no"}"#, "network_required"),
        ("401 Unauthorized", r#"{"error":"sdk_token_required","message":"no"}"#, "arcane_unavailable"),
    ] {
        let _stub = net_stub(Reply { status, body });
        let client = ArcaneClient::init().expect("init");
        let err = client
            .net()
            .open("lobby-1", NetOptions::default())
            .expect_err("refused");
        assert_eq!(err.code(), code, "{body}");
    }
}

#[test]
fn closing_a_network_that_was_never_opened_makes_no_request() {
    let stub = net_stub(DRM_OFF);
    let client = ArcaneClient::init().expect("init");

    client.net().close();

    assert!(stub.matching("/net/").is_empty());
}

#[test]
fn the_c_abi_reports_an_empty_receive_queue_and_no_events() {
    let _stub = net_stub(DRM_OFF);
    let mut err = [0 as c_char; 512];
    let rc = unsafe { ffi::arcane_sdk_init(err.as_mut_ptr(), err.len()) };
    assert_eq!(rc, ffi::ARCANE_OK, "{}", read_c_string(&err));

    let mut peer = 0u16;
    let mut channel: c_int = -1;
    let mut buf = [0u8; 16];
    let rc = unsafe {
        ffi::arcane_sdk_net_receive(&mut peer, &mut channel, buf.as_mut_ptr(), buf.len())
    };
    assert_eq!(rc, ffi::ARCANE_ERR_UNAVAILABLE);
    assert_eq!(ffi::arcane_sdk_net_is_open(), 0);

    let mut json = [0 as c_char; 64];
    let written = unsafe { ffi::arcane_sdk_net_events_json(json.as_mut_ptr(), json.len()) };
    assert!(written > 0);
    assert_eq!(read_c_string(&json), r#"{"events":[]}"#);

    let rc = unsafe {
        ffi::arcane_sdk_net_send(
            ffi::ARCANE_NET_PEER_HOST,
            7,
            std::ptr::null(),
            0,
            err.as_mut_ptr(),
            err.len(),
        )
    };
    assert_eq!(rc, ffi::ARCANE_ERR_ARGUMENT);

    ffi::arcane_sdk_shutdown();
}

fn saves_stub(saves_reply: Reply) -> Stub {
    Stub::start_with(move |request| {
        if request.line.contains("/v1/health") {
            HEALTHY
        } else if request.line.contains("/saves/") {
            saves_reply
        } else {
            DRM_OFF
        }
    })
}

#[test]
fn the_c_abi_tells_a_missing_save_slot_from_a_failed_read() {
    assert_ne!(ffi::ARCANE_ERR_NOT_FOUND, ffi::ARCANE_ERR_UNAVAILABLE);

    let missing = saves_stub(Reply {
        status: "404 Not Found",
        body: r#"{"ok":false,"error":"slot_not_found","message":"No such slot."}"#,
    });
    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);
    let slot = std::ffi::CString::new("slot-1").unwrap();
    let mut buf = [0u8; 16];
    let mut out_size = 99usize;
    let rc = unsafe {
        ffi::arcane_sdk_saves_read(slot.as_ptr(), buf.as_mut_ptr(), buf.len(), &mut out_size)
    };
    assert_eq!(rc, ffi::ARCANE_ERR_NOT_FOUND);
    assert_eq!(out_size, 0);
    ffi::arcane_sdk_shutdown();
    drop(missing);

    let failing = saves_stub(Reply {
        status: "500 Internal Server Error",
        body: r#"{"ok":false,"error":"internal","message":"boom"}"#,
    });
    assert_eq!(unsafe { ffi::arcane_sdk_init(std::ptr::null_mut(), 0) }, 0);
    let rc = unsafe {
        ffi::arcane_sdk_saves_read(slot.as_ptr(), buf.as_mut_ptr(), buf.len(), &mut out_size)
    };
    assert_eq!(rc, ffi::ARCANE_ERR_UNAVAILABLE);
    let mut json = [0 as c_char; 512];
    let written = unsafe { ffi::arcane_sdk_last_error_json(json.as_mut_ptr(), json.len()) };
    assert!(written > 0);
    ffi::arcane_sdk_shutdown();
    drop(failing);
}
