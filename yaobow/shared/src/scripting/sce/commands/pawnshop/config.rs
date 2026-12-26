use anyhow::{Context, Result, ensure};

// Native HockShopLevel.hsl parser, 0x522225. Group zero is ANY. The other
// groups begin at offsets 0x48, 0x78 and 0xa8 in each 0xdc-byte record.
const POLICIES: [&str; 4] = ["any", "catholicon", "chandlery", "jewellery"];
const FLAGS: [&str; 7] = [
    "sale",
    "buy",
    "meloncutting",
    "dealin",
    "invest",
    "rest",
    "exhibit",
];
const CATEGORIES: [&str; 3] = ["resume", "attack", "ancient"];
const MODIFIERS: [&str; 3] = ["periodplus", "accrualplus", "unhockplus"];

#[derive(Debug, Clone, Default)]
pub(super) struct Level {
    pub flags: u8,
    pub discount: f32,
    pub min: usize,
    pub max: usize,
    pub rate: f32,
    pub weights: [[[f32; 3]; 3]; 4],
    count: usize,
    chances: [[usize; 3]; 4],
}

impl Level {
    pub fn quotas(&self, policy: usize, mut roll: impl FnMut() -> usize) -> [usize; 3] {
        let mut quotas = [0; 3];
        let mut left = self.count;
        // 0x52111e. Each class gets its own draw, stopping on the first hit.
        // A full miss retries the same slot. Bound retries for non-retail data.
        for _ in 0..self.count * 1024 {
            if let Some(index) = self.chances[policy]
                .iter()
                .position(|&n| n > 0 && roll() < n)
            {
                quotas[index] += 1;
                left -= 1;
                if left == 0 {
                    break;
                }
            }
        }
        quotas
    }
}

fn ratio(value: &str) -> Result<f32> {
    let number: f32 = value.parse()?;
    ensure!((0.0..=1.0).contains(&number), "invalid HSL ratio {value}");
    Ok(number)
}

pub(super) fn parse(text: &str) -> Result<[Level; 5]> {
    let mut levels: [Level; 5] = Default::default();
    let mut seen = [false; 5];
    let mut level = None;
    let mut group = None;
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or_default().trim();
        let Some((key, value)) = line.split_once('$') else {
            let name = line.to_ascii_lowercase();
            if let Some(i) = ["hl_e", "hl_d", "hl_c", "hl_b", "hl_a"]
                .iter()
                .position(|&s| s == name)
            {
                ensure!(!seen[i], "duplicate HSL level {name}");
                seen[i] = true;
                level = Some(i);
                group = None;
            } else if name == "#" {
                level = None;
                group = None;
            } else if name == "*" || name == "&" {
                group = None;
            } else {
                let sub = name.strip_prefix("dividend_");
                if let Some(i) = POLICIES.iter().position(|&s| s == sub.unwrap_or(&name)) {
                    group = Some((i, sub.is_some()));
                }
            }
            continue;
        };
        let Some(index) = level else { continue };
        let level = &mut levels[index];
        let key = key.trim().to_ascii_lowercase();
        let value = value
            .split_once('&')
            .context("unterminated HSL value")?
            .0
            .trim();
        if let Some((policy, dividend)) = group {
            if dividend {
                // 0x52283e..0x5229ac and the three following tables store
                // lo/mi/hi in reverse order. Script value 0 is high/long.
                let (prefix, modifier) = key.split_once('_').context("invalid HSL modifier")?;
                let row = MODIFIERS
                    .iter()
                    .position(|&s| s == modifier)
                    .context("unknown HSL modifier")?;
                let column = ["hi", "mi", "lo"]
                    .iter()
                    .position(|&s| s == prefix)
                    .context("unknown HSL tier")?;
                let weight: f32 = value.parse()?;
                ensure!(weight.is_finite(), "invalid HSL weight");
                level.weights[policy][row][column] = weight;
            } else if let Some(i) = CATEGORIES.iter().position(|&s| s == key) {
                let percent = (f64::from(ratio(value)?) * 100.0).trunc() as f32;
                level.chances[policy][i] = (percent * 10.24).round_ties_even() as usize;
            }
        } else if let Some(i) = FLAGS.iter().position(|&s| s == key) {
            if value.parse::<i32>()? != 0 {
                level.flags |= 1 << i;
            }
        } else {
            match key.as_str() {
                "buydiscount" => level.discount = ratio(value)?,
                "propnum" => level.count = value.parse()?,
                "disminnum" => level.min = value.parse()?,
                "dismaxnum" => level.max = value.parse()?,
                "basedividend" => level.rate = ratio(value)?,
                _ => {}
            }
        }
    }
    ensure!(seen.into_iter().all(|v| v), "incomplete HSL grade table");
    for level in &levels {
        if level.flags & super::BUY != 0 {
            ensure!(
                (1..=50).contains(&level.count)
                    && level.min < level.max
                    && level.max <= 50
                    && level.discount > 0.0
                    && !level.chances.contains(&[0; 3]),
                "invalid HSL stock configuration"
            );
        }
    }
    Ok(levels)
}
