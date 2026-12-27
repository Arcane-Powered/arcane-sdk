//! One `init` for titles with and without DRM.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::raw::c_char;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use arcane_sdk::ffi;
use arcane_sdk::{
    ArcaneClient, Channel, LobbyQuery, NetOptions, OwnershipStatus, Peer, SaveSyncState, SdkError,
    TrackingState,
};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::json;
use tempfile::TempDir;

const GAME_ID: &str = "7c9e6f21-4b58-4a3d-8e10-5d2f9b0c1a34";
const USER_ID: &str = "5015f926-d8cf-4085-ac59-77ef625f8fdb";
const KID: &str = "test-signing-key";
const PRIVATE_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgSLMeeFfBzO3gTkgm
MRRokxGE4otJKfAV1KkC/+VN0UChRANCAATBUnxtU5F3q1nKibTMC7FzNXJ/vi2n
k/rKqhYBgk+LxyHx9OlwZnXGNs+Ew+eGZUatvFi0TdCSkcb6an0Z5ZPD
-----END PRIVATE KEY-----";
const PUBLIC_X: &str = "wVJ8bVORd6tZyom0zAuxczVyf74tp5P6yqoWAYJPi8c";
const PUBLIC_Y: &str = "IfH06XBmdcY2z4TD54ZlRq28WLRN0JKRxvpqfRnlk8M";

fn sign_drm_off_jwt(user_id: &str, game_id: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64;
    let claims = json!({
        "sub": user_id,
        "gid": game_id,
        "own": true,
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

const OTHER_GAME_ID: &str = "4c02b7d5-1111-4a3d-8e10-5d2f9b0c1a34";
const OTHER_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgd9DHr8fB62dAd1xE
FzOShfYhG9NrEU9j2D7sz8N1kUChRANCAASrTnqu282WxS//T3XEe2055jEsW973
O47WIuouhuW4juDgVO91TV8oWRJuWLa8oJJl+ewwH6zzfWPJ87BhElYk
-----END PRIVATE KEY-----";

fn sign_proof(pem: &str, kid: &str, game_id: &str, drm: bool) -> String {
    let claims = json!({
        "iss": "arcane-drm",
        "aud": "arcane-drm-free",
        "gid": game_id,
        "drm": drm,
        "iat": 1,
    });
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(kid.into());
    let key = EncodingKey::from_ec_pem(pem.as_bytes()).expect("signing key");
    jsonwebtoken::encode(&header, &claims, &key).expect("sign proof")
}

fn proof_of(game_id: &str) -> String {
    sign_proof(PRIVATE_KEY_PEM, KID, game_id, false)
}

fn write_jwks(drm_root: &Path) {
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
}

fn write_signed_drm_off_ticket(drm_root: &Path, user_id: &str, game_id: &str) {
    write_jwks(drm_root);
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

fn write_file(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create dirs");
    fs::write(path, body).expect("write file");
}

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct Env {
    dir: TempDir,
    log: Arc<Mutex<Vec<String>>>,
    _guard: MutexGuard<'static, ()>,
}

impl Env {
    fn bare() -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDir::new().expect("temp dir");
        for var in [
            "ARCANE_GAME_ID",
            "ARCANE_USER_ID",
            "ARCANE_SDK_TOKEN",
            "ARCANE_OFFLINE_ONLY",
        ] {
            std::env::remove_var(var);
        }
        let unused = TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("addr")
            .port();
        std::env::set_var("ARCANE_DRM_ROOT", dir.path().join("drm"));
        std::env::set_var("ARCANE_DRM_FREE_PROOF", dir.path().join("proof.jwt"));
        write_jwks(&dir.path().join("drm"));
        std::env::set_var("ARCANE_SDK_PORT", unused.to_string());
        fake_opener(dir.path());
        Self {
            dir,
            log: Arc::new(Mutex::new(Vec::new())),
            _guard: guard,
        }
    }

    fn launched() -> Self {
        let env = Self::bare();
        std::env::set_var("ARCANE_GAME_ID", GAME_ID);
        env
    }

    fn sold_without_drm() -> Self {
        let env = Self::launched();
        env.write_proof(&proof_of(GAME_ID));
        env
    }

    fn write_proof(&self, jwt: &str) {
        write_file(&self.dir.path().join("proof.jwt"), jwt);
    }

    fn drm_root(&self) -> PathBuf {
        self.dir.path().join("drm")
    }

    fn deep_link_opened(&self) -> bool {
        self.dir.path().join("opened").exists()
    }

    fn requests(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn desktop(&self, health: &'static str, refresh: (&'static str, &'static str)) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        std::env::set_var("ARCANE_SDK_PORT", port.to_string());
        let log = Arc::clone(&self.log);
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                reader.read_line(&mut line).ok();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut sink = vec![0; length];
                reader.read_exact(&mut sink).ok();
                log.lock().unwrap().push(line.trim().to_string());
                let (status, body) = if line.contains("/v1/health") {
                    ("200 OK", health)
                } else if line.contains("/ownership/refresh") {
                    refresh
                } else {
                    ("200 OK", r#"{"session_id":"s-1","achievements":[]}"#)
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
    }
}

#[cfg(unix)]
fn fake_opener(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("bin").join("xdg-open");
    write_file(
        &script,
        &format!("#!/bin/sh\n: > '{}'\n", dir.join("opened").display()),
    );
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", dir.join("bin").display()));
}

#[cfg(not(unix))]
fn fake_opener(_dir: &Path) {}

const SIGNED_IN: &str = r#"{"ok":true,"authenticated":true}"#;
const REFRESHED: (&str, &str) = ("200 OK", r#"{"ok":true,"drm_enabled":false}"#);

fn assert_offline<T: std::fmt::Debug>(result: Result<T, SdkError>) {
    let err = result.expect_err("a disconnected client makes no online call");
    assert_eq!(err.code(), "arcane_unavailable");
    assert!(!err.is_retryable());
    assert!(err
        .context()
        .iter()
        .any(|(key, _)| key == "disconnected_reason"));
}

fn disconnected(env: &Env, reason: &str) -> ArcaneClient {
    let started = Instant::now();
    let mut client = ArcaneClient::init(GAME_ID).expect("a valid proof never fails");
    assert!(
        started.elapsed() < Duration::from_millis(1800),
        "took {:?}",
        started.elapsed()
    );

    assert_eq!(client.disconnected_reason().expect("reason").code(), reason);
    assert_eq!(client.ownership(), OwnershipStatus::DrmDisabled);
    assert!(!client.is_owned());
    assert_eq!(client.user_id(), None);
    assert_eq!(client.game_id(), GAME_ID);
    assert_eq!(client.device_hash(), "");
    assert_eq!(client.ticket_expires_at(), None);
    assert_eq!(client.session().tracking, TrackingState::Disabled);

    let before = env.requests().len();
    assert_offline(client.refresh());
    assert_eq!(client.disconnected_reason().expect("kept").code(), reason);
    assert_offline(client.achievements().list());
    assert_offline(client.achievements().unlock("first-blood"));
    assert_offline(client.friends().list());
    assert_offline(client.friends().send_request("user-b"));
    client.friends().subscribe();
    assert!(client.friends().poll_events().is_empty());
    assert_offline(client.p2p().search(&LobbyQuery::default()));
    assert_offline(client.p2p().join("lobby-1", b""));
    assert_offline(client.p2p().leave("lobby-1"));
    assert_eq!(client.p2p().launch_join_code(), None);
    assert!(client.p2p().poll_events().is_empty());
    assert_offline(client.net().open("lobby-1", NetOptions::default()));
    assert!(client
        .net()
        .send(Peer::Host, Channel::Reliable, b"x")
        .is_err());
    assert!(!client.net().is_open());
    assert_offline(client.saves().list());
    assert_offline(client.saves().read("slot-1"));
    assert_offline(client.saves().write("slot-1", b"x"));
    assert_offline(client.saves().delete("slot-1"));
    assert_offline(client.saves().status().map(|status| {
        assert_eq!(status.status, SaveSyncState::Offline);
    }));
    assert_offline(client.saves().flush());
    client.frame();
    assert_eq!(
        env.requests().len(),
        before,
        "nothing reached the desktop app"
    );
    assert!(!env.deep_link_opened());
    client
}

#[test]
fn no_arcane_environment_at_all() {
    let env = Env::bare();
    env.write_proof(&proof_of(GAME_ID));
    disconnected(&env, "arcane_unavailable").shutdown();
}

#[test]
fn desktop_absent_even_with_a_cached_ticket() {
    let env = Env::sold_without_drm();
    write_signed_drm_off_ticket(&env.drm_root(), USER_ID, GAME_ID);
    disconnected(&env, "arcane_unavailable");
}

#[test]
fn a_port_that_never_answers_does_not_hold_the_start() {
    let env = Env::sold_without_drm();
    let silent = TcpListener::bind("127.0.0.1:0").expect("bind");
    std::env::set_var(
        "ARCANE_SDK_PORT",
        silent.local_addr().expect("addr").port().to_string(),
    );
    disconnected(&env, "arcane_unavailable");
}

#[test]
fn desktop_says_not_owned() {
    let env = Env::sold_without_drm();
    env.desktop(SIGNED_IN, ("403 Forbidden", r#"{"error":"not_owned"}"#));
    disconnected(&env, "not_owned");
}

#[test]
fn nobody_signed_in() {
    let env = Env::sold_without_drm();
    env.desktop(r#"{"ok":true,"authenticated":false}"#, REFRESHED);
    disconnected(&env, "not_authenticated");
}

#[test]
fn no_ticket_after_the_refresh() {
    let env = Env::sold_without_drm();
    env.desktop(SIGNED_IN, REFRESHED);
    disconnected(&env, "ticket_missing");
}

#[test]
fn desktop_present_and_fine_connects() {
    let env = Env::sold_without_drm();
    write_signed_drm_off_ticket(&env.drm_root(), USER_ID, GAME_ID);
    env.desktop(SIGNED_IN, REFRESHED);

    let client = ArcaneClient::init(GAME_ID).expect("init");
    assert_eq!(client.disconnected_reason(), None);
    assert_eq!(client.user_id(), Some(USER_ID));
    assert_ne!(client.session().tracking, TrackingState::Disabled);
    client.achievements().list().expect("online call");
    assert!(env
        .requests()
        .iter()
        .any(|line| line.contains("/achievements")));
    assert!(!env.deep_link_opened());
}

fn refused_proof(jwt: &str) -> SdkError {
    let env = Env::launched();
    env.write_proof(jwt);
    env.desktop(SIGNED_IN, ("403 Forbidden", r#"{"error":"not_owned"}"#));
    let err = ArcaneClient::init(GAME_ID).expect_err("an unusable proof changes nothing");
    assert_eq!(err.code(), "not_owned");
    assert!(err.context().iter().any(|(k, _)| k == "drm_free_proof"));
    err
}

fn proof_reason(err: &SdkError) -> &str {
    &err.context()
        .iter()
        .find(|(k, _)| k == "drm_free_proof")
        .expect("reason")
        .1
}

#[test]
fn a_proof_for_another_title_is_refused() {
    let err = refused_proof(&proof_of(OTHER_GAME_ID));
    assert!(proof_reason(&err).contains("another title"));
}

#[test]
fn a_proof_signed_by_another_key_is_refused() {
    let err = refused_proof(&sign_proof(OTHER_KEY_PEM, KID, GAME_ID, false));
    assert!(proof_reason(&err).contains("signature"));
    let err = refused_proof(&sign_proof(OTHER_KEY_PEM, "unknown-kid", GAME_ID, false));
    assert!(proof_reason(&err).contains("does not trust"));
}

#[test]
fn a_proof_that_keeps_drm_on_is_refused() {
    refused_proof(&sign_proof(PRIVATE_KEY_PEM, KID, GAME_ID, true));
}

#[test]
fn a_ticket_used_as_a_proof_is_refused() {
    refused_proof(&sign_drm_off_jwt(USER_ID, GAME_ID));
}

#[test]
fn an_oversized_proof_is_refused() {
    let padded = format!("{}{}", proof_of(GAME_ID), " ".repeat(20 * 1024));
    let err = refused_proof(&padded);
    assert!(proof_reason(&err).contains("too large"));
}

#[test]
fn a_proof_used_as_a_ticket_is_refused() {
    let env = Env::launched();
    write_signed_drm_off_ticket(&env.drm_root(), USER_ID, GAME_ID);
    let ticket = env
        .drm_root()
        .join("tickets")
        .join(USER_ID)
        .join(format!("{GAME_ID}.ticket"));
    let mut file: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&ticket).expect("ticket")).expect("json");
    file["ticket"] = proof_of(GAME_ID).into();
    write_file(&ticket, &file.to_string());
    env.desktop(SIGNED_IN, REFRESHED);

    let err = ArcaneClient::init(GAME_ID).expect_err("a proof is not a ticket");
    assert_eq!(err.code(), "ticket_invalid");
}

#[test]
fn the_proof_is_found_in_a_parent_of_the_executable() {
    let env = Env::launched();
    std::env::remove_var("ARCANE_DRM_FREE_PROOF");
    let exe = std::env::current_exe().expect("exe");
    let path = exe
        .ancestors()
        .nth(2)
        .expect("parent")
        .join("arcane-drm-free.jwt");
    write_file(&path, &proof_of(GAME_ID));

    let client = ArcaneClient::init(GAME_ID);
    fs::remove_file(&path).expect("clean up");

    assert_eq!(
        client
            .expect("proof found")
            .disconnected_reason()
            .expect("no desktop app")
            .code(),
        "arcane_unavailable"
    );
    assert!(!env.deep_link_opened());
}

#[cfg(target_os = "linux")]
#[test]
fn the_proof_is_found_beside_the_appimage() {
    let env = Env::launched();
    std::env::remove_var("ARCANE_DRM_FREE_PROOF");
    write_file(&env.dir.path().join("arcane-drm-free.jwt"), &proof_of(GAME_ID));
    std::env::set_var("APPIMAGE", env.dir.path().join("Game.AppImage"));

    let client = ArcaneClient::init(GAME_ID);

    assert!(client.expect("proof beside the AppImage").disconnected_reason().is_some());

    std::env::set_var("APPIMAGE", env.dir.path().join("a/b/c/d/e/f/Game.AppImage"));
    let nested = ArcaneClient::init(GAME_ID);
    std::env::set_var("APPIMAGE", env.dir.path().join("a/b/c/d/e/f/g/Game.AppImage"));
    let too_deep = ArcaneClient::init(GAME_ID);
    std::env::remove_var("APPIMAGE");

    assert!(nested.expect("proof 6 parents above the AppImage").disconnected_reason().is_some());
    assert!(too_deep.is_err(), "a proof 7 parents above the AppImage is out of reach");
}

#[test]
fn a_launched_title_that_differs_from_the_code_is_refused() {
    let env = Env::sold_without_drm();
    std::env::set_var("ARCANE_GAME_ID", OTHER_GAME_ID);
    env.desktop(SIGNED_IN, REFRESHED);

    let err = ArcaneClient::init(GAME_ID).expect_err("wrong title");

    assert_eq!(err.code(), "invalid_game_id");
    for (key, value) in [("game_id", GAME_ID), ("ARCANE_GAME_ID", OTHER_GAME_ID)] {
        assert!(err.context().iter().any(|(k, v)| k == key && v == value));
    }
    assert!(env.requests().is_empty());
    assert!(!env.deep_link_opened());
}

#[test]
fn an_owned_title_cannot_open_another() {
    let env = Env::launched();
    write_signed_drm_off_ticket(&env.drm_root(), USER_ID, GAME_ID);
    env.desktop(SIGNED_IN, REFRESHED);

    assert_eq!(
        ArcaneClient::init(OTHER_GAME_ID).expect_err("swap").code(),
        "invalid_game_id"
    );
    std::env::remove_var("ARCANE_GAME_ID");
    assert_eq!(
        ArcaneClient::init(OTHER_GAME_ID).expect_err("swap").code(),
        "ticket_missing"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_drm_title_without_a_proof_still_opens_the_deep_link() {
    let env = Env::launched();
    let err = ArcaneClient::init(GAME_ID).expect_err("no desktop app");
    assert_eq!(err.code(), "arcane_unavailable");
    assert!(env.deep_link_opened());
}

#[test]
fn the_c_abi_starts_a_disconnected_client() {
    let env = Env::sold_without_drm();
    let id = std::ffi::CString::new(GAME_ID).unwrap();
    let mut buf = [0 as c_char; 2048];
    let (ptr, len) = (buf.as_mut_ptr(), buf.len());
    unsafe {
        assert_eq!(ffi::arcane_sdk_init_game(id.as_ptr(), ptr, len), ffi::ARCANE_OK);
        assert_eq!(
            ffi::arcane_sdk_ownership(),
            ffi::ARCANE_OWNERSHIP_DRM_DISABLED
        );
        assert_eq!(ffi::arcane_sdk_game_id(ptr, len), GAME_ID.len() as i32);
        assert_eq!(
            ffi::arcane_sdk_user_id(ptr, len),
            ffi::ARCANE_ERR_UNAVAILABLE
        );
        assert!(ffi::arcane_sdk_disconnected_reason_json(ptr, len) > 0);
        assert!(std::ffi::CStr::from_ptr(ptr)
            .to_str()
            .expect("utf-8")
            .contains("\"code\":\"arcane_unavailable\""));
        assert_eq!(
            ffi::arcane_sdk_saves_list_json(ptr, len),
            ffi::ARCANE_ERR_UNAVAILABLE
        );
        assert_eq!(ffi::arcane_sdk_refresh(ptr, len), ffi::ARCANE_ERR_SDK);
    }
    ffi::arcane_sdk_shutdown();
    assert!(!env.deep_link_opened());
}
