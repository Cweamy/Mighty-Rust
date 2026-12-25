use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Zero chooses the highest unlocked weight on each new round.
    pub level: u8,
    pub protein: bool,
}

impl Options {
    pub fn load(dir: &Path) -> [Self; 2] {
        let text = fs::read_to_string(dir.join("lifting.txt")).unwrap_or_default();
        let mut lines = text.lines();
        std::array::from_fn(|_| {
            let mut fields = lines.next().unwrap_or_default().split_whitespace();
            let level = fields
                .next()
                .and_then(|s| s.parse().ok())
                .filter(|&n| n <= 6)
                .unwrap_or_default();
            Self {
                level,
                protein: fields.next() == Some("1"),
            }
        })
    }
    pub fn save(dir: &Path, options: [Self; 2]) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let rows = options.map(|o| format!("{} {}", o.level, u8::from(o.protein)));
        fs::write(dir.join("lifting.txt"), rows.join("\n"))
    }
    pub fn choose(self, available: u8) -> Result<u8, &'static str> {
        if available == 0 {
            return Err("All six weights are locked");
        }
        if self.level > available {
            return Err("Selected level is locked");
        }
        Ok(if self.level == 0 {
            available
        } else {
            self.level
        })
    }
}
