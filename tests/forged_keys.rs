//! A production build trusts no key and no proof the player can write.
#![cfg(all(target_os = "linux", not(feature = "dev-overrides")))]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::thread;

use arcane_sdk::{ArcaneClient, SdkError};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{json, Value};

const PEM: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgSLMeeFfBzO3gTkgm
MRRokxGE4otJKfAV1KkC/+VN0UChRANCAATBUnxtU5F3q1nKibTMC7FzNXJ/vi2n
k/rKqhYBgk+LxyHx9OlwZnXGNs+Ew+eGZUatvFi0TdCSkcb6an0Z5ZPD
-----END PRIVATE KEY-----";
const GAME: &str = "game-never-bought";

struct Planted(Vec<PathBuf>);

impl Drop for Planted {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn forge(kid: &str, claims: Value) -> String {
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(kid.into());
    let key = EncodingKey::from_ec_pem(PEM.as_bytes()).unwrap();
    jsonwebtoken::encode(&header, &claims, &key).unwrap()
}

fn fake_launcher() {
    let listener = TcpListener::bind("127.0.0.1:39284").expect("close Arcane to run this test");
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).ok();
            let mut length = 0;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut sink = vec![0; length];
            reader.read_exact(&mut sink).ok();
            let body = if first.contains("health") {
                r#"{"ok":true,"authenticated":true}"#
            } else {
                r#"{"ok":true,"drm_enabled":false,"session_id":"s"}"#
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .ok();
        }
    });
}

fn refused(kid: &str) -> SdkError {
    let err = ArcaneClient::init(GAME).expect_err("forged files must not open the game");
    assert_eq!(err.code(), "ticket_invalid", "{kid}: {err}");
    err
}

#[test]
fn forged_key_ticket_and_proof_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let opener = dir.path().join("xdg-open");
    fs::write(&opener, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PATH", dir.path());
    std::env::set_var("XDG_DATA_HOME", dir.path());
    std::env::set_var("ARCANE_GAME_ID", GAME);
    std::env::set_var("ARCANE_USER_ID", "pirate");
    let root = dir.path().join("Arcane Powered/drm");
    fs::create_dir_all(root.join("tickets/pirate")).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    fake_launcher();

    let exe = std::env::current_exe().unwrap();
    for kid in ["drm-prod-1", "made-up"] {
        fs::write(
            root.join("jwks.json"),
            json!({"keys": [{
                "kty": "EC", "crv": "P-256", "alg": "ES256", "kid": kid,
                "x": "wVJ8bVORd6tZyom0zAuxczVyf74tp5P6yqoWAYJPi8c",
                "y": "IfH06XBmdcY2z4TD54ZlRq28WLRN0JKRxvpqfRnlk8M",
            }]})
            .to_string(),
        )
        .unwrap();
        let ticket = forge(
            kid,
            json!({"sub": "pirate", "gid": GAME, "own": true, "drm": false, "iat": now - 60,
                   "nbf": now - 60, "exp": now + 3600, "jti": "x", "ver": 1,
                   "iss": "arcane-drm", "aud": "arcane-game-sdk"}),
        );
        fs::write(
            root.join(format!("tickets/pirate/{GAME}.ticket")),
            json!({"ticket": ticket, "cached_at": "", "expires_at": "", "game_id": GAME,
                   "user_id": "pirate", "device_hash": "", "drm_enabled": false})
            .to_string(),
        )
        .unwrap();
        refused(kid);

        let proof = forge(
            kid,
            json!({"iss": "arcane-drm", "aud": "arcane-drm-free", "gid": GAME,
                   "drm": false, "iat": now}),
        );
        for depth in [1, 3] {
            let path = exe
                .ancestors()
                .nth(depth)
                .unwrap()
                .join("arcane-drm-free.jwt");
            let _planted = Planted(vec![path.clone()]);
            fs::write(&path, &proof).unwrap();
            let err = refused(kid);
            assert!(
                err.context().iter().any(|(k, _)| k == "drm_free_proof"),
                "{err}"
            );
        }
    }
}
