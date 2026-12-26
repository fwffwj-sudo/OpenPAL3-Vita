use super::*;
use crate::openpal3::{
    asset_manager::AssetManager,
    ui_art::{Canvas, Tile},
};

const ROLES: [&str; 5] = ["jingtian", "xuejian", "longkui", "zixuan", "changqing"];

pub(in crate::openpal3::combat) fn tile(a: &AssetManager, name: &str) -> Option<Tile> {
    a.ui_art()?.loose(a, &format!("combat/{name}"))
}

// The reference viewport is 1280 by 768. Use its pixel pitch, but anchor
// directly to the screen edges so wider framebuffers do not shift the HUD.
fn hud_canvas(ui: &Ui) -> Canvas {
    let [w, h] = ui.io().display_size;
    let scale = (w / 1280.).min(h / 768.).max(0.001);
    Canvas {
        origin: [w * 0.10, h - 99. * scale],
        scale,
    }
}

const STRIDE: f32 = 212.;
const BUTTONS: [(&str, &str, f32, f32); 10] = [
    ("attack", "击", 76., 76.),
    ("magic", "术", 21., 76.),
    ("skill", "技", 76., 21.),
    ("item", "物", 76., 132.),
    ("defence", "防", 131., 76.),
    ("flee", "逃", 111., 111.),
    ("ai", "AI", 41., 41.),
    ("lineup", "阵", 41., 111.),
    ("protect", "援", 111., 41.),
    ("mj", "魔剑技", 205., 76.),
];

fn digits(ui: &Ui, a: &AssetManager, c: Canvas, center: f32, y: f32, value: i32, tint: [f32; 4]) {
    let text = value.max(0).to_string();
    let x = center - text.len() as f32 * 6.;
    let draw = ui.get_background_draw_list();
    let Some(font) = a.ui_art().and_then(|art| art.loose(a, "gbdata/number")) else {
        draw.add_text(c.pos(x, y), tint, text);
        return;
    };
    for (i, d) in text.bytes().enumerate() {
        let d = d - b'0';
        let (u, v) = ((d % 4) as f32 / 4., (d / 4) as f32 / 3.);
        let l = x + 12. * i as f32;
        draw.add_image(font.id, c.pos(l, y), c.pos(l + 12., y + 15.6))
            .uv_min([u, v])
            .uv_max([u + 0.25, v + 1. / 3.])
            .col(tint)
            .build();
    }
}

impl BattleUi {
    pub(super) fn native_hud(
        &mut self,
        a: &AssetManager,
        ui: &Ui,
        commands: &BattleCommands,
        names: &[String; ACTOR_SLOTS],
        next: Option<usize>,
        idle: [bool; ACTOR_SLOTS],
        resolving: bool,
    ) -> bool {
        let Some(track) = tile(a, "attacksequen/back") else {
            return false;
        };
        let Some(bar) = tile(a, "state/progbar") else {
            return false;
        };
        let c = hud_canvas(ui);
        let battle = commands.battle();
        let mut col = 0;
        for (slot, name) in ROLES.iter().enumerate() {
            let Some(actor) = battle.actor(slot) else {
                continue;
            };
            let x = col as f32 * STRIDE;
            col += 1;
            let first = slot == 0;
            let Some(panel) = tile(
                a,
                if first {
                    "state/statepanel0"
                } else {
                    "state/statepanel"
                },
            ) else {
                return false;
            };
            let dx = if first { 0. } else { -13. };
            let base = x + dx;
            c.paint(ui, panel, x, 0.);
            if let Some(face) = tile(a, &format!("state/{name}")) {
                c.paint(ui, face, base + 41., 6.);
            }
            if let Some(label) = tile(a, &format!("state/{name}name")) {
                c.paint(ui, label, base + 37., 30.);
            }
            if first {
                if let Some(sword) = tile(a, "state/swordbar") {
                    c.paint(ui, sword, x + 17., 10.);
                }
                if let Some(charge) = actor.magic_sword_charge
                    && charge.charge > 0.
                    && let Some(fill) = tile(a, "state/sword")
                {
                    let skip = fill.size[1] * (1. - (charge.charge / 200.).clamp(0., 1.));
                    c.paint(
                        ui,
                        fill.crop(0., skip, fill.size[0], fill.size[1] - skip),
                        x + 21.,
                        14. + skip,
                    );
                }
            }
            let now = actor.vitals.current;
            let max = actor.vitals.maximum;
            for (kind, value, limit, offset, y, color) in [
                ("hp", now.hp, max.hp, 119., 19., [1., 0.76, 0.59, 1.]),
                ("gp", now.qi, max.qi, 128., 45., [0.60, 0.88, 1., 1.]),
                ("mp", now.mp, max.mp, 121., 73., [0.84, 0.66, 1., 1.]),
            ] {
                let l = base + offset;
                c.paint(ui, bar, l, y);
                if value > 0
                    && let Some(fill) = tile(a, &format!("state/progbar_{kind}"))
                {
                    c.paint(
                        ui,
                        fill.fraction(value as f32 / limit.max(1) as f32),
                        l + 2.,
                        y + 2.,
                    );
                }
                digits(ui, a, c, l + 40., y - 10., value, color);
            }
            if let Some(key) = match actor.control_label() {
                Some("定") => Some("stable"),
                Some("封") => Some("bound"),
                Some("禁") => Some("forbid"),
                Some("眠") => Some("sleep"),
                Some("乱") => Some("chaos"),
                Some("狂") => Some("mad"),
                _ => None,
            } && let Some(icon) = tile(a, &format!("state/specstate/{key}"))
            {
                c.paint(ui, icon, x + 7., 0.);
            }
            if self.source.is_none()
                && !resolving
                && idle[slot]
                && next == Some(slot)
                && c.hit(ui, x, 0., 207., 99.)
                && ui.is_mouse_clicked(imgui::MouseButton::Left)
                && !ui.io().want_capture_mouse
            {
                self.select_source(commands, slot);
            }
        }
        let c = Canvas {
            origin: [
                ui.io().display_size[0] * 0.9 - 316. * c.scale,
                14. * c.scale,
            ],
            ..c
        };
        c.paint(ui, track, 0., 0.);
        let data = a.stats_data();
        for slot in (0..ACTOR_SLOTS).filter(|s| Some(*s) != next).chain(next) {
            let Some(actor) = battle.actor(slot) else {
                continue;
            };
            if !actor.vitals.enabled || actor.vitals.removed || actor.vitals.current.hp <= 0 {
                continue;
            }
            let Some(meter) = battle.timeline().meter(slot) else {
                continue;
            };
            let model = super::super::arena::party_battle_model(slot).or_else(|| {
                actor
                    .role_id
                    .and_then(|id| data.combat_role(id))
                    .map(|def| def.model.as_str())
            });
            // Ready marker is at 208px, where the original track turns purple.
            let phase = meter_fraction(meter);
            let x = if phase < 0.5 {
                10. + phase * 396.
            } else {
                208. + (phase - 0.5) * 176.
            };
            let y = if slot < 5 { 9. } else { 36. };
            if let Some(icon) = model.and_then(|m| tile(a, &format!("attacksequen/{m}"))) {
                c.paint(ui, icon, x - icon.size[0] * 0.5, y - icon.size[1] * 0.5);
            } else if c.hit(ui, x - 12., y - 12., 24., 24.) {
                ui.tooltip_text(&names[slot]);
            }
        }
        true
    }

    pub(super) fn wheel(
        &mut self,
        a: &AssetManager,
        ui: &Ui,
        commands: &BattleCommands,
        source: usize,
        defend: bool,
        escape: bool,
        formation: bool,
        pad: &super::super::trial::TrialInput,
    ) -> bool {
        let Some(back) = tile(a, "control/back") else {
            return false;
        };
        let Some(actor) = commands.battle().actor(source) else {
            return false;
        };
        let charge = actor
            .magic_sword_charge
            .as_ref()
            .filter(|s| source == 0 && s.spell_id != 0);
        let protect = commands.battle().can_open_protect(source);
        let enabled = [
            !Self::attack_targets(commands, source).is_empty(),
            !actor.silenced(),
            true,
            !actor.item_sealed(),
            defend,
            escape && !actor.item_sealed(),
            true,
            formation,
            protect,
            charge.is_some_and(|s| s.can_release()),
        ];
        let c = hud_canvas(ui);
        let col = (0..source)
            .filter(|&s| commands.battle().actor(s).is_some())
            .count();
        let (x, y) = (9. + STRIDE * col as f32, -173.);
        c.paint(ui, back, x, y);
        // The atlas and gamepad use the same admission checks. If a command
        // just became unavailable, don't redirect a confirm to its neighbour.
        let valid = enabled[self.wheel_focus];
        if !valid || pad.target_step != 0 {
            let step = if pad.target_step < 0 { -1 } else { 1 };
            for _ in 0..enabled.len() {
                self.wheel_focus =
                    (self.wheel_focus as i32 + step).rem_euclid(enabled.len() as i32) as usize;
                if enabled[self.wheel_focus] {
                    break;
                }
            }
        }
        let mut selected = None;
        let mut hovered = None;
        let _border = ui.push_style_var(imgui::StyleVar::WindowBorderSize(0.));
        ui.window("##pal3-command-wheel")
            .position(c.pos(x - 5., y - 5.), Condition::Always)
            .size([255. * c.scale, 163. * c.scale], Condition::Always)
            .no_decoration()
            .movable(false)
            .bg_alpha(0.)
            .scroll_bar(false)
            .scrollable(false)
            .build(|| {
                for (i, (key, label, dx, dy)) in BUTTONS.into_iter().enumerate() {
                    if i == 9 && charge.is_none() {
                        continue;
                    }
                    let base = tile(a, &format!("control/{key}0"));
                    let [w, h] = base.map_or([39., 39.], |b| b.size);
                    let (l, t) = (x + dx - w / 2., y + dy - h / 2.);
                    let pos = c.pos(l, t);
                    let [mx, my] = ui.io().mouse_pos;
                    let over = c.hit(ui, l, t, w, h)
                        && a.ui_art().is_some_and(|art| {
                            art.hit(
                                &format!("combat/control/{key}0"),
                                (mx - pos[0]) / c.scale,
                                (my - pos[1]) / c.scale,
                            )
                        });
                    if over {
                        hovered = Some(i);
                    }
                    let focused = (cfg!(vita) || self.wheel_focus != 0)
                        && !ui.io().mouse_draw_cursor
                        && self.wheel_focus == i;
                    let active = enabled[i] && self.pending.is_none();
                    let frame = if !active {
                        if i == 9 { 2 } else { 3 }
                    } else if !over {
                        usize::from(focused)
                    } else if ui.is_mouse_down(imgui::MouseButton::Left) {
                        2
                    } else {
                        1
                    };
                    if let Some(image) = tile(a, &format!("control/{key}{frame}")).or(base) {
                        image.paint(&ui.get_window_draw_list(), pos, [w * c.scale, h * c.scale]);
                    } else {
                        ui.get_window_draw_list()
                            .add_text(pos, [1., 1., 1., 1.], label);
                    }
                }
                if ui.is_mouse_clicked(imgui::MouseButton::Left) {
                    self.wheel_press = hovered.filter(|&i| enabled[i] && ui.is_window_hovered());
                }
                if ui.is_mouse_released(imgui::MouseButton::Left) {
                    selected = self
                        .wheel_press
                        .take()
                        .filter(|&i| enabled[i] && hovered == Some(i) && ui.is_window_hovered());
                }
            });
        if selected.is_none() && self.source == Some(source) && self.pending.is_none() {
            if pad.confirm && valid && enabled[self.wheel_focus] {
                selected = Some(self.wheel_focus);
            } else if !pad.confirm && pad.defend && defend {
                selected = Some(4);
            }
        }
        match selected {
            Some(0) => {
                self.begin_attack(commands);
            }
            Some(1 | 2) => {
                self.selection = Selection::PartyAction {
                    skill: selected == Some(2),
                }
            }
            Some(3) => self.selection = Selection::Recovery,
            Some(4) => {
                self.choose_defend();
            }
            Some(5) => {
                self.choose_escape();
            }
            Some(6) => {
                self.begin_tactics(commands);
            }
            Some(7) => {
                self.selection = Selection::Formation {
                    before: commands.battle().party_formation(),
                    held: None,
                }
            }
            Some(8) => {
                self.selection = Selection::Protection {
                    target: commands.battle().protect_target(),
                }
            }
            Some(9) => self.pending = Some(BattleUiCommand::Sword { source }),
            _ => {}
        }
        true
    }
}

impl BattleUi {
    pub(in crate::openpal3::combat) fn target_markers(
        &mut self,
        ui: &Ui,
        commands: &BattleCommands,
        arena: &super::super::arena::BattleArena,
        names: &[String; ACTOR_SLOTS],
    ) {
        use radiance::{
            comdef::{IEntityExt, ISceneExt},
            math::Mat44,
        };
        let (Some(source), Selection::AttackTarget, Some(assets)) =
            (self.source, self.selection, self.assets.as_ref())
        else {
            self.target_press = None;
            return;
        };
        if self.pending.is_some() || assets.ui_art().is_none() {
            self.target_press = None;
            return;
        }
        let camera = arena.scene.camera();
        let matrix = Mat44::multiplied(
            camera.projection_matrix(),
            &Mat44::inversed(&camera.transform().matrix()),
        );
        let [mx, my] = ui.io().mouse_pos;
        let mut closest = None;
        let mut distance = 32. * Canvas::new(ui).scale;
        for target in Self::attack_targets(commands, source) {
            let Some(actor) = arena.actor(target) else {
                continue;
            };
            let mut point = actor.world_transform().position();
            point.y += 48.;
            let Some([x, y]) =
                crate::scripting::sce::project_world_point(&matrix, point, ui.io().display_size)
            else {
                continue;
            };
            let d = (x - mx).hypot(y - my);
            if d < distance && !ui.io().want_capture_mouse {
                distance = d;
                closest = Some(target);
            }
            let Some(unit) = commands.battle().actor(target) else {
                continue;
            };
            let label = format!(
                "{}  {}/{}",
                names[target], unit.vitals.current.hp, unit.vitals.maximum.hp
            );
            let size = ui.calc_text_size(&label);
            let draw = ui.get_background_draw_list();
            if let Some(plate) = tile(assets, "tricknameback") {
                plate.paint(
                    &draw,
                    [x - size[0] / 2. - 10., y - size[1] / 2. - 8.],
                    [size[0] + 20., size[1] + 16.],
                );
            }
            draw.add_text(
                [x - size[0] / 2., y - size[1] / 2.],
                if self.focused_target == Some(target) && !ui.io().mouse_draw_cursor {
                    [1., 0.8, 0.18, 1.]
                } else {
                    [1., 0.95, 0.75, 1.]
                },
                label,
            );
        }
        if ui.is_mouse_clicked(imgui::MouseButton::Left) {
            self.target_press = closest;
        }
        if ui.is_mouse_released(imgui::MouseButton::Left)
            && let Some(target) = self.target_press.take()
            && closest == Some(target)
        {
            self.choose_target(commands, target);
        }
    }
}

// Coordinates are relative to the visible bounds of each original panel.
#[derive(Clone, Copy)]
pub(super) struct Page<'a> {
    assets: &'a AssetManager,
    panel: Tile,
    canvas: Canvas,
}

impl<'a> Page<'a> {
    pub(super) fn new(assets: &'a AssetManager, ui: &Ui, selection: Selection) -> Option<Self> {
        let key = match selection {
            Selection::Tactics(_) => "ai",
            Selection::Formation { .. } => "lineup",
            Selection::Protection { .. } => "protect",
            _ => return None,
        };
        let panel = tile(assets, &format!("control/{key}/back"))?;
        let mut canvas = Canvas::new(ui);
        canvas.origin = canvas.pos(782. - panel.size[0], 424. - panel.size[1]);
        Some(Self {
            assets,
            panel,
            canvas,
        })
    }
    pub(super) fn bounds(self) -> ([f32; 2], [f32; 2]) {
        let c = self.canvas;
        (
            c.pos(-4., -4.),
            [
                (self.panel.size[0] + 8.) * c.scale,
                (self.panel.size[1] + 61.) * c.scale,
            ],
        )
    }
    pub(super) fn paint(self, ui: &Ui, source: usize, selection: Selection) {
        let c = self.canvas;
        self.panel.paint(
            &ui.get_window_draw_list(),
            c.origin,
            self.panel.size.map(|d| d * c.scale),
        );
        if matches!(selection, Selection::Tactics(_))
            && let Some(name) = tile(self.assets, &format!("control/ai/{}", ROLES[source]))
        {
            name.paint(
                &ui.get_window_draw_list(),
                c.pos(60., 6.),
                name.size.map(|d| d * c.scale),
            );
        }
    }
    fn image(
        self,
        ui: &Ui,
        label: &str,
        key: &str,
        at: [f32; 2],
        size: [f32; 2],
        dim: bool,
        mark: bool,
    ) -> bool {
        let c = self.canvas;
        let pos = c.pos(at[0], at[1]);
        let size = size.map(|d| d * c.scale);
        ui.set_cursor_screen_pos(pos);
        let clicked = ui.invisible_button(format!("##{key}-{}", label), size);
        let draw = ui.get_window_draw_list();
        let end = [pos[0] + size[0], pos[1] + size[1]];
        if !key.is_empty() {
            if let Some(t) = tile(self.assets, &format!("control/{key}")) {
                t.paint(&draw, pos, size);
            } else {
                draw.add_text(pos, [1.; 4], label);
            }
        }
        if dim {
            draw.add_rect(pos, end, [0., 0., 0., 0.43])
                .filled(true)
                .build();
        }
        if mark || ui.is_item_hovered() {
            draw.add_rect(pos, end, [1., 0.88, 0.4, 1.])
                .thickness(2.)
                .build();
        }
        drop(draw);
        if ui.is_item_hovered() {
            ui.tooltip_text(label);
        }
        clicked
    }
    pub(super) fn tactic(
        self,
        ui: &Ui,
        i: usize,
        label: &str,
        checked: bool,
        disabled: bool,
    ) -> bool {
        let name = ["ai", "attack", "item", "skill", "magic", "affirmative"][i];
        self.image(
            ui,
            label,
            &format!("ai/{name}{}", u8::from(checked)),
            [5. + 74. * (i % 2) as f32, 26. + 27. * (i / 2) as f32],
            [72., 25.],
            disabled,
            false,
        )
    }
    pub(super) fn protect(
        self,
        ui: &Ui,
        slot: usize,
        label: &str,
        selected: bool,
        enabled: bool,
    ) -> bool {
        let state = if !enabled { 3 } else { u8::from(selected) };
        self.image(
            ui,
            label,
            &format!("protect/{}{state}", ROLES[slot]),
            [34. + 53. * (slot - 1) as f32, 54.],
            [32., 32.],
            false,
            selected,
        )
    }
    pub(super) fn place(
        self,
        ui: &Ui,
        i: usize,
        label: &str,
        occupant: Option<usize>,
        held: Option<usize>,
        enabled: bool,
    ) -> bool {
        let [x, y] = [
            [148., 82.],
            [186., 155.],
            [49., 155.],
            [117., 196.],
            [85., 82.],
            [117., 133.],
        ][i];
        let key = occupant.map_or_else(String::new, |s| {
            format!("lineup/{}{}", ROLES[s], if enabled { "" } else { "_d" })
        });
        self.image(
            ui,
            label,
            &key,
            [x - 19., y - 19.],
            [38., 39.],
            false,
            held.is_some() && held == occupant,
        )
    }
    pub(super) fn confirm(self, ui: &Ui, key: &str) -> bool {
        let c = self.canvas;
        let x = (self.panel.size[0] - 89.) * 0.5;
        let y = self.panel.size[1] - 33.;
        let over = c.hit(ui, x, y, 89., 25.);
        let state = if !over {
            0
        } else if ui.is_mouse_down(imgui::MouseButton::Left) {
            2
        } else {
            1
        };
        let pos = c.pos(x, y);
        ui.set_cursor_screen_pos(pos);
        let size = [89. * c.scale, 25. * c.scale];
        // The hit ID must stay the same across hover, press and release.
        let clicked = ui.invisible_button(format!("##{key}-ok"), size);
        if let Some(t) = tile(self.assets, &format!("control/{key}/ok{state}")) {
            t.paint(&ui.get_window_draw_list(), pos, size);
        } else {
            ui.get_window_draw_list().add_text(pos, [1.; 4], "确定");
        }
        clicked
    }
    pub(super) fn footer(self, ui: &Ui) {
        ui.set_cursor_screen_pos(self.canvas.pos(8., self.panel.size[1] + 4.));
    }
}
