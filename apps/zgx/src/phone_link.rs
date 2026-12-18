//! Settings → Link phone: this window's view of the engine's phone link (crates/engine/src/phone_link, docs/phone-link.md).
//!
//! The engine does the linking, peer to peer over iroh; this file only asks it (the `Phone*` RPCs, local only) and
//! draws the QR code it hands back, since the engine has no window.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value as Json, json};
use zgx_script::{ScriptHost, Value};

use crate::auth::text;
use crate::engine;
use crate::plugins::json_value;

const QR_PREFIX: &str = "phone-link-pairing-";

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn render_qr(data: &str, path: &Path) -> Result<(), &'static str> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M).map_err(|_| "qr")?;
    let n = code.width();
    let (scale, quiet) = (6usize, 4usize);
    let side = (n + 2 * quiet) * scale;
    let colors = code.to_colors();
    let mut pixels = vec![255u8; side * side];
    for y in 0..n {
        for x in 0..n {
            if colors[y * n + x] == Color::Dark {
                for dy in 0..scale {
                    let row = ((y + quiet) * scale + dy) * side + (x + quiet) * scale;
                    pixels[row..row + scale].fill(0);
                }
            }
        }
    }
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, side as u32, side as u32);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().and_then(|mut w| w.write_image_data(&pixels)).map_err(|_| "qr")?;
    }
    std::fs::write(path, png).map_err(|_| "failed")
}

/// The QR picture for the open pairing window (one file per window; older ones are removed), or nothing when none is open.
fn qr_for(status: &Json, dir: &Path) -> Option<String> {
    let wanted = status["pairing"]["url"].as_str().map(|url| (url, status["pairing"]["expiresAt"].as_i64().unwrap_or(0)));
    let name = wanted.map(|(_, expires)| format!("{QR_PREFIX}{expires}.png"));
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if file.starts_with(QR_PREFIX) && Some(&file) != name.as_ref() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let (url, _) = wanted?;
    let path = dir.join(name?);
    if !path.exists() {
        render_qr(url, &path).ok()?;
    }
    Some(path.to_string_lossy().into_owned())
}

/// What the settings page shows, from the engine's `PhoneLinkStatus`.
fn view(status: &Json, qr: Option<String>, now: i64) -> Json {
    let request = status.get("request").filter(|r| !r.is_null());
    let pairing = status.get("pairing").filter(|p| !p.is_null());
    let error = status["error"].as_str();
    let stage = if request.is_some() {
        "verifying"
    } else if pairing.is_some() {
        "waiting"
    } else if error.is_some() {
        "failed"
    } else {
        "idle"
    };
    let devices: Vec<Json> = status["phones"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            json!({
                "id": p["id"],
                "name": p["name"],
                "platform": p["platform"],
                "added": p["linkedAt"].as_i64().unwrap_or(0) / 1000,
                "seen": p["lastSeenAt"].as_i64().map(|t| t / 1000),
                "connected": p["connected"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    json!({
        "stage": stage,
        "enabled": status["enabled"].as_bool().unwrap_or(false),
        "online": status["online"].as_bool().unwrap_or(false),
        "error": error,
        "qr": qr,
        "expires_in": pairing.map(|p| (p["expiresAt"].as_i64().unwrap_or(0) - now).max(0) / 1000),
        "lan_only": pairing.is_some_and(|p| p["lanOnly"].as_bool().unwrap_or(false)),
        "request": request.map(|r| r["id"].clone()),
        "code": request.map(|r| r["code"].clone()),
        "phone": request.map(|r| r["name"].clone()),
        "devices": devices,
    })
}

async fn ask(method: &str, params: Json) -> Result<Value, String> {
    let status = engine::get().call(method, params).await.map_err(|e| match engine::outcome(&e) {
        "offline" => "offline".to_string(),
        _ => e.trim_start_matches("rpc error: ").trim().trim_end_matches('.').to_string(),
    })?;
    let dir = engine::get().ipc_endpoint().map(|(_, dir)| dir);
    let qr = dir.as_deref().and_then(|dir| qr_for(&status, dir));
    Ok(json_value(&view(&status, qr, now_ms())))
}

pub fn install(host: &ScriptHost) {
    host.async_action("phone.status", |_| ask("PhoneLinkStatus", json!({})));
    host.async_action("phone.start", |_| {
        let allowed = crate::plugins::preview::refuse("phone.start");
        async move {
            allowed?;
            ask("StartPhonePairing", json!({})).await
        }
    });
    host.async_action("phone.cancel", |_| {
        let allowed = crate::plugins::preview::refuse("phone.cancel");
        async move {
            allowed?;
            ask("CancelPhonePairing", json!({})).await
        }
    });
    host.async_action("phone.confirm", |args| {
        let allowed = crate::plugins::preview::refuse("phone.confirm");
        let id = args.field("id").map(text).unwrap_or_default();
        let allow = matches!(args.field("accept"), Some(Value::Bool(true)));
        async move {
            allowed?;
            ask("DecidePhonePairing", json!({ "requestId": id, "allow": allow })).await
        }
    });
    host.async_action("phone.revoke", |args| {
        let allowed = crate::plugins::preview::refuse("phone.revoke");
        let id = args.field("id").map(text).unwrap_or_default();
        async move {
            allowed?;
            ask("RemovePhone", json!({ "phoneId": id })).await
        }
    });
    host.async_action("phone.enable", |args| {
        let allowed = crate::plugins::preview::refuse("phone.enable");
        let on = matches!(args.field("on"), Some(Value::Bool(true)));
        async move {
            allowed?;
            ask("SetPhoneLinkEnabled", json!({ "enabled": on })).await
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("zeren-phone-view-{tag}-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_page_with_nothing_going_on_is_idle_and_lists_the_phones() {
        let status = json!({ "enabled": true, "running": false, "online": false, "phones": [
            { "id": "p1", "name": "Pixel", "platform": "android", "deviceId": "d", "linkedAt": 5000, "lastSeenAt": 9000, "connected": true },
            { "id": "p2", "name": "Old", "platform": "android", "deviceId": "e", "linkedAt": 1000, "connected": false },
        ] });
        let v = view(&status, None, 0);
        assert_eq!(v["stage"], "idle");
        assert_eq!(v["devices"][0]["added"], 5);
        assert_eq!(v["devices"][0]["seen"], 9);
        assert!(v["devices"][1]["seen"].is_null());
        assert_eq!(v["devices"][0]["connected"], true);
    }

    #[test]
    fn an_open_code_waits_and_counts_down_and_a_phone_asking_is_verified() {
        let waiting = json!({ "enabled": true, "pairing": { "url": "zeren://link?t=x", "expiresAt": 130_000, "lanOnly": true } });
        let v = view(&waiting, Some("q.png".into()), 10_000);
        assert_eq!((v["stage"].clone(), v["expires_in"].clone(), v["lan_only"].clone()), (json!("waiting"), json!(120), json!(true)));
        let asking = json!({ "enabled": true, "pairing": { "url": "u", "expiresAt": 1 }, "request": { "id": "r1", "name": "Pixel", "platform": "android", "code": "123456" } });
        let v = view(&asking, None, 0);
        assert_eq!((v["stage"].clone(), v["code"].clone(), v["request"].clone(), v["phone"].clone()), (json!("verifying"), json!("123456"), json!("r1"), json!("Pixel")));
    }

    #[test]
    fn an_error_shows_only_when_nothing_else_is_happening() {
        assert_eq!(view(&json!({ "error": "no network" }), None, 0)["stage"], "failed");
        assert_eq!(view(&json!({ "error": "x", "pairing": { "url": "u", "expiresAt": 1 } }), None, 0)["stage"], "waiting");
    }

    #[test]
    fn the_qr_is_drawn_once_per_window_and_removed_with_it() {
        let dir = temp("qr");
        let open = json!({ "pairing": { "url": format!("zeren://link?t={}", "A".repeat(220)), "expiresAt": 7 } });
        let path = qr_for(&open, &dir).unwrap();
        assert!(Path::new(&path).exists());
        assert_eq!(qr_for(&open, &dir).as_deref(), Some(path.as_str()));
        assert!(qr_for(&json!({}), &dir).is_none());
        assert!(!Path::new(&path).exists());
    }
}
