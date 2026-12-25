use super::*;
use image::{GrayImage, Luma};
use std::{
    io::{self, Write},
    sync::mpsc::{self, SyncSender},
    thread,
};

fn white(frame: &Frame, x: usize, y: usize) -> bool {
    let [_, r, g, b] = frame.0[800 * y + x].to_be_bytes();
    r.min(g).min(b) > 180 && r.max(g).max(b) - r.min(g).min(b) < 40
}
// Locate the fixed "Players:" lettering even when the header is centered differently.
fn header(f: &Frame) -> Option<(usize, usize)> {
    const LABEL: [u64; 14] = [
        287,
        307,
        291,
        291,
        984021754147,
        10063414858035,
        10038182451487,
        142577533187,
        280219926787,
        554087002371,
        9899935830275,
        10038181140739,
        1241617846531,
        829401706755,
    ];
    for y in 68..80 {
        for x in 560..584 {
            let mut diff = 0;
            let mut missing = 0;
            for (j, &mask) in LABEL.iter().enumerate() {
                let row = (0..44).fold(0u64, |v, i| v | (u64::from(white(f, x + i, y + j)) << i));
                // Bright sky can show through the negative space of the label.
                missing += (mask & !row).count_ones();
                diff += (row ^ mask).count_ones();
                if diff > 140 || missing > 38 {
                    break;
                }
            }
            if diff <= 38 || (missing <= 16 && diff <= 140) {
                return Some((x, y));
            }
        }
    }
    None
}
fn digits(f: &Frame, (x, y): (usize, usize)) -> GrayImage {
    GrayImage::from_fn(86, 27, |i, j| {
        Luma([
            if (5..=79).contains(&i) && white(f, x - 5 + i as usize, y + j as usize - 5) {
                0
            } else {
                255
            },
        ])
    })
}
fn total(img: &GrayImage) -> Option<usize> {
    // The condensed font loses the final digit at some scales.
    let wide = image::imageops::resize(img, 140, 27, image::imageops::FilterType::Triangle);
    [&wide, img].into_iter().find_map(|input| {
        crate::overlay::ocr_pair(input, [3, 5], |s| {
            s.trim()
                .rsplit([':', ' '])
                .next()?
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=200).contains(n))
        })
    })
}
#[derive(Clone)]
struct Row {
    y: i32,
    ink: [u8; 180],
}
impl Row {
    fn same(&self, b: &Self) -> bool {
        let mut diff = 0;
        let mut sum = 0;
        for (&a, &v) in self.ink.iter().zip(&b.ink) {
            diff += a.abs_diff(v) as u32;
            sum += u32::from(a) + u32::from(v);
        }
        diff * 5 < sum
    }
}
fn rows(f: &Frame) -> Vec<Row> {
    let mut out = vec![];
    let mut first = 0;
    for y in 100..436 {
        let lit = y < 435 && (556..736).filter(|&x| white(f, x, y)).take(4).count() == 4;
        if lit && first == 0 {
            first = y
        }
        if !lit && first != 0 {
            if (7..=20).contains(&(y - first)) && first > 101 && y < 435 {
                let ink = std::array::from_fn(|i| {
                    (first..y).filter(|&j| white(f, 556 + i, j)).count() as u8
                });
                if ink.iter().map(|&v| u32::from(v)).sum::<u32>() >= 60 {
                    out.push(Row {
                        y: ((first + y) / 2) as i32,
                        ink,
                    });
                }
            }
            first = 0;
        }
    }
    if out.len() > 2 {
        let ys = out.iter().map(|r| r.y).collect::<Vec<_>>();
        let score = |y: i32| {
            ys.iter()
                .filter(|&&a| ((a - y + 4).rem_euclid(36)) <= 8)
                .count()
        };
        let best = ys.iter().map(|&y| score(y)).max().unwrap();
        out.retain(|r| score(r.y) * 2 >= best);
    }
    out
}

// Capture only the Roblox client. The encoder never blocks movement or holds input.
struct Shot {
    frame: Vec<u32>,
    hover: Option<i32>,
}
fn encode(rx: mpsc::Receiver<Shot>, dir: PathBuf) -> io::Result<()> {
    fs::create_dir_all(&dir)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let base = dir.join(format!("Roster-{stamp}"));
    let mut child = crate::recording::ffmpeg()
        .args([
            "-n",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            "800x598",
            "-framerate",
            "7",
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-threads",
            "2",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(base.with_extension("mp4"))
        .spawn()?;
    let result = (|| -> io::Result<()> {
        let mut input = child.stdin.take().unwrap();
        for (n, shot) in rx.into_iter().enumerate() {
            let mut img = image::RgbImage::from_fn(800, 599, |x, y| {
                let [_, r, g, b] = shot.frame[(800 * y + x) as usize].to_be_bytes();
                image::Rgb([r, g, b])
            });
            if n == 0 {
                img.save(base.with_extension("png"))
                    .map_err(io::Error::other)?;
            }
            if let Some(y) = shot.hover {
                for j in y - 9..=y + 9 {
                    for i in 549..553 {
                        img.put_pixel(i, j as u32, image::Rgb([255, 65, 75]));
                    }
                }
            }
            input.write_all(&img.as_raw()[..800 * 598 * 3])?;
        }
        Ok(())
    })();
    let ok = child.wait()?.success();
    result?;
    if !ok {
        return Err(io::Error::other("Encoder failed"));
    }
    Ok(())
}
fn point(game: HWND, x: i32, y: i32) -> bool {
    unsafe {
        let mut p = POINT { x, y };
        if GetForegroundWindow() != game
            || crate::ClientToScreen(game, &mut p) == 0
            || WindowFromPoint(p) != game
            || !absolute_move(p)
        {
            return false;
        }
        mouse_event(MOUSEEVENTF_MOVE, 0, 0, 0, 0);
        let mut actual = POINT::default();
        GetCursorPos(&mut actual) != 0
            && (p.x - actual.x).abs() < 6
            && (p.y - actual.y).abs() < 6
            && WindowFromPoint(actual) == game
            && GetForegroundWindow() == game
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Start,
    Read,
    Wheel,
    Next,
    Recheck(Row),
    Park,
    Hover {
        row: Row,
        x: i32,
        ticks: u8,
        verified: u8,
    },
}
const MAX_PAGES: u32 = 3;
fn wheel_delta(top: bool, scrolls: u32) -> Option<i32> {
    if top {
        Some(120 * 20)
    } else {
        (scrolls < MAX_PAGES).then_some(-360)
    }
}
fn new_rows(page: &[Row], seen: &[Row], missed: &[Row]) -> std::collections::VecDeque<Row> {
    page.iter()
        .filter(|r| !seen.iter().chain(missed).any(|s| s.same(r)))
        .cloned()
        .collect()
}
fn stationary(a: &[Row], b: &[Row]) -> bool {
    !a.is_empty()
        && a.len() == b.len()
        && a.iter()
            .zip(b)
            .filter(|(r, s)| (r.y - s.y).abs() <= 3 && r.same(s))
            .count()
            * 4
            >= 3 * a.len()
}
fn revealed(page: &[Row], row: &Row) -> bool {
    page.iter()
        .any(|r| (r.y - row.y).abs() <= 5 && !row.same(r))
}
fn at(game: HWND, x: i32, y: i32) -> bool {
    let mut p = POINT { x, y };
    let mut actual = POINT::default();
    unsafe {
        GetForegroundWindow() == game
            && crate::ClientToScreen(game, &mut p) != 0
            && GetCursorPos(&mut actual) != 0
            && WindowFromPoint(actual) == game
            && (actual.x - p.x).abs() <= 6
            && (actual.y - p.y).abs() <= 6
    }
}
#[derive(Default)]
pub(crate) struct Scan {
    pub enabled: bool,
    pub status: String,
    started: Option<u64>,
    done: bool,
    writer: Option<SyncSender<Shot>>,
    encoder: Option<thread::JoinHandle<io::Result<()>>>,
    count: Option<thread::JoinHandle<Option<usize>>>,
    target: Option<usize>,
    seen: Vec<Row>,
    phase: Phase,
    previous: Vec<Row>,
    before_scroll: Option<Vec<Row>>,
    missed: Vec<Row>,
    pending: std::collections::VecDeque<Row>,
    top: bool,
    tab: Option<crate::eat::windows::Pending>,
    opened: bool,
    missing_since: Option<u64>,
    count_at: u64,
    blocked: u8,
    ready: u64,
    pub allow_turn: u64,
    scrolls: u32,
}
impl Scan {
    pub fn poll(&mut self) {
        if self.encoder.as_ref().is_some_and(|j| j.is_finished()) {
            let ok = self.encoder.take().unwrap().join().is_ok_and(|r| r.is_ok());
            if !ok {
                self.finish("Video failed");
            }
        }
    }
    fn finish(&mut self, why: &str) {
        self.writer = None;
        self.done = true;
        self.phase = Phase::Start;
        self.tab = None;
        self.status = format!(
            "{why} · {}/{}",
            self.seen.len(),
            self.target
                .map_or_else(|| "?".to_owned(), |v| v.to_string())
        );
    }
    pub fn stop(&mut self) {
        if self.started.take().is_some() && !self.done {
            self.finish("Interrupted")
        }
        self.tab = None;
    }
    pub fn released(&mut self, now: u64) {
        if self.writer.is_some() {
            self.ready = self.ready.max(now + 150);
            self.allow_turn = 0;
        }
    }
    pub fn free(&self, now: u64) -> bool {
        self.started.is_none() || self.done || now < self.allow_turn
    }
    pub fn done(&self) -> bool {
        self.started.is_some() && self.done
    }
    pub fn complete(&self) -> bool {
        self.started.is_some() && self.done && self.encoder.is_none()
    }
    pub fn step(&mut self, game: HWND, f: &Frame, now: u64, turning: bool, waiting: bool) {
        let bar = f.hotbar_view();
        if bar.inventory {
            return;
        }
        if self.started.is_none() {
            if self.encoder.is_some() {
                return;
            }
            self.started = Some(now);
            self.done = false;
            self.ready = 0;
            self.allow_turn = 0;
            self.scrolls = 0;
            self.phase = Phase::Start;
            self.top = true;
            self.missed.clear();
            self.previous.clear();
            self.pending.clear();
            self.before_scroll = None;
            self.opened = false;
            self.missing_since = None;
            self.count_at = 0;
            self.blocked = 0;
            self.target = None;
            self.count = None;
            self.seen.clear();
            self.status = "Looking for Players".into();
        }
        if self.done {
            return;
        }
        let elapsed = now - self.started.unwrap();
        if elapsed > 42000 {
            self.finish("Timed out");
            return;
        }
        if let Some(key) = &mut self.tab {
            let Some(ok) = key.poll(game) else { return };
            self.tab = None;
            if !ok {
                self.finish("Tab interrupted");
                return;
            }
        }
        let Some(pos) = header(f) else {
            let missing = now - *self.missing_since.get_or_insert(now);
            if self.writer.is_none()
                && !self.opened
                && missing >= 350
                && !turning
                && !pressed(VK_TAB)
                && !pressed(VK_RBUTTON)
            {
                self.tab = crate::eat::windows::Pending::key(game, VK_TAB);
                if self.tab.is_some() {
                    self.opened = true;
                    self.status = "Opening players".into();
                }
            }
            if missing > 3000 {
                self.finish("List hidden")
            }
            return;
        };
        self.missing_since = None;
        if self.count.is_none() && now >= self.count_at {
            let img = digits(f, pos);
            self.count = Some(thread::spawn(move || total(&img)));
            self.count_at = now + 2500;
        }
        if self.writer.is_none() {
            let Some(root) = std::env::var_os("USERPROFILE") else {
                self.finish("No video folder");
                return;
            };
            let (tx, rx) = mpsc::sync_channel(6);
            self.encoder = Some(thread::spawn(move || {
                encode(rx, PathBuf::from(root).join("Videos").join("Mighty Rust"))
            }));
            self.writer = Some(tx);
        }
        if self.count.as_ref().is_some_and(|j| j.is_finished()) {
            self.target = self
                .count
                .take()
                .unwrap()
                .join()
                .ok()
                .flatten()
                .or(self.target);
        }
        if let Some(tx) = &self.writer {
            match tx.try_send(Shot {
                frame: f.0.clone(),
                hover: match &self.phase {
                    Phase::Hover { row, .. } => Some(row.y),
                    _ => None,
                },
            }) {
                Ok(()) => {}
                Err(_) => {
                    self.finish("Recording stalled");
                    return;
                }
            }
        }
        if now < self.ready || turning || pressed(VK_RBUTTON) {
            return;
        }
        if self.blocked > 0 {
            if !point(game, 525, 230) {
                self.blocked += 1;
                if self.blocked >= 8 {
                    self.finish("Cursor locked");
                }
                return;
            }
            self.blocked = 0;
            self.ready = now + 180;
            return;
        }
        let page = rows(f);
        let count = self.target.map_or_else(|| "?".into(), |n| n.to_string());
        self.status = format!("Players {}/{}", self.seen.len(), count);
        match std::mem::take(&mut self.phase) {
            Phase::Start => {
                // One upward sweep, even when the last test ended at the bottom.
                self.aim_scroll(game, now);
            }
            Phase::Wheel => {
                if !at(game, 694, 244) {
                    self.aim_scroll(game, now);
                    return;
                }
                let Some(delta) = wheel_delta(self.top, self.scrolls) else {
                    self.finish("Page limit");
                    return;
                };
                unsafe { mouse_event(MOUSEEVENTF_WHEEL, 0, 0, delta, 0) }
                if !self.top {
                    self.scrolls += 1;
                }
                self.top = false;
                self.phase = Phase::Park;
                self.ready = now + 310;
                self.status = "Scrolling list".into();
            }
            Phase::Park => {
                if !point(game, 525, 230) {
                    self.finish("Cursor blocked");
                    return;
                }
                self.previous.clear();
                self.phase = Phase::Read;
                self.ready = now + 230;
            }
            Phase::Read => {
                if !stationary(&page, &self.previous) {
                    self.previous = page;
                    self.phase = Phase::Read;
                    self.status = "Waiting for rows".into();
                    return;
                }
                if let Some(before) = self.before_scroll.take()
                    && stationary(&page, &before)
                {
                    self.finish(if self.target == Some(self.seen.len()) {
                        "Scanned"
                    } else {
                        "List stopped"
                    });
                    return;
                }
                self.pending = new_rows(&page, &self.seen, &self.missed);
                self.next_row(game, now);
            }
            Phase::Next => self.next_row(game, now),
            Phase::Recheck(row) => {
                // The initial page can contain a username left over from a scroll.
                // Read its normal label again with the pointer outside the list.
                if let Some(fresh) = page.iter().find(|r| (r.y - row.y).abs() <= 5) {
                    if !point(game, 608, fresh.y) {
                        self.finish("Cursor blocked");
                        return;
                    }
                    self.phase = Phase::Hover {
                        row: fresh.clone(),
                        x: 608,
                        ticks: 0,
                        verified: 0,
                    };
                } else {
                    self.missed.push(row);
                    self.next_row(game, now)
                }
            }
            Phase::Hover {
                row,
                x,
                ticks,
                verified,
            } => {
                let valid = at(game, x, row.y) && revealed(&page, &row);
                let verified = if valid { verified + 1 } else { 0 };
                if verified >= 2 {
                    self.seen.push(row);
                } else if ticks < 4 {
                    let x = if ticks == 1 && !valid && x != 608 {
                        636
                    } else {
                        x
                    };
                    if ticks == 1 && !valid && !point(game, x, row.y) {
                        self.finish("Cursor blocked");
                        return;
                    }
                    self.phase = Phase::Hover {
                        row,
                        x,
                        ticks: ticks + 1,
                        verified,
                    };
                    return;
                } else if x != 608 {
                    if !point(game, 503, 250) {
                        self.finish("Cursor blocked");
                        return;
                    }
                    self.phase = Phase::Recheck(row);
                    self.ready = now + 280;
                    return;
                } else {
                    self.missed.push(row);
                }
                // Only yield at a completed hover. Don't stall a stationary
                // list scan or make a queued flick wait another four names.
                if self.yield_after_hover(waiting) {
                    self.allow_turn = now + 210;
                    self.ready = now + 250;
                    self.phase = Phase::Next;
                } else {
                    self.next_row(game, now);
                }
            }
        }
    }
    fn yield_after_hover(&self, waiting: bool) -> bool {
        waiting
            && !self.pending.is_empty()
            && (self.seen.len() + self.missed.len()).is_multiple_of(2)
    }
    fn aim_scroll(&mut self, game: HWND, now: u64) {
        if !point(game, 694, 244) {
            self.finish("Cursor blocked");
            return;
        }
        self.phase = Phase::Wheel;
        self.ready = now + 130;
    }
    fn next_row(&mut self, game: HWND, now: u64) {
        if let Some(row) = self.pending.pop_front() {
            if !point(game, 590, row.y) {
                self.pending.push_front(row);
                self.phase = Phase::Next;
                self.blocked = 1;
                self.status = "Waiting for cursor".into();
                return;
            }
            self.phase = Phase::Hover {
                row,
                x: 590,
                ticks: 0,
                verified: 0,
            };
            return;
        }
        if self.target == Some(self.seen.len()) && self.missed.is_empty() {
            self.finish("Scanned");
        } else if self.scrolls >= MAX_PAGES {
            self.finish("Page limit");
        } else {
            self.before_scroll = Some(std::mem::take(&mut self.previous));
            self.aim_scroll(game, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "local server header images"]
    fn real_counts() {
        for n in [26, 27, 28, 29] {
            let img = image::open(format!("target/header{n}.png"))
                .unwrap()
                .to_rgb8();
            let f = Frame(
                img.pixels()
                    .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                    .collect(),
            );
            assert_eq!(total(&digits(&f, header(&f).unwrap())), Some(n));
        }
    }
    #[test]
    fn queued_turn_waits_for_two_completed_hovers() {
        let mut scan = Scan::default();
        let row = Row {
            y: 130,
            ink: [5; 180],
        };
        scan.pending.push_back(row.clone());
        scan.seen.push(row.clone());
        assert!(!scan.yield_after_hover(true));
        scan.seen.push(row);
        assert!(!scan.yield_after_hover(false));
        assert!(scan.yield_after_hover(true));
        scan.pending.clear();
        assert!(!scan.yield_after_hover(true));
    }
    #[test]
    fn bounds_page_advances() {
        assert_eq!(wheel_delta(true, 0), Some(2400));
        for n in 0..3 {
            assert_eq!(wheel_delta(false, n), Some(-360));
        }
        assert_eq!(wheel_delta(false, 3), None);
    }
    #[test]
    fn stable_hover_and_scroll() {
        let r = Row {
            y: 122,
            ink: [5; 180],
        };
        let page = [
            r.clone(),
            Row {
                y: 160,
                ink: [9; 180],
            },
        ];
        assert!(stationary(&page, &page));
        assert!(!revealed(&page, &r));
        let other = [
            Row {
                y: 123,
                ink: [10; 180],
            },
            page[1].clone(),
        ];
        assert!(revealed(&other, &r));
        assert!(!stationary(&page, &other));
        assert!(!revealed(&[], &r));
    }
    #[test]
    #[ignore = "local recording frames"]
    fn previous_clip() {
        let pages: Vec<_> = (1..=6)
            .map(|n| {
                let img = image::open(format!("target/scan{n}.png"))
                    .unwrap()
                    .to_rgb8();
                let f = Frame(
                    img.pixels()
                        .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                        .collect(),
                );
                assert!(header(&f).is_some());
                rows(&f)
            })
            .collect();
        assert!(revealed(&pages[1], &pages[0][0]));
        assert!(stationary(&pages[0], &pages[2]));
        for n in 3..=5 {
            assert!(!stationary(&pages[n - 1], &pages[n]));
        }
    }
    #[test]
    #[ignore = "local roster screenshots"]
    fn pages() {
        let (tx, rx) = mpsc::channel();

        let mut seen: Vec<Row> = vec![];
        for i in 0..2 {
            let img = image::open(format!("target/list{i}.png"))
                .unwrap()
                .to_rgb8();
            let f = Frame(
                img.pixels()
                    .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                    .collect(),
            );
            let pos = header(&f).unwrap();
            tx.send(Shot {
                frame: f.0.clone(),
                hover: None,
            })
            .unwrap();
            let page = rows(&f);
            println!(
                "{pos:?} {:?} {:?}",
                total(&digits(&f, pos)),
                page.iter().map(|r| r.y).collect::<Vec<_>>()
            );
            assert_eq!(page.len(), 9);
            assert_eq!(
                new_rows(&page, &seen, &[]).len(),
                if i == 0 { 9 } else { 8 }
            );
            for row in &page {
                tx.send(Shot {
                    frame: f.0.clone(),
                    hover: Some(row.y),
                })
                .unwrap();
            }
            assert_eq!(total(&digits(&f, pos)), Some(19));
            for row in page {
                if !seen.iter().any(|s| s.same(&row)) {
                    seen.push(row)
                }
            }
        }
        assert_eq!(seen.len(), 17);
        drop(tx);
        encode(rx, PathBuf::from("target/roster-test")).unwrap();
    }
}
