use std::{fs, io, path::PathBuf, time::Instant};

pub const MODES: [&str; 7] = [
    "Striking Power",
    "Striking Speed",
    "Bench Press",
    "Barbell Squat",
    "Solo Durability",
    "Treadmill · Stamina",
    "Treadmill · Running Speed",
];

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Totals {
    pub time: u64,
    pub food: u64,
    pub modes: [u64; 7],
}

impl Totals {
    fn encode(&self) -> String {
        let mut data = format!("{} {}", self.time, self.food);
        for ms in self.modes {
            data.push_str(&format!(" {ms}"));
        }
        data
    }
    fn parse(data: &str) -> io::Result<Self> {
        let values = data
            .split_whitespace()
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(io::Error::other)?;
        if values.len() != 9 {
            return Err(io::Error::other("Invalid macro totals"));
        }
        Ok(Self {
            time: values[0],
            food: values[1],
            modes: values[2..].try_into().unwrap(),
        })
    }
}

use std::collections::BTreeMap;
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::{
        SystemInformation::GetLocalTime,
        Time::{FileTimeToSystemTime, SystemTimeToFileTime},
    },
};

const DAY_MS: u64 = 86_400_000;
// Calendar days from 1601-01-01 (a Monday). Treat local fields as a civil
// date, so the grid stays aligned through daylight saving transitions.
fn local_day() -> (u32, u64) {
    let mut local = SYSTEMTIME::default();
    let mut ft = FILETIME::default();
    unsafe {
        GetLocalTime(&mut local);
        SystemTimeToFileTime(&local, &mut ft);
    }
    let ms = (u64::from(ft.dwHighDateTime) << 32 | u64::from(ft.dwLowDateTime)) / 10_000;
    ((ms / DAY_MS) as u32, ms % DAY_MS)
}
pub fn calendar(day: u32) -> (u16, &'static str, u16) {
    let ticks = u64::from(day) * DAY_MS * 10_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut dt = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&ft, &mut dt);
    }
    let month = [
        "", "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][dt.wMonth as usize];
    (dt.wDay, month, dt.wYear)
}

pub struct Activity {
    pub today: u32,
    pub since: u32,
    pub days: BTreeMap<u32, [u64; 7]>,
    dirty: bool,
}
impl Activity {
    fn new(today: u32) -> Self {
        Self {
            today,
            since: today,
            days: BTreeMap::new(),
            dirty: true,
        }
    }
    fn record(&mut self, (day, elapsed): (u32, u64), delta: u64, mode: Option<usize>) {
        let before = if self.today + 1 == day {
            delta.saturating_sub(elapsed)
        } else {
            0
        };
        self.today = day;
        let Some(i) = mode else {
            return;
        };
        if delta == 0 {
            return;
        }
        if before > 0 {
            self.days.entry(day - 1).or_default()[i] += before;
        }
        if delta > before {
            self.days.entry(day).or_default()[i] += delta - before;
        }
        self.dirty = true;
    }
    fn encode(&self) -> String {
        use std::fmt::Write;
        let mut data = format!("{}\n", self.since);
        for (day, times) in &self.days {
            write!(&mut data, "{day}").unwrap();
            for ms in times {
                write!(&mut data, " {ms}").unwrap();
            }
            data.push('\n');
        }
        data
    }
    fn parse(raw: &str, today: u32) -> Option<Self> {
        let mut lines = raw.lines();
        let mut board = Self::new(today);
        board.since = lines.next()?.parse().ok()?;
        for line in lines {
            let mut items = line.split_whitespace();
            let day = items.next()?.parse().ok()?;
            let times = items
                .map(str::parse)
                .collect::<Result<Vec<u64>, _>>()
                .ok()?;
            board.days.insert(day, times.try_into().ok()?);
        }
        board.dirty = false;
        Some(board)
    }
}
pub struct Stats {
    path: PathBuf,
    started: Instant,
    saved: u64,
    pub active: Option<usize>,
    pub session: Totals,
    pub total: Totals,
    pub activity: Activity,
    pub failed: bool,
}

impl Stats {
    pub fn load() -> io::Result<Self> {
        let dir = PathBuf::from(
            std::env::var_os("LOCALAPPDATA")
                .ok_or_else(|| io::Error::other("Missing LOCALAPPDATA"))?,
        )
        .join("MightyRust");
        fs::create_dir_all(&dir)?;
        let path = dir.join("totals.txt");
        let total = match fs::read_to_string(&path) {
            Ok(data) => Totals::parse(&data)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Totals::default(),
            Err(e) => return Err(e),
        };
        let mut stats = Self::new(path, total);
        match fs::read_to_string(stats.path.with_extension("days")) {
            Ok(raw) => {
                stats.activity = Activity::parse(&raw, stats.activity.today)
                    .ok_or_else(|| io::Error::other("Invalid activity data"))?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(stats)
    }
    fn new(path: PathBuf, total: Totals) -> Self {
        Self {
            path,
            total,
            session: Totals::default(),
            activity: Activity::new(local_day().0),
            started: Instant::now(),
            saved: 0,
            active: None,
            failed: false,
        }
    }
    fn advance(&mut self, ms: u64) {
        let delta = ms.saturating_sub(self.session.time);
        self.activity.record(local_day(), delta, self.active);
        for counts in [&mut self.session, &mut self.total] {
            counts.time += delta;
            if let Some(i) = self.active {
                counts.modes[i] += delta;
            }
        }
    }
    pub fn tick(&mut self) -> bool {
        let old = self.session.time / 1000;
        self.advance(self.started.elapsed().as_millis() as u64);
        if self.session.time - self.saved >= 5000 {
            self.save();
        }
        old != self.session.time / 1000
    }
    pub fn set_farming(&mut self, mode: Option<usize>) {
        if self.active != mode {
            self.tick();
            self.active = mode;
            self.save();
        }
    }
    pub fn save(&mut self) {
        self.saved = self.session.time;
        let tmp = self.path.with_extension("tmp");
        self.failed = fs::write(&tmp, self.total.encode())
            .and_then(|_| fs::rename(tmp, &self.path))
            .is_err();
        if self.activity.dirty {
            let tmp = self.path.with_extension("days.tmp");
            self.activity.dirty = fs::write(&tmp, self.activity.encode())
                .and_then(|_| fs::rename(tmp, self.path.with_extension("days")))
                .is_err();
            self.failed |= self.activity.dirty;
        }
    }
}

pub fn clock(ms: u64) -> String {
    let sec = ms / 1000;
    format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
}

#[test]
fn separate_active_and_idle_time() {
    let mut stats = Stats::new(PathBuf::new(), Totals::default());
    stats.advance(1000);
    stats.active = Some(5);
    stats.advance(4500);
    stats.active = Some(6);
    stats.advance(6000);
    assert_eq!(stats.total.time, 6000);
    assert_eq!(stats.total.modes[5..], [3500, 1500]);

    assert_eq!(Totals::parse(&stats.total.encode()).unwrap(), stats.total);
}
#[test]
fn food_and_time_persist() {
    let path = std::env::temp_dir().join(format!("mighty-rust-test-{}.txt", std::process::id()));
    let mut s = Stats::new(path.clone(), Totals::default());
    s.advance(1234);
    s.total.food = 1;
    s.save();
    let data = Totals::parse(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!((data.food, data.time), (1, 1234));
    fs::remove_file(path.with_extension("days")).unwrap();
    fs::remove_file(path).unwrap();
}

#[test]
fn daily_history_splits_midnight_and_ignores_idle() {
    let mut board = Activity::new(10000);
    board.record((10000, 100), 100, None);
    assert!(board.days.is_empty());
    board.record((10001, 300), 800, Some(1));
    board.record((10001, 900), 600, Some(0));
    let saved = Activity::parse(&board.encode(), 10002).unwrap();
    assert_eq!(saved.since, 10000);
    assert_eq!(saved.days[&10000][1], 500);
    assert_eq!(saved.days[&10001][..2], [600, 300]);
    assert_eq!(calendar(0), (1, "Jan", 1601));
    assert_eq!(calendar(134774), (1, "Jan", 1970));
}
