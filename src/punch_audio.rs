use std::{
    io::{self, Read, Write},
    mem::{ManuallyDrop, size_of},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Media::Audio::*,
        System::{
            Com::{StructuredStorage::*, *},
            Variant::VT_BLOB,
        },
    },
    core::{HRESULT, Interface, Ref, Result, implement},
};

// The worker only sends onset times. No microphone, desktop mix, or audio files.
pub struct Listener {
    events: Receiver<Event>,
    _stop: mpsc::Sender<()>,
    pub status: &'static str,
    sounds: Vec<u32>,
}
enum Event {
    Ready,
    Onset(Instant),
}

impl Listener {
    pub fn start(pid: u32) -> Self {
        let (tx, events) = mpsc::sync_channel(64);
        let (cancel, stop) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("punch audio".into())
            .spawn(move || {
                if pid == 0 {
                    return;
                }
                let _ = relay(pid, tx, stop);
            });
        Self {
            events,
            _stop: cancel,
            status: "Connecting audio",
            sounds: Vec::new(),
        }
    }
    pub fn begin(&mut self) {
        self.sounds.clear();
    }
    pub fn poll(&mut self, start: Option<Instant>) {
        loop {
            match self.events.try_recv() {
                Ok(Event::Ready) => self.status = "Audio ready",
                Ok(Event::Onset(t)) => {
                    if let Some(start) = start
                        && t >= start
                        && self.sounds.len() < 5
                    {
                        self.sounds.push((t - start).as_millis() as u32);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "Stamina only";
                    self.sounds.clear();
                    break;
                }
            }
        }
    }
    pub fn supports(&self, drops: &[u32], falls: &[u32]) -> bool {
        matches_punches(&self.sounds, drops) || merged_punches(&self.sounds, drops, falls)
    }
}

// Keep native loopback capture out of the overlay process. Only readiness
// and onset markers cross the pipe. Losing the helper leaves stamina active.
fn relay(pid: u32, tx: SyncSender<Event>, stop: Receiver<()>) -> io::Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--punch-audio")
        .arg(pid.to_string())
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut output = child.stdout.take().unwrap();
    let reader = std::thread::Builder::new()
        .name("punch markers".into())
        .spawn(move || {
            let mut marker = [0];
            while output.read_exact(&mut marker).is_ok() {
                let event = match marker[0] {
                    b'R' => Event::Ready,
                    b'P' => Event::Onset(Instant::now()),
                    _ => break,
                };
                if tx.try_send(event).is_err() {
                    break;
                }
            }
        });
    if let Ok(reader) = reader {
        while !reader.is_finished()
            && matches!(
                stop.recv_timeout(Duration::from_millis(50)),
                Err(mpsc::RecvTimeoutError::Timeout)
            )
        {}
    }
    // EOF also stops capture if the parent exits unexpectedly.
    drop(child.stdin.take());
    for _ in 0..20 {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    child.wait().map(|_| ())
}

pub fn helper(pid: u32) -> io::Result<()> {
    let game = crate::find_player();
    let mut actual = 0;
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(game, &mut actual);
    }
    if pid == 0 || pid != actual {
        return Ok(());
    }
    let (tx, events) = mpsc::sync_channel(64);
    let (cancel, stop) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let _ = io::stdin().read_exact(&mut [0]);
        drop(cancel);
    })?;
    let writer = std::thread::Builder::new().spawn(move || {
        let mut out = io::stdout().lock();
        for event in events {
            let marker = match event {
                Event::Ready => b'R',
                Event::Onset(_) => b'P',
            };
            if out.write_all(&[marker]).and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    })?;
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _ = capture(pid, tx, stop);
        CoUninitialize();
    }
    let _ = writer.join();
    Ok(())
}

// With fewer than three distinct edges, require four properly spaced
// sounds AND a sustained stamina decrease near every sound at the same lag.
fn merged_punches(sounds: &[u32], drops: &[u32], falls: &[u32]) -> bool {
    if !(1..=2).contains(&drops.len()) || !regular_combo(sounds) {
        return false;
    }
    let lag = i64::from(sounds[0]) - i64::from(drops[0]);
    let aligned = |sound: u32, fall: u32| (i64::from(sound) - i64::from(fall) - lag).abs() <= 55;
    (-100..=180).contains(&lag)
        && sounds.iter().all(|&s| falls.iter().any(|&f| aligned(s, f)))
        && drops.iter().all(|&f| sounds.iter().any(|&s| aligned(s, f)))
}

fn regular_combo(sounds: &[u32]) -> bool {
    if sounds.len() != 4 || sounds[0] < 15 {
        return false;
    }
    let mut min = u32::MAX;
    let mut max = 0;
    for pair in sounds.windows(2) {
        let gap = pair[1].saturating_sub(pair[0]);
        min = min.min(gap);
        max = max.max(gap);
    }
    min >= 130 && max <= 650 && max <= 2 * min
}

// Require four spaced transients and a consistent audio/visual offset for
// three of them. Do not invent a missing first timestamp for M2 -> M1.
fn matches_punches(sounds: &[u32], drops: &[u32]) -> bool {
    if drops.len() != 3 || !regular_combo(sounds) {
        return false;
    }
    (1..4).any(|missing| {
        let mut offsets = [0; 3];
        for (i, &drop) in drops.iter().enumerate() {
            offsets[i] = sounds[i + usize::from(i >= missing)] as i64 - drop as i64;
        }
        offsets.sort_unstable();
        offsets[0] >= -100 && offsets[2] <= 180 && offsets[2] - offsets[0] <= 85
    })
}

#[derive(Default)]
struct Detector {
    baseline: f64,
    previous: f64,
    last: Option<Instant>,
}
impl Detector {
    fn onset(&mut self, energy: f64, now: Instant) -> bool {
        let spike =
            energy > 0.000004 && energy > self.baseline * 4.0 && energy > self.previous * 1.8;
        self.baseline = 0.88 * self.baseline + 0.12 * energy;
        self.previous = energy;
        if spike
            && self
                .last
                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(125))
        {
            self.last = Some(now);
            true
        } else {
            false
        }
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(SyncSender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        let _ = self.0.try_send(());
        Ok(())
    }
}

unsafe fn capture(pid: u32, tx: SyncSender<Event>, stop: Receiver<()>) -> Result<()> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    // The BLOB borrows stack storage. PROPVARIANT::drop calls PropVariantClear,
    // which would try to free params as a COM allocation on every shutdown.
    let blob = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: std::ptr::from_mut(&mut params).cast(),
                    },
                },
                ..Default::default()
            }),
        },
    });
    let (notify, ready) = mpsc::sync_channel(1);
    let callback: IActivateAudioInterfaceCompletionHandler = Activated(notify).into();
    // All COM objects stay on this worker. The callback only signals readiness.
    unsafe {
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*blob),
            &callback,
        )?;
        if ready.recv_timeout(Duration::from_secs(3)).is_err() {
            return Ok(());
        }
        let mut hr = HRESULT(0);
        let mut object = None;
        operation.GetActivateResult(&mut hr, &mut object)?;
        hr.ok()?;
        let Some(object) = object else { return Ok(()) };
        let client: IAudioClient = object.cast()?;
        let format = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 2,
            nSamplesPerSec: 44100,
            nAvgBytesPerSec: 176400,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            2000000,
            0,
            &format,
            None,
        )?;
        let audio: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let _ = tx.try_send(Event::Ready);
        let mut detector = Detector::default();
        while matches!(
            stop.recv_timeout(Duration::from_millis(8)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            while audio.GetNextPacketSize()? > 0 {
                let (mut ptr, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                audio.GetBuffer(&mut ptr, &mut frames, &mut flags, None, None)?;
                let energy = if ptr.is_null()
                    || frames == 0
                    || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0
                {
                    0.0
                } else {
                    // The shared stream above is interleaved signed 16-bit stereo.
                    let samples =
                        std::slice::from_raw_parts(ptr.cast::<i16>(), frames as usize * 2);
                    samples
                        .iter()
                        .map(|v| (*v as f64 / 32768.0).powi(2))
                        .sum::<f64>()
                        / samples.len() as f64
                };
                audio.ReleaseBuffer(frames)?;
                let now = Instant::now();
                if detector.onset(energy, now) {
                    let _ = tx.try_send(Event::Onset(now));
                }
            }
        }
        client.Stop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merged_audio_needs_four_aligned_confirmed_falls() {
        let sounds = [140, 340, 540, 740];
        let falls = [100, 175, 290, 500, 695];
        assert!(merged_punches(&sounds, &[100], &falls));
        assert!(merged_punches(&sounds, &[100, 500], &falls));
        assert!(!merged_punches(&sounds, &[100], &falls[..4]));
        assert!(!merged_punches(&sounds, &[100, 400], &falls));
        assert!(!merged_punches(&sounds, &[], &falls));
    }
    #[test]
    fn only_assist_one_missing_drop_with_aligned_sounds() {
        let sounds = [140, 400, 670, 930];
        assert!(matches_punches(&sounds, &[110, 365, 635]));
        assert!(matches_punches(&sounds, &[110, 635, 900]));
        assert!(!matches_punches(&sounds, &[110, 365]));
        assert!(!matches_punches(&sounds, &[300, 700, 940]));
        assert!(!matches_punches(&sounds[..3], &[110, 365, 635]));
        assert!(!matches_punches(&[140, 400, 670, 700], &[110, 365, 635]));
        assert!(!matches_punches(
            &[140, 400, 670, 930, 1200],
            &[110, 365, 635]
        ));
    }
    #[test]
    fn steady_noise_and_echo_are_not_extra_punches() {
        let mut detector = Detector::default();
        let t = Instant::now();
        for _ in 0..30 {
            detector.onset(0.001, t);
        }
        assert!(!detector.onset(0.001, t + Duration::from_millis(200)));
        assert!(detector.onset(0.05, t + Duration::from_millis(250)));
        detector.onset(0.001, t + Duration::from_millis(275));
        assert!(!detector.onset(0.05, t + Duration::from_millis(300)));
    }
    #[test]
    #[ignore = "requires Windows Audio"]
    fn process_loopback_opens_and_closes() {
        let pid = std::env::var("MIGHTY_RUST_TEST_ROBLOX_PID")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(std::process::id);
        let (tx, events) = mpsc::sync_channel(64);
        let (cancel, stop) = mpsc::channel();
        let worker = std::thread::spawn(move || unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            let result = capture(pid, tx, stop);
            CoUninitialize();
            result.unwrap();
        });
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(4)),
            Ok(Event::Ready)
        ));
        if pid != std::process::id() {
            match events.recv_timeout(Duration::from_secs(4)) {
                Ok(Event::Onset(_)) => println!("Received an audio transient"),
                Err(mpsc::RecvTimeoutError::Timeout) => println!("Stream open, no transient"),
                _ => panic!("Capture stopped"),
            }
        }
        drop(cancel);
        worker.join().unwrap();
    }
}
