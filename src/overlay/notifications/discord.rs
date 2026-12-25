use super::snapshot::Snapshot;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData},
};

fn unprotect(blob: &[u8]) -> Option<String> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: blob.len().try_into().ok()?,
            pbData: blob.as_ptr().cast_mut(),
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        ) == 0
        {
            return None;
        }
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        String::from_utf8(data).ok()
    }
}
fn snowflake(s: &str) -> bool {
    (15..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}
pub(super) fn webhook(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://discord.com/api/")?;
    let (id, token) = rest
        .strip_prefix("v10/")
        .unwrap_or(rest)
        .strip_prefix("webhooks/")?
        .split_once('/')?;
    (snowflake(id)
        && (32..=256).contains(&token.len())
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c)))
    .then_some((id, token))
}
fn destination(url: &str, mid: Option<&str>) -> Option<String> {
    let (id, key) = webhook(url)?;
    let root = format!("https://discord.com/api/v10/webhooks/{id}/{key}");
    match mid {
        None => Some(format!("{root}?wait=true")),
        Some(m) if snowflake(m) => Some(format!("{root}/messages/{m}")),
        _ => None,
    }
}
fn event_body(mask: u8, mode: Option<usize>) -> Value {
    let title = mode
        .and_then(|i| crate::stats::MODES.get(i))
        .copied()
        .unwrap_or(crate::APP_NAME);
    let labels = super::EVENTS
        .iter()
        .enumerate()
        .filter_map(|(i, &s)| (mask & (1 << i) != 0).then_some(s))
        .collect::<Vec<_>>()
        .join(" · ");
    json!({"content":format!("**{title}**\n{labels}"),"allowed_mentions":{"parse":[]}})
}
pub(super) fn events(dir: &Path, mask: u8, mode: Option<usize>) -> Result<(), &'static str> {
    let target = fs::read(dir.join("webhook.dpapi"))
        .ok()
        .and_then(|b| unprotect(&b))
        .and_then(|s| destination(&s, None))
        .ok_or("Check the Discord webhook")?;
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(4)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let body = event_body(mask, mode).to_string();
    let response = agent
        .post(target)
        .header("Content-Type", "application/json")
        .send(body.as_bytes())
        .map_err(|_| "Could not confirm Discord alert")?;
    match response.status().as_u16() {
        200..=299 => Ok(()),
        429 => Err("Discord rate limit reached"),
        _ => Err("Discord rejected the alert. Check the webhook."),
    }
}
const BOUNDARY: &str = "MightyRustMonitorForm_f4ef3ac491d16";
fn multipart(shot: &Snapshot, now: u64) -> Vec<u8> {
    use std::io::Write;
    let fatigue = shot.reading.as_ref().map_or_else(
        || "See close-up".to_owned(),
        |n| format!("{} (screen estimate)", n),
    );
    let payload = json!({
        "content":format!("**Cream's Macro · Monitor**   <t:{now}:R>\nBody fatigue · {fatigue}"),
        "allowed_mentions":{"parse":[]},
        "attachments":[{"id":0,"filename":"fatigue.png"},{"id":1,"filename":"roblox.png"}],
        "embeds":[
            {"color":16736354,"image":{"url":"attachment://fatigue.png"}},
            {"color":16736354,"image":{"url":"attachment://roblox.png"}}
        ]
    });
    let mut data = Vec::new();
    write!(&mut data,"--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n{payload}\r\n").unwrap();
    for (idx, name, bytes) in [(0, "fatigue", &shot.crop), (1, "roblox", &shot.game)] {
        write!(&mut data,"--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"files[{idx}]\"; filename=\"{name}.png\"\r\nContent-Type: image/png\r\n\r\n").unwrap();
        data.extend_from_slice(bytes);
        data.extend_from_slice(b"\r\n");
    }
    write!(&mut data, "--{BOUNDARY}--\r\n").unwrap();
    data
}
pub(super) fn publish(dir: &Path, shot: &Snapshot) -> Result<&'static str, &'static str> {
    let url = fs::read(dir.join("webhook.dpapi"))
        .ok()
        .and_then(|b| unprotect(&b))
        .ok_or("Paste a Discord webhook first")?;
    let (id, _) = webhook(&url).ok_or("Use a Discord webhook URL")?;
    let file = dir.join(format!("monitor-{id}.txt"));
    let existing = match fs::read_to_string(&file) {
        Ok(id) => Some(id),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        _ => return Err("Cannot read monitor message ID"),
    };
    let target = destination(&url, existing.as_deref())
        .ok_or("Unconfirmed message. Check Discord before retrying.")?;
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(25)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let req = if existing.is_some() {
        agent.patch(target)
    } else {
        agent.post(target)
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let data = multipart(shot, now);
    // Never create another message after an ambiguous first response.
    if existing.is_none() {
        fs::File::create_new(&file).map_err(|_| "Cannot reserve monitor message")?;
    }
    let response = req
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .send(&data[..]);
    let mut response = match response {
        Ok(r) => r,
        Err(ureq::Error::HostNotFound | ureq::Error::ConnectionFailed) => {
            if existing.is_none() {
                let _ = fs::remove_file(&file);
            }
            return Err("Could not connect to Discord");
        }
        Err(_) => return Err("Delivery unconfirmed. Check Discord."),
    };
    let status = response.status().as_u16();
    if (400..500).contains(&status) && existing.is_none() {
        let _ = fs::remove_file(&file);
    }
    if status == 429 {
        return Err("Discord rate limit. Wait before retrying.");
    }
    if status == 404 && existing.is_some() {
        let body = response.body_mut().read_to_string().unwrap_or_default();
        if serde_json::from_str::<Value>(&body)
            .ok()
            .is_some_and(|s| s["code"] == 10008)
        {
            let _ = fs::remove_file(&file);
            return Err("Message deleted. Send now to create a new one.");
        }
    }
    if status != 200 {
        return Err("Discord rejected the update. Check webhook.");
    }
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|_| "Check Discord for delivery")?;
    let msg: Value = serde_json::from_str(&body).map_err(|_| "Invalid Discord response")?;
    let mid = msg["id"]
        .as_str()
        .filter(|m| snowflake(m))
        .ok_or("Missing message ID")?;
    if let Some(old) = existing {
        if old != mid {
            return Err("Discord message ID changed");
        }
        Ok("Monitor updated")
    } else {
        fs::write(file, mid).map_err(|_| "Sent but could not save message ID")?;
        Ok("Monitor posted")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_discord_and_same_message() {
        let url = format!(
            "https://discord.com/api/webhooks/123456789012345678/{}",
            "a".repeat(64)
        );
        assert!(destination(&url, None).unwrap().ends_with("?wait=true"));
        assert!(
            destination(&url, Some("876543210123456789"))
                .unwrap()
                .ends_with("/messages/876543210123456789")
        );
        assert!(destination(&url, Some("")).is_none());
        assert!(webhook(&url.replace("discord.com", "discord.com.example.com")).is_none());
        assert!(webhook(&format!("{url}/messages")).is_none());
        assert_eq!(
            unprotect(&super::super::protect(url.as_bytes()).unwrap()).unwrap(),
            url
        );
    }
    #[test]
    fn replaces_both_images_without_mentions() {
        let b = multipart(
            &Snapshot {
                crop: vec![1],
                game: vec![2],
                reading: None,
            },
            1234,
        );
        let data = String::from_utf8(b).unwrap();
        let v: Value = serde_json::from_str(
            data.split("\r\n\r\n")
                .nth(1)
                .unwrap()
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(v["allowed_mentions"]["parse"], json!([]));
        for i in 0..2 {
            assert_eq!(v["attachments"][i]["id"], i);
            assert!(data.contains(&format!("files[{i}]")));
        }
    }
}

#[test]
fn event_alert_contains_only_selected_labels_and_no_mentions() {
    let payload = event_body(32 | 16, Some(5));
    assert_eq!(
        payload["content"],
        "**Treadmill · Stamina**\nTraining stopped · Under attack"
    );
    assert_eq!(payload["allowed_mentions"]["parse"], json!([]));
    assert!(payload.get("attachments").is_none());
}
