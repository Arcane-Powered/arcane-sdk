//! Offline ownership ticket verification.

#[cfg(feature = "dev-overrides")]
use std::fs;

use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::Deserialize;

use crate::device::{device_hashes, live_machine_hash, now_unix, short_hashes, CachedTicketFile};
use crate::error::{OwnershipStatus, SdkError};
use crate::paths::resolve_ticket;

pub(crate) const ISS: &str = "arcane-drm";
const AUD: &str = "arcane-game-sdk";
const CLOCK_SKEW_SECS: i64 = 300;
const PINNED_JWKS_JSON: Option<&str> = option_env!("ARCANE_PINNED_DRM_JWKS_JSON");
const PRODUCTION_JWKS_JSON: &str = r#"{"keys":[{"kty":"EC","x":"mfNL8upEknQAYFTo7YwfzJ-CmcbYz7OGl3oE0TvbBzU","y":"x7mG03xNVh0Z_i1OEG60iw8ly3bh8RJSJtCh3MlELbc","crv":"P-256","kid":"drm-prod-1","alg":"ES256","use":"sig"}]}"#;

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum DevClaim {
    One(String),
    Many(Vec<String>),
}

impl DevClaim {
    fn hashes(&self) -> &[String] {
        match self {
            Self::One(hash) => std::slice::from_ref(hash),
            Self::Many(hashes) => hashes,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // full JWT claim set; only a subset is enforced today
pub(crate) struct OwnershipTicketClaims {
    pub sub: String,
    pub gid: String,
    #[serde(default)]
    pub own: bool,
    #[serde(default)]
    pub drm: Option<bool>,
    #[serde(default)]
    pub mid: Option<String>,
    pub iat: i64,
    pub nbf: i64,
    pub exp: i64,
    pub jti: String,
    #[serde(default)]
    pub dev: Option<DevClaim>,
    pub ver: i64,
    #[serde(default)]
    pub acc: Option<String>,
    #[serde(default)]
    pub iss: Option<String>,
    #[serde(default)]
    pub aud: Option<serde_json::Value>,
}

#[derive(Debug, Clone)]
pub(crate) struct VerifiedTicket {
    pub claims: OwnershipTicketClaims,
    pub device_hash: String,
}

#[derive(Debug, Clone)]
pub(crate) struct OwnershipCheck {
    pub status: OwnershipStatus,
    pub user_id: Option<String>,
    pub ticket_expires_at: Option<i64>,
    pub device_hash: String,
    pub trial: bool,
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<serde_json::Value>,
}

/// Never read the player's disk here outside `dev-overrides`: a forged key would open any title.
fn trusted_jwks() -> Result<(String, String), SdkError> {
    if let Some(pinned) = PINNED_JWKS_JSON.filter(|s| !s.trim().is_empty()) {
        return Ok(("pinned_jwks".to_string(), pinned.to_string()));
    }
    #[cfg(feature = "dev-overrides")]
    {
        let path = crate::paths::jwks_path()?;
        if path.exists() {
            let content = fs::read_to_string(&path).map_err(|e| {
                SdkError::ticket_invalid(format!("Could not read jwks.json: {e}"))
                    .with_context("path", path.display())
            })?;
            return Ok((path.display().to_string(), content));
        }
    }
    Ok(("built_in_jwks".to_string(), PRODUCTION_JWKS_JSON.to_string()))
}

pub(crate) fn load_decoding_key(kid: Option<&str>) -> Result<DecodingKey, SdkError> {
    let kid = kid.map(str::trim).filter(|k| !k.is_empty()).ok_or_else(|| {
        SdkError::ticket_invalid("The ticket header is missing a signing key id (`kid`).")
            .with_hint("Refresh via Arcane desktop to obtain a newly signed ticket.")
    })?;

    let (source_label, raw) = trusted_jwks()?;

    let jwks: Jwks = serde_json::from_str(&raw).map_err(|e| {
        SdkError::ticket_invalid(format!("The JWKS verification keys are not valid JSON: {e}"))
            .with_hint("Check the keys this build was compiled with.")
            .with_context("source", &source_label)
    })?;

    let key_jwk = jwks
        .keys
        .into_iter()
        .find(|k| k.get("kid").and_then(|v| v.as_str()) == Some(kid))
        .ok_or_else(|| {
            SdkError::ticket_invalid(
                "The ticket was signed with a key this build does not trust.",
            )
            .with_hint("The game needs an update to trust the current signing key.")
            .with_context("kid", kid)
            .with_context("source", &source_label)
        })?;

    let kty = key_jwk.get("kty").and_then(|v| v.as_str());
    let crv = key_jwk.get("crv").and_then(|v| v.as_str());
    let alg = key_jwk.get("alg").and_then(|v| v.as_str());
    if kty != Some("EC") || crv != Some("P-256") || matches!(alg, Some(a) if a != "ES256") {
        return Err(SdkError::ticket_invalid(
            "The matching JWK is not a P-256 EC key for ES256 verification.",
        )
        .with_hint("The game needs an update to get valid verification keys.")
        .with_context("kid", kid)
        .with_context("source", &source_label));
    }

    let jwk: Jwk = serde_json::from_value(key_jwk).map_err(|e| {
        SdkError::ticket_invalid(format!("A JWKS entry is not a valid JWK: {e}"))
            .with_context("source", &source_label)
    })?;
    DecodingKey::from_jwk(&jwk).map_err(|e| {
        SdkError::ticket_invalid(format!(
            "Could not build a verification key from the JWKS: {e}"
        ))
        .with_context("source", &source_label)
    })
}

pub(crate) fn verify_ticket(
    jwt: &str,
    game_id: &str,
    expected_account: &str,
    local_devices: Result<Vec<String>, SdkError>,
    allow_unreadable_mid: bool,
) -> Result<VerifiedTicket, SdkError> {
    let header = decode_header(jwt).map_err(|e| {
        SdkError::ticket_invalid(format!("The ticket is not a readable JWT: {e}"))
            .with_hint("Delete the cached ticket and refresh via Arcane desktop.")
    })?;
    if header.alg != Algorithm::ES256 {
        return Err(
            SdkError::ticket_invalid("The ticket uses an unsupported signing algorithm.")
                .with_hint("Delete the cached ticket and refresh via Arcane desktop."),
        );
    }
    let key = load_decoding_key(header.kid.as_deref())?;

    let mut validation = Validation::new(Algorithm::ES256);
    validation.set_issuer(&[ISS]);
    validation.set_audience(&[AUD]);
    validation.leeway = CLOCK_SKEW_SECS as u64;

    let data = decode::<OwnershipTicketClaims>(jwt, &key, &validation).map_err(|e| {
        let detail = e.to_string();
        if matches!(e.kind(), ErrorKind::ExpiredSignature) {
            SdkError::ticket_expired("The cached ownership ticket has expired.")
                .with_hint("Reconnect online via Arcane desktop to mint a fresh ticket.")
                .with_context("detail", detail)
        } else {
            SdkError::ticket_invalid(format!("Ticket signature or claims rejected: {detail}"))
                .with_hint("Refresh via Arcane desktop; if it persists, the ticket is corrupt.")
                .with_context("issuer_expected", ISS)
                .with_context("audience_expected", AUD)
        }
    })?;

    let claims = data.claims;
    let now = now_unix();
    if now + CLOCK_SKEW_SECS < claims.iat || now + CLOCK_SKEW_SECS < claims.nbf {
        return Err(SdkError::clock_rollback(
            "The system clock is earlier than the ticket issue time.",
        )
        .with_hint("Enable automatic date & time on this machine, then retry.")
        .with_context("now", now)
        .with_context("ticket_iat", claims.iat)
        .with_context("ticket_nbf", claims.nbf));
    }
    if claims.gid != game_id {
        return Err(SdkError::ticket_invalid(
            "The cached ticket was issued for a different title.",
        )
        .with_hint(
            "Confirm the game id compiled into your build matches the one in the Arcane portal.",
        )
        .with_context("expected", game_id)
        .with_context("ticket_gid", &claims.gid));
    }
    if claims.sub != expected_account {
        return Err(SdkError::ticket_invalid(
            "The cached ticket was issued for a different account.",
        )
        .with_hint("Sign in to the owning account in Arcane desktop and refresh ownership.")
        .with_context("expected_sub", expected_account)
        .with_context("ticket_sub", &claims.sub));
    }
    check_machine_binding(
        claims.mid.as_deref(),
        live_machine_hash(),
        allow_unreadable_mid,
    )?;

    if !claims.own {
        return Err(
            SdkError::ticket_invalid("The ticket does not assert ownership.")
                .with_hint(
                    "Refresh via Arcane desktop; the account may have lost access to this title.",
                )
                .with_context("game_id", game_id),
        );
    }

    if claims.drm == Some(false) {
        let device_hash = local_devices
            .ok()
            .and_then(|list| list.into_iter().next())
            .unwrap_or_default();
        return Ok(VerifiedTicket {
            claims,
            device_hash,
        });
    }

    let local_devices = local_devices?;
    let ticket_devices = claims.dev.as_ref().map(DevClaim::hashes).unwrap_or(&[]);
    let Some(device_hash) = local_devices
        .iter()
        .find(|local| {
            ticket_devices
                .iter()
                .any(|claimed| claimed.eq_ignore_ascii_case(local))
        })
        .cloned()
    else {
        return Err(SdkError::device_mismatch(
            "This ownership ticket was issued for a different machine.",
        )
        .with_hint("Refresh ownership on this machine via Arcane desktop while online.")
        .with_context("this_device", short_hashes(&local_devices))
        .with_context("ticket_device", short_hashes(ticket_devices)));
    };

    Ok(VerifiedTicket {
        device_hash,
        claims,
    })
}

fn check_machine_binding(
    mid: Option<&str>,
    live: Option<String>,
    allow_unreadable_mid: bool,
) -> Result<(), SdkError> {
    let expected = match mid.map(str::trim) {
        Some(m) if !m.is_empty() => m,
        _ => return Ok(()),
    };
    match live {
        Some(live) if live.eq_ignore_ascii_case(expected) => Ok(()),
        Some(_) => Err(SdkError::device_mismatch(
            "This ownership ticket is bound to a different machine.",
        )
        .with_hint("Refresh ownership on this machine via Arcane desktop while online.")),
        None if allow_unreadable_mid => Ok(()),
        None => Err(SdkError::device_mismatch(
            "This ownership ticket is bound to a machine id this machine cannot read.",
        )
        .with_hint("Refresh ownership on this machine via Arcane desktop while online.")),
    }
}

fn check_clock_rollback(file: &CachedTicketFile) -> Result<(), SdkError> {
    let now = now_unix();
    if let Some(last) = file.last_seen_wall_time {
        if now + CLOCK_SKEW_SECS < last {
            return Err(SdkError::clock_rollback(
                "The system clock moved backwards since the last ownership check.",
            )
            .with_hint("Enable automatic date & time on this machine, then retry.")
            .with_context("now", now)
            .with_context("last_seen", last));
        }
    }
    Ok(())
}

pub(crate) fn check_ownership_offline(
    game_id: &str,
    allow_unreadable_mid: bool,
) -> Result<OwnershipCheck, SdkError> {
    let resolved = resolve_ticket(game_id)?;
    let file = &resolved.file;
    check_clock_rollback(file)?;

    if file.ticket.trim().is_empty() {
        return Err(SdkError::ticket_missing(
            "The cached ownership ticket is empty.",
        )
        .with_hint("Open the Arcane desktop app while online so it can mint a signed ticket.")
        .with_context("game_id", game_id)
        .with_context("path", resolved.path.display()));
    }

    let local_devices = device_hashes(&resolved.account);
    let verified = verify_ticket(
        &file.ticket,
        game_id,
        &resolved.account,
        local_devices,
        allow_unreadable_mid,
    )
        .map_err(|e| e.with_context("path", resolved.path.display()))?;

    let drm_disabled = verified.claims.drm == Some(false);
    Ok(OwnershipCheck {
        status: if drm_disabled {
            OwnershipStatus::DrmDisabled
        } else {
            OwnershipStatus::Owned
        },
        trial: !drm_disabled && verified.claims.acc.as_deref() == Some("trial"),
        user_id: Some(verified.claims.sub),
        device_hash: verified.device_hash,
        ticket_expires_at: Some(verified.claims.exp),
    })
}

#[cfg(test)]
mod machine_binding_tests {
    use super::*;

    #[test]
    fn unreadable_id_with_bound_ticket_is_a_mismatch_offline() {
        let err = check_machine_binding(Some("abc"), None, false).unwrap_err();
        assert_eq!(err.code(), "device_mismatch");
    }

    #[test]
    fn unreadable_id_is_tolerated_right_after_an_online_refresh() {
        assert!(check_machine_binding(Some("abc"), None, true).is_ok());
    }

    #[test]
    fn matching_and_unbound_tickets_pass() {
        assert!(check_machine_binding(Some("ABC"), Some("abc".into()), false).is_ok());
        assert!(check_machine_binding(Some("  "), None, false).is_ok());
        assert!(check_machine_binding(None, None, false).is_ok());
    }

    #[test]
    fn a_different_machine_is_always_a_mismatch() {
        let err = check_machine_binding(Some("abc"), Some("def".into()), true).unwrap_err();
        assert_eq!(err.code(), "device_mismatch");
    }
}
