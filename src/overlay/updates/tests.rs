use super::*;

#[test]
fn only_stable_newer_releases_can_proceed() {
    let latest = |tag: &str| format!(r#"{{"tag_name":"{tag}","draft":false,"prerelease":false}}"#);
    let good = latest("v0.10.0");
    assert_eq!(
        newer(good.as_bytes(), "0.9.9").unwrap().as_deref(),
        Some("v0.10.0")
    );
    assert_eq!(newer(good.as_bytes(), "0.10.0"), Ok(None));
    assert_eq!(newer(good.as_bytes(), "1.0.0"), Ok(None));
    for tag in [
        "0.2.0",
        "v3",
        "v1.2.3-rc",
        "v1.2.03",
        "v1.2.3+4",
        "v1.2.3/../",
        "v+1.2.3",
        "v1.2.4294967296",
    ] {
        assert!(newer(latest(tag).as_bytes(), "0.1.0").is_err());
    }
    for bad in [
        good.replace("false", "true"),
        good.replace("draft", "other"),
        "{".into(),
    ] {
        assert!(newer(bad.as_bytes(), "0.1.0").is_err());
    }
}

const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
fn manifest() -> String {
    format!(
        "mighty-update-v1\nCweamy/Mighty-Rust\nstable\nwindows-x86_64\nv1.2.3\nmighty-rust.exe\n3\n{DIGEST}\nImproves window sizing.\n"
    )
}

#[test]
fn signed_release_binds_product_platform_version_notes_and_exact_bytes() {
    let body = manifest();
    let (key, sig) = crypto::sign_once(body.as_bytes());
    let offer = authenticate("1.0.0", &key, "v1.2.3", body.as_bytes(), &sig).unwrap();
    assert_eq!(offer.notes, "Improves window sizing.");
    assert_eq!(offer.tag, "v1.2.3");
    assert!(offer.verify(b"abc").is_ok());
    assert!(offer.verify(b"bad").is_err());
    assert!(offer.verify(b"abcd").is_err());
    assert!(authenticate("1.0.0", &key, "v1.2.4", body.as_bytes(), &sig).is_err());
    assert!(authenticate("1.0.0", &key, "v1.2.3", body.as_bytes(), &sig[..63]).is_err());
    let (other, _) = crypto::sign_once(body.as_bytes());
    assert!(authenticate("1.0.0", &other, "v1.2.3", body.as_bytes(), &sig).is_err());
    for altered in [
        body.replace("Cweamy", "Another"),
        body.replace("stable", "beta"),
        body.replace("x86_64", "arm64"),
        body.replace("mighty-rust.exe", "../bad.exe"),
        body.replace("\n3\n", "\n0\n"),
        body.replace("\n3\n", "\n9999999999\n"),
        body.replace(DIGEST, "FAKE"),
        body.replace("sizing.", "sizing.\r"),
        body.replace("sizing.", "sizing.\nextra"),
        body.replace("sizing.", &"a".repeat(90)),
    ] {
        let (k, s) = crypto::sign_once(altered.as_bytes());
        assert!(authenticate("1.0.0", &k, "v1.2.3", altered.as_bytes(), &s).is_err());
    }
    let changed = body.replace("sizing.", "layout.");
    assert!(authenticate("1.0.0", &key, "v1.2.3", changed.as_bytes(), &sig).is_err());
}

#[test]
fn unpinned_download_is_denied_and_only_fixed_github_download_destinations_are_allowed() {
    assert!(
        request_fixture("1.0.0", None, Job::Download(sample_offer()), |_, _| panic!(
            "untrusted"
        ))
        .is_err()
    );
    let cdn = "https://release-assets.githubusercontent.com/github-production-release-asset/1234/11111111-1111-1111-1111-111111111111?token=1";
    assert!(transport::approved_redirect(cdn));
    for wrong in [
        cdn.replace("https:", "http:"),
        cdn.replace(".com/", ".com.evil/"),
        cdn.replace(".com/", ".com@localhost/"),
        cdn.replace(".com/", ".com:443/"),
        cdn.replace("/1234/", "/../"),
        cdn.replace("/1234/", "/1234/a/"),
        cdn.replace("token=1", "token=1#bad"),
    ] {
        assert!(!transport::approved_redirect(&wrong));
    }
}

#[test]
fn check_returns_only_a_signed_prompt_then_download_rejects_wrong_content() {
    let body = manifest();
    let (key, sig) = crypto::sign_once(body.as_bytes());
    let checked = request_fixture("1.0.0", Some(&key),Job::Check, |url,_| match url {
        "https://api.github.com/repos/Cweamy/Mighty-Rust/releases/latest" =>
            Ok(br#"{"tag_name":"v1.2.3","draft":false,"prerelease":false,"assets":[{"browser_download_url":"https://invalid.invalid"}]}"#.to_vec()),
        "https://github.com/Cweamy/Mighty-Rust/releases/download/v1.2.3/mighty-update.txt" => Ok(body.as_bytes().to_owned()),
        "https://github.com/Cweamy/Mighty-Rust/releases/download/v1.2.3/mighty-update.sig" => Ok(sig.to_vec()),
        _ => panic!("unexpected download"),
    }).unwrap();
    let mut tampered = sig;
    tampered[0] ^= 1;
    let failed = request_fixture("1.0.0", Some(&key), Job::Check, |url, _| {
        if url == META {
            Ok(latest("v1.2.3"))
        } else if url.ends_with("/mighty-update.txt") {
            Ok(body.as_bytes().to_vec())
        } else if url.ends_with("/mighty-update.sig") {
            Ok(tampered.to_vec())
        } else {
            panic!("unexpected download")
        }
    });
    assert!(matches!(
        failed,
        Err("Release signature invalid. Update skipped.")
    ));
    let Reply::Prompt(offer) = checked else {
        panic!()
    };
    let bad = request_fixture("1.0.0", Some(&key), Job::Download(offer), |url, limit| {
        if url.ends_with("/latest") {
            return Ok(latest("v1.2.3"));
        }
        assert_eq!(
            url,
            "https://github.com/Cweamy/Mighty-Rust/releases/download/v1.2.3/mighty-rust.exe"
        );
        assert_eq!(limit, 3);
        Ok(b"xyz".to_vec())
    });
    assert!(bad.is_err());
}

fn sample_offer() -> Offer {
    let body = manifest();
    let (key, sig) = crypto::sign_once(body.as_bytes());
    authenticate("1.0.0", &key, "v1.2.3", body.as_bytes(), &sig).unwrap()
}

fn latest(tag: &str) -> Vec<u8> {
    format!(r#"{{"draft":false,"prerelease":false,"tag_name":"{tag}"}}"#).into_bytes()
}

#[test]
fn signed_but_old_and_stale_offers_do_not_fetch_a_binary() {
    let body = manifest();
    let (pin, sig) = crypto::sign_once(body.as_bytes());
    for installed in ["1.2.3", "1.2.4", "2.0.0"] {
        assert!(authenticate(installed, &pin, "v1.2.3", body.as_bytes(), &sig).is_err());
        assert!(
            request_fixture(
                installed,
                Some(&pin),
                Job::Download(sample_offer()),
                |_, _| panic!("old version")
            )
            .is_err()
        );
    }
    for tag in ["v1.2.2", "v1.2.4"] {
        assert!(
            request_fixture(
                "1.0.0",
                Some(&pin),
                Job::Download(sample_offer()),
                |url, _| {
                    assert!(url.ends_with("/latest"));
                    Ok(latest(tag))
                }
            )
            .is_err()
        );
    }
}

use std::{fs, path::PathBuf};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("mighty-update-test-{}-{n}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn store(&self) -> storage::Store {
        storage::Store::fixture(&self.0).unwrap()
    }
    fn updates(&self) -> PathBuf {
        self.0.join("MightyRust/Updates")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn persistent_consent_is_exact_default_off_and_never_overwrites_unknown_files() {
    let f = Fixture::new();
    assert!(!f.store().automatic().unwrap());
    assert!(!f.updates().exists());
    f.store().set_automatic(true, &Cancel::default()).unwrap();
    let pref = f.updates().join("automatic-v1.json");
    assert_eq!(fs::read(&pref).unwrap(), b"{\"automatic\":true}\n");
    assert!(f.store().automatic().unwrap());
    f.store().set_automatic(false, &Cancel::default()).unwrap();
    assert!(!f.store().automatic().unwrap());
    for bad in [
        b"true".as_slice(),
        b"{\"automatic\":\"true\"}",
        b"{\"automatic\":true}\nx",
        b"",
    ] {
        fs::write(&pref, bad).unwrap();
        assert!(f.store().automatic().is_err());
        for value in [true, false] {
            assert!(f.store().set_automatic(value, &Cancel::default()).is_err());
            assert_eq!(fs::read(&pref).unwrap(), bad);
        }
    }
}

#[test]
fn interrupted_opt_in_never_exposes_partial_consent_and_can_be_retried() {
    use std::io::{Error, ErrorKind};
    let f = Fixture::new();
    let pref = f.updates().join("automatic-v1.json");
    for short_success in [false, true] {
        let result = f.store().write_opt_in(&Cancel::default(), |file| {
            file.write_all(b"{\"auto")?;
            assert!(!pref.exists());
            assert_eq!(f.store().automatic(), Ok(false));
            if short_success {
                Ok(())
            } else {
                Err(Error::from(ErrorKind::WriteZero))
            }
        });
        assert!(result.is_err());
        assert_eq!(fs::read_dir(f.updates()).unwrap().count(), 0);
    }
    let cancel = Cancel::default();
    let result = f.store().write_opt_in(&cancel, |file| {
        file.write_all(b"{\"automatic\":true}\n")?;
        assert!(cancel.stop());
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(fs::read_dir(f.updates()).unwrap().count(), 0);
    f.store().set_automatic(true, &Cancel::default()).unwrap();
    assert_eq!(f.store().automatic(), Ok(true));
    f.store().set_automatic(false, &Cancel::default()).unwrap();
    assert_eq!(f.store().automatic(), Ok(false));
}

#[test]
fn competing_marker_is_not_replaced_and_only_our_temporary_is_removed() {
    let f = Fixture::new();
    let pref = f.updates().join("automatic-v1.json");
    fs::create_dir_all(f.updates()).unwrap();
    let orphan = f.updates().join("automatic-0-0.tmp");
    fs::write(&orphan, b"partial").unwrap();
    let result = f.store().write_opt_in(&Cancel::default(), |file| {
        file.write_all(b"{\"automatic\":true}\n")?;
        assert!(!pref.exists());
        fs::write(&pref, b"occupied")
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&pref).unwrap(), b"occupied");
    assert_eq!(fs::read(&orphan).unwrap(), b"partial");
    assert_eq!(fs::read_dir(f.updates()).unwrap().count(), 2);
}

fn package() -> Package {
    Package {
        offer: sample_offer(),
        bytes: b"abc".to_vec(),
    }
}

#[test]
fn fresh_versions_avoid_collisions_interruptions_and_tampered_files() {
    let f = Fixture::new();
    let first = f.updates().join("v1.2.3");
    fs::create_dir_all(&first).unwrap();
    fs::write(first.join("mighty-rust.exe"), b"keep").unwrap();
    let cancel = Cancel::default();
    assert!(
        f.store()
            .stage(&package(), &cancel, || {
                cancel.stop();
            })
            .is_err()
    );
    assert!(!f.updates().join("v1.2.3-2/mighty-rust.exe").exists());
    let folder = f
        .store()
        .stage(&package(), &Cancel::default(), || {})
        .unwrap();
    assert_eq!(folder, "v1.2.3-3");
    assert_eq!(
        fs::read(f.updates().join(folder).join("mighty-rust.exe")).unwrap(),
        b"abc"
    );
    assert_eq!(fs::read(first.join("mighty-rust.exe")).unwrap(), b"keep");
    for bytes in [b"ab".as_slice(), b"xyz", b"abcd"] {
        let mut p = package();
        p.bytes = bytes.to_vec();
        assert!(
            f.store()
                .stage(&p, &Cancel::default(), || panic!())
                .is_err()
        );
    }
    assert_eq!(fs::read_dir(f.updates()).unwrap().count(), 3);
}

#[test]
fn collision_after_verification_never_replaces_another_file() {
    let f = Fixture::new();
    let dest = f.updates().join("v1.2.3/mighty-rust.exe");
    assert!(
        f.store()
            .stage(&package(), &Cancel::default(), || fs::write(
                &dest,
                b"occupied"
            )
            .unwrap())
            .is_err()
    );
    assert_eq!(fs::read(dest).unwrap(), b"occupied");
}

#[test]
fn two_sessions_never_share_a_download_folder() {
    let f = Fixture::new();
    let stage = || {
        f.store()
            .stage(&package(), &Cancel::default(), || {})
            .unwrap()
    };
    let (a, b) = std::thread::scope(|s| {
        let other = s.spawn(stage);
        (stage(), other.join().unwrap())
    });
    assert_ne!(a, b);
    for name in [a, b] {
        assert_eq!(
            fs::read(f.updates().join(name).join("mighty-rust.exe")).unwrap(),
            b"abc"
        );
    }
}

fn preference_job(f: &Fixture, job: Job, cancel: &Cancel) -> Result<Reply> {
    execute(
        "1.0.0",
        None,
        job,
        |_, _| panic!("preference access must not contact the network"),
        || Ok(f.store()),
        cancel,
    )
}

#[test]
fn unreadable_opt_in_stays_unknown_through_manual_check_and_retry_only_reads() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    f.store().set_automatic(true, &Cancel::default()).unwrap();
    let pref = f.updates().join("automatic-v1.json");
    let now = Instant::now();
    let mut s = Session::loading();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&pref)
        .unwrap();
    let load = preference_job(&f, Job::Load, &s.cancel);
    assert!(load.is_err());
    s.complete(load, now);
    assert_eq!(s.background(), None);
    assert!(s.request(Command::Background, now).is_none());
    let manual = s.request(Command::Check, now).unwrap();
    let mut requests = 0;
    s.complete(
        request_fixture("1.0.0", None, manual, |url, _| {
            assert_eq!(url, META);
            requests += 1;
            Ok(latest("v1.2.3"))
        }),
        now,
    );
    assert_eq!(requests, 1);
    assert_eq!(s.notice(), Some("v1.2.3"));
    assert!(s.prompt().is_none());
    s.request(Command::Later, now);
    assert_eq!(s.background(), None);
    assert!(s.next.is_none());
    assert!(s.due(now + Duration::from_secs(86400)).is_none());
    drop(lock);
    let retry = s.request(Command::RetryPreference, now).unwrap();
    assert!(matches!(retry, Job::Load));
    assert!(s.request(Command::RetryPreference, now).is_none());
    s.complete(preference_job(&f, retry, &s.cancel), now);
    assert_eq!(s.background(), Some(true));
    assert!(s.request(Command::RetryPreference, now).is_none());
    assert_eq!(fs::read(&pref).unwrap(), b"{\"automatic\":true}\n");
    let automatic = s.due(now).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&pref)
        .unwrap();
    s.complete(preference_job(&f, automatic, &s.cancel), now);
    assert_eq!(s.background(), None);
    assert!(s.can_check() && s.next.is_none());
    drop(lock);
    assert_eq!(f.store().automatic(), Ok(true));
}

#[test]
fn cancelled_load_discards_stale_reply_then_reloads_the_current_choice() {
    let f = Fixture::new();
    f.store().set_automatic(true, &Cancel::default()).unwrap();
    let now = Instant::now();
    let mut s = Session::loading();
    let stale = preference_job(&f, Job::Load, &s.cancel);
    assert!(matches!(stale, Ok(Reply::Preference(true))));
    s.close_pressed();
    assert!(s.request(Command::RetryPreference, now).is_none());
    s.complete(stale, now);
    assert_eq!(s.background(), None);
    assert!(s.due(now).is_none());
    assert_eq!(f.store().automatic(), Ok(true));
    f.store().set_automatic(false, &Cancel::default()).unwrap();
    let retry = s.request(Command::RetryPreference, now).unwrap();
    s.complete(preference_job(&f, retry, &s.cancel), now);
    assert_eq!(s.background(), Some(false));
    assert!(s.due(now).is_none());
    assert_eq!(f.store().automatic(), Ok(false));
}

#[test]
fn stale_toggle_conflicts_require_a_read_before_another_change() {
    let f = Fixture::new();
    let now = Instant::now();
    let mut s = Session::loading();
    s.complete(preference_job(&f, Job::Load, &s.cancel), now);
    for on in [true, false] {
        f.store().set_automatic(on, &Cancel::default()).unwrap();
        let save = s.request(Command::Background, now).unwrap();
        assert!(matches!(save, Job::Save(value) if value == on));
        let failed = preference_job(&f, save, &s.cancel);
        assert!(failed.is_err());
        s.complete(failed, now);
        assert_eq!(s.background(), None);
        assert!(s.next.is_none() && s.can_check());
        assert!(s.request(Command::Background, now).is_none());
        assert_eq!(f.store().automatic(), Ok(on));
        let retry = s.request(Command::RetryPreference, now).unwrap();
        assert!(matches!(retry, Job::Load));
        s.complete(preference_job(&f, retry, &s.cancel), now);
        assert_eq!(s.background(), Some(on));
    }
}

fn request_fixture(
    current: &str,
    pin: Option<&crypto::Public>,
    job: Job,
    get: impl FnMut(&str, usize) -> Result<Vec<u8>>,
) -> Result<Reply> {
    execute(
        current,
        pin,
        job,
        get,
        || panic!("unexpected disk access"),
        &Cancel::default(),
    )
}

#[test]
fn private_test_dry_run_and_preview_builds_cannot_schedule_checks() {
    for (name, testing, dry, preview) in [
        ("private", false, false, false),
        ("mighty-rust", true, false, false),
        ("mighty-rust", false, true, false),
        ("mighty-rust", false, false, true),
    ] {
        assert!(!eligible(name, testing, dry, preview));
    }
    assert!(eligible("mighty-rust", false, false, false));
    assert!(!Session::default().enabled());
    let mut s = Session::live();
    assert!(!s.enabled());
    for cmd in [
        Command::Check,
        Command::Background,
        Command::RetryPreference,
        Command::Accept,
    ] {
        s.act(cmd);
        assert!(!s.poll(false));
        assert_eq!(s.background(), None);
        assert!(!s.can_check());
    }
    assert!(storage::Store::local().is_err());
    assert!(transport::get("https://example.invalid/", 3, &Cancel::default()).is_err());
}

#[test]
fn automatic_checks_require_saved_consent_and_serialize_with_manual_requests() {
    let f = Fixture::new();
    let (pin, _) = crypto::sign_once(b"fixture");
    let now = Instant::now();
    let mut s = Session::loading();
    let run = |job| {
        execute(
            "1.0.0",
            Some(&pin),
            job,
            |_, _| panic!("automatic check without consent"),
            || Ok(f.store()),
            &Cancel::default(),
        )
    };
    s.complete(run(Job::Load), now);
    assert!(s.due(now).is_none());
    assert!(s.request(Command::Accept, now).is_none());
    let save = s.request(Command::Background, now).unwrap();
    assert!(s.request(Command::Check, now).is_none());
    s.complete(run(save), now);
    assert_eq!(s.background(), Some(true));
    let mut reopened = Session::loading();
    reopened.complete(run(Job::Load), now);
    assert_eq!(reopened.background(), Some(true));
    assert!(matches!(s.due(now), Some(Job::Automatic)));
    assert!(s.request(Command::Check, now).is_none());
    s.complete(Err("offline"), now);
    assert_eq!(s.status(), "offline");
    assert!(s.due(now + Duration::from_secs(86399)).is_none());
    let later = s.due(now + Duration::from_secs(86400)).unwrap();
    let disable = reopened.request(Command::Background, now).unwrap();
    reopened.complete(run(disable), now);
    s.complete(run(later), now);
    assert_eq!(s.background(), Some(false));
    assert!(s.due(now + Duration::from_secs(172800)).is_none());
    assert!(matches!(s.request(Command::Check, now), Some(Job::Check)));
}

#[test]
fn later_cancel_and_close_down_discard_late_results_before_release() {
    let now = Instant::now();
    let mut s = Session::fixture();
    for cmd in [None, Some(Command::Later), Some(Command::Accept)] {
        assert!(matches!(s.request(Command::Check, now), Some(Job::Check)));
        s.complete(Ok(Reply::Prompt(sample_offer())), now);
        assert_eq!(s.prompt(), Some(("v1.2.3", "Improves window sizing.")));
        if cmd.is_none() {
            assert!(s.request(Command::Later, now).is_none());
            assert!(s.request(Command::Accept, now).is_none());
            continue;
        }
        assert!(matches!(
            s.request(Command::Accept, now),
            Some(Job::Download(_))
        ));
        assert!(s.request(Command::Check, now).is_none());
        assert!(s.request(Command::Accept, now).is_none());
        if cmd == Some(Command::Later) {
            s.act(Command::Later)
        } else {
            s.close_pressed();
        }
        assert!(s.cancel.active().is_err());
        s.complete(Ok(Reply::Ready("v1.2.3".into(), sample_offer())), now);
        assert!(s.folder().is_none());
        assert!(!s.poll(true));
        s.close_pressed();
        assert!(s.folder().is_none());
    }
}

#[test]
fn explicit_download_shows_the_verified_copy_and_does_nothing_on_close() {
    let f = Fixture::new();
    let now = Instant::now();
    let mut s = Session::fixture();
    let body = manifest();
    let (pin, sig) = crypto::sign_once(body.as_bytes());
    let check = s.request(Command::Check, now).unwrap();
    s.complete(
        execute(
            "1.0.0",
            Some(&pin),
            check,
            |url, _| {
                if url.ends_with("/latest") {
                    Ok(latest("v1.2.3"))
                } else if url.ends_with("/mighty-update.txt") {
                    Ok(body.as_bytes().to_vec())
                } else if url.ends_with("/mighty-update.sig") {
                    Ok(sig.to_vec())
                } else {
                    panic!("binary before consent")
                }
            },
            || panic!("unexpected write"),
            &s.cancel,
        ),
        now,
    );
    assert!(!f.updates().exists());
    let download = s.request(Command::Accept, now).unwrap();
    let result = execute(
        "1.0.0",
        Some(&pin),
        download,
        |url, limit| {
            if url.ends_with("/latest") {
                return Ok(latest("v1.2.3"));
            }
            assert!(url.ends_with("/v1.2.3/mighty-rust.exe"));
            assert_eq!(limit, 3);
            Ok(b"abc".to_vec())
        },
        || Ok(f.store()),
        &s.cancel,
    );
    s.complete(result, now);
    assert_eq!(s.folder(), Some("v1.2.3"));
    let dest = f.updates().join("v1.2.3/mighty-rust.exe");
    assert_eq!(fs::read(&dest).unwrap(), b"abc");
    s.close_pressed();
    drop(s);
    assert_eq!(fs::read(&dest).unwrap(), b"abc");
    assert_eq!(fs::read_dir(f.updates()).unwrap().count(), 1);
}

#[test]
fn slow_transfer_close_is_nonblocking_and_late_bytes_are_rejected() {
    use std::{io, sync::mpsc};
    struct Slow(mpsc::Sender<()>, mpsc::Receiver<()>);
    impl io::Read for Slow {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.0.send(()).unwrap();
            self.1.recv_timeout(Duration::from_secs(5)).unwrap();
            b[0] = 1;
            Ok(1)
        }
    }
    let mut s = Session::fixture();
    let now = Instant::now();
    s.request(Command::Check, now);
    s.complete(Ok(Reply::Prompt(sample_offer())), now);
    let job = s.request(Command::Accept, now).unwrap();
    let cancel = s.cancel.clone();
    let (begin, started) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let (pin, _) = crypto::sign_once(b"fixture");
    let mut reader = Slow(begin, wait);
    s.worker = Some(thread::spawn(move || {
        execute(
            "1.0.0",
            Some(&pin),
            job,
            |url, max| {
                if url.ends_with("/latest") {
                    return Ok(latest("v1.2.3"));
                }
                let result = transport::receive(&mut reader, max, &cancel);
                assert_eq!(result, Err("Cancelled."));
                result
            },
            || panic!("cancelled before writing"),
            &cancel,
        )
    }));
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    s.close_pressed();
    assert!(!s.poll(true));
    assert!(s.request(Command::Check, now).is_none());
    resume.send(()).unwrap();
    let result = s.worker.take().unwrap().join().unwrap();
    assert!(matches!(result, Err("Cancelled.")));
    s.complete(result, now);
    assert!(s.can_check());
    assert!(s.folder().is_none());
}

#[test]
fn short_oversize_and_corrupt_transfers_never_reach_storage() {
    let (pin, _) = crypto::sign_once(b"fixture");
    for data in [b"".as_slice(), b"ab", b"abcd", b"xyz"] {
        let result = request_fixture(
            "1.0.0",
            Some(&pin),
            Job::Download(sample_offer()),
            |url, max| {
                if url.ends_with("/latest") {
                    return Ok(latest("v1.2.3"));
                }
                transport::receive(data, max, &Cancel::default())
            },
        );
        assert!(result.is_err());
    }
    let stop = Cancel::default();
    stop.stop();
    assert!(transport::receive(&b"abc"[..], 3, &stop).is_err());
    assert!(transport::receive(&b"abcd"[..], 3, &Cancel::default()).is_err());
}

#[test]
fn linked_preferences_and_unsafe_destinations_are_rejected() {
    let f = Fixture::new();
    for bad in [r"relative", r"\\remote\share", r"\rooted"] {
        assert!(storage::Store::fixture(std::path::Path::new(bad)).is_err());
    }
    assert!(storage::Store::fixture(&f.0.join("..")).is_err());
    let p = f.0.join("MightyRust");
    fs::write(&p, b"keep").unwrap();
    assert!(
        f.store()
            .stage(&package(), &Cancel::default(), || panic!())
            .is_err()
    );
    assert_eq!(fs::read(&p).unwrap(), b"keep");
    fs::remove_file(p).unwrap();
    f.store().set_automatic(true, &Cancel::default()).unwrap();
    let marker = f.updates().join("automatic-v1.json");
    let other = f.0.join("other");
    fs::hard_link(&marker, &other).unwrap();
    assert!(f.store().automatic().is_err());
    assert!(f.store().set_automatic(false, &Cancel::default()).is_err());
    assert!(marker.exists() && other.exists());
}

// Settings tests exercise the real hit boxes for both kinds of update.
// These helpers do not spawn workers or touch the live transport.
impl Session {
    pub(in super::super) fn loading_fixture() -> Self {
        Self::loading()
    }
    pub(in super::super) fn deliver_fixture_opt_in(&mut self) {
        self.complete(Ok(Reply::Preference(true)), Instant::now());
    }
    pub(in super::super) fn notice_fixture() -> Self {
        let now = Instant::now();
        let mut session = Self::fixture();
        let job = session.request(Command::Check, now).unwrap();
        session.complete(
            request_fixture("1.0.0", None, job, |url, _| {
                assert_eq!(url, META);
                Ok(latest("v1.2.3"))
            }),
            now,
        );
        session
    }
    pub(in super::super) fn signed_prompt_fixture() -> Self {
        let mut session = Self::fixture();
        let now = Instant::now();
        session.request(Command::Check, now).unwrap();
        session.complete(Ok(Reply::Prompt(sample_offer())), now);
        session
    }
    pub(in super::super) fn begin_fixture_download(&mut self) {
        assert!(matches!(
            self.request(Command::Accept, Instant::now()),
            Some(Job::Download(_))
        ));
    }
    pub(in super::super) fn deliver_fixture_ready(&mut self) {
        self.complete(
            Ok(Reply::Ready("v1.2.3".into(), sample_offer())),
            Instant::now(),
        );
    }
}

#[test]
fn close_down_prevents_new_automatic_work_until_release() {
    let mut s = Session::signed_prompt_fixture();
    s.begin_fixture_download();
    s.background = Some(true);
    s.next = Some(Instant::now());
    s.close_pressed();
    s.deliver_fixture_ready();
    assert!(!s.poll(true));
    assert_eq!(s.status(), "Cancelled.");
    assert!(s.folder().is_none());
}

#[test]
fn cancelled_preference_change_does_not_write_on_close() {
    let f = Fixture::new();
    let mut s = Session::fixture();
    let job = s.request(Command::Background, Instant::now()).unwrap();
    let (key, _) = crypto::sign_once(b"fixture");
    s.close_pressed();
    let result = execute(
        "1.0.0",
        Some(&key),
        job,
        |_, _| panic!("unexpected network"),
        || Ok(f.store()),
        &s.cancel,
    );
    assert!(result.is_err());
    assert!(!f.updates().exists());
    let now = Instant::now();
    s.complete(result, now);
    assert_eq!(s.background(), None);
    assert!(s.next.is_none());
    assert!(matches!(
        s.request(Command::RetryPreference, now),
        Some(Job::Load)
    ));
}

const META: &str = "https://api.github.com/repos/Cweamy/Mighty-Rust/releases/latest";

#[test]
fn unpinned_checks_only_request_metadata_and_offer_no_download() {
    let f = Fixture::new();
    let mut session = Session::loading();
    let now = Instant::now();
    let mut calls = 0;
    let mut run = |job| {
        execute(
            "1.0.0",
            None,
            job,
            |url, limit| {
                assert_eq!((url, limit), (META, 256 * 1024));
                calls += 1;
                Ok(br#"{"tag_name":"v1.2.3","draft":false,"prerelease":false,"body":"untrusted","html_url":"https://example.invalid/"}"#.to_vec())
            },
            || Ok(f.store()),
            &Cancel::default(),
        )
    };
    session.complete(run(Job::Load), now);
    assert_eq!(session.background(), Some(false));
    assert!(session.due(now).is_none());
    let manual = session.request(Command::Check, now).unwrap();
    session.complete(run(manual), now);
    assert!(!f.updates().exists());
    assert_eq!(session.notice(), Some("v1.2.3"));
    assert!(session.prompt().is_none() && session.folder().is_none());
    assert!(session.request(Command::Accept, now).is_none());
    session.act(Command::Later);
    let save = session.request(Command::Background, now).unwrap();
    session.complete(run(save), now);
    let auto = session.due(now).unwrap();
    session.complete(run(auto), now);
    assert_eq!(calls, 2);
    assert_eq!(session.notice(), Some("v1.2.3"));
    assert_eq!(fs::read_dir(f.updates()).unwrap().count(), 1);
    assert!(f.updates().join("automatic-v1.json").is_file());
}

#[test]
fn invalid_or_prerelease_metadata_never_creates_a_notice() {
    for data in [
        latest("v2.0.0-beta"),
        latest("v02.0.0"),
        latest("v2.0.0/other"),
        br#"{"tag_name":"v2.0.0","draft":false,"prerelease":true}"#.to_vec(),
        br#"{"tag_name":"v2.0.0","draft":true,"prerelease":false}"#.to_vec(),
    ] {
        let reply = request_fixture("1.0.0", None, Job::Check, |url, _| {
            assert_eq!(url, META);
            Ok(data.clone())
        });
        assert!(reply.is_err());
    }
}

#[test]
fn only_latest_not_found_means_no_public_release() {
    for (status, message) in [
        (404, "No public release available."),
        (500, "Unexpected response. Update skipped."),
    ] {
        let mut s = Session::fixture();
        let now = Instant::now();
        let job = s.request(Command::Check, now).unwrap();
        s.complete(
            request_fixture("1.0.0", None, job, |url, _| {
                assert_eq!(url, META);
                transport::check_status(url, status)?;
                panic!("unexpected success")
            }),
            now,
        );
        assert_eq!(s.status(), message);
        assert!(s.notice().is_none() && s.prompt().is_none());
    }
    assert_eq!(
        transport::check_status(
            "https://github.com/Cweamy/Mighty-Rust/releases/download/v1.2.3/mighty-update.sig",
            404
        ),
        Err("Release or signed files unavailable.")
    );
}

#[test]
fn cancellation_after_metadata_stops_both_modes() {
    let key = [0u8; 72];
    for pin in [None, Some(&key)] {
        let stop = Cancel::default();
        let result = execute(
            "1.0.0",
            pin,
            Job::Check,
            |url, _| {
                assert_eq!(url, META);
                stop.stop();
                Ok(latest("v1.2.3"))
            },
            || panic!("unexpected storage"),
            &stop,
        );
        assert!(matches!(result, Err("Cancelled.")));
    }
}

#[test]
fn first_start_checks_immediately_and_respects_later_opt_out() {
    let f = Fixture::new();
    let now = Instant::now();
    let mut session = Session::loading();
    session.complete(preference_job(&f, Job::Startup, &session.cancel), now);
    assert!(matches!(session.due(now), Some(Job::Automatic)));
    f.store().set_automatic(false, &Cancel::default()).unwrap();
    assert!(!f.store().initial(&Cancel::default()).unwrap());
}

#[test]
fn install_refuses_changed_bytes_and_preserves_the_previous_file() {
    let f = Fixture::new();
    let exe = f.0.join("Cream's Macro (1).exe");
    fs::write(&exe, b"original").unwrap();
    let p = package();
    let folder = f.store().stage(&p, &Cancel::default(), || {}).unwrap();
    let staged = f.updates().join(&folder).join(ASSET);
    fs::write(&staged, b"bad").unwrap();
    assert!(f.store().replace(&folder, &p.offer, &exe).is_err());
    assert_eq!(fs::read(&exe).unwrap(), b"original");
    fs::write(&staged, &p.bytes).unwrap();
    let backup =
        f.0.join(format!("mighty-{CURRENT}-{}.bak", std::process::id()));
    fs::write(&backup, b"other").unwrap();
    assert!(f.store().replace(&folder, &p.offer, &exe).is_err());
    assert_eq!(fs::read(&backup).unwrap(), b"other");
    assert_eq!(fs::read(&exe).unwrap(), b"original");
    fs::remove_file(&backup).unwrap();
    let ready = f.store().replace(&folder, &p.offer, &exe).unwrap();
    assert!(fs::write(&exe, b"change").is_err());
    drop(ready);
    assert_eq!(fs::read(&exe).unwrap(), b"abc");
    assert_eq!(fs::read(&backup).unwrap(), b"original");
}

#[test]
fn replace_running_fixture() {
    use std::process::{Command, Stdio};
    if std::env::var_os("MIGHTY_TEST_UPDATE_CHILD").is_some() {
        let _ = std::io::stdin().read_line(&mut String::new());
        return;
    }
    let f = Fixture::new();
    let exe = f.0.join(ASSET);
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let mut child = Command::new(&exe)
        .args([
            "--exact",
            "overlay::updates::tests::replace_running_fixture",
        ])
        .env("MIGHTY_TEST_UPDATE_CHILD", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let p = package();
    let folder = f.store().stage(&p, &Cancel::default(), || {}).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    let result = f.store().replace(&folder, &p.offer, &exe);
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    drop(result.unwrap());
    assert_eq!(fs::read(&exe).unwrap(), b"abc");
}

#[test]
#[ignore = "Run against locally signed assets before publishing a release"]
fn verify_local_release_bundle() {
    let dir = PathBuf::from(std::env::var_os("MIGHTY_RELEASE_BUNDLE").unwrap());
    let tag = format!("v{CURRENT}");
    let offer = authenticate(
        "0.0.0",
        PIN.as_ref().unwrap(),
        &tag,
        &fs::read(dir.join("mighty-update.txt")).unwrap(),
        &fs::read(dir.join("mighty-update.sig")).unwrap(),
    )
    .unwrap();
    offer.verify(&fs::read(dir.join(ASSET)).unwrap()).unwrap();
}
