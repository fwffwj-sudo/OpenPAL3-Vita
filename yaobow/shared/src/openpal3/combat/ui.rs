use imgui::{Condition, ProgressBar, StyleColor, Ui};

use super::{
    commands::{ActionId, AttackMarkers, BattleCommands, CommandError},
    timeline::{ACTOR_SLOTS, InitiativeMeter, READY_THRESHOLD},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BattleUiCommand {
    Attack { source: usize, target: usize },
    Defend { source: usize },
    Escape { source: usize },
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Selection {
    #[default]
    Command,
    AttackTarget,
    Recovery,
    PartyAction { skill: bool },
}

#[derive(Default)]
pub struct BattleUi {
    source: Option<usize>,
    selection: Selection,
    pending: Option<BattleUiCommand>,
    prompted_source: Option<usize>,
}

impl BattleUi {
    pub fn is_open(&self) -> bool {
        self.source.is_some()
    }

    pub(super) fn selected_source(&self) -> Option<usize> {
        self.source
    }

    pub(super) fn recovery_source(&self) -> Option<usize> {
        (self.selection == Selection::Recovery && self.pending.is_none())
            .then_some(self.source)
            .flatten()
    }

    pub(super) fn party_action_source(&self) -> Option<(usize, bool)> {
        let Selection::PartyAction { skill } = self.selection else { return None };
        self.source.filter(|_| self.pending.is_none()).map(|source| (source, skill))
    }

    pub fn cancel(&mut self) {
        self.source = None;
        self.selection = Selection::Command;
        self.pending = None;
    }

    pub fn select_source(&mut self, commands: &BattleCommands, source: usize) -> bool {
        if self.pending.is_some()
            || source >= 5
            || !commands.ready_actors().any(|actor| actor == source)
        {
            return false;
        }
        self.source = Some(source);
        self.selection = Selection::Command;
        true
    }

    pub fn attack_targets(commands: &BattleCommands, source: usize) -> Vec<usize> {
        (5..ACTOR_SLOTS)
            .filter(|&target| {
                commands
                    .validate_attack_command(source, target, Some(AttackMarkers::NATIVE))
                    .is_ok()
            })
            .collect()
    }

    pub fn begin_attack(&mut self, commands: &BattleCommands) -> bool {
        let Some(source) = self.source else {
            return false;
        };
        if self.pending.is_some() || Self::attack_targets(commands, source).is_empty() {
            return false;
        }
        self.selection = Selection::AttackTarget;
        true
    }

    pub fn choose_target(&mut self, commands: &BattleCommands, target: usize) -> bool {
        let Some(source) = self.source else {
            return false;
        };
        if self.selection != Selection::AttackTarget
            || self.pending.is_some()
            || !Self::attack_targets(commands, source).contains(&target)
        {
            return false;
        }
        self.pending = Some(BattleUiCommand::Attack { source, target });
        true
    }

    pub fn choose_defend(&mut self) -> bool {
        let Some(source) = self.source else {
            return false;
        };
        if self.pending.is_some() {
            return false;
        }
        self.pending = Some(BattleUiCommand::Defend { source });
        true
    }

    pub(super) fn choose_escape(&mut self) -> bool {
        let Some(source) = self.source else { return false };
        if self.selection != Selection::Command || self.pending.is_some() {
            return false;
        }
        self.pending = Some(BattleUiCommand::Escape { source });
        true
    }

    /// UI paints before director updates. Revalidate the deferred click on the
    /// game thread; neither drawing nor selecting a target applies an effect.
    pub fn apply_pending(
        &mut self,
        commands: &mut BattleCommands,
    ) -> Result<Option<ActionId>, CommandError> {
        let Some(command) = self.take_pending() else {
            return Ok(None);
        };
        let source = match command {
            BattleUiCommand::Attack { source, .. }
            | BattleUiCommand::Defend { source }
            | BattleUiCommand::Escape { source } => source,
        };
        if source >= 5 || !commands.ready_actors().any(|actor| actor == source) {
            return Err(CommandError::NotReady);
        }
        match command {
            BattleUiCommand::Attack { source, target } => {
                commands.queue_attack_with_markers(source, target, AttackMarkers::NATIVE)
            }
            BattleUiCommand::Defend { source } => commands.queue_defend(source),
            BattleUiCommand::Escape { .. } => Err(CommandError::NotActive),
        }
        .map(Some)
    }

    pub(super) fn take_pending(&mut self) -> Option<BattleUiCommand> {
        let command = self.pending.take()?;
        self.source = None;
        self.selection = Selection::Command;
        Some(command)
    }

    pub(super) fn take_escape_source(&mut self) -> Option<usize> {
        let Some(BattleUiCommand::Escape { source }) = self.pending else {
            return None;
        };
        self.cancel();
        Some(source)
    }

    /// Functional host controls; native atlas composition is a separate layer.
    pub fn draw(&mut self, ui: &Ui, commands: &BattleCommands, names: &[String; ACTOR_SLOTS]) {
        self.draw_with_actor_idle(ui, commands, names, [true; ACTOR_SLOTS],
            &[None; ACTOR_SLOTS], true, false, false, false);
    }

    pub(super) fn draw_with_actor_idle(
        &mut self,
        ui: &Ui,
        commands: &BattleCommands,
        names: &[String; ACTOR_SLOTS],
        actor_idle: [bool; ACTOR_SLOTS],
        positions: &[Option<radiance::math::Vec3>; ACTOR_SLOTS],
        defend_supported: bool,
        recovery_supported: bool,
        escape_supported: bool,
        resolving_action: bool,
    ) {
        if self
            .source
            .is_some_and(|source| !commands.ready_actors().any(|actor| actor == source))
        {
            self.cancel();
        }
        if ui.is_key_pressed(imgui::Key::Escape) {
            self.cancel();
        }
        if let Some(actor) = self.source.and_then(|slot| commands.battle().actor(slot)) {
            if (self.selection == Selection::Recovery && actor.item_sealed())
                || (matches!(self.selection, Selection::PartyAction { skill: false }) && actor.silenced())
            {
                self.selection = Selection::Command;
            }
        }
        let next = if recovery_supported {
            commands.first_manual(actor_idle)
        } else {
            commands.first_ready(actor_idle)
        };
        if recovery_supported {
            let active_party = next.filter(|&slot| slot < 5 && !resolving_action);
            if active_party != self.prompted_source {
                self.prompted_source = active_party;
                if let Some(slot) = active_party {
                    self.select_source(commands, slot);
                }
            }
        }
        let [width, height] = ui.io().display_size;
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|font| ui.push_font(font));
        self.draw_timeline(ui, commands, names, commands.first_ready(actor_idle));
        ui.window("敌方状态##pal3-enemy-turns")
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .always_auto_resize(true)
            .bg_alpha(0.92)
            .position([width - 12., 12.], Condition::Always)
            .position_pivot([1., 0.])
            .build(|| {
                for (slot, name) in names.iter().enumerate().skip(5) {
                    let Some(actor) = commands.battle().actor(slot) else {
                        continue;
                    };
                    if actor.vitals.removed {
                        continue;
                    }
                    if actor.vitals.enabled {
                        ui.text(name);
                    } else {
                        ui.text_disabled(format!("{name}  已击败"));
                    }
                    draw_resource(
                        ui, "精", actor.vitals.current.hp, actor.vitals.maximum.hp, 142., HEALTH,
                    );
                }
            });
        ui.window("PAL3 battle party")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .always_auto_resize(true)
            .bg_alpha(0.92)
            .position([12., height - 12.], Condition::Always)
            .position_pivot([0., 1.])
            .build(|| {
                for (slot, name) in names.iter().enumerate().take(5) {
                    let Some(actor) = commands.battle().actor(slot) else {
                        continue;
                    };
                    let enabled = !resolving_action
                        && actor_idle[slot]
                        && next == Some(slot);
                    {
                        let _disabled = ui.begin_disabled(!enabled || self.pending.is_some());
                        let label = if self.source == Some(slot) {
                            format!("{name} 已选##battle-role-{slot}")
                        } else {
                            format!("{name}##battle-role-{slot}")
                        };
                        if ui.button_with_size(label, [126., 0.]) {
                            self.select_source(commands, slot);
                        }
                    }
                    ui.same_line();
                    if !actor.vitals.enabled {
                        ui.text_disabled("倒下");
                    } else if let Some(label) = actor.control_label() {
                        ui.text(label);
                    } else if enabled {
                        ui.text("可行动");
                    }
                    let current = actor.vitals.current;
                    let maximum = actor.vitals.maximum;
                    draw_resource(ui, "精", current.hp, maximum.hp, 106., HEALTH);
                    ui.same_line();
                    draw_resource(ui, "气", current.qi, maximum.qi, 106., [0.48, 0.33, 0.13, 1.]);
                    ui.same_line();
                    draw_resource(ui, "神", current.mp, maximum.mp, 106., [0.19, 0.35, 0.61, 1.]);
                }
            });
        ui.window("PAL3 battle commands")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .always_auto_resize(true)
            .position([width - 12., height - 12.], Condition::Always)
            .position_pivot([1., 1.])
            .build(|| {
                let Some(source) = self.source else {
                    ui.text(if resolving_action {
                        "行动结算中"
                    } else if next.is_some_and(|slot| slot < 5) {
                        "选择可行动的队员"
                    } else {
                        "等待行动"
                    });
                    return;
                };
                ui.text(&names[source]);
                if self.selection == Selection::AttackTarget {
                    ui.text("选择攻击目标");
                    let mut targets = Self::attack_targets(commands, source);
                    if let Some(origin) = positions[source] {
                        let distance = |slot: usize| positions[slot].map_or(f32::INFINITY, |p| {
                            (p.x - origin.x).hypot(p.z - origin.z)
                        });
                        targets.sort_by(|&a, &b| distance(a).total_cmp(&distance(b)).then(a.cmp(&b)));
                    }
                    for (index, target) in targets.into_iter().enumerate() {
                        if index % 2 == 1 {
                            ui.same_line();
                        }
                        let _disabled = ui.begin_disabled(self.pending.is_some());
                        if ui.button(format!("{}##battle-target-{target}", names[target])) {
                            self.choose_target(commands, target);
                        }
                    }
                } else if self.selection == Selection::Recovery {
                    ui.text("选择道具和目标");
                } else if let Selection::PartyAction { skill } = self.selection {
                    ui.text(if skill { "选择特技和目标" } else { "选择仙术和目标" });
                } else {
                    {
                        let _disabled = ui.begin_disabled(
                            self.pending.is_some()
                                || Self::attack_targets(commands, source).is_empty(),
                        );
                        if ui.button("攻击") {
                            self.begin_attack(commands);
                        }
                    }
                    if recovery_supported {
                        ui.same_line();
                        let sealed = commands.battle().actor(source).is_some_and(|actor| actor.item_sealed());
                        let _disabled = ui.begin_disabled(self.pending.is_some() || sealed);
                        if ui.button("道具") {
                            self.selection = Selection::Recovery;
                        }
                    }
                    {
                        ui.same_line();
                        let _disabled =
                            ui.begin_disabled(self.pending.is_some() || !defend_supported);
                        if ui.button("防御") {
                            self.choose_defend();
                        }
                        if !defend_supported
                            && ui.is_item_hovered_with_flags(
                                imgui::ItemHoveredFlags::ALLOW_WHEN_DISABLED,
                            )
                        {
                            ui.tooltip_text("尚未实现，不能使用");
                        }
                    }
                    if escape_supported {
                        ui.same_line();
                        let _disabled = ui.begin_disabled(self.pending.is_some());
                        if ui.button("逃跑") {
                            self.choose_escape();
                        }
                    }
                    if recovery_supported {
                        {
                            let silenced = commands.battle().actor(source).is_some_and(|actor| actor.silenced());
                            let _disabled = ui.begin_disabled(self.pending.is_some() || silenced);
                            if ui.button("仙术") {
                                self.selection = Selection::PartyAction { skill: false };
                            }
                        }
                        ui.same_line();
                        let _disabled = ui.begin_disabled(self.pending.is_some());
                        if ui.button("特技") {
                            self.selection = Selection::PartyAction { skill: true };
                        }
                    }
                }
                if ui.button("取消") {
                    if self.selection == Selection::Command {
                        self.cancel();
                    } else {
                        self.selection = Selection::Command;
                    }
                }
            });
    }

    fn draw_timeline(&self, ui: &Ui, commands: &BattleCommands, names: &[String; ACTOR_SLOTS],
                     next: Option<usize>) {
        let width = ui.io().display_size[0];
        ui.window("行动顺序##pal3-battle-timeline")
            .position([width * 0.5, 12.], Condition::Always)
            .position_pivot([0.5, 0.])
            .title_bar(false).always_auto_resize(true).movable(false)
            .build(|| {
                ui.text(next.map_or("行动顺序".into(), |slot| format!("下一位：{}", names[slot])));
                let track = width * 0.39;
                let [x, y] = ui.cursor_screen_pos();
                let draw = ui.get_window_draw_list();
                draw.add_line([x + 10., y + 22.], [x + track - 10., y + 22.], [0.68, 0.68, 0.68, 1.])
                    .thickness(3.).build();
                draw.add_line([x + track * 0.5, y + 6.], [x + track * 0.5, y + 38.],
                              [0.95, 0.8, 0.4, 1.]).thickness(2.).build();
                for slot in (0..ACTOR_SLOTS).filter(|&slot| Some(slot) != next).chain(next) {
                    if !commands.battle().actor(slot).is_some_and(|actor| {
                        actor.vitals.enabled && !actor.vitals.removed && actor.vitals.current.hp > 0
                    }) {
                        continue;
                    }
                    let Some(meter) = commands.battle().timeline().meter(slot) else { continue };
                    let fraction = meter_fraction(meter);
                    let px = x + 10. + fraction * (track - 20.);
                    let py = y + if slot < 5 { 7. + 2. * slot as f32 } else { 29. + 2. * (slot - 5) as f32 };
                    let tint = if meter.preparing { [0.95, 0.8, 0.4, 1.] } else if slot < 5 {
                        [0.35, 0.84, 1., 1.]
                    } else { [1., 0.46, 0.39, 1.] };
                    draw.add_circle([px, py], if next == Some(slot) { 7. } else { 5. }, tint)
                        .filled(true).build();
                    if meter.held() {
                        draw.add_circle([px, py], 8., [1., 1., 1., 0.9])
                            .thickness(1.5).build();
                    }
                    let [mx, my] = ui.io().mouse_pos;
                    if (mx - px).abs() <= 8. && (my - py).abs() <= 8. {
                        ui.tooltip_text(&names[slot]);
                    }
                }
                ui.dummy([track, 42.]);
            });
    }
}

fn meter_fraction(meter: &InitiativeMeter) -> f32 {
    let progress = |value: i32| (value as f32 / READY_THRESHOLD as f32).clamp(0., 1.);
    if meter.preparing {
        0.5 + progress(meter.action) * 0.5
    } else {
        progress(meter.ready) * 0.5
    }
}

const HEALTH: [f32; 4] = [0.64, 0.23, 0.26, 1.];

fn draw_resource(ui: &Ui, label: &str, current: i32, maximum: i32, width: f32, fill: [f32; 4]) {
    let _fill = ui.push_style_color(StyleColor::PlotHistogram, fill);
    ProgressBar::new((current as f32 / maximum.max(1) as f32).clamp(0., 1.))
        .size([width, ui.text_line_height() + 2.])
        .overlay_text(format!("{label} {current}/{maximum}"))
        .build(ui);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        combat::{
            battle::{BattleState, PhysicalActor},
            timeline::Opening,
        },
        states::stats::{Attributes, Resources},
    };

    fn commands(unsupported: bool) -> BattleCommands {
        let actor = || {
            let mut actor = PhysicalActor::new(
                20,
                Attributes {
                    hp: 10000,
                    attack: 350,
                    defense: 30,
                    speed: 3,
                    ..Default::default()
                },
                Resources {
                    hp: 10000,
                    qi: 0,
                    mp: 0,
                },
            );
            actor.normal_attack = 924;
            actor
        };
        let mut actors = std::array::from_fn(|_| None);
        let mut player = actor();
        player.magic_sword = unsupported;
        actors[0] = Some(player);
        actors[5] = Some(actor());
        BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0))
    }

    #[test]
    fn target_selection_only_queues_a_command_and_cannot_submit_twice() {
        let mut commands = commands(false);
        let mut ui = BattleUi::default();
        assert!(!ui.select_source(&commands, 5));
        assert!(ui.select_source(&commands, 0));
        assert!(ui.is_open());
        assert!(ui.begin_attack(&commands));
        assert!(!ui.choose_target(&commands, 0));
        assert!(ui.choose_target(&commands, 5));
        assert!(!ui.choose_target(&commands, 5));
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
        assert!(ui.apply_pending(&mut commands).unwrap().is_some());
        assert!(!ui.is_open());
        assert_eq!(ui.apply_pending(&mut commands).unwrap(), None);
        commands.advance_to(0.).unwrap();
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
    }

    #[test]
    fn attack_uses_full_command_admission_and_rejects_stale_ready_clicks() {
        let mut unsupported = commands(true);
        let mut ui = BattleUi::default();
        assert!(ui.select_source(&unsupported, 0));
        assert!(BattleUi::attack_targets(&unsupported, 0).is_empty());
        assert!(!ui.begin_attack(&unsupported));
        assert!(ui.choose_defend());
        assert!(ui.apply_pending(&mut unsupported).unwrap().is_some());
        assert!(!unsupported.battle().actor(0).unwrap().vitals.defending);

        let mut commands = commands(false);
        assert!(ui.select_source(&commands, 0));
        assert!(ui.begin_attack(&commands));
        assert!(ui.choose_target(&commands, 5));
        commands.queue_defend(0).unwrap();
        assert_eq!(ui.apply_pending(&mut commands), Err(CommandError::NotReady));
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
        assert!(!ui.is_open());
    }

    #[test]
    fn cancelling_discards_pending_click_without_consuming_the_turn() {
        let mut commands = commands(false);
        let mut ui = BattleUi::default();
        assert!(ui.select_source(&commands, 0));
        assert!(ui.choose_defend());
        ui.cancel();
        assert_eq!(ui.apply_pending(&mut commands).unwrap(), None);
        assert!(commands.ready_actors().any(|slot| slot == 0));
    }

    #[test]
    fn drawing_clears_a_pending_click_when_its_actor_has_become_busy() {
        let mut commands = commands(false);
        let mut panel = BattleUi::default();
        assert!(panel.select_source(&commands, 0));
        assert!(panel.choose_defend());
        commands
            .queue_attack_with_markers(0, 5, AttackMarkers::NATIVE)
            .unwrap();
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [800., 600.];
        context.fonts().build_rgba32_texture();
        let names = std::array::from_fn(|slot| format!("actor-{slot}"));
        panel.draw(context.frame(), &commands, &names);
        assert!(!panel.is_open());
        assert_eq!(panel.apply_pending(&mut commands).unwrap(), None);
        context.render();
    }
}
