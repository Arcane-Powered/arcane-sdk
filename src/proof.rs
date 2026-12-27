use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use jsonwebtoken::{decode, decode_header, Algorithm, Validation};
use serde::Deserialize;

use crate::ticket::{load_decoding_key, ISS};

const FILE_NAME: &str = "arcane-drm-free.jwt";
const AUD: &str = "arcane-drm-free";
const MAX_BYTES: u64 = 16 * 1024;
const MAX_PARENTS: usize = 6;

#[cfg(feature = "dev-overrides")]
const PATH_ENV: &str = "ARCANE_DRM_FREE_PROOF";

pub(crate) enum Proof {
    Valid,
    Absent,
    Invalid(String),
}

#[derive(Deserialize)]
struct Claims {
    gid: String,
    drm: bool,
}

pub(crate) fn lookup(game_id: &str) -> Proof {
    let mut rejected = None;
    for path in candidates().into_iter().filter(|path| path.is_file()) {
        match check(&path, game_id) {
            Ok(()) => return Proof::Valid,
            Err(why) => {
                rejected.get_or_insert_with(|| format!("{}: {why}", path.display()));
            }
        }
    }
    rejected.map_or(Proof::Absent, Proof::Invalid)
}

fn candidates() -> Vec<PathBuf> {
    #[cfg(feature = "dev-overrides")]
    if let Some(path) = std::env::var_os(PATH_ENV).filter(|path| !path.is_empty()) {
        return vec![PathBuf::from(path)];
    }
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    let dirs = exe.ancestors().skip(1).take(1 + MAX_PARENTS);
    #[cfg(target_os = "linux")]
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
    #[cfg(target_os = "linux")]
    let dirs = dirs.chain(appimage.iter().flat_map(|path| {
        path.ancestors()
            .skip(1)
            .take(1 + MAX_PARENTS)
            .filter(|dir| !dir.as_os_str().is_empty())
    }));
    dirs.map(|dir| dir.join(FILE_NAME)).collect()
}

fn check(path: &Path, game_id: &str) -> Result<(), String> {
    let mut jwt = String::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_string(&mut jwt))
        .map_err(|e| e.to_string())?;
    if jwt.len() as u64 > MAX_BYTES {
        return Err("the file is too large".to_string());
    }
    verify(jwt.trim(), game_id)
}

fn verify(jwt: &str, game_id: &str) -> Result<(), String> {
    let header = decode_header(jwt).map_err(|e| format!("not a readable JWT: {e}"))?;
    let key = load_decoding_key(header.kid.as_deref()).map_err(|e| e.message().to_string())?;

    let mut validation = Validation::new(Algorithm::ES256);
    validation.set_required_spec_claims(&["iss", "aud"]);
    validation.validate_exp = false;
    validation.set_issuer(&[ISS]);
    validation.set_audience(&[AUD]);

    let claims = decode::<Claims>(jwt, &key, &validation)
        .map_err(|e| format!("signature or claims rejected: {e}"))?
        .claims;
    if claims.gid != game_id {
        return Err(format!("issued for another title ({})", claims.gid));
    }
    if claims.drm {
        return Err("it does not say the title is sold without DRM".to_string());
    }
    Ok(())
}
