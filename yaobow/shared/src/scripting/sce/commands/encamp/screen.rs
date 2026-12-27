use super::*;
use crate::openpal3::ui_art::{Art, Flex, Tile};
use common::store_ext::StoreExt2;

type Color = [f32; 4];
const PAPER: Color = [0.97, 0.98, 0.92, 1.];
const GOLD: Color = [1., 0.84, 0.43, 1.];
const CYAN: Color = [0.49, 0.96, 0.97, 1.];
const INK: Color = [0.015, 0.072, 0.12, 0.94];
const SECTORS: [(f32, Color); 5] = [
    (180., [0.24, 0.52, 0.91, 1.]),
    (270., [0.92, 0.29, 0.56, 1.]),
    (318.6, [0.95, 0.54, 0.21, 1.]),
    (354.2, [0.96, 0.89, 0.18, 1.]),
    (359., [0.95, 0.13, 0.18, 1.]),
];

// Keep the right side clear for the party, fire and moon.
const CENTER: [f32; 2] = [390., 334.];
const RADIUS: f32 = 190.;
const INTRO: [f32; 4] = [120., 157., 520., 230.];
const PROMPT: [f32; 4] = [230., 178., 304., 120.];
const BACK: [f32; 4] = [828., 478., 108., 44.];
const NEXT: [f32; 4] = [704., 478., 112., 44.];
const ACTION: [f32; 4] = [786., 478., 150., 44.];

pub(super) fn intro(assets: &AssetManager) -> String {
    assets.vfs().read_to_end_from_gbk("/basedata/basedata/AssisLang.lang").ok()
        .and_then(|text| text.lines().find_map(|line| {
            let (key, body) = line.split_once('$')?;
            let (value, _) = body.split_once('&')?;
            (key.trim() == "Lang152" && !value.trim().is_empty()).then(|| value.trim().to_owned())
        }))
        .unwrap_or_else(|| "宿营时转动轮盘，按指针停下的区域恢复全队的精。".into())
}

struct View {
    scale: f32,
    origin: [f32; 2],
}

impl View {
    fn new(ui: &Ui) -> Self {
        let [w, h] = ui.io().display_size;
        let scale = (w / 960.).min(h / 544.).max(0.001);
        Self { scale, origin: [(w - scale * 960.) * 0.5, (h - scale * 544.) * 0.5] }
    }

    fn pos(&self, x: f32, y: f32) -> [f32; 2] {
        [self.origin[0] + x * self.scale, self.origin[1] + y * self.scale]
    }
}

fn tile(art: Option<&Art>, name: &str) -> Option<Tile> {
    art?.atlas(&format!("subgame/encampment/{name}.tga"))
}

impl Camp {
    pub(super) fn hit(&self, ui: &Ui) -> (bool, bool) {
        let v = View::new(ui);
        let [mx, my] = ui.io().mouse_pos;
        let x = (mx - v.origin[0]) / v.scale;
        let y = (my - v.origin[1]) / v.scale;
        let before = matches!(self.phase, Phase::Rules | Phase::Prompt);
        let inside = |[l, t, w, h]: [f32; 4]| (l..l + w).contains(&x) && (t..t + h).contains(&y);
        let body = match self.phase {
            Phase::Rules => inside(INTRO),
            Phase::Prompt => inside(PROMPT),
            Phase::Spin => (x - CENTER[0]).hypot(y - CENTER[1]) <= RADIUS,
            Phase::Result => false,
            Phase::Status => inside([0., 0., 960., 544.]),
        };
        (body || inside(if before { NEXT } else { ACTION }), before && inside(BACK))
    }

    // 0x52c480 releases the status page when any HP bar has finished.
    pub(super) fn status_ready(&self, assets: &AssetManager, saved: &PersistentState) -> bool {
        let data = assets.stats_data();
        self.age > 2. || saved.party().members().any(|role| {
            let Some(stats) = saved.stats().character(role) else { return true };
            let Some(max) = saved.stats().attributes(role, &data) else { return true };
            self.age * 0.5 > stats.current().hp as f32 / max.hp.max(1) as f32
        })
    }

    pub(super) fn draw(&self, ui: &Ui, assets: &AssetManager, saved: &PersistentState) {
        let v = View::new(ui);
        let pos = |x, y| v.pos(x, y);
        let draw = ui.get_foreground_draw_list();
        let art = assets.ui_art();
        let art = art.as_deref();
        let panel = |x, y, w, h| {
            draw.add_rect(pos(x, y), pos(x + w, y + h), INK)
                .rounding(9.).filled(true).build();
            draw.add_rect(pos(x, y), pos(x + w, y + h), [0.31, 0.73, 0.82, 0.74])
                .rounding(9.).build();
        };
        let text = |x, y, color: Color, s: &str| {
            let [cx, cy] = pos(x, y);
            // The Vita font atlas does not contain U+25CB. Draw the
            // confirm ring separately instead of showing a question mark.
            let label = s.strip_prefix("○  ");
            let [w, h] = ui.calc_text_size(label.unwrap_or(s));
            let mut left = cx - w * 0.5;
            if label.is_some() {
                left += h * 0.65;
                draw.add_circle([left - h * 0.82, cy], h * 0.34, color)
                    .thickness(2.).build();
            }
            draw.add_text([left.round(), (cy - h * 0.5).round()], color, label.unwrap_or(s));
        };
        let paint = |tile: Tile, x, y, w, h| {
            tile.paint(&draw, pos(x, y), [w * v.scale, h * v.scale]);
        };
        let note = |[x, y, w, h]: [f32; 4]| {
            if let Some(frame) = Flex::load(assets, "note") {
                frame.paint(&draw, pos(x, y), [w * v.scale, h * v.scale], 16. * v.scale);
            } else {
                panel(x, y, w, h);
            }
        };
        let button = |[x, y, w, h]: [f32; 4], label, color| {
            panel(x, y, w, h);
            text(x + w * 0.5, y + h * 0.5, color, label);
        };
        let action = match self.phase {
            Phase::Rules => "○  继续",
            Phase::Prompt => "○  开始",
            Phase::Spin if self.wheel.braking => "指针减速中",
            Phase::Spin => "○  停止",
            Phase::Result => "○  查看队伍",
            Phase::Status if self.status_ready(assets, saved) => "○  返回场景",
            Phase::Status => "恢复中",
        };
        if matches!(self.phase, Phase::Rules | Phase::Prompt) {
            let ([x, y, w, h], margin, body) = if self.phase == Phase::Rules {
                let [x, y, w, h] = INTRO;
                if let Some(bg) = tile(art, "Remark") {
                    paint(bg, x, y, w, h);
                } else {
                    panel(x, y, w, h);
                }
                (INTRO, 56., self.intro.as_str())
            } else {
                note(PROMPT);
                (PROMPT, 24., "轮盘旋转开始后按确认键令其停止。指针停止的区域决定恢复量多少。")
            };
            let mut wrapped = String::new();
            let mut width = 0.;
            for ch in body.chars() {
                let advance = ui.calc_text_size(ch.encode_utf8(&mut [0; 4]))[0];
                if width + advance > (w - 2. * margin) * v.scale {
                    wrapped.push('\n');
                    width = 0.;
                }
                width += advance;
                wrapped.push(ch);
            }
            let [left, middle] = pos(x + margin, y + h * 0.5);
            let top = middle - ui.calc_text_size(&wrapped)[1] * 0.5;
            draw.add_text([left.round(), top.round()], [0.1, 1., 1., 1.], wrapped);
            button(NEXT, action, GOLD);
            button(BACK, "×  离开", PAPER);
            return;
        }

        button(ACTION, action, GOLD);
        if self.phase == Phase::Status {
            let data = assets.stats_data();
            let count = saved.party().members().count() as f32;
            let width = (910. / count.max(1.)).min(194.);
            for (i, role) in saved.party().members().enumerate() {
                let x = 480. + (i as f32 + 0.5 - count * 0.5) * width;
                if let Some(bg) = tile(art, "BlanceBk") {
                    paint(bg, x - width * 0.5 + 3., 124., width - 6., 286.);
                } else {
                    panel(x - width * 0.5 + 3., 124., width - 6., 286.);
                }
                text(x, 143., GOLD, NAMES[role as usize]);
                if let Some(head) = tile(art, &format!("head{role}")) {
                    paint(head, x - 34., 168., 68., 68.);
                }
                let Some(member) = saved.stats().character(role) else { continue };
                let Some(max) = saved.stats().attributes(role, &data) else { continue };
                let current = member.current();
                for (name, y, value, limit, color) in [
                    ("精", 268., current.hp, max.hp, [1., 0.54, 0.32, 1.]),
                    ("神", 334., current.mp, max.mp, CYAN),
                ] {
                    let fraction = (value as f32 / limit.max(1) as f32).clamp(0., 1.);
                    let shown = fraction.min(self.age * 0.5);
                    let amount = (shown * limit as f32).round_ties_even() as i32;
                    text(x, y, PAPER, &format!("{name}  {amount}/{limit}"));
                    draw.add_rect(pos(x - 68., y + 21.), pos(x + 68., y + 28.), [0., 0., 0., 0.75])
                        .filled(true).build();
                    draw.add_rect(pos(x - 68., y + 21.), pos(x - 68. + shown * 136., y + 28.), color)
                        .filled(true).build();
                }
            }
            return;
        }

        let [cx, cy] = CENTER;
        let polar = |angle: f32, radius| {
            let (sin, cos) = angle.to_radians().sin_cos();
            pos(cx + sin * radius, cy - cos * radius)
        };
        if let Some(bg) = tile(art, "TurnTable") {
            paint(bg, cx - RADIUS, cy - RADIUS, RADIUS * 2., RADIUS * 2.);
        } else {
            let mut from = 0.;
            for (to, color) in SECTORS {
                while from < to {
                    let end = (from + 4f32).min(to);
                    draw.add_triangle(pos(cx, cy), polar(from, 105.), polar(end, 105.), color)
                        .filled(true).build();
                    from = end;
                }
            }
        }
        if let Some(heads) = self.wheel.heads {
            for (id, (dx, dy)) in heads.into_iter().zip([(0., -153.), (-153., 0.), (0., 153.), (153., 0.)]) {
                let (x, y) = (cx + dx, cy + dy);
                if let Some(head) = tile(art, &format!("head{id}")) {
                    paint(head, x - 32., y - 32., 64., 64.);
                } else {
                    text(x, y, PAPER, NAMES[id as usize]);
                }
            }
        }
        let angle = -self.wheel.angle;
        if let Some(needle) = tile(art, "Pointer") {
            let [u, v, s, t] = needle.uv;
            let (sin, cos) = angle.to_radians().sin_cos();
            let corner = |x, y| pos(cx + x * cos - y * sin, cy + x * sin + y * cos);
            draw.add_image_quad(
                needle.id,
                corner(-22., -90.), corner(22., -90.),
                corner(22., 90.), corner(-22., 90.),
            ).uv([u, v], [s, v], [s, t], [u, t]).build();
        } else {
            draw.add_line(pos(cx, cy), polar(angle, 100.), GOLD).thickness(5.).build();
        }

        if self.phase == Phase::Result {
            let percent = self.wheel.percent();
            note([631., 370., 304., 98.]);
            text(783., 402., GOLD, &format!("全队恢复精 {percent}%"));
            let bonus = match self.wheel.matched() {
                Some(role @ (0 | 4)) => format!("{}精、气、神全满", NAMES[role as usize]),
                Some(role) => format!("{}好感 +10，另恢复精 {percent}%", NAMES[role as usize]),
                None => "本轮无额外奖励".into(),
            };
            text(783., 437., CYAN, &bonus);
        }
    }
}
