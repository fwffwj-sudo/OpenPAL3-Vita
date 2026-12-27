use super::*;
use crate::openpal3::ui_art::{Art, Tile};

type Color = [f32; 4];
const PAPER: Color = [0.97, 0.98, 0.92, 1.];
const GOLD: Color = [1., 0.84, 0.43, 1.];
const CYAN: Color = [0.49, 0.96, 0.97, 1.];
const INK: Color = [0.015, 0.072, 0.12, 0.94];
const SECTORS: [(f32, Color, &str); 5] = [
    (180., [0.24, 0.52, 0.91, 1.], "0%"),
    (270., [0.92, 0.29, 0.56, 1.], "30%"),
    (318.6, [0.95, 0.54, 0.21, 1.], "50%"),
    (354.2, [0.96, 0.89, 0.18, 1.], "75%"),
    (359., [0.95, 0.13, 0.18, 1.], "100%"),
];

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
        let strip = (478.0..536.).contains(&y);
        let back = before && strip && (490.0..670.).contains(&x);
        let action = if before { (290.0..470.).contains(&x) } else { (360.0..600.).contains(&x) };
        let body = match self.phase {
            Phase::Rules | Phase::Prompt => (202.0..758.).contains(&x) && (136.0..406.).contains(&y),
            Phase::Spin => (284.0..676.).contains(&x) && (72.0..464.).contains(&y),
            Phase::Result => false,
            Phase::Status => (0.0..960.).contains(&x) && (0.0..478.).contains(&y),
        };
        (body || (strip && action), back)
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
        let [w, h] = ui.io().display_size;
        draw.add_rect([0., 0.], [w, h], [0.015, 0.04, 0.08, 0.38]).filled(true).build();

        let (title, action) = match self.phase {
            Phase::Rules => ("宿营", "○  继续"),
            Phase::Prompt => ("宿营", "○  开始"),
            Phase::Spin if self.wheel.braking => ("宿营轮盘", "指针减速中"),
            Phase::Spin => ("宿营轮盘", "○  停止"),
            Phase::Result => ("宿营结果", "○  查看队伍"),
            Phase::Status if self.status_ready(assets, saved) => ("队伍状态", "○  返回场景"),
            Phase::Status => ("队伍状态", "恢复中"),
        };
        panel(384., 14., 192., 44.);
        text(480., 36., GOLD, title);
        if matches!(self.phase, Phase::Rules | Phase::Prompt) {
            if let Some(bg) = tile(art, "Remark") {
                paint(bg, 200., 138., 560., 266.);
            } else {
                panel(200., 138., 560., 266.);
            }
            if self.phase == Phase::Rules {
                text(480., 155., CYAN, "宿营说明");
                text(480., 211., PAPER, "轮盘停止后，按指针所在的颜色恢复全队的精。");
                text(480., 250., GOLD, "四个头像相同时，该队员另有奖励");
                text(480., 291., PAPER, "景天、长卿　精、气、神全满");
                text(480., 329., PAPER, "雪见、龙葵、紫萱　好感增加，额外恢复一次精");
            } else {
                text(480., 155., CYAN, "操作方法");
                text(480., 225., GOLD, "按确认键启动轮盘，再按一次让指针减速。");
                text(480., 272., PAPER, "指针会继续转动一段距离才停下。");
                text(480., 322., PAPER, "启动前可按×离开，启动后本轮必定结算。");
            }
            panel(290., 479., 180., 52.);
            panel(490., 479., 180., 52.);
            text(380., 505., GOLD, action);
            text(580., 505., PAPER, "×  离开");
            return;
        }

        panel(360., 479., 240., 52.);
        text(480., 505., GOLD, action);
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

        let polar = |angle: f32, radius| {
            let (sin, cos) = angle.to_radians().sin_cos();
            pos(480. + sin * radius, 268. - cos * radius)
        };
        panel(54., 144., 170., 248.);
        text(139., 174., CYAN, "全队恢复精");
        let table = tile(art, "TurnTable");
        if let Some(bg) = table {
            paint(bg, 284., 72., 392., 392.);
        }
        let mut from = 0.;
        for (i, (to, color, label)) in SECTORS.into_iter().enumerate() {
            let y = 214. + i as f32 * 36.;
            draw.add_rect(pos(86., y - 8.), pos(104., y + 8.), color).filled(true).build();
            text(153., y, PAPER, label);
            if table.is_none() {
                while from < to {
                    let end = (from + 4f32).min(to);
                    draw.add_triangle(pos(480., 268.), polar(from, 135.), polar(end, 135.), color)
                        .filled(true).build();
                    from = end;
                }
            }
            from = to;
        }
        if let Some(heads) = self.wheel.heads {
            for (i, (x, y)) in [(480., 110.), (322., 268.), (480., 426.), (638., 268.)]
                .into_iter().enumerate()
            {
                let id = heads[i];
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
            let corner = |x, y| pos(480. + x * cos - y * sin, 268. + x * sin + y * cos);
            draw.add_image_quad(
                needle.id,
                corner(-22., -90.), corner(22., -90.),
                corner(22., 90.), corner(-22., 90.),
            ).uv([u, v], [s, v], [s, t], [u, t]).build();
        } else {
            draw.add_line(pos(480., 268.), polar(angle, 107.), GOLD).thickness(5.).build();
        }

        panel(701., 174., 228., 188.);
        if self.phase == Phase::Result {
            text(815., 211., GOLD, &format!("全队恢复精 {}%", self.wheel.percent()));
            if let Some(role) = self.wheel.matched() {
                text(815., 256., CYAN, &format!("{}头像出现四次", NAMES[role as usize]));
                if matches!(role, 0 | 4) {
                    text(815., 307., PAPER, "精、气、神全满");
                } else {
                    text(815., 292., PAPER, "好感增加 10");
                    text(815., 326., PAPER, &format!("额外恢复精 {}%", self.wheel.percent()));
                }
            } else {
                text(815., 284., PAPER, "本轮无额外奖励");
            }
        } else if self.wheel.braking {
            text(815., 247., CYAN, "指针正在减速");
            text(815., 292., PAPER, "停稳后结算");
        } else {
            text(815., 235., GOLD, "按确认键停止");
            text(815., 275., PAPER, "指针有惯性");
            text(815., 310., PAPER, "记得提前按下");
        }
    }
}
