pub(super) mod aim;
pub(super) mod native;
use imgui::{Condition, ProgressBar, StyleColor, Ui};

pub use super::tactics::TacticsMenu;
use super::{
    commands::{ActionId, AttackMarkers, BattleCommands, CommandError},
    tactics::{TacticOption, TacticsKeys},
    timeline::{ACTOR_SLOTS, InitiativeMeter, READY_THRESHOLD},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BattleUiCommand {
    Attack {
        source: usize,
        target: usize,
    },
    Defend {
        source: usize,
    },
    Protect {
        source: usize,
        target: Option<usize>,
    },
    Sword {
        source: usize,
    },
    Escape {
        source: usize,
    },
    Formation {
        source: usize,
        before: [Option<u8>; 5],
    },
    Tactics {
        source: usize,
        menu: TacticsMenu,
    },
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Selection {
    #[default]
    Command,
    AttackTarget,
    Protection {
        target: Option<usize>,
    },
    Formation {
        before: [Option<u8>; 5],
        held: Option<usize>,
    },
    Tactics(TacticsMenu),
    Recovery,
    PartyAction {
        skill: bool,
    },
}

#[derive(Default)]
pub struct BattleUi {
    pointer: std::cell::OnceCell<Option<aim::Pointer>>,
    target_press: Option<usize>,
    pub(super) assets: Option<std::rc::Rc<crate::openpal3::asset_manager::AssetManager>>,
    source: Option<usize>,
    selection: Selection,
    pending: Option<BattleUiCommand>,
    prompted_source: Option<usize>,
    wheel_press: Option<usize>,
    wheel_focus: usize,
    submenu: crate::openpal3::pad_focus::PadFocus<usize>,
    pub(super) focused_target: Option<usize>,
    keys: TacticsKeys,
    closing_scans: u8,
}

impl BattleUi {
    pub fn is_open(&self) -> bool {
        self.source.is_some() || self.closing_scans > 0
    }

    pub(super) fn poll_shortcuts(
        &mut self,
        commands: &mut BattleCommands,
        levels: [bool; 3],
        blocked: bool,
    ) {
        self.closing_scans = self.closing_scans.saturating_sub(1);
        let input = self.keys.sample(levels, blocked);
        commands.shortcuts(input);
        if self.source.is_some() && (input.quick || input.repeat) {
            // 0x513b49 checks these bytes before the confirmed menu command.
            // 0x4df2f0 occupies an earlier queue cell than a submenu task,
            // so unwinding a submenu takes one additional scan.
            self.closing_scans = if self.selection == Selection::Command {
                1
            } else {
                2
            };
            self.cancel();
            self.prompted_source = None;
        }
    }

    pub(super) fn in_formation(&self) -> bool {
        matches!(self.selection, Selection::Formation { .. })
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
        self.target_press = None;
        self.wheel_press = None;
        self.focused_target = None;
        self.source = None;
        self.selection = Selection::Command;
        self.pending = None;
    }

    pub fn select_source(&mut self, commands: &BattleCommands, source: usize) -> bool {
        if self.pending.is_some()
            || matches!(self.selection, Selection::Formation { .. })
            || self.closing_scans > 0
            || source >= 5
            || !commands.ready_actors().any(|actor| actor == source)
        {
            return false;
        }
        self.source = Some(source);
        self.wheel_focus = 0;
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

    fn focus_attack(
        &mut self,
        commands: &BattleCommands,
        source: usize,
        positions: &[Option<radiance::math::Vec3>; ACTOR_SLOTS],
        step: i32,
    ) -> (Vec<usize>, Option<usize>) {
        let mut targets = Self::attack_targets(commands, source);
        if let Some(origin) = positions[source] {
            let distance = |slot: usize| {
                positions[slot].map_or(f32::INFINITY, |p| (p.x - origin.x).hypot(p.z - origin.z))
            };
            targets.sort_by(|&a, &b| distance(a).total_cmp(&distance(b)).then(a.cmp(&b)));
        }
        // Keep focus on the actor across changes in distance order.
        // A gone target must never redirect the same confirm to its replacement.
        let previous = targets
            .iter()
            .position(|&slot| Some(slot) == self.focused_target);
        self.focused_target = if targets.is_empty() {
            None
        } else {
            let index = (previous.unwrap_or(0) as i32 + step).rem_euclid(targets.len() as i32);
            Some(targets[index as usize])
        };
        (targets, previous)
    }

    pub fn begin_attack(&mut self, commands: &BattleCommands) -> bool {
        let Some(source) = self.source else {
            return false;
        };
        if self.pending.is_some() || Self::attack_targets(commands, source).is_empty() {
            return false;
        }
        self.target_press = None;
        self.focused_target = None;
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

    pub(super) fn begin_tactics(&mut self, commands: &BattleCommands) -> bool {
        let Some(source) = self.source else {
            return false;
        };
        if self.pending.is_some() || !commands.ready_actors().any(|i| i == source) {
            return false;
        }
        self.submenu = Default::default();
        self.selection = Selection::Tactics(TacticsMenu::new(commands.battle().tactics[source]));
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
            | BattleUiCommand::Protect { source, .. }
            | BattleUiCommand::Sword { source }
            | BattleUiCommand::Formation { source, .. }
            | BattleUiCommand::Tactics { source, .. }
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
            BattleUiCommand::Protect { source, target } => commands.queue_protect(source, target),
            BattleUiCommand::Escape { source } => commands.queue_escape(source),
            BattleUiCommand::Formation { source, before } => {
                return commands.confirm_formation(source, before);
            }
            BattleUiCommand::Tactics { source, menu } => {
                return commands.confirm_tactics(source, menu);
            }
            BattleUiCommand::Sword { .. } => Err(CommandError::NotActive),
        }
        .map(Some)
    }

    pub(super) fn take_pending(&mut self) -> Option<BattleUiCommand> {
        let command = self.pending.take()?;
        self.focused_target = None;
        self.target_press = None;
        if !matches!(command,BattleUiCommand::Tactics {menu,..} if !menu.confirm().1) {
            self.source = None;
        }
        self.selection = Selection::Command;
        Some(command)
    }

    /// Functional host controls; native atlas composition is a separate layer.
    pub fn draw(&mut self, ui: &Ui, commands: &BattleCommands, names: &[String; ACTOR_SLOTS]) {
        self.draw_with_actor_idle(
            ui,
            commands,
            names,
            [true; ACTOR_SLOTS],
            &[None; ACTOR_SLOTS],
            true,
            false,
            false,
            false,
            false,
            &Default::default(),
        );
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
        formation_supported: bool,
        pad: &super::trial::TrialInput,
    ) -> Option<(usize, usize, u8)> {
        let mut movement = None;
        if self
            .source
            .is_some_and(|source| !commands.ready_actors().any(|actor| actor == source))
        {
            self.cancel();
        }
        if ui.is_key_pressed_no_repeat(imgui::Key::Escape) {
            if matches!(self.selection, Selection::Formation { .. } | Selection::Tactics(_)) {
                self.back(commands);
            } else {
                self.cancel();
            }
        }
        if let Some(actor) = self.source.and_then(|slot| commands.battle().actor(slot)) {
            if (self.selection == Selection::Recovery && actor.item_sealed())
                || (matches!(self.selection, Selection::PartyAction { skill: false })
                    && actor.silenced())
            {
                self.selection = Selection::Command;
            }
        }
        let next = if recovery_supported {
            commands.first_manual(actor_idle)
        } else {
            commands.first_ready(actor_idle)
        };
        // Reopening a dismissed prompt spends this confirm on the portrait.
        let reopening = recovery_supported && self.source.is_none() && pad.confirm;
        if recovery_supported && self.closing_scans == 0 {
            let active_party = next.filter(|&slot| slot < 5 && !resolving_action);
            if active_party != self.prompted_source || (self.source.is_none() && pad.confirm) {
                self.prompted_source = active_party;
                if let Some(slot) = active_party {
                    self.select_source(commands, slot);
                }
            }
        }
        let idle_pad = super::trial::TrialInput::default();
        let pad = if reopening { &idle_pad } else { pad };
        let [width, height] = ui.io().display_size;
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|font| ui.push_font(font));
        let art = self.assets.clone().filter(|a| a.ui_art().is_some());
        let native = art.as_ref().is_some_and(|a| {
            self.native_hud(a, ui, commands, names, next, actor_idle, resolving_action)
        });
        if !native {
            self.fallback_hud(ui, commands, names, actor_idle, next, resolving_action);
        }
        let col = (0..self.source.unwrap_or(0))
            .filter(|&s| commands.battle().actor(s).is_some())
            .count();
        let back_pressed = ui.is_mouse_clicked(imgui::MouseButton::Right)
            || (native && ui.is_mouse_clicked(imgui::MouseButton::Left)
                && !ui.io().want_capture_mouse && native::portrait_hit(ui, col));
        let leaving_ai = matches!(self.selection, Selection::Tactics(_))
            && self.pending.is_none() && back_pressed;
        if leaving_ai {
            self.back(commands);
        }
        let pad = if leaving_ai { &idle_pad } else { pad };
        if self.selection == Selection::Command {
            self.submenu = Default::default();
        }
        self.submenu.begin(pad.target_step, pad.confirm);
        if recovery_supported
            && self.selection == Selection::Command
            && let (Some(a), Some(source)) = (art.as_ref(), self.source)
            && self.wheel(
                a,
                ui,
                commands,
                source,
                defend_supported,
                escape_supported,
                formation_supported,
                pad,
            )
            && !self.in_formation()
            && !matches!(self.selection, Selection::Tactics(_))
        {
            return None;
        }
        if native && recovery_supported {
            let source = self.source?;
            if matches!(
                self.selection,
                Selection::AttackTarget | Selection::Recovery | Selection::PartyAction { .. }
            ) {
                if back_pressed {
                    self.back(commands);
                    return None;
                }
                if self.selection == Selection::AttackTarget {
                    let (_, previous) =
                        self.focus_attack(commands, source, positions, pad.target_step);
                    if pad.confirm
                        && pad.target_step == 0
                        && previous.is_some()
                        && let Some(target) = self.focused_target
                    {
                        self.choose_target(commands, target);
                    }
                }
                return None;
            }
        }
        if self.in_formation() && back_pressed {
            self.close_formation(commands);
            return None;
        }
        let page = art
            .as_deref()
            .and_then(|a| native::Page::new(a, ui, self.selection, col));
        let _border = page.map(|_| ui.push_style_var(imgui::StyleVar::WindowBorderSize(0.)));
        let window = ui
            .window("PAL3 battle commands")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .scroll_bar(page.is_none());
        let window = if let Some(page) = page {
            let (position, size) = page.bounds();
            window
                .position(position, Condition::Always)
                .size(size, Condition::Always)
                .bg_alpha(0.)
        } else {
            window
                .always_auto_resize(true)
                .position([width - 12., height - 12.], Condition::Always)
                .position_pivot([1., 1.])
        };
        window
            .scrollable(page.is_none())
            .build(|| {
                let Some(source) = self.source else {
                    if self.closing_scans > 0 {
                        return;
                    }
                    ui.text(if resolving_action {
                        "行动结算中"
                    } else if next.is_some_and(|slot| slot < 5) {
                        "选择可行动的队员"
                    } else {
                        "等待行动"
                    });
                    if recovery_supported && commands.battle().tactics.iter().any(|t| t.automatic) {
                        ui.text_disabled(if cfg!(vita) { "L 取消自动" } else { "F5 取消自动" });
                    }
                    return;
                };
                if let Some(page) = page {
                    page.paint(ui, source, self.selection);
                } else {
                    ui.text(&names[source]);
                }
                if self.selection == Selection::AttackTarget {
                    ui.text(if cfg!(vita) { "方向键选择目标  ○确定  ×返回" } else { "选择攻击目标" });
                    let (targets, previous) = self.focus_attack(commands, source, positions, pad.target_step);
                    for (index, target) in targets.into_iter().enumerate() {
                        if index % 2 == 1 {
                            ui.same_line();
                        }
                        let _disabled = ui.begin_disabled(self.pending.is_some());
                        let focused = self.focused_target == Some(target);
                        let _highlight = (cfg!(vita) && focused).then(|| {
                            ui.push_style_color(StyleColor::Button, ui.style_color(StyleColor::ButtonHovered))
                        });
                        if ui.button(format!("{}##battle-target-{target}", names[target]))
                            || (focused && previous.is_some() && pad.confirm)
                        {
                            self.choose_target(commands, target);
                        }
                    }
                } else if let Selection::Formation { before, mut held } = self.selection {
                    let battle = commands.battle();
                    let places = battle.party_formation();
                    if page.is_none() {
                        if let Some(pick) = held {
                            ui.text(format!("{}  选择去处或再选本人放下", names[pick]));
                        } else {
                            ui.text("选择要移动的队员");
                        }
                    }
                    for (i, label) in ["水", "火", "风", "雷", "土", "中"].into_iter().enumerate()
                    {
                        let to = i as u8 + 1;
                        let occupant = places.iter().position(|p| *p == Some(to));
                        let enabled = occupant
                            .map_or(held.is_some(), |slot| battle.movable_party_member(slot));
                        let name = occupant.map_or("空位", |slot| names[slot].as_str());
                        let mark = if held.is_some() && occupant == held {
                            "●"
                        } else {
                            ""
                        };
                        if page.is_none() && i % 2 != 0 {
                            ui.same_line();
                        }
                        let _disabled = ui.begin_disabled(self.pending.is_some() || !enabled);
                        let clicked = if let Some(page) = page {
                            page.place(ui, i, &format!("{label}  {name}"), occupant, held, enabled)
                        } else {
                            ui.button_with_size(
                                format!("{label}  {name}{mark}##place-{to}"),
                                [146., 0.],
                            )
                        };
                        if clicked || self.submenu.item(ui, i, enabled && self.pending.is_none()) {
                            if let Some(slot) = held.take() {
                                if occupant != Some(slot) {
                                    movement = Some((source, slot, to));
                                }
                            } else {
                                held = occupant;
                            }
                        }
                    }
                    self.selection = Selection::Formation { before, held };
                    let label = if before == places {
                        "返回##formation"
                    } else {
                        "确定换阵##formation"
                    };
                    if page.map_or_else(|| ui.button(label), |p| p.lineup_exit(ui))
                        || self.submenu.item(ui, 6, self.pending.is_none())
                    {
                        self.close_formation(commands);
                    }
                    return;
                } else if let Selection::Tactics(mut menu) = self.selection {
                    if page.is_none() {
                        ui.text("战术");
                    }
                    let _actor = ui.push_id_usize(source);
                    let draft = menu.draft();
                    let mut toggle = None;
                    for (index, (option, label, mut checked)) in [
                        (TacticOption::Attack, "攻击", draft.attack),
                        (TacticOption::Item, "道具", draft.item),
                        (TacticOption::Skill, "特技", draft.skill),
                        (TacticOption::Magic, "仙术", draft.magic),
                        (TacticOption::Aggressive, "优先进攻", !draft.support_first),
                        (TacticOption::Automatic, "自动", draft.automatic),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if page.is_none() && index % 2 == 1 {
                            ui.same_line();
                        }
                        let disabled = self.pending.is_some()
                            || (!draft.automatic
                                && option != TacticOption::Automatic
                                && !(option == TacticOption::Attack && draft.attack));
                        let _disabled = ui.begin_disabled(disabled);
                        let clicked = if let Some(page) = page {
                            page.tactic_hit(ui, index)
                        } else {
                            ui.checkbox(format!("{label}##tactic-{index}"), &mut checked)
                        };
                        if self.submenu.item(ui, index, !disabled) || clicked {
                            toggle = Some(option);
                        }
                    }
                    if let Some(option) = toggle {
                        menu.toggle(option);
                    }
                    self.selection = Selection::Tactics(menu);
                    if let Some(page) = page {
                        page.paint_tactics(ui, menu);
                        if page.ai_exit(ui) && self.pending.is_none() {
                            self.back(commands);
                            return;
                        }
                    }
                    let ok = page.map_or_else(
                        || ui.button("确定##tactics"),
                        |page| page.confirm(ui, "ai"),
                    );
                    if (self.submenu.item(ui, 6, self.pending.is_none()) || ok)
                        && self.pending.is_none() && toggle.is_none()
                    {
                        self.pending = Some(BattleUiCommand::Tactics { source, menu });
                    }
                    if page.is_some() {
                        return;
                    }
                    ui.same_line();
                } else if let Selection::Protection { mut target } = self.selection {
                    if page.is_none() {
                        ui.text("选择援护对象");
                    }
                    for slot in 1..=3 {
                        let Some(actor) = commands.battle().actor(slot) else {
                            continue;
                        };
                        let _disabled = ui.begin_disabled(!actor.vitals.enabled);
                        let mut selected = target == Some(slot);
                        let clicked = if let Some(page) = page {
                            let hit = page.protect(ui, slot, &names[slot], selected, actor.vitals.enabled);
                            selected ^= hit;
                            hit
                        } else {
                            ui.checkbox(format!("{}##protect-{slot}", names[slot]), &mut selected)
                        };
                        if self.submenu.item(ui, slot, actor.vitals.enabled) {
                            target = (target != Some(slot)).then_some(slot);
                        } else if clicked {
                            target = selected.then_some(slot);
                        }
                    }
                    self.selection = Selection::Protection { target };
                    if page.map_or_else(
                        || ui.button("确定##protect"),
                        |page| page.confirm(ui, "protect"),
                    ) || self.submenu.item(ui, 4, self.pending.is_none()) {
                        if target != commands.battle().protect_target() {
                            self.pending = Some(BattleUiCommand::Protect { source, target });
                        }
                        self.selection = Selection::Command;
                    }
                    ui.same_line();
                } else if self.selection == Selection::Recovery {
                    ui.text(if cfg!(vita) { "上下翻页  左右选目标  ○使用" } else { "选择道具和目标" });
                } else if let Selection::PartyAction { skill } = self.selection {
                    ui.text(if cfg!(vita) {
                        "方向键选招式和目标  ○使用"
                    } else if skill {
                        "选择特技和目标"
                    } else {
                        "选择仙术和目标"
                    });
                } else {
                    {
                        let _disabled = ui.begin_disabled(
                            self.pending.is_some()
                                || Self::attack_targets(commands, source).is_empty(),
                        );
                        if ui.button(if cfg!(vita) { "攻击 ○" } else { "攻击" }) || pad.confirm {
                            self.begin_attack(commands);
                        }
                    }
                    if recovery_supported {
                        ui.same_line();
                        let sealed = commands
                            .battle()
                            .actor(source)
                            .is_some_and(|actor| actor.item_sealed());
                        let _disabled = ui.begin_disabled(self.pending.is_some() || sealed);
                        if ui.button("道具") {
                            self.selection = Selection::Recovery;
                        }
                    }
                    {
                        ui.same_line();
                        let _disabled =
                            ui.begin_disabled(self.pending.is_some() || !defend_supported);
                        if ui.button(if cfg!(vita) { "防御 △" } else { "防御" })
                            || (pad.defend && !pad.confirm && defend_supported)
                        {
                            self.choose_defend();
                        }
                        if !defend_supported
                            && ui.is_item_hovered_with_flags(
                                imgui::ItemHoveredFlags::ALLOW_WHEN_DISABLED,
                            )
                        {
                            ui.tooltip_text("当前角色无法执行防御动作");
                        }
                    }
                    if escape_supported {
                        ui.same_line();
                        let sealed = commands
                            .battle()
                            .actor(source)
                            .is_some_and(|actor| actor.item_sealed());
                        let _disabled = ui.begin_disabled(self.pending.is_some() || sealed);
                        if ui.button("逃跑") {
                            self.choose_escape();
                        }
                    }
                    if recovery_supported {
                        {
                            let silenced = commands
                                .battle()
                                .actor(source)
                                .is_some_and(|actor| actor.silenced());
                            let _disabled = ui.begin_disabled(self.pending.is_some() || silenced);
                            if ui.button("仙术") {
                                self.selection = Selection::PartyAction { skill: false };
                            }
                        }
                        ui.same_line();
                        {
                            let _disabled = ui.begin_disabled(self.pending.is_some());
                            if ui.button("特技") {
                                self.selection = Selection::PartyAction { skill: true };
                            }
                        }
                        ui.same_line();
                        if ui.button("战术") && self.pending.is_none() {
                            self.begin_tactics(commands);
                        }
                        ui.same_line();
                        {
                            let _disabled =
                                ui.begin_disabled(self.pending.is_some() || !formation_supported);
                            if ui.button("换阵") {
                                self.selection = Selection::Formation {
                                    before: commands.battle().party_formation(),
                                    held: None,
                                };
                            }
                        }
                        if commands.battle().can_open_protect(source) {
                            ui.same_line();
                            let target = commands.battle().protect_target();
                            let label = target.map_or_else(
                                || "援护".to_owned(),
                                |i| format!("援护·{}", names[i]),
                            );
                            let _disabled = ui.begin_disabled(self.pending.is_some());
                            if ui.button(label) {
                                self.selection = Selection::Protection { target };
                            }
                        }
                        if source == 0
                            && let Some(charge) = commands
                                .battle()
                                .actor(0)
                                .and_then(|a| a.magic_sword_charge)
                            && charge.spell_id != 0
                        {
                            ui.same_line();
                            let _disabled =
                                ui.begin_disabled(self.pending.is_some() || !charge.can_release());
                            if ui.button(format!("魔剑技 {:.0}/200##sword", charge.charge)) {
                                self.pending = Some(BattleUiCommand::Sword { source });
                            }
                        }
                    }
                }
                if recovery_supported && self.selection == Selection::Command {
                    ui.text_disabled(if cfg!(vita) {
                        "□ 攻击  R 重复  L 取消自动  SELECT 光标"
                    } else {
                        "R 重复   F 攻击   F5 取消自动"
                    });
                }
                if page.map_or_else(|| ui.button("取消"), |p| p.footer(ui, "取消")) {
                    if self.selection == Selection::Command {
                        self.cancel();
                    } else {
                        self.selection = Selection::Command;
                    }
                }
            });
        movement
    }

    pub(super) fn back(&mut self, commands: &BattleCommands) {
        self.target_press = None;
        self.focused_target = None;
        self.wheel_press = None;
        if matches!(self.selection, Selection::Formation { .. }) {
            self.close_formation(commands);
        } else if self.selection != Selection::Command && self.pending.is_none() {
            self.selection = Selection::Command;
        } else {
            self.cancel();
        }
    }

    fn close_formation(&mut self, commands: &BattleCommands) {
        let (Some(source), Selection::Formation { before, .. }) = (self.source, self.selection)
        else {
            return;
        };
        // Normal exit is the native portrait event. Interrupts instead
        // discard only the menu, keeping the drops that already happened.
        if before != commands.battle().party_formation() {
            self.pending = Some(BattleUiCommand::Formation { source, before });
        }
        self.selection = Selection::Command;
    }

    fn fallback_hud(
        &mut self,
        ui: &Ui,
        commands: &BattleCommands,
        names: &[String; ACTOR_SLOTS],
        actor_idle: [bool; ACTOR_SLOTS],
        next: Option<usize>,
        resolving_action: bool,
    ) {
        let [width, height] = ui.io().display_size;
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
                        ui,
                        "精",
                        actor.vitals.current.hp,
                        actor.vitals.maximum.hp,
                        142.,
                        HEALTH,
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
                    let enabled = !resolving_action && actor_idle[slot] && next == Some(slot);
                    {
                        let _disabled = ui.begin_disabled(
                            !enabled
                                || self.pending.is_some()
                                || matches!(self.selection, Selection::Formation { .. }),
                        );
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
                    } else if commands.battle().tactics[slot].automatic {
                        ui.text("自动");
                    } else if enabled {
                        ui.text("可行动");
                    }
                    let current = actor.vitals.current;
                    let maximum = actor.vitals.maximum;
                    draw_resource(ui, "精", current.hp, maximum.hp, 106., HEALTH);
                    ui.same_line();
                    draw_resource(
                        ui,
                        "气",
                        current.qi,
                        maximum.qi,
                        106.,
                        [0.48, 0.33, 0.13, 1.],
                    );
                    ui.same_line();
                    draw_resource(
                        ui,
                        "神",
                        current.mp,
                        maximum.mp,
                        106.,
                        [0.19, 0.35, 0.61, 1.],
                    );
                }
            });
    }

    fn draw_timeline(
        &self,
        ui: &Ui,
        commands: &BattleCommands,
        names: &[String; ACTOR_SLOTS],
        next: Option<usize>,
    ) {
        let width = ui.io().display_size[0];
        ui.window("行动顺序##pal3-battle-timeline")
            .position([width * 0.5, 12.], Condition::Always)
            .position_pivot([0.5, 0.])
            .title_bar(false)
            .always_auto_resize(true)
            .movable(false)
            .build(|| {
                ui.text(next.map_or("行动顺序".into(), |slot| {
                    format!("下一位：{}", names[slot])
                }));
                let track = width * 0.39;
                let [x, y] = ui.cursor_screen_pos();
                let draw = ui.get_window_draw_list();
                draw.add_line(
                    [x + 10., y + 22.],
                    [x + track - 10., y + 22.],
                    [0.68, 0.68, 0.68, 1.],
                )
                .thickness(3.)
                .build();
                draw.add_line(
                    [x + track * 0.5, y + 6.],
                    [x + track * 0.5, y + 38.],
                    [0.95, 0.8, 0.4, 1.],
                )
                .thickness(2.)
                .build();
                for slot in (0..ACTOR_SLOTS)
                    .filter(|&slot| Some(slot) != next)
                    .chain(next)
                {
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
        setup(unsupported, false, false)
    }

    fn setup(unsupported: bool, party: bool, extra: bool) -> BattleCommands {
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
        if extra { actors[6] = Some(actor()); }
        if party {
            actors[1] = Some(actor());
        }
        let mut state = BattleState::new(actors, Opening::PartyReady, 1, 0);
        if party {
            let mut places = [None; ACTOR_SLOTS];
            places[0] = Some(6);
            places[1] = Some(1);
            state.set_formation(
                places,
                [crate::openpal3::combat::battle::AttackPattern::Single; ACTOR_SLOTS],
            );
        }
        BattleCommands::new(state)
    }

    #[test]
    #[ignore = "local PAL3_ASSET_PATH"]
    fn shipped_reference_wheel_and_hud_match_viewport_edges() {
        use crate::openpal3::ui_art::fixture;
        let assets = fixture::shipped();
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        let font = ctx.fonts().build_rgba32_texture();
        let font = image::RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
        let mut actors = std::array::from_fn(|_| None);
        let player = PhysicalActor::new(
            20,
            Attributes {
                hp: 112,
                mp: 41,
                speed: 3,
                attack: 350,
                ..Default::default()
            },
            Resources {
                hp: 112,
                qi: 26,
                mp: 41,
            },
        );
        actors[5] = Some(player.clone());
        actors[5].as_mut().unwrap().role_id = Some(7301);
        actors[0] = Some(player);
        let commands = BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0));
        let names = std::array::from_fn(|slot| format!("actor-{slot}"));
        for ([w, h], center) in [([1280., 768.], [213., 572.]), ([960., 544.], [156., 405.])] {
            ctx.io_mut().display_size = [w, h];
            let mut panel = BattleUi {
                assets: Some(assets.clone()),
                ..Default::default()
            };
            for (i, (pos, down)) in [([0., 0.], false), (center, true), (center, false)]
                .into_iter()
                .enumerate()
            {
                ctx.io_mut().mouse_pos = pos;
                ctx.io_mut().mouse_down[0] = down;
                panel.draw_with_actor_idle(
                    ctx.frame(),
                    &commands,
                    &names,
                    [true; ACTOR_SLOTS],
                    &[None; ACTOR_SLOTS],
                    true,
                    true,
                    true,
                    false,
                    true,
                    &Default::default(),
                );
                let data = ctx.render();
                if i == 0 {
                    fixture::capture("battle", data, &font);
                    let scale = (w / 1280.).min(h / 768.);
                    for [x, y] in [
                        [w * 0.1, h - 99. * scale],
                        [w * 0.1 + 9. * scale, h - 272. * scale],
                        [w * 0.9 - 316. * scale, 14. * scale],
                    ] {
                        assert!(
                            data.draw_lists()
                                .flat_map(|l| l.vtx_buffer())
                                .any(|v| (v.pos[0] - x).abs() < 0.1 && (v.pos[1] - y).abs() < 0.1)
                        );
                    }
                }
            }
            assert!(panel.selection == Selection::AttackTarget);
        }
    }

    #[test]
    #[ignore = "requires local PAL3_ASSET_PATH"]
    fn shipped_sword_joins_lineup_and_respects_charge() {
        use super::super::{sword::MagicSwordCharge, trial::TrialInput};
        use crate::openpal3::ui_art::fixture;
        let assets = fixture::shipped();
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        let font = ctx.fonts().build_rgba32_texture();
        let font = image::RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
        let names = std::array::from_fn(|i| i.to_string());
        for [w, h] in [[1280., 768.], [960., 544.]] {
            ctx.io_mut().display_size = [w, h];
            let scale = h / 768.;
            let at = |x: f32, y: f32| [w * 0.1 + (9. + x) * scale, h + (y - 272.) * scale];
            for charged in [false, true] {
                let mut cmds = commands(false);
                cmds.battle_mut_for_test()
                    .actor_mut_for_test(0)
                    .magic_sword_charge = Some(MagicSwordCharge {
                    spell_id: 501,
                    charge: if charged { 200. } else { 199. },
                    gain_per_marker: 1,
                });
                let mut panel = BattleUi {
                    assets: Some(assets.clone()),
                    ..Default::default()
                };
                let mut frame =
                    |panel: &mut BattleUi, pos, down, step, confirm, name: Option<&str>| {
                        ctx.io_mut().mouse_pos = pos;
                        ctx.io_mut().mouse_down[0] = down;
                        let mut pad = TrialInput::default();
                        pad.confirm = confirm;
                        pad.target_step = step;
                        panel.draw_with_actor_idle(
                            ctx.frame(),
                            &cmds,
                            &names,
                            [true; ACTOR_SLOTS],
                            &[None; ACTOR_SLOTS],
                            true,
                            true,
                            true,
                            false,
                            true,
                            &pad,
                        );
                        let data = ctx.render();
                        if let Some(name) = name {
                            fixture::capture(name, data, &font);
                        }
                    };
                let outside = [0., 0.];
                frame(
                    &mut panel,
                    outside,
                    false,
                    0,
                    false,
                    Some(if charged { "sword" } else { "sword-disabled" }),
                );
                // Transparent lower right corner of mj0 must pass through.
                for down in [true, false] {
                    frame(&mut panel, at(60., 160.), down, 0, false, None);
                }
                assert!(panel.pending.is_none() && panel.selection == Selection::Command);
                for down in [true, false] {
                    frame(&mut panel, at(13., 144.), down, 0, false, None);
                }
                let sword = Some(BattleUiCommand::Sword { source: 0 });
                assert_eq!(
                    panel.take_pending(),
                    if charged { sword.clone() } else { None }
                );
                assert!(panel.select_source(&cmds, 0));
                for down in [true, false] {
                    frame(&mut panel, at(76., 132.), down, 0, false, None);
                }
                assert!(panel.selection == Selection::Recovery);
                panel.back(&cmds);
                frame(&mut panel, outside, false, -1, false, None);
                assert_eq!(panel.wheel_focus == 9, charged);
                if charged {
                    frame(&mut panel, outside, false, 0, true, None);
                    assert_eq!(panel.take_pending(), sword);
                }
            }
        }
    }

    #[test]
    #[ignore = "requires local PAL3_ASSET_PATH"]
    fn shipped_wheel_uses_cropped_tiles_and_queues_only_valid_targets() {
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [960., 544.];
        context.fonts().build_rgba32_texture();
        let commands = commands(false);
        let mut panel = BattleUi {
            assets: Some(assets.clone()),
            ..Default::default()
        };
        let names = std::array::from_fn(|slot| format!("actor-{slot}"));
        let mut frame = |x: f32, y: f32, held| {
            let io = context.io_mut();
            io.mouse_pos = [x,y];
            io.mouse_down[0] = held;
            panel.draw_with_actor_idle(
                context.frame(),
                &commands,
                &names,
                [true; ACTOR_SLOTS],
                &[None; ACTOR_SLOTS],
                true,
                true,
                false,
                false,
                true,
                &Default::default(),
            );
            let draw = context.render();
            assert!(draw.total_vtx_count > 0);
            assert!(
                draw.draw_lists()
                    .flat_map(|list| list.commands())
                    .any(|cmd| matches!(cmd,
                imgui::DrawCmd::Elements { cmd_params, .. } if cmd_params.texture_id.id()>100))
            );
            panel.selection
        };
        frame(0., 0., false);
        frame(181., 431., true);
        assert!(frame(181., 431., false) == Selection::Command);
        frame(156., 406., true);
        assert!(frame(156., 406., false) == Selection::AttackTarget);
        assert!(!panel.choose_target(&commands, 0));
        assert!(panel.choose_target(&commands, 5));
        assert_eq!(
            native::tile(&assets, "control/attack0").unwrap().size,
            [45., 45.]
        );
        assert_eq!(
            native::tile(&assets, "attacksequen/back").unwrap().size,
            [312., 27.]
        );
    }

    #[test]
    #[ignore = "requires local PAL3_ASSET_PATH"]
    fn shipped_submenus_route_tactics_formation_and_protection_clicks() {
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.io_mut().display_size = [800., 600.];
        ctx.style_mut().anti_aliased_lines_use_tex = false;
        let font = ctx.fonts().build_rgba32_texture();
        let font = image::RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
        let mut pages = std::collections::HashSet::new();
        let commands = setup(false, true, false);
        let mut panel = BattleUi {
            assets: Some(assets),
            ..Default::default()
        };
        let names = std::array::from_fn(|slot| format!("actor-{slot}"));
        let mut click = |pos, panel: &mut BattleUi| {
            let mut movement = None;
            for down in [false, true, false] {
                ctx.io_mut().mouse_pos = pos;
                ctx.io_mut().mouse_down[0] = down;
                let page = match panel.selection {
                    Selection::Tactics(_) => Some("tactics"),
                    Selection::Formation { .. } => Some("formation"),
                    Selection::Protection { .. } => Some("protection"),
                    _ => None,
                };
                let ui = ctx.frame();
                let white = ui.font_tex_uv_white_pixel();
                movement = panel.draw_with_actor_idle(
                    ui,
                    &commands,
                    &names,
                    [true; ACTOR_SLOTS],
                    &[None; ACTOR_SLOTS],
                    true,
                    true,
                    false,
                    false,
                    true,
                    &Default::default(),
                );
                let data = ctx.render();
                assert!(data.total_vtx_count > 0);
                if let Some(page) = page
                    && pages.insert(page)
                {
                    crate::openpal3::ui_art::fixture::capture(page, data, &font);
                    // ImGui uses the font texture's white pixel for solid
                    // disabled fills and focus outlines. Reject actual glyphs.
                    for list in data.draw_lists() {
                        for cmd in list.commands() {
                            if let imgui::DrawCmd::Elements {
                                count,
                                cmd_params: p,
                            } = cmd
                                && p.texture_id.id() == 0
                            {
                                assert!(
                                    list.idx_buffer()[p.idx_offset..p.idx_offset + count]
                                        .iter()
                                        .all(|&i| list.vtx_buffer()[p.vtx_offset + usize::from(i)]
                                            .uv
                                            == white),
                                    "{page} has an extra text overlay"
                                );
                            }
                        }
                    }
                }
            }
            movement
        };
        click([111., 456.], &mut panel);
        assert!(matches!(panel.selection, Selection::Tactics(_)));
        click([160., 492.], &mut panel);
        assert!(matches!(panel.selection,Selection::Tactics(m) if m.draft().automatic));
        click([101., 439.], &mut panel);
        assert!(panel.selection == Selection::Command && panel.pending.is_none());
        click([111., 499.], &mut panel);
        assert!(matches!(
            panel.selection,
            Selection::Formation { held: None, .. }
        ));
        click([161.25, 467.], &mut panel);
        assert!(matches!(
            panel.selection,
            Selection::Formation { held: Some(0), .. }
        ));
        // The center is occupied. Each elemental medallion must point
        // at its stored slot, even if the arena uses a rotated grid.
        for (i, pos) in [
            [162., 503.],
            [129., 478.],
            [182., 440.],
            [141., 441.],
            [195., 478.],
        ]
        .into_iter()
        .enumerate()
        {
            if i != 0 {
                click([161.25, 467.], &mut panel);
            }
            assert_eq!(click(pos, &mut panel), Some((0, 0, i as u8 + 1)));
        }
        click([97., 390.], &mut panel);
        assert!(panel.selection == Selection::Command);
        click([155., 456.], &mut panel);
        assert!(matches!(panel.selection, Selection::Protection { .. }));
        click([626., 325.], &mut panel);
        assert!(matches!(
            panel.selection,
            Selection::Protection { target: Some(1) }
        ));
        click([678., 402.], &mut panel);
        assert_eq!(
            panel.pending,
            Some(BattleUiCommand::Protect {
                source: 0,
                target: Some(1)
            })
        );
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
    fn invalid_target_cannot_redirect_a_confirm_to_a_survivor() {
        let mut commands = setup(false, false, true);
        let mut ui = BattleUi::default();
        assert!(ui.select_source(&commands, 0));
        assert!(ui.begin_attack(&commands));
        let positions = [None; ACTOR_SLOTS];
        ui.focus_attack(&commands, 0, &positions, 0);
        assert_eq!(ui.focused_target, Some(5));
        let dead = commands.battle_mut_for_test().actor_mut_for_test(5);
        dead.vitals.current.hp = 0;
        dead.vitals.enabled = false;
        let (targets, previous) = ui.focus_attack(&commands, 0, &positions, 0);
        assert_eq!(targets, [6]);
        assert_eq!(previous, None);
        assert_eq!(ui.focused_target, Some(6));
        assert!(!ui.choose_target(&commands, 5));
        commands
            .battle_mut_for_test()
            .actor_mut_for_test(6)
            .vitals
            .removed = true;
        ui.focus_attack(&commands, 0, &positions, 0);
        assert_eq!(ui.focused_target, None);
        assert_eq!(ui.take_pending(), None);
    }

    #[test]
    fn cancelling_discards_pending_click_without_consuming_the_turn() {
        let mut commands = commands(false);
        let mut ui = BattleUi::default();
        assert!(ui.select_source(&commands, 0));
        assert!(ui.choose_defend());
        ui.back(&commands);
        assert_eq!(ui.apply_pending(&mut commands).unwrap(), None);
        assert!(commands.ready_actors().any(|slot| slot == 0));
    }

    #[test]
    #[ignore = "requires local PAL3_ASSET_PATH"]
    fn shipped_ai_focus_seam_and_private_draft() {
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let commands = setup(false, true, false);
        let mut panel = BattleUi {
            assets: Some(assets.clone()),
            ..Default::default()
        };
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.io_mut().display_size = [1280., 768.];
        ctx.fonts().build_rgba32_texture();
        let names = std::array::from_fn(|slot| format!("actor-{slot}"));
        let mut frame = |panel: &mut BattleUi, pos, down, right, step, confirm| {
            let mut pad = super::super::trial::TrialInput::default();
            pad.confirm = confirm;
            pad.target_step = step;
            ctx.io_mut().mouse_pos = pos;
            ctx.io_mut().mouse_down[0] = down;
            ctx.io_mut().mouse_down[1] = right;
            panel.draw_with_actor_idle(
                ctx.frame(),
                &commands,
                &names,
                [true; ACTOR_SLOTS],
                &[None; ACTOR_SLOTS],
                true,
                true,
                true,
                false,
                true,
                &pad,
            );
            let data = ctx.render();
            if let Selection::Tactics(menu) = panel.selection {
                let drawn = |name: &str| {
                    let id = native::tile(&assets, name).unwrap().id;
                    data.draw_lists().flat_map(|list| list.commands()).any(|cmd| {
                        matches!(cmd, imgui::DrawCmd::Elements { cmd_params: p, .. } if p.texture_id == id)
                    })
                };
                assert!(drawn("control/ai/back") && !drawn("control/back"));
                assert!(drawn("control/ai/ok0"));
                assert!(drawn(if panel.source == Some(0) {
                    "control/ai/jingtian"
                } else {
                    "control/ai/xuejian"
                }));
                for (key, state) in ["attack", "item", "skill", "magic", "affirmative", "ai"]
                    .into_iter()
                    .zip({
                        let t = menu.draft();
                        [
                            t.attack,
                            t.item,
                            t.skill,
                            t.magic,
                            t.support_first,
                            t.automatic,
                        ]
                    })
                {
                    assert!(drawn(&format!("control/ai/{key}{}", u8::from(state))));
                }
            }
        };
        let away = [600., 300.];
        frame(&mut panel, away, false, false, 0, false);
        panel.wheel_focus = 6;
        frame(&mut panel, away, false, false, 0, true);
        assert!(matches!(panel.selection, Selection::Tactics(m) if !m.draft().automatic));
        frame(&mut panel, away, false, false, 1, true);
        assert!(panel.pending.is_none() && panel.submenu.focused(6));
        frame(&mut panel, away, false, false, -1, false);
        frame(&mut panel, away, false, false, 0, true);
        assert!(matches!(panel.selection, Selection::Tactics(m) if m.draft().automatic));
        for down in [false, true, false] {
            frame(&mut panel, [220., 544.], down, false, 0, false);
        }
        assert!(
            matches!(panel.selection, Selection::Tactics(m) if m.draft().item && m.draft().attack)
        );
        assert!(panel.select_source(&commands, 1));
        assert!(panel.begin_tactics(&commands));
        frame(&mut panel, away, false, false, 0, true);
        assert!(
            matches!(panel.selection, Selection::Tactics(m) if !m.draft().automatic && !m.draft().item)
        );
        frame(&mut panel, away, false, true, 0, true);
        assert!(panel.selection == Selection::Command);
        assert!(panel.pending.is_none());
        frame(&mut panel, away, false, false, 0, false);
        assert!(panel.begin_tactics(&commands));
        frame(&mut panel, [400., 676.], false, false, 0, false);
        frame(&mut panel, [400., 676.], true, false, 0, false);
        assert!(panel.selection == Selection::Command);
        assert!(panel.pending.is_none());
        assert_eq!(commands.battle().tactics[0].to_world(), [0; 6]);
    }

    #[test]
    #[ignore = "requires local PAL3_ASSET_PATH"]
    fn shipped_wheel_pad_routes_commands_once_and_skips_disabled_tiles() {
        use super::super::trial::TrialInput;
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let commands = setup(false, true, true);
        let mut panel = BattleUi { assets: Some(assets), ..Default::default() };
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.io_mut().display_size = [960., 544.];
        ctx.fonts().build_rgba32_texture();
        let names = std::array::from_fn(|slot| format!("actor-{slot}"));
        let mut frame = |panel: &mut BattleUi, step, confirm, defend, allow| {
            let mut pad = TrialInput::default();
            pad.confirm = confirm;
            pad.defend = defend;
            pad.target_step = step;
            panel.draw_with_actor_idle(
                ctx.frame(), &commands, &names, [true; ACTOR_SLOTS], &[None; ACTOR_SLOTS],
                allow, true, allow, false, true, &pad,
            );
            assert!(ctx.render().total_vtx_count > 0);
            panel.selection
        };
        frame(&mut panel, 0, false, true, false);
        assert!(panel.pending.is_none());
        panel.back(&commands);
        assert!(panel.source.is_none());
        assert!(frame(&mut panel, 0, true, false, true) == Selection::Command);
        assert_eq!(panel.source, Some(0));
        assert!(frame(&mut panel, 0, true, false, true) == Selection::AttackTarget);
        frame(&mut panel, 0, false, false, true);
        frame(&mut panel, 1, false, false, true);
        frame(&mut panel, 0, true, false, true);
        assert_eq!(panel.take_pending(), Some(BattleUiCommand::Attack { source: 0, target: 6 }));
        assert!(panel.select_source(&commands, 0));
        for expected in [
            Selection::PartyAction { skill: false },
            Selection::PartyAction { skill: true },
            Selection::Recovery,
        ] {
            assert!(frame(&mut panel, 1, true, false, true) == expected);
            panel.back(&commands);
        }
        assert!(matches!(frame(&mut panel, 1, true, false, false), Selection::Tactics(_)));
        frame(&mut panel, 0, false, false, true);
        assert!(matches!(
            frame(&mut panel, 0, true, false, true),
            Selection::Tactics(menu) if menu.draft().automatic
        ));
        panel.back(&commands);
        assert!(matches!(frame(&mut panel, 1, true, false, true), Selection::Formation { .. }));
        frame(&mut panel, 0, false, false, true);
        assert!(matches!(
            frame(&mut panel, 0, true, false, true),
            Selection::Formation { held: Some(1), .. }
        ));
        panel.back(&commands);
        assert!(matches!(frame(&mut panel, 1, true, false, true), Selection::Protection { .. }));
        frame(&mut panel, 0, false, false, true);
        assert!(matches!(
            frame(&mut panel, 0, true, false, true),
            Selection::Protection { target: Some(1) }
        ));
        frame(&mut panel, 1, false, false, true);
        frame(&mut panel, 0, true, false, true);
        assert_eq!(panel.take_pending(), Some(BattleUiCommand::Protect { source: 0, target: Some(1) }));
        assert!(panel.select_source(&commands, 0));
        frame(&mut panel, -1, false, false, true);
        assert_eq!(panel.wheel_focus, 8);
        frame(&mut panel, 1, false, false, true);
        assert_eq!(panel.wheel_focus, 0);
        frame(&mut panel, 0, false, true, true);
        assert_eq!(panel.take_pending(), Some(BattleUiCommand::Defend { source: 0 }));
        assert!(panel.select_source(&commands, 0));
        for _ in 0..4 {
            frame(&mut panel, -1, false, false, true);
        }
        frame(&mut panel, 0, true, false, true);
        assert_eq!(panel.take_pending(), Some(BattleUiCommand::Escape { source: 0 }));
    }

    #[test]
    fn gamepad_attack_requires_visible_target_and_defend_respects_admission() {
        use super::super::trial::TrialInput;
        let _lock = super::super::trial::TRIAL_UI.lock().unwrap();
        let commands = setup(false, false, true);
        let mut panel = BattleUi::default();
        assert!(panel.select_source(&commands, 0));
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [960., 544.];
        context.fonts().build_rgba32_texture();
        let names = std::array::from_fn(|slot| format!("actor-{slot}"));
        let mut frame = |panel: &mut BattleUi, confirm, defend, supported, step| {
            let mut pad = TrialInput::default();
            pad.confirm = confirm;
            pad.defend = defend;
            pad.target_step = step;
            panel.draw_with_actor_idle(
                context.frame(), &commands, &names, [true; ACTOR_SLOTS], &[None; ACTOR_SLOTS],
                supported, false, false, false, false, &pad,
            );
            context.render();
        };
        frame(&mut panel, true, false, true, 0);
        assert!(panel.selection == Selection::AttackTarget);
        frame(&mut panel, true, false, true, 0);
        assert_eq!(panel.focused_target, Some(5));
        assert!(panel.pending.is_none());
        panel.back(&commands);
        assert!(panel.selection == Selection::Command);
        frame(&mut panel, false, true, false, 0);
        assert!(panel.pending.is_none());
        frame(&mut panel, false, true, true, 0);
        assert_eq!(panel.take_pending(), Some(BattleUiCommand::Defend { source: 0 }));
        assert!(panel.select_source(&commands, 0));
        frame(&mut panel, true, false, true, 0);
        frame(&mut panel, false, false, true, 0);
        frame(&mut panel, false, false, true, -1);
        assert_eq!(panel.focused_target, Some(6));
        frame(&mut panel, true, false, true, 0);
        assert_eq!(panel.take_pending(), Some(BattleUiCommand::Attack { source: 0, target: 6 }));
    }

    #[test]
    fn drawing_clears_a_pending_click_when_its_actor_has_become_busy() {
        let _lock = super::super::trial::TRIAL_UI.lock().unwrap();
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
