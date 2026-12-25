pub(crate) mod capture;
pub(crate) mod desktop;
use crate::{HWND, is_player};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SECONDS: usize = 15;
const FPS: u64 = 15;
const ENCODERS: [(&str, &str); 4] = [
    ("h264_nvenc", "NVENC"),
    ("h264_qsv", "Quick Sync"),
    ("h264_amf", "AMD"),
    ("libx264", "CPU"),
];

#[derive(Default)]
struct Buffer {
    header: Vec<u8>,
    parts: VecDeque<Arc<Vec<u8>>>,
    encoder: &'static str,
    paused: bool,
    fps: f32,
}

impl Buffer {
    fn push(&mut self, part: Vec<u8>) {
        if self.parts.len() == SECONDS {
            self.parts.pop_front();
        }
        self.parts.push_back(Arc::new(part));
    }
}

#[derive(Default)]
struct Session {
    stop: AtomicBool,
    failed: AtomicBool,
    buffer: Mutex<Buffer>,
}

#[derive(Default)]
pub struct Recorder {
    session: Option<Arc<Session>>,
    save: Option<thread::JoinHandle<io::Result<()>>>,
    pub message: &'static str,
}

impl Recorder {
    pub fn busy(&self) -> bool {
        self.enabled() || self.save.is_some()
    }
    pub fn enabled(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| !s.failed.load(Ordering::Relaxed))
    }
    pub fn toggle(&mut self, game: HWND) {
        self.message = "";
        if self.enabled() {
            self.stop();
            return;
        }
        let session = Arc::new(Session::default());
        self.session = Some(session.clone());
        let handle = game as usize;
        thread::spawn(move || {
            unsafe {
                use windows_sys::Win32::UI::HiDpi::*;
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            for (codec, label) in ENCODERS {
                if session.stop.load(Ordering::Relaxed) {
                    return;
                }
                *session.buffer.lock().unwrap() = Buffer::default();
                if record(handle as HWND, &session, codec, label).is_ok() {
                    return;
                }
            }
            session.failed.store(true, Ordering::Relaxed);
        });
    }
    fn stop(&mut self) {
        if let Some(s) = self.session.take() {
            s.stop.store(true, Ordering::Relaxed);
        }
    }
    pub fn status(&self) -> String {
        let Some(s) = &self.session else {
            return "Off".into();
        };
        if s.failed.load(Ordering::Relaxed) {
            return "Check FFmpeg".into();
        }
        let b = s.buffer.lock().unwrap();
        if b.paused {
            "Paused".into()
        } else if b.encoder.is_empty() {
            "Starting".into()
        } else {
            format!("{}   {} s   {:.1} FPS", b.encoder, b.parts.len(), b.fps)
        }
    }
    pub fn poll(&mut self) {
        if self.save.as_ref().is_some_and(|job| job.is_finished()) {
            self.message = if matches!(self.save.take().unwrap().join(), Ok(Ok(()))) {
                "Saved to Videos / Mighty Rust"
            } else {
                "Could not save clip"
            };
        }
    }
    pub fn save(&mut self) {
        if self.save.is_some() {
            return;
        }
        let Some(s) = &self.session else { return };
        let b = s.buffer.lock().unwrap();
        if b.parts.is_empty() {
            self.message = "Waiting for video";
            return;
        }
        let header = b.header.clone();
        let parts = b.parts.clone();
        self.message = "Saving clip...";
        self.save = Some(thread::spawn(move || export(header, parts)));
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
        if let Some(job) = self.save.take() {
            let _ = job.join();
        }
    }
}

pub(crate) fn ffmpeg() -> Command {
    let mut cmd = Command::new("ffmpeg.exe");
    cmd.creation_flags(0x08000000)
        .args(["-hide_banner", "-loglevel", "error"])
        .stdin(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

// FFmpeg emits a small initialization header and independently decodable
// one-second fragments. Keep complete moof/mdat pairs, never raw video.
fn collect(mut stream: impl Read, session: &Session, label: &'static str) -> io::Result<()> {
    let mut part = Vec::new();
    loop {
        let mut head = [0u8; 8];
        stream.read_exact(&mut head)?;
        let size = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        if !(8..=4_000_000).contains(&size) || part.len() + size > 4_000_000 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let start = part.len();
        part.extend_from_slice(&head);
        part.resize(start + size, 0);
        stream.read_exact(&mut part[start + 8..])?;
        match &head[4..] {
            b"moov" => {
                let mut b = session.buffer.lock().unwrap();
                b.header = std::mem::take(&mut part);
                b.encoder = label;
            }
            b"mdat" => session
                .buffer
                .lock()
                .unwrap()
                .push(std::mem::take(&mut part)),
            _ => {}
        }
    }
}

fn record(game: HWND, session: &Session, codec: &str, label: &'static str) -> io::Result<()> {
    let mut cmd = ffmpeg();
    cmd.args([
        "-f",
        "rawvideo",
        "-pix_fmt",
        "bgra",
        "-s",
        "800x599",
        "-framerate",
        &FPS.to_string(),
        "-i",
        "pipe:0",
        "-an",
        "-filter_threads",
        "1",
        "-vf",
        "pad=800:600,format=nv12",
        "-c:v",
        codec,
    ]);
    match codec {
        "libx264" => {
            cmd.args([
                "-threads",
                "2",
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-sc_threshold",
                "0",
            ]);
        }
        "h264_nvenc" => {
            cmd.args([
                "-preset",
                "p2",
                "-tune",
                "ll",
                "-zerolatency",
                "1",
                "-forced-idr",
                "1",
                "-no-scenecut",
                "1",
            ]);
        }
        _ => {}
    }
    let mut child = cmd
        .args([
            "-force_key_frames",
            "expr:gte(t,n_forced*1)",
            "-g",
            "15",
            "-bf",
            "0",
            "-b:v",
            "1500k",
            "-maxrate",
            "2000k",
            "-bufsize",
            "2000k",
            "-movflags",
            "+frag_keyframe+empty_moov+default_base_moof",
            "-flush_packets",
            "1",
            "-f",
            "mp4",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let output = child.stdout.take().unwrap();
    let mut input = child.stdin.take().unwrap();
    thread::scope(|scope| {
        let reader = scope.spawn(move || collect(output, session, label));
        let period = Duration::from_secs(1) / FPS as u32;
        let mut next = Instant::now();
        let mut sampled = next;
        let mut frames = 0;
        let mut check = next;
        let mut capture = capture::Capture::default();
        let result = loop {
            if session.stop.load(Ordering::Relaxed) {
                break Ok(());
            }
            if reader.is_finished() {
                break Err(io::ErrorKind::BrokenPipe.into());
            }
            let now = Instant::now();
            if now >= check {
                if !is_player(game) {
                    break Err(io::ErrorKind::NotFound.into());
                }
                check = now + Duration::from_secs(1);
            }
            if let Some(bytes) = capture.frame(game) {
                if let Err(err) = input.write_all(bytes) {
                    break Err(err);
                }
                let mut b = session.buffer.lock().unwrap();
                b.paused = false;
                frames += 1;
                if sampled.elapsed() >= Duration::from_secs(2) {
                    b.fps = frames as f32 / sampled.elapsed().as_secs_f32();
                    sampled = Instant::now();
                    frames = 0;
                }
            } else {
                session.buffer.lock().unwrap().paused = true;
                thread::sleep(Duration::from_millis(200));
                next = Instant::now();
                continue;
            }
            next += period;
            let now = Instant::now();
            if now > next {
                next = now;
            } else {
                thread::sleep(next - now);
            }
        };
        drop(input);
        let _ = child.kill();
        let _ = child.wait();
        result
    })
}

fn export(header: Vec<u8>, parts: VecDeque<Arc<Vec<u8>>>) -> io::Result<()> {
    let dir = PathBuf::from(std::env::var_os("USERPROFILE").ok_or(io::ErrorKind::NotFound)?)
        .join("Videos")
        .join("Mighty Rust");
    fs::create_dir_all(&dir)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = dir.join(format!("Roblox-{stamp}.mp4"));
    let mut child = ffmpeg()
        .args([
            "-n",
            "-i",
            "pipe:0",
            "-c",
            "copy",
            "-movflags",
            "+faststart",
        ])
        .arg(path)
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let result = input
        .write_all(&header)
        .and_then(|_| parts.iter().try_for_each(|p| input.write_all(p)));
    drop(input);
    let status = child.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other("MP4 export failed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_keeps_only_complete_recent_fragments() {
        let session = Session::default();
        let mut data = Vec::new();
        let mut append = |kind: &[u8], id| {
            data.extend_from_slice(&9u32.to_be_bytes());
            data.extend_from_slice(kind);
            data.push(id);
        };
        append(b"ftyp", 0);
        append(b"moov", 0);
        for i in 1..=20 {
            append(b"moof", i);
            append(b"mdat", i);
        }
        append(b"moof", 21);
        assert_eq!(
            collect(data.as_slice(), &session, "Test")
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
        let b = session.buffer.lock().unwrap();
        assert_eq!(b.header.len(), 18);
        assert_eq!(b.parts.len(), 15);
        assert_eq!(b.parts.front().unwrap().last(), Some(&6));
        assert_eq!(b.parts.back().unwrap().last(), Some(&20));
    }

    #[test]
    fn replay_starts_disabled_and_rejects_invalid_boxes() {
        let r = Recorder::default();
        assert!(!r.enabled());
        let s = Session::default();
        assert_eq!(
            collect(&[255u8; 8][..], &s, "Test").unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}

#[test]
#[ignore = "Records a local Roblox clip. Run only for an explicit recording test."]
fn live_replay_export() {
    let game = crate::find_player();
    assert!(!game.is_null());
    let mut r = Recorder::default();
    r.toggle(game);
    for _ in 0..21 {
        thread::sleep(Duration::from_secs(1));
        println!(
            "{} {:?} {:?} minimized={}",
            r.status(),
            game,
            crate::dimensions(game),
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(game) }
        );
    }
    assert_eq!(
        r.session
            .as_ref()
            .unwrap()
            .buffer
            .lock()
            .unwrap()
            .parts
            .len(),
        SECONDS
    );
    r.save();
    r.stop();
    assert!(r.save.take().unwrap().join().unwrap().is_ok());
}
