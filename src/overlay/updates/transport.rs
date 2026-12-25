//! No URLs from release JSON. Only a single HTTPS hop to GitHub's asset CDN.
use super::{Cancel, INVALID, LATEST_URL, Result};
use std::{io::Read, time::Duration};

const OFFLINE: &str = "Cannot reach GitHub. Try again later.";
const FAILED: &str = "Download incomplete or too large.";
const CDN: &str = "https://release-assets.githubusercontent.com/github-production-release-asset/";

pub(super) fn approved_redirect(url: &str) -> bool {
    let Some((path, query)) = url.strip_prefix(CDN).and_then(|s| s.split_once('?')) else {
        return false;
    };
    let Some((id, file)) = path.split_once('/') else {
        return false;
    };
    url.len() <= 8192
        && !query.is_empty()
        && query
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\'))
        && !id.is_empty()
        && id.bytes().all(|c| c.is_ascii_digit())
        && file.len() == 36
        && file.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub(super) fn receive(input: impl Read, limit: usize, cancel: &Cancel) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut reader = input.take(limit as u64 + 1);
    let mut block = [0u8; 16384];
    loop {
        cancel.active()?;
        let count = reader.read(&mut block).map_err(|_| FAILED)?;
        cancel.active()?;
        if count == 0 {
            return Ok(bytes);
        }
        if count > limit - bytes.len() {
            return Err(FAILED);
        }
        bytes.extend_from_slice(&block[..count]);
    }
}

pub(super) fn get(url: &str, limit: usize, cancel: &Cancel) -> Result<Vec<u8>> {
    if !super::allowed() || (super::PIN.is_none() && url != LATEST_URL) {
        return Err(OFFLINE);
    }
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .https_only(true)
        .max_redirects(0)
        .max_response_header_size(16 * 1024)
        .timeout_global(Some(Duration::from_secs(if limit > 256 * 1024 {
            60
        } else {
            12
        })))
        .timeout_per_read(Some(Duration::from_secs(8)))
        .user_agent("Mighty-Rust-updater")
        .http_status_as_error(false)
        .build()
        .new_agent();
    let request = |target: &str| {
        cancel.active()?;
        agent
            .get(target)
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(|_| OFFLINE)
    };
    let mut response = request(url)?;
    if matches!(response.status().as_u16(), 302 | 307) && url.starts_with("https://github.com/") {
        let location = response
            .headers()
            .get("location")
            .and_then(|s| s.to_str().ok())
            .filter(|s| approved_redirect(s))
            .ok_or(INVALID)?;
        response = request(location)?;
    }
    check_status(url, response.status().as_u16())?;
    if response.headers().contains_key("content-encoding") {
        return Err(INVALID);
    }
    receive(response.body_mut().as_reader(), limit, cancel)
}

pub(super) fn check_status(url: &str, status: u16) -> Result<()> {
    match status {
        200 => Ok(()),
        403 | 429 => Err("GitHub is busy. Check again later."),
        404 if url == LATEST_URL => Err("No public release available."),
        404 => Err("Release or signed files unavailable."),
        _ => Err("Unexpected response. Update skipped."),
    }
}
