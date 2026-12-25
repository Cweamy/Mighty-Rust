use crate::combat::HEALTH_AREA;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Meter {
    #[default]
    Hidden,
    Red,
    Pixels(u8),
}

type Color = (i32, i32, i32);

impl Meter {
    pub fn pixels(self) -> Option<u8> {
        match self {
            Self::Pixels(n) => Some(n),
            _ => None,
        }
    }

    pub fn read(rgb: impl Fn(i32, i32) -> Color) -> Self {
        let a = HEALTH_AREA;
        let mut widths = [0u8; HEALTH_AREA.h as usize];
        let mut valid = 0;
        let mut red = 0;
        for y in a.y..a.y + a.h {
            let row = |x| rgb(x, y);
            if red_gradient(&row) {
                red += 1;
            } else if let Some(n) = width(row) {
                widths[valid] = n;
                valid += 1;
            }
        }
        if red >= 3 {
            return Self::Red;
        }
        if valid < 3 {
            return Self::Hidden;
        }
        let rows = &mut widths[..valid];
        rows.sort_unstable();
        let mid = rows[valid / 2];
        // Discard obscured rows, but never pick between contradictory edges.
        if rows.iter().any(|&n| n.abs_diff(mid) > 4) {
            return Self::Hidden;
        }
        Self::Pixels(mid)
    }
}

// A downed character can have a full-width red-to-orange gradient. It is
// distinct from both normal HP and the muted red trail behind a damage tick.
fn red_gradient(rgb: &impl Fn(i32) -> Color) -> bool {
    let red = |(r, g, b): Color| r >= 75 && r > 2 * g && g <= 35 && b <= 30;
    let (r, g, b) = rgb(218);
    red(rgb(30)) && red(rgb(55)) && r >= 65 && r > g + 20 && g > b + 8
}

// The damage trail starts near #a13d3d and fades toward the #434343
// empty track. Also accept the darker tones under translucent Roblox chat.
// Check channel differences to exclude the orange end of the live gradient.
fn spent((r, g, b): Color) -> bool {
    let gray = (30..=92).contains(&r) && r.max(g).max(b) - r.min(g).min(b) <= 9;
    let red = (121..=201).contains(&r)
        && (27..=96).contains(&g)
        && (25..=98).contains(&b)
        && (g - b).abs() <= 26
        && r >= g.max(b) + 42;
    let fading = (28..=78).contains(&g) && (g - b).abs() <= 10 && r > g && r <= 180 && r <= 3 * g;
    gray || red || fading
}

fn bright((r, g, b): Color) -> bool {
    g > 86 && g > b + 34 && r.max(g) > 145 && b < 96
}

fn width(rgb: impl Fn(i32) -> Color) -> Option<u8> {
    let a = HEALTH_AREA;
    let mut streak = 0;
    let mut edge = None;
    let mut filled = 0;
    let mut last = 0;
    let mut shaded = 0;
    let mut orange = false;
    let mut green = false;
    // Scan left to right. Red and grey belong to the same depleted run.
    // Keep its first pixel, not the transition from the red trail to grey.
    for i in 0..a.w {
        let p @ (r, g, b) = rgb(a.x + i);
        if spent(p) {
            streak += 1;
            if streak == 3 || i + 1 == a.w {
                edge = Some(i + 1 - streak);
                break;
            }
            continue;
        }
        streak = 0;
        let lit = bright(p);
        if lit || ((24..=80).contains(&b) && g >= 46 && g > b + 13 && r.max(g) >= 69) {
            filled += 1;
            last = i + 1;
            shaded += i32::from(!lit);
            orange |= r > g + 10;
            green |= g > r + 10;
        }
    }
    if shaded > 4 && !(orange && green) {
        return None;
    }
    let Some(n) = edge else {
        // No red/grey can also mean the HUD is gone. Only a clearly filled
        // meter reaching the right edge can authorize a full-health start.
        return (filled >= a.w - 10 && last >= a.w - 3).then_some(last as u8);
    };
    if filled * 4 < n * 3 {
        return None;
    }
    // Ignore effects after the edge. Three sparse probes only veto a broad
    // second band of health, or a few grey pixels in front of a blank HUD.
    let tail = a.w - n;
    if tail >= 12 {
        let probes = [n + tail / 2, n + 3 * tail / 4, a.w - 3].map(|i| rgb(a.x + i));
        if probes.into_iter().all(bright)
            || (n == 0 && probes.into_iter().filter(|&p| spent(p)).count() < 2)
        {
            return None;
        }
    }
    Some(n as u8)
}
