use super::*;
use crate::openpal3::{
    asset_manager::AssetManager,
    ui_art::{Canvas, Tile},
};

const ROLES: [&str; 5] = ["jingtian", "xuejian", "longkui", "zixuan", "changqing"];

pub(in crate::openpal3::combat) fn tile(a: &AssetManager, name: &str) -> Option<Tile> {
    a.ui_art()?.loose(a, &format!("combat/{name}"))
}

// Centers are relative to the 151x153 opaque part of control/back.
const BUTTONS: [(&str, &str, f32, f32); 10] = [
    ("attack", "攻击", 76., 76.),
    ("magic", "仙术", 38., 38.),
    ("skill", "特技", 114., 38.),
    ("item", "道具", 38., 114.),
    ("defence", "防御", 114., 114.),
    ("flee", "逃跑", 76., 132.),
    ("ai", "战术", 76., 22.),
    ("lineup", "换阵", 130., 76.),
    ("protect", "援护", 21., 76.),
    ("mj", "魔剑技", -49., 76.),
];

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
        let c = Canvas::new(ui);
        let battle = commands.battle();
        let mut col = 0;
        for (slot, name) in ROLES.iter().enumerate() {
            let Some(actor) = battle.actor(slot) else {
                continue;
            };
            let x = 6. + col as f32 * 145.;
            col += 1;
            let panel = if slot == 0 {
                "state/statepanel0"
            } else {
                "state/statepanel"
            };
            let Some(panel) = tile(a, panel) else {
                return false;
            };
            c.paint(ui, panel, x, 495.);
            if let Some(face) = tile(a, &format!("state/{name}")) {
                c.paint(ui, face, x + 3., 500.);
            }
            if let Some(label) = tile(a, &format!("state/{name}name")) {
                c.paint(ui, label, x + 108., 496.);
            }
            let now = actor.vitals.current;
            let max = actor.vitals.maximum;
            for (i, (kind, value, limit)) in [
                ("hp", now.hp, max.hp),
                ("gp", now.qi, max.qi),
                ("mp", now.mp, max.mp),
            ]
            .into_iter()
            .enumerate()
            {
                let y = 532. + i as f32 * 20.;
                c.paint(ui, bar, x + 52., y);
                if let Some(fill) = tile(a, &format!("state/progbar_{kind}")) {
                    if value > 0 {
                        c.paint(
                            ui,
                            fill.fraction(value as f32 / limit.max(1) as f32),
                            x + 54.,
                            y + 2.,
                        );
                    }
                }
                ui.get_background_draw_list().add_text(
                    c.pos(x + 60., y - 4.),
                    [1., 1., 0.93, 1.],
                    value.to_string(),
                );
            }
            let ready = !resolving && idle[slot] && next == Some(slot);
            let status = if !actor.vitals.enabled {
                "倒下"
            } else if let Some(label) = actor.control_label() {
                label
            } else if battle.tactics[slot].automatic {
                "自动"
            } else if ready {
                "可行动"
            } else {
                ""
            };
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
                c.paint(ui, icon, x + 7., 476.);
            }
            ui.get_background_draw_list().add_text(
                c.pos(x + 30., 476.),
                [1., 0.91, 0.51, 1.],
                status,
            );
            if c.hit(ui, x, 495., 135., 99.) {
                ui.tooltip_text(format!(
                    "{}  精 {}/{}  气 {}/{}  神 {}/{}",
                    names[slot], now.hp, max.hp, now.qi, max.qi, now.mp, max.mp
                ));
                if ready
                    && ui.is_mouse_clicked(imgui::MouseButton::Left)
                    && !ui.io().want_capture_mouse
                {
                    self.select_source(commands, slot);
                }
            }
        }
        c.paint(ui, track, 244., 24.);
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
            let x = 264. + 272. * meter_fraction(meter);
            let y = if slot < 5 { 21. } else { 50. };
            if let Some(icon) = model.and_then(|m| tile(a, &format!("attacksequen/{m}"))) {
                c.paint(ui, icon, x - icon.size[0] / 2., y - icon.size[1] / 2.);
            } else {
                ui.get_background_draw_list().add_text(
                    c.pos(x - 10., y - 9.),
                    [1., 0.84, 0.5, 1.],
                    &names[slot],
                );
            }
            if meter.held() {
                ui.get_background_draw_list()
                    .add_circle(c.pos(x, y), 16. * c.scale, [1., 1., 1., 0.9])
                    .build();
            }
            if c.hit(ui, x - 14., y - 14., 28., 28.) {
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
        let c = Canvas::new(ui);
        let (x, y) = (631., 421.);
        c.paint(ui, back, x, y);
        // The atlas and gamepad use the same admission checks. If a command
        // just became unavailable, don't redirect a confirm to its neighbour.
        let valid = enabled[self.wheel_focus];
        if !valid || pad.target_step != 0 {
            let step = if pad.target_step < 0 { -1 } else { 1 };
            for _ in 0..enabled.len() {
                self.wheel_focus = (self.wheel_focus as i32 + step)
                    .rem_euclid(enabled.len() as i32) as usize;
                if enabled[self.wheel_focus] {
                    break;
                }
            }
        }
        let mut selected = None;
        let mut hovered = false;
        ui.window("##pal3-command-wheel")
            .position(c.pos(535., 412.), Condition::Always)
            .size([264. * c.scale, 188. * c.scale], Condition::Always)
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
                    let over = c.hit(ui, l, t, w, h);
                    hovered |= over;
                    let focused = (cfg!(vita) || self.wheel_focus != 0)
                        && !ui.io().mouse_draw_cursor && self.wheel_focus == i;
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
                    let pos = c.pos(l, t);
                    ui.set_cursor_screen_pos(pos);
                    let _disabled = ui.begin_disabled(!active);
                    if ui.invisible_button(format!("##cmd-{key}"), [w * c.scale, h * c.scale])
                        && active
                    {
                        selected = Some(i);
                    }
                    if let Some(image) = tile(a, &format!("control/{key}{frame}")).or(base) {
                        image.paint(&ui.get_window_draw_list(), pos, [w * c.scale, h * c.scale]);
                    } else {
                        ui.get_window_draw_list()
                            .add_text(pos, [1., 1., 1., 1.], label);
                    }
                    if over {
                        let tip = if i == 9 {
                            format!("魔剑技 {:.0}/200", charge.unwrap().charge)
                        } else {
                            label.to_owned()
                        };
                        ui.tooltip_text(if active {
                            tip
                        } else {
                            format!("{tip}  不可用")
                        });
                    }
                }
                if !hovered && !ui.io().mouse_draw_cursor && cfg!(vita) {
                    ui.get_window_draw_list().add_text(
                        c.pos(553., 527.), [1., 0.95, 0.75, 1.], BUTTONS[self.wheel_focus].1,
                    );
                }
                ui.set_cursor_screen_pos(c.pos(553., 558.));
                if ui.small_button("取消") {
                    self.cancel();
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
