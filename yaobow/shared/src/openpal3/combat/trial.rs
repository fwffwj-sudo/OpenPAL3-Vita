use std::{collections::VecDeque, rc::Rc};

#[cfg(test)]
use super::battle::RecoveryEffect;
use anyhow::{Context, Result, bail};
use crosscom::ComRc;
#[cfg(test)]
use fileformats::pal3::gdb::ItemDefinition;
use imgui::Ui;
use radiance::comdef::{IEntityExt, IScene, ISceneExt, ISceneManager};
use radiance::math::{Mat44, Vec3};

use crate::openpal3::{
    directors::SceneManagerExtensions,
    scene::{ScnScene, create_mv3_entity},
    states::global_state::GlobalState,
};

use super::{
    CombatRng,
    arena::{ArenaConfig, BattleArena, party_battle_model},
    battle::{AttackOutcome, AttackReport},
    commands::BattleCommands,
    ending_group::{EndingEvent, VictoryEvent},
    ending_music::EndingMusicState,
    ending_presentation::EndingGroupStep,
    ending_ui::{EndingUiInput, EndingUiStep},
    lifecycle::{
        BattleId, BattleOutcome, BattleReturn, BattleTerminal, StoryBattleRequest, TerminalPhase,
    },
    magic::{SpellStatus, SpellTargets},
    presentation_host::BattlePresentationHost,
    settlement::BattleSettlement,
    setup::BattleSetup,
    timeline::{ACTOR_SLOTS, Opening},
};
use super::{
    ending_exp::ExpPanelOverlay, ending_gains::GainNoticeOverlay,
    ending_rewards::RewardNoticeOverlay, ui::native::tile,
};
use crate::openpal3::ui_art::Canvas;

#[path = "trial_loading.rs"]
mod loading;

#[path = "native_list.rs"]
mod native_list;

#[derive(Default)]
pub(crate) struct TrialInput {
    page: i32,
    pub(super) target_step: i32,
    pub(super) defend: bool,
    pub(super) confirm: bool,
    cancel: bool,
    shortcuts: [bool; 3],
}

impl TrialInput {
    pub(crate) fn read(input: &dyn radiance::input::InputEngine) -> Self {
        use radiance::input::Key;
        let pressed = |key| input.get_key_state(key).pressed();
        let cancel = pressed(Key::GamePadSouth);
        let page = i32::from(pressed(Key::GamePadDPadDown)) - i32::from(pressed(Key::GamePadDPadUp));
        Self {
            page,
            target_step: if page != 0 { page } else {
                i32::from(pressed(Key::GamePadDPadRight)) - i32::from(pressed(Key::GamePadDPadLeft))
            },
            defend: !cancel && pressed(Key::GamePadNorth),
            confirm: !cancel && pressed(Key::GamePadEast),
            cancel,
            // Keep levels, not edges: TacticsKeys owns repeat and release timing.
            shortcuts: [Key::GamePadL, Key::GamePadR, Key::GamePadWest]
                .map(|key| input.get_key_state(key).is_down()),
        }
    }

    #[cfg(test)]
    fn confirmation(confirm: bool) -> Self {
        Self { confirm, ..Self::default() }
    }
}

#[derive(Default)]
pub(crate) struct StoryBattleTrial {
    active: Option<ActiveTrial>,
    loading: Option<Box<loading::Entry>>,
    #[cfg(test)]
    staged: bool,
    session: super::commands::party_commands::PartySession,
    blocked: Option<String>,
    game_over: bool,
    return_to_title: bool,
    encounter_rejected: bool,
    timing: BattleTiming,
}

// CPU time for the trial update, including the audio pump and logging.
// The general Vita frame timer measures rendering separately.
#[derive(Default)]
struct BattleTiming {
    fight: u128,
    transition: u128,
    ending: u128,
    over_50ms: usize,
}

struct ActiveTrial {
    id: BattleId,
    host: Box<BattlePresentationHost>,
    pearl_movies: super::pearl_movie::PearlMovies,
    adventure: ComRc<IScene>,
    adventure_active: bool,
    terminal: BattleTerminal,
    encounter_role: Option<u8>,
    names: [String; ACTOR_SLOTS],
    result: Option<(BattleOutcome, BattleSettlement)>,
    animated_ending: bool,
    ending_elapsed: f32,
    ending_banner: bool,
    ending_fade: [u8; 4],
    cards: Option<ExpPanelOverlay>,
    gains: Option<GainNoticeOverlay>,
    rewards: Option<RewardNoticeOverlay>,
    native_list: native_list::List,
    result_panel: ResultPanel,
    game_over_on_defeat: bool,
    opening: Opening,
    opening_notice_secs: f32,
    escape_failure_secs: f32,
    loss_notices: VecDeque<(String, f32)>,
    item_page: usize,
    list_focus: crate::openpal3::pad_focus::PadFocus<(u32, Option<usize>)>,
    item_touch_y: Option<f32>,
    impacts: [f32; ACTOR_SLOTS],
    spell_flashes: [f32; ACTOR_SLOTS],
    damage_numbers: [VecDeque<DamageNumber>; ACTOR_SLOTS],
    framed_formation: bool,
}

const DAMAGE_NUMBER_SECS: f32 = 1.2;

fn number_duplicate_enemies(names: &mut [String; ACTOR_SLOTS]) {
    let base_names = names.clone();
    for (slot, name) in names.iter_mut().enumerate().skip(5) {
        let matches = |other: &&String| other.as_str() == name.as_str();
        if !name.is_empty() && base_names[5..].iter().filter(matches).count() > 1 {
            let ordinal = base_names[5..=slot].iter().filter(matches).count();
            *name = format!("{name} {ordinal}");
        }
    }
}

/// Confirmation belongs to the trial UI. It can advance one callback, but
/// must never stand in for the ending group's completion signal.
#[derive(Default)]
struct ResultPanel {
    age: Option<f32>,
    confirmed: bool,
    pending_click: bool,
    notice: Option<usize>,
    // Keep the earned amount legible during the final wait after a skip.
    // A live item or progression notice always takes priority.
    money_notice: Option<usize>,
}

impl ResultPanel {
    const REVEAL: f32 = 0.4;

    fn interactive(&self) -> bool {
        self.age.is_some_and(|age| age >= Self::REVEAL)
    }

    fn advance(&mut self, visible: bool, delta: f32) {
        if let Some(age) = &mut self.age {
            *age += delta;
        } else if visible {
            self.age = Some(0.);
        }
    }

    fn animation_input(&mut self, pressed: bool, animated: bool) -> bool {
        let click = std::mem::take(&mut self.pending_click);
        // The native callbacks own their individual input windows. Applying
        // a second guard here would lose edges during the first 0.8 seconds.
        let accepted = pressed && (animated || self.interactive());
        self.confirmed |= accepted;
        accepted || click
    }

    fn click(&mut self) {
        if self.interactive() {
            // The UI is drawn after this frame's group scan.
            self.confirmed = true;
            self.pending_click = true;
        }
    }

    fn can_commit(
        &self,
        animated: bool,
        terminal: &BattleTerminal,
        outcome: BattleOutcome,
    ) -> bool {
        if animated {
            terminal.outcome() == Some(outcome)
        } else {
            self.confirmed
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DamageValue {
    Hp(i32),
    Status(SpellStatus),
    Evaded,
    Missed,
    Blocked,
    ChargeInterrupted,
    ChargeRestarted,
}

impl DamageValue {
    fn physical(hit: &AttackReport) -> Self {
        if hit.hp_delta != 0 {
            Self::Hp(hit.hp_delta)
        } else if hit.evaded {
            Self::Evaded
        } else if hit.outcome == AttackOutcome::Blocked {
            Self::Blocked
        } else {
            Self::Hp(0)
        }
    }

    fn label(self) -> (String, [f32; 3]) {
        match self {
            Self::Hp(delta) if delta < 0 => (delta.unsigned_abs().to_string(), [1., 0.46, 0.34]),
            Self::Hp(delta) if delta > 0 => (format!("+{delta}"), [0.44, 1., 0.57]),
            Self::Hp(_) => ("0".into(), [0.94, 0.88, 0.65]),
            Self::Status(status) => (status.label().into(), match status {
                SpellStatus::DefenseUp => [1., 0.84, 0.42],
                SpellStatus::SpeedUp => [0.44, 1., 0.57],
                SpellStatus::AllAttributesUp => [1., 0.96, 0.78],
                SpellStatus::AttackUp => [1., 0.48, 0.40],
                SpellStatus::LuckUp => [0.81, 0.70, 1.],
                SpellStatus::Mirror => [0.44, 0.86, 1.],
                SpellStatus::AttackDown => [1., 0.55, 0.32],
                SpellStatus::DefenseDown => [1., 0.72, 0.24],
                SpellStatus::LuckDown => [0.74, 0.52, 0.95],
                SpellStatus::SpeedDown => [0.42, 0.72, 1.],
                SpellStatus::PhysicalBarrier => [0.97, 0.86, 0.59],
                SpellStatus::MagicBarrier => [0.66, 0.76, 1.],
                SpellStatus::Asleep => [0.66, 0.86, 1.],
                SpellStatus::Confused => [0.95, 0.64, 1.],
                SpellStatus::Berserk => [1., 0.46, 0.32],
                SpellStatus::Hidden => [1., 0.75, 0.48],
                SpellStatus::Cleanse | SpellStatus::ClearMind | SpellStatus::ClearControl => [0.62, 1., 0.83],
                SpellStatus::InstantDeath => [0.91, 0.54, 1.],
                SpellStatus::Silenced => [0.78, 0.65, 1.],
                SpellStatus::ItemSealed => [1., 0.65, 0.36],
            }),
            Self::Evaded => ("闪避".into(), [0.78, 0.91, 1.]),
            Self::Missed => ("未命中".into(), [0.78, 0.91, 1.]),
            Self::Blocked => ("无效".into(), [0.94, 0.88, 0.65]),
            Self::ChargeInterrupted => ("施法中断".into(), [1., 0.82, 0.45]),
            Self::ChargeRestarted => ("重新集气".into(), [1., 0.82, 0.45]),
        }
    }
}

struct DamageNumber {
    value: DamageValue,
    elapsed: f32,
}

#[cfg(test)]
#[test]
fn physical_popup_distinguishes_zero_damage_evasion_and_immunity() {
    let mut hit = AttackReport {
        target: 5,
        outcome: AttackOutcome::Miss,
        critical: false,
        evaded: false,
        reflected: false,
        recipient: None,
        hp_delta: 0,
        hp_change: 0,
        qi_change: 0,
        mp_change: 0,
        charge_interrupted: false,
        theft: None,
        stack_loss: None,
    };
    assert_eq!(DamageValue::physical(&hit).label().0, "0");
    hit.evaded = true;
    assert_eq!(DamageValue::physical(&hit).label().0, "闪避");
    hit.evaded = false;
    hit.outcome = AttackOutcome::Blocked;
    assert_eq!(DamageValue::physical(&hit).label().0, "无效");
    hit.outcome = AttackOutcome::Hit;
    hit.hp_delta = -28;
    hit.hp_change = -12;
    assert_eq!(DamageValue::physical(&hit).label().0, "28");
}

impl StoryBattleTrial {
    pub fn take_return_to_title(&mut self) -> bool {
        std::mem::take(&mut self.return_to_title)
    }

    /// Issue only ordinary player commands in the desktop script route.
    #[cfg(all(test, target_os = "windows"))]
    pub(crate) fn play_story_frame(&mut self, defend_after_swap: bool, swapped: &mut bool) -> bool {
        assert!(self.blocked.is_none(), "{:?}", self.blocked);
        assert!(!self.game_over);
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        let battle = active.host.commands().battle();
        *swapped |= battle.actor(10).is_some_and(|a| a.role_id == Some(739));
        if active.result.is_some() {
            return active.result_panel.interactive();
        }
        if active.host.entry_finished() {
            // ActiveTrial owns model updates and parks its scene between ticks.
            // Use the same active window as draw_trial_ui for this input only.
            let scene = active.host.arena().scene.clone();
            let was_active = scene.is_active();
            scene.set_active(true);
            for slot in 0..5 {
                if !active.host.select_source(slot) {
                    continue;
                }
                if *swapped && defend_after_swap {
                    assert!(active.host.select_defend());
                    break;
                }
                if (5..ACTOR_SLOTS).any(|i| active.host.select_attack_target(i)) {
                    break;
                }
            }
            scene.set_active(was_active);
        }
        false
    }

    pub(crate) fn take_encounter_rejection(&mut self) -> bool {
        std::mem::take(&mut self.encounter_rejected)
    }

    /// True also on the return frame: exploration and SCE resume next frame,
    /// never underneath the final battle UI or its consumed confirmation click.
    pub fn update(
        &mut self,
        state: &mut GlobalState,
        scenes: &ComRc<ISceneManager>,
        ui: &Ui,
        delta: f32,
        pad: TrialInput,
    ) -> bool {
        if self.game_over {
            return true;
        }
        if let Some(reason) = &self.blocked {
            ui.window("战斗中断")
                .size([480., 180.], imgui::Condition::FirstUseEver)
                .build(|| {
                    ui.text_wrapped(reason);
                    self.return_to_title |= ui.button("返回标题");
                });
            return true;
        }
        if self.active.is_none() {
            let Some(request) = state.story_battle().current().copied() else {
                self.loading.take();
                return false;
            };
            let result = self.load_entry(state, scenes, ui, request).and_then(|ready| {
                let Some((trial, mut timing)) = ready else {
                    return Ok(None);
                };
                let activation = std::time::Instant::now();
                state
                    .story_battle_mut()
                    .begin(request.id)
                    .map_err(|error| anyhow::anyhow!("Cannot begin battle: {error:?}"))?;
                if let Some(scene) = scenes.scn_scene() {
                    let scene = scene.inner::<ScnScene>();
                    state.start_battle_bgm(scene.name(), scene.sub_name());
                }
                trial.adventure.set_active(false);
                scenes.push_scene(trial.host.arena().scene.clone());
                trial.host.arena().scene.set_active(false);
                timing.record("activate", activation.elapsed());
                Ok(Some((trial, timing)))
            });
            match result {
                Ok(None) => {
                    // Staged loads suspend the field VM. Keep feeding its audio
                    // streams until the active battle takes over on the next tick.
                    if delta > 0. {
                        state.update(delta);
                    }
                    return true;
                }
                Ok(Some((mut trial, timing))) => {
                    trial.host.restore_session(self.session);
                    log::info!(
                        "PAL3 combat trial started: {:?}, enemies={:?}, opening={:?}, prepare_ms={} work_ms={} slices={} peak_ms={} peak_phase={}",
                        request.id,
                        request.enemies,
                        trial.opening,
                        timing.started.elapsed().as_millis(),
                        timing.work.as_millis(),
                        timing.slices,
                        timing.peak.as_millis(),
                        timing.phase,
                    );
                    self.timing = BattleTiming::default();
                    #[cfg(vita)]
                    super::effect_instances::log_heap("enter", 0);
                    self.active = Some(trial);
                }
                Err(error)
                    if request.encounter_role.is_some()
                        && state.cancel_encounter(request.id).is_ok() =>
                {
                    log::warn!("PAL3 map encounter could not start: {error:#}");
                    self.encounter_rejected = true;
                }
                Err(error) => self.stop(state, scenes, error),
            }
            return true;
        }
        let start = std::time::Instant::now();
        let active = self.active.as_mut().unwrap();
        let ending = active.result.is_some();
        state.update(delta);
        match active.advance(state, scenes, ui, delta, pad) {
            Ok(Some(action)) => {
                self.game_over = action == BattleReturn::GameOver;
                self.return_to_title |= self.game_over;
                self.session = active.host.commands().party_session();
                self.active = None;
                #[cfg(vita)]
                super::effect_instances::log_heap("returned", 0);
                let return_ms = start.elapsed().as_millis();
                self.timing.over_50ms += usize::from(return_ms >= 50);
                log::info!(
                    "PAL3 battle update ms: fight_max={} stage={} ending_max={} return={} frames_ge50={}",
                    self.timing.fight, self.timing.transition, self.timing.ending,
                    return_ms, self.timing.over_50ms,
                );
            }
            Ok(None) => {
                let ms = start.elapsed().as_millis();
                self.timing.over_50ms += usize::from(ms >= 50);
                if ending {
                    self.timing.ending = self.timing.ending.max(ms);
                } else if active.result.is_some() {
                    self.timing.transition = ms;
                } else {
                    self.timing.fight = self.timing.fight.max(ms);
                }
            }
            Err(error) => self.stop(state, scenes, error),
        }
        true
    }

    fn stop(
        &mut self,
        state: &mut GlobalState,
        scenes: &ComRc<ISceneManager>,
        error: anyhow::Error,
    ) {
        let reason = format!("{error:#}");
        log::error!("PAL3 combat trial stopped: {reason}");
        self.blocked = Some(reason);
        state.stop_combat_travel_sounds();
        state.end_battle_bgm(false);
        if let Some(scene) = scenes.scene() {
            scene.set_active(false);
        }
    }
}

enum EndingProgress {
    Waiting,
    Panel,
    Escaped,
}

impl ActiveTrial {
    #[cfg(test)]
    fn prepare_hit_sounds(&self, state: &mut GlobalState) {
        for name in self.hit_sounds() {
            state.prepare_combat_hit_sound(&name);
        }
    }

    fn hit_sounds(&self) -> VecDeque<String> {
        let mut sounds = VecDeque::new();
        let mut add = |name: &str| {
            if !sounds.iter().any(|s| s == name) {
                sounds.push_back(name.to_owned());
            }
        };
        let battle = self.host.commands().battle();
        let markers = super::commands::AttackMarkers::NATIVE;
        for slot in 5..ACTOR_SLOTS {
            let Some(actor) = battle.actor(slot) else { continue };
            if let Some(name) = super::enemy_cues::enemy_reaction_sound(actor) {
                add(name);
            }
            let marker = markers.primary;
            if let Some(cue) = super::enemy_cues::enemy_melee_cue(actor, marker) {
                add(cue.sound);
            }
        }
        for slot in 0..5 {
            let Some(actor) = battle.actor(slot) else { continue };
            for marker in [markers.primary, markers.secondary] {
                if let Some(name) = super::melee_presentation::party_attack_sound(
                    slot, actor.weapon_subtype, actor.magic_sword, marker, markers,
                ) {
                    add(name);
                }
            }
            for name in [
                super::reaction_presentation::party_reaction_sound(slot, false),
                super::melee_presentation::party_travel_sound(slot),
            ].into_iter().flatten() {
                add(name);
            }
        }
        // Guard, cleanup, item cue, results and upgrades. Long or looping
        // samples keep their usual streaming path on the first marker.
        for name in ["we020", "wd020", "wd206", "wa012", "wa013", "wa014", "wa015"] {
            add(name);
        }
        sounds
    }

    #[cfg(test)]
    fn prepare(
        state: &GlobalState,
        scenes: &ComRc<ISceneManager>,
        ui: &Ui,
        request: StoryBattleRequest,
    ) -> Result<Self> {
        let mut task = Self::prepare_steps(state, scenes, ui, request, Default::default())?;
        loop {
            if let std::task::Poll::Ready(result) = loading::poll(&mut task) {
                return result;
            }
        }
    }

    // Keep the battle setup's large temporaries out of the idle update's stack frame.
    #[cfg_attr(target_os = "vita", inline(never))]
    fn prepare_steps(
        state: &GlobalState,
        scenes: &ComRc<ISceneManager>,
        ui: &Ui,
        request: StoryBattleRequest,
        progress: loading::Progress,
    ) -> Result<loading::Task> {
        if request.enemies.iter().all(Option::is_none) {
            bail!("The combat trial requires an authored enemy formation");
        }
        if request.settings.must_fail && request.settings.max_rounds != i32::MAX {
            bail!("Must-fail round-limit handoff is not supported by the combat trial");
        }
        let adventure = scenes.scene().context("Missing adventure scene")?;
        let component = scenes.scn_scene().context("Missing adventure SCN")?;
        let scn = component.inner::<ScnScene>();
        let assets = state.asset_mgr();
        let data = assets.stats_data();
        // Asset fixtures need reproducible outcomes; live battles stay random.
        let rng = CombatRng::new(if cfg!(test) { 6 } else { rand::random() });
        let mut setup = {
            let persistent = state.persistent_state();
            BattleSetup::for_request(
                persistent.party(),
                persistent.stats(),
                &data,
                &request,
                rng,
                persistent.money(),
                persistent.encounter_items(),
            )
            .map_err(|error| anyhow::anyhow!("Unsupported combat setup: {error:?}"))?
        };
        setup.battle.set_must_fail(request.settings.must_fail);
        setup
            .battle
            .set_party_magic(state.persistent_state().magic().clone());
        setup
            .battle
            .item_bag
            .load(state.persistent_state().inventory(), &data);
        if request.encounter_role.is_some() {
            for (index, profile) in setup.enemy_profiles.iter().enumerate() {
                let Some(profile) = profile else { continue };
                let actor = setup
                    .battle
                    .actor(index + 5)
                    .context("Missing encounter actor")?;
                if actor.unsupported_turn_effects || !actor.supports_enemy_normal_attack() {
                    bail!(
                        "Encounter enemy {} uses unsupported turn or attack effects",
                        profile.role_id
                    );
                }
            }
        }
        // Snapshot the inputs now. No UI, GlobalState or scene borrow
        // survives a yield. All graphics and sound calls stay on the main thread.
        let terrain = scn.battle_terrain(state.role_controlled()).unwrap_or(0);
        let [width, height] = ui.io().display_size;
        let weapons: [_; 5] = std::array::from_fn(|slot| {
            state.persistent_state().stats().character(slot as i32)
                .and_then(|c| c.equipment()[5])
        });
        let adventure_active = adventure.is_active();
        Ok(Box::pin(async move {
            let config = ArenaConfig::load(&assets)?;
            let scn = component.inner::<ScnScene>();
            let selection = config.select(scn.name(), scn.sub_name(), terrain)?;
            setup.battle.set_arena_element(selection.element);
            progress.step(0.06, "arena").await;
            let (mut arena, entry) = BattleArena::load_ordinary_entry(
                &assets,
                &config,
                selection,
                &setup.formation_slots,
                width / height,
            )?;
            progress.step(0.20, "actors").await;
            let mut names = std::array::from_fn(|_| String::new());
            for (slot, name) in names.iter_mut().enumerate() {
                let Some(actor) = setup.battle.actor(slot) else {
                    continue;
                };
                let (model, idle) = if slot < 5 {
                    (
                        party_battle_model(slot)
                            .context("Missing party battle model")?
                            .to_owned(),
                        "z04",
                    )
                } else {
                    (
                        data.combat_role(actor.role_id.unwrap())
                            .context("Missing battle enemy definition")?
                            .model
                            .clone(),
                        "z1",
                    )
                };
                *name = match actor.role_id {
                    Some(id) => data
                        .combat_role(id)
                        .filter(|definition| !definition.name.is_empty())
                        .map_or_else(|| model.clone(), |definition| definition.name.clone()),
                    None => ["景天", "雪见", "龙葵", "紫萱", "长卿"][slot].to_owned(),
                };
                if let Some(id) = actor.role_id {
                    let effective = actor.effective_attributes();
                    log::info!(
                        "PAL3 enemy slot {slot} id {id}: Lv={} HP={} MP={} ATK={} DEF={} SPD={} LUK={}",
                        actor.level,
                        actor.vitals.maximum.hp,
                        actor.vitals.maximum.mp,
                        effective.attack,
                        effective.defense,
                        effective.speed,
                        effective.luck,
                    );
                }
                arena.add_actor(
                    slot,
                    create_mv3_entity(
                        Rc::clone(&assets),
                        &model,
                        idle,
                        format!("trial-battle-{slot}"),
                        true,
                    )
                    .map_err(|error| anyhow::anyhow!("Cannot load battle actor {model}: {error:?}"))?,
                )?;
                if slot < 5 {
                    let weapon = weapons[slot];
                    if let Some(id) = weapon {
                        super::weapons::attach(
                            &assets,
                            &arena.scene,
                            slot,
                            arena.actor(slot).unwrap(),
                            data.item(id)
                                .context("Missing equipped weapon definition")?,
                        )?;
                    }
                }
                progress.step(0.20 + 0.26 * (slot + 1) as f32 / ACTOR_SLOTS as f32, "actors").await;
            }
            progress.step(0.46, "commands").await;
            number_duplicate_enemies(&mut names);
            // The synchronous host still validates the whole lineup. Warm the
            // same clips one at a time so its checks are cache hits. The entry
            // driver continues polling cheap hits within the frame budget.
            for slot in 0..ACTOR_SLOTS {
                let Some(actor) = setup.battle.actor(slot) else { continue };
                let entity = arena.actor(slot).context("Missing arena actor")?;
                let controller = crate::openpal3::scene::RoleController::get_role_controller(entity)
                    .context("Missing entry controller")?;
                let role = controller.inner::<crate::openpal3::scene::RoleController>();
                let melee = super::melee_presentation::MeleePresentation::entry_clips(slot, actor)?;
                let reaction = super::reaction_presentation::HitReaction::entry_clips(
                    slot, actor, &role.active_animation_name(),
                );
                for clip in melee.into_iter().chain(reaction) {
                    progress.step(0.46 + 0.04 * slot as f32 / ACTOR_SLOTS as f32, "action_clip").await;
                    if !role.prepare_anim(clip) {
                        bail!("Missing entry animation {clip} in slot {slot}");
                    }
                }
            }
            progress.step(0.50, "commands").await;
            let mut host = Box::new(BattlePresentationHost::new(
                arena,
                BattleCommands::new(setup.battle),
                entry,
            )?);
            progress.step(0.50, "effects").await;
            host.enable_trial_casting(&assets)?;
            progress.step(0.60, "art").await;
            let warm = std::time::Instant::now();
            host.prepare_trial_art(&assets);
            let art_ms = warm.elapsed().as_millis();
            progress.step(0.65, "labels").await;
            // Keep failures non-fatal. The original paths can still retry or
            // fall back if an optional resource is missing at the end of combat.
            if let Err(err) = assets.battle_labels() {
                log::warn!("PAL3 battle labels not prepared: {err}");
            }
            for slot in 0..5 {
                if let Some(controller) = host.arena().actor(slot)
                    .and_then(crate::openpal3::scene::RoleController::get_role_controller)
                {
                    let role = controller.inner::<crate::openpal3::scene::RoleController>();
                    for clip in ["z14", "z142", "z15", "z20"] {
                        progress.step(0.66 + 0.024 * slot as f32, "poses").await;
                        role.prepare_anim(clip);
                    }
                }
            }
            log::info!("PAL3 battle art ms: {art_ms}");
            progress.step(0.79, "cards").await;
            host.set_max_rounds(request.settings.max_rounds);
            // Only encounter requests have a map enemy to release. Keep story
            // battles under the same restriction for manual and item escapes.
            host.block_escape(request.encounter_role.is_none());
            let uploader = assets.ui_art().map(|art| {
                radiance_scripting::services::sprite::SpriteUploader::new(&art.cache.borrow())
            });
            Ok(Self {
                id: request.id,
                host,
                pearl_movies: Default::default(),
                adventure_active,
                adventure,
                terminal: BattleTerminal::new(request.settings),
                encounter_role: request.encounter_role,
                names,
                result: None,
                animated_ending: false,
                ending_elapsed: 0.,
                ending_banner: false,
                ending_fade: [0; 4],
                cards: uploader.as_ref().and_then(|u| ExpPanelOverlay::load(&assets, u).ok()),
                gains: uploader.as_ref().and_then(|u| GainNoticeOverlay::load(&assets, u).ok()),
                rewards: uploader.as_ref().and_then(|u| RewardNoticeOverlay::load(&assets, u).ok()),
                native_list: Default::default(),
                result_panel: ResultPanel::default(),
                game_over_on_defeat: request.settings.game_over_enabled,
                opening: setup.opening,
                opening_notice_secs: 2.5,
                escape_failure_secs: 0.,
                loss_notices: VecDeque::new(),
                item_page: 0,
                list_focus: Default::default(),
                item_touch_y: None,
                impacts: [0.; ACTOR_SLOTS],
                spell_flashes: [0.; ACTOR_SLOTS],
                damage_numbers: std::array::from_fn(|_| VecDeque::new()),
                framed_formation: false,
            })
        }))
    }

    fn advance(
        &mut self,
        state: &mut GlobalState,
        scenes: &ComRc<ISceneManager>,
        ui: &Ui,
        delta: f32,
        pad: TrialInput,
    ) -> Result<Option<BattleReturn>> {
        let delta = crate::openpal3::asset_manager::pal3_actor_frame_delta(delta);
        let scene = scenes.scene().context("Battle scene was removed")?;
        if !std::ptr::eq(&*scene, &*self.host.arena().scene) {
            bail!("Battle scene ownership changed");
        }
        let Some(delta) = self.pearl_movies.frame_delta(
            delta,
            || self.host.prepare_pearl_movies(delta),
            state,
            ui,
            pad.cancel || ui.is_key_pressed_no_repeat(imgui::Key::Escape),
        )?
        else {
            return Ok(None);
        };
        for time in &mut self.impacts {
            *time = (*time - delta).max(0.);
        }
        for time in &mut self.spell_flashes {
            *time = (*time - delta).max(0.);
        }
        for numbers in &mut self.damage_numbers {
            for number in numbers.iter_mut() {
                number.elapsed += delta;
            }
            numbers.retain(|number| number.elapsed < DAMAGE_NUMBER_SECS);
        }
        let confirm = pad.confirm || ui.is_key_pressed_no_repeat(imgui::Key::Enter);
        let mut first_scan = false;
        if self.result.is_none() {
            scene.set_active(true);
            self.host.poll_shortcuts(ui, pad.cancel, pad.shortcuts);
            let first_form: [bool; ACTOR_SLOTS] = std::array::from_fn(|slot| {
                slot >= 5
                    && self
                        .host
                        .commands()
                        .battle()
                        .actor(slot)
                        .is_some_and(|actor| actor.role_id == Some(738))
            });
            let battle_start = std::time::Instant::now();
            let step = self.host.advance_trial_input(
                f64::from(delta),
                &mut self.terminal,
                state.persistent_state().magic(),
                confirm,
            )?;
            if step.escaped {
                return self.finish_escape(state, scenes).map(Some);
            }
            if step.escape_notices.iter().any(|(_, success)| !success) {
                self.escape_failure_secs = 3.;
            }
            // Publish all item mutations atomically in their callback order.
            step.publish_live_inventory(&mut state.persistent_state_mut())
                .context("Inventory changed before the battle callbacks could be applied")?;
            if step.entry_finished && !std::mem::replace(&mut self.framed_formation, true) {
                self.host.arena().frame_formation(true);
            }
            let before_audio = battle_start.elapsed();
            step.play_motion_audio(state)?;
            let after_audio = battle_start.elapsed();
            let mut hit_log = std::time::Duration::ZERO;
            let mut replaced = std::array::from_fn::<_, ACTOR_SLOTS, _>(|slot| {
                step.turns
                    .as_ref()
                    .is_some_and(|turns| turns.replaced(slot))
                    || (first_form[slot]
                        && self
                            .host
                            .commands()
                            .battle()
                            .actor(slot)
                            .is_some_and(|actor| actor.role_id == Some(739)))
            });
            for (_, cast) in &step.casts {
                if let Some(effect) = cast.callback.as_ref().and_then(|cb| cb.effect.as_ref()) {
                    for &(slot, _) in &effect.summons {
                        replaced[slot] = true;
                    }
                }
            }
            if replaced.contains(&true) {
                let data = state.asset_mgr().stats_data();
                for (slot, name) in self.names.iter_mut().enumerate().skip(5) {
                    if replaced[slot] {
                        self.damage_numbers[slot].clear();
                        self.spell_flashes[slot] = 0.;
                        self.impacts[slot] = 0.;
                    }
                    let Some(id) = self
                        .host
                        .commands()
                        .battle()
                        .actor(slot)
                        .and_then(|a| a.role_id)
                    else {
                        continue;
                    };
                    let role = data.combat_role(id).context("Missing enemy after summon")?;
                    *name = if role.name.is_empty() {
                        role.model.clone()
                    } else {
                        role.name.clone()
                    };
                }
                number_duplicate_enemies(&mut self.names);
            }
            for (source, melee) in &step.melees {
                for hit in &melee.hits {
                    if let Some(loss) = hit.stack_loss {
                        // The packet has already removed this stack exactly once.
                        let data = state.asset_mgr().stats_data();
                        let name = data
                            .item(loss.id)
                            .map_or_else(|| loss.id.to_string(), |item| item.name.clone());
                        log::info!("PAL3 attack 914 removed {loss:?}");
                        self.loss_notices
                            .push_back((format!("被偷走了 {name} × {}", loss.count), 2.5));
                    }
                    let target = hit.recipient.unwrap_or(hit.target);
                    let value = DamageValue::physical(hit);
                    if hit.hp_change < 0 {
                        self.impacts[target] = 0.26;
                    }
                    if hit.charge_interrupted {
                        self.show_damage(target, DamageValue::ChargeInterrupted);
                        log::info!("PAL3 melee interrupted preparation on slot {target}");
                    }
                    let battle = self.host.commands().battle();
                    let attacker = battle.actor(*source).unwrap();
                    let defender = battle.actor(target).unwrap();
                    let logging = std::time::Instant::now();
                    log::info!(
                        "PAL3 melee {source}({:?}) -> {target}: {value:?}, hp_packet={}, hp_delta={}, hp_after_update={}, reflected={}, attack={}, defense={}",
                        attacker.role_id,
                        hit.hp_delta,
                        hit.hp_change,
                        defender.vitals.current.hp,
                        hit.reflected,
                        attacker.effective_attributes().attack,
                        defender.effective_attributes().defense,
                    );
                    hit_log += logging.elapsed();
                }
            }
            for (source, cast) in &step.casts {
                if cast.animation_started {
                    self.spell_flashes[*source] = 0.45;
                }
                if !cast.visuals.is_empty() {
                    match cast.status_targets {
                        Some(SpellTargets::Single(slot)) => self.spell_flashes[slot] = 0.45,
                        Some(SpellTargets::Group(mask)) => {
                            for (flash, selected) in self.spell_flashes.iter_mut().zip(mask) {
                                if selected {
                                    *flash = 0.45;
                                }
                            }
                        }
                        None => self.spell_flashes[*source] = 0.45,
                    }
                }
                if let Some(effect) = cast.callback.as_ref().and_then(|step| step.effect.as_ref()) {
                    let data = state.asset_mgr().stats_data();
                    let changes_hp = if cast.attack_item {
                        data.item(cast.spell_id)
                            .is_some_and(|item| item.amounts[0] != 0)
                    } else {
                        data.magic(cast.spell_id)
                            .is_some_and(|spell| spell.resource_amounts[0] != 0)
                    };
                    for packet in &effect.targets {
                        if !packet.missed {
                            self.spell_flashes[packet.target] = 0.45;
                        }
                        if packet.triggers_impact() {
                            self.impacts[packet.target] = 0.26;
                        }
                        if packet.charge_restarted {
                            let restarting = self
                                .host
                                .commands()
                                .battle()
                                .timeline()
                                .meter(packet.target)
                                .is_some_and(|m| m.preparing);
                            self.show_damage(
                                packet.target,
                                if restarting {
                                    DamageValue::ChargeRestarted
                                } else {
                                    DamageValue::ChargeInterrupted
                                },
                            );
                        }
                        if let Some(status) = packet.status_applied {
                            self.show_damage(packet.target, DamageValue::Status(status));
                        } else if packet.missed || packet.hp_change != 0 || changes_hp {
                            let value = if packet.missed {
                                DamageValue::Missed
                            } else {
                                DamageValue::Hp(if packet.hp_delta > 0 {
                                    packet.hp_change
                                } else {
                                    packet.hp_delta
                                })
                            };
                            log::info!(
                                "PAL3 spell {} {source} -> {}: {value:?}",
                                cast.spell_id,
                                packet.target
                            );
                        }
                    }
                }
            }
            if let Some(turns) = &step.turns {
                for turn in &turns.turns {
                    if turns.replaced(turn.source) {
                        continue;
                    }
                    for poison in &turn.poison {
                        if poison.hp_change != 0 {
                            log::info!(
                                "PAL3 poison slot {}: hp_delta={}",
                                turn.source,
                                poison.hp_change
                            );
                        }
                    }
                }
            }
            if let Some(Err(error)) = step.ui_command {
                log::warn!("PAL3 trial command rejected: {error:?}");
            }
            if let Some(reason) = self.host.blocked() {
                bail!("Battle animation stopped: {reason}");
            }
            if self.terminal.phase() != TerminalPhase::Fighting {
                let outcome = match self.terminal.phase() {
                    TerminalPhase::Victory => BattleOutcome::Victory,
                    TerminalPhase::Defeat => BattleOutcome::Defeat,
                    _ => bail!("Unsupported trial terminal phase"),
                };
                let before_settlement = battle_start.elapsed();
                let plan = BattleSettlement::prepare(
                    self.host.commands().battle(),
                    &state.persistent_state(),
                    &state.asset_mgr().stats_data(),
                    outcome,
                    self.host.victory_reward_available(),
                )
                .map_err(|error| anyhow::anyhow!("Cannot settle combat trial: {error:?}"))?;
                // Live post-award packets such as 914 address the bag after
                // loot insertion. HP and wallet copyback stay at this boundary.
                self.host
                    .install_staged_inventory(&plan, &state.asset_mgr().stats_data());
                // The original publishes a missing group 23 on the next
                // terminal check, without displaying a reward panel.
                if outcome == BattleOutcome::Victory && !self.host.victory_reward_available() {
                    self.result = Some((outcome, plan));
                    self.animated_ending = true;
                    scene.set_active(false);
                    return Ok(None);
                }
                let before_ending = battle_start.elapsed();
                let report = (outcome == BattleOutcome::Victory).then(|| plan.report());
                self.animated_ending = match self.host.begin_ending(
                    &state.asset_mgr(),
                    &self.terminal,
                    report,
                    EndingMusicState::default(),
                ) {
                    Ok(()) => true,
                    Err(error) => {
                        log::warn!("PAL3 ending presentation unavailable: {error:#}");
                        false
                    }
                };
                self.result = Some((outcome, plan));
                first_scan = step.selected_ending;
                super::weapons::synchronize(&scene);
                scene.set_active(false);
                log::info!(
                    "PAL3 combat trial result staged: {:?}, {outcome:?}, animated={}, before_ms={} settlement_ms={} presentation_ms={}",
                    self.id,
                    self.animated_ending,
                    before_settlement.as_millis(),
                    (before_ending - before_settlement).as_millis(),
                    (battle_start.elapsed() - before_ending).as_millis(),
                );
                if !first_scan {
                    return Ok(None);
                }
            } else {
                let before_ui = battle_start.elapsed();
                self.host
                    .queue_ready_trial_orders(state.persistent_state().magic())?;
                let before = (self.host.trial_item_source(), self.host.trial_party_action_source());
                self.host.draw_trial_ui(ui, &self.names, self.encounter_role.is_some(), &pad);
                self.draw_combat_feedback(ui);
                let list = (self.host.trial_item_source(), self.host.trial_party_action_source());
                // Opening a list consumes the wheel's confirm. Never apply it
                // to a target, even when the same list was open last turn.
                let first = list != before || list == (None, None);
                if first {
                    self.list_focus = Default::default();
                    self.native_list = Default::default();
                    self.item_page = 0;
                    self.item_touch_y = None;
                }
                if list != (None, None) && !self.draw_native_list(state, ui, &pad, first) {
                    let page = if first { 0 } else { pad.page };
                    let focus_step = if first || (list.0.is_some() && page != 0) {
                        0
                    } else {
                        pad.target_step
                    };
                    self.list_focus.begin(focus_step, !first && pad.confirm && page == 0);
                    self.draw_battle_items(state, ui, page);
                    self.draw_party_actions(state, ui);
                }
                if let Some(notice) = self.host.theft_notice() {
                    Self::draw_notice(ui, state, notice);
                } else if let Some((notice, remaining)) = self.loss_notices.front_mut() {
                    *remaining -= delta;
                    Self::draw_notice(ui, state, notice);
                    if *remaining <= 0. {
                        self.loss_notices.pop_front();
                    }
                } else if self.escape_failure_secs > 0. {
                    self.escape_failure_secs -= delta;
                    Self::draw_notice(ui, state, "逃跑失败，已消耗本次行动");
                } else if self.opening != Opening::Normal
                    && self.opening_notice_secs > 0.
                    && self.host.entry_finished()
                {
                    self.opening_notice_secs -= delta;
                    let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
                        .map(|font| ui.push_font(font));
                    let message = match self.opening {
                        Opening::PartyReady => "偷袭成功，我方先手",
                        Opening::EnemiesReady => "遭到偷袭，敌方先手",
                        Opening::Normal => "",
                    };
                    let x = (ui.io().display_size[0] - ui.calc_text_size(message)[0]) * 0.5;
                    let y = ui.io().display_size[1] * 0.085;
                    let draw = ui.get_background_draw_list();
                    draw.add_text([x + 1., y + 1.], [0., 0., 0., 0.85], message);
                    draw.add_text([x, y], [1., 0.94, 0.65, 1.], message);
                }
                let before_models = battle_start.elapsed();
                if delta > 0. {
                    self.host.update_models(delta);
                }
                let elapsed = battle_start.elapsed();
                if elapsed.as_millis() >= 80 || step.melees.iter().any(|(_, m)| !m.hits.is_empty()) {
                    log::info!(
                        "PAL3 battle frame ms: host={} audio={} feedback_ui={} models={} total={} hit_log_us={} packet_us={} ui_us={}",
                        before_audio.as_millis(),
                        (after_audio - before_audio).as_millis(),
                        (before_models - after_audio).as_millis(),
                        (elapsed - before_models).as_millis(),
                        elapsed.as_millis(),
                        hit_log.as_micros(),
                        (before_ui - after_audio).saturating_sub(hit_log).as_micros(),
                        (before_models - before_ui).as_micros(),
                    );
                }
                scene.set_active(false);
                return Ok(None);
            }
        }
        let outcome = self.result.as_ref().unwrap().0;
        if outcome == BattleOutcome::Victory && !self.host.victory_reward_available() {
            self.terminal.finish(super::lifecycle::TerminalSignals {
                rounds: self.host.commands().rounds(),
                blocking_hit_group: false,
                victory_group_active: false,
                active_presentations: self.host.occupied_groups() as i32,
            });
        }
        if !first_scan {
            self.ending_elapsed += delta;
        }
        let tap = self.animated_ending
            && (self.ending_banner
                || (self.cards.is_some() && self.result_panel.interactive() && !ui.io().want_capture_mouse))
            && ui.is_mouse_clicked(imgui::MouseButton::Left);
        let pressed = self
            .result_panel
            .animation_input(confirm || tap, self.animated_ending);
        let mut panel_ready = false;
        if self.animated_ending && self.terminal.outcome().is_none() {
            scene.set_active(true);
            let presentation = self.advance_ending(state, first_scan, delta, pressed);
            if presentation.is_ok() && self.terminal.outcome().is_none() && delta > 0. {
                self.host.update_models(delta);
            }
            scene.set_active(false);
            match presentation {
                Ok(EndingProgress::Escaped) => return self.finish_escape(state, scenes).map(Some),
                Ok(EndingProgress::Waiting) => {}
                Ok(EndingProgress::Panel) => panel_ready = true,
                Err(error) if error.is::<super::settlement::SettlementFailure>() => {
                    return Err(error);
                }
                Err(error) => {
                    log::warn!("PAL3 result animation stopped: {error:#}");
                    // A skip intended for the failed animation must not confirm
                    // the fallback report before it has appeared.
                    self.result_panel = ResultPanel::default();
                    self.animated_ending = false;
                    self.ending_banner = false;
                    self.ending_fade = [0; 4];
                }
            }
        }
        if !self.animated_ending {
            panel_ready = self.ending_elapsed >= 0.85;
        }
        if self.animated_ending && panel_ready && self.result_panel.age.is_none() {
            self.result_panel.age = Some(ResultPanel::REVEAL);
        }
        self.result_panel.advance(panel_ready, delta);
        if !self
            .result_panel
            .can_commit(self.animated_ending, &self.terminal, outcome)
        {
            if self.result_panel.age.is_none() || (self.animated_ending && !panel_ready) {
                self.draw_combat_feedback(ui);
                self.draw_ending_transition(ui, outcome, state);
                if let Some(text) = self.host.theft_notice() {
                    Self::draw_notice(ui, state, text);
                }
                return Ok(None);
            }
            let (_, plan) = self.result.as_ref().unwrap();
            if self.draw_result(ui, state, outcome, plan, pad.page) {
                self.result_panel.click();
            }
        }
        if !self
            .result_panel
            .can_commit(self.animated_ending, &self.terminal, outcome)
        {
            return Ok(None);
        }
        let (outcome, plan) = self.result.take().unwrap();
        let reward_money = plan.report().money_gained;
        let prior_money = state.persistent_state().money();
        state
            .story_battle_mut()
            .finish_presentation(self.id, outcome)
            .map_err(|error| anyhow::anyhow!("Cannot finish battle: {error:?}"))?;
        state
            .commit_story_battle_settlement(self.id, plan)
            .map_err(|error| anyhow::anyhow!("Cannot commit battle: {error:?}"))?;
        // Battle actions can change the wallet independently of victory rewards.
        let wallet_delta = i64::from(state.persistent_state().money()) - i64::from(prior_money);
        let action = state
            .take_battle_return(self.id)
            .map_err(|error| anyhow::anyhow!("Cannot return from battle: {error:?}"))?
            .context("Battle return already consumed")?;
        if matches!(action, BattleReturn::ContinueStory { .. }) {
            self.resume_adventure(state, scenes, false);
        }
        log::info!(
            "PAL3 combat trial settled: {:?}, {outcome:?}, return={action:?}, reward_money={reward_money}, money_notice_queued={}, wallet_delta={wallet_delta}",
            self.id, self.result_panel.money_notice.is_some()
        );
        Ok(Some(action))
    }

    fn resume_adventure(
        &self,
        state: &mut GlobalState,
        scenes: &ComRc<ISceneManager>,
        escaped: bool,
    ) {
        scenes.pop_scene();
        self.adventure.set_active(self.adventure_active);
        // 0x405b06 clears the encounter on a committed map return. A
        // successful escape also publishes result 2 (0x4f7e09..0x4f7f58).
        if let Some(role) = self.encounter_role
            && let Some(scene) = scenes.scn_scene()
        {
            let scene = scene.inner::<ScnScene>();
            scene.finish_encounter(role, escaped);
            // Exploration starts next frame. Publish both changes now.
            scene.snapshot_encounters(&mut state.persistent_state_mut());
        }
    }

    fn finish_escape(
        &self,
        state: &mut GlobalState,
        scenes: &ComRc<ISceneManager>,
    ) -> Result<BattleReturn> {
        let role = self
            .encounter_role
            .context("Missing escaped map encounter")?;
        let defeat = match self.result.as_ref() {
            None => None,
            Some((BattleOutcome::Defeat, plan)) => Some(plan),
            _ => bail!("Already settled encounter cannot escape"),
        };
        state
            .escape_encounter(
                self.id,
                self.host.commands().battle(),
                self.host.occupied_groups() < super::ending_group::GROUP_CAPACITY,
                defeat,
            )
            .map_err(|error| anyhow::anyhow!("Cannot escape battle: {error:?}"))?;
        let action = state
            .take_battle_return(self.id)
            .map_err(|error| anyhow::anyhow!("Cannot return from escape: {error:?}"))?
            .context("Battle escape return already consumed")?;
        self.resume_adventure(state, scenes, true);
        log::info!("PAL3 player escaped: {:?}, map role {role}", self.id);
        Ok(action)
    }

    fn advance_ending(
        &mut self,
        state: &mut GlobalState,
        first_scan: bool,
        delta: f32,
        pressed: bool,
    ) -> Result<EndingProgress> {
        // PC 0x513060 checks 0x4ecb00 before scanning tasks (0x4fca80).
        // A release during this scan is observed on the next update.
        let signals = self
            .host
            .ending_terminal_signals()
            .context("Missing ending signals")?;
        if !first_scan && self.terminal.finish(signals).is_some() {
            return Ok(EndingProgress::Panel);
        }
        let step = self.host.advance_trial_ending(
            first_scan,
            delta,
            EndingUiInput {
                pressed,
                ..Default::default()
            },
            state.has_battle_bgm(),
        )?;
        if step.escaped {
            return Ok(EndingProgress::Escaped);
        }
        self.result
            .as_mut()
            .context("Missing staged settlement")?
            .1
            .apply_late_inventory(&step)
            .context("Cannot apply late battle inventory packet")?;
        step.play_motion_audio(state)?;
        let Some(ending) = &step.ending else {
            bail!("Missing battle ending frame")
        };
        ending.play_audio(state)?;
        let mut apply = |step: &EndingUiStep| {
            if let Some((_, visible)) = step.banner {
                self.ending_banner = visible;
            }
            if let Some(fade) = step.fade {
                self.ending_fade = fade;
            }
        };
        match &ending.group {
            EndingGroupStep::Victory(group) => {
                // Each running callback reports a step, even on frames with
                // no visibility change. A new notice can start in this scan.
                self.result_panel.notice = None;
                let victory = self.host.ending().and_then(|e| e.victory_presentation());
                for event in &group.events {
                    match event {
                        VictoryEvent::Ui(step) => apply(step),
                        VictoryEvent::Gain { index, step } => {
                            if let (Some(view), Some(n)) =
                                (&mut self.gains, victory.and_then(|v| v.gain_notice(*index)))
                            {
                                view.apply(n, step);
                            }
                            if !step.finished {
                                self.result_panel.notice = Some(*index);
                            }
                        }
                        VictoryEvent::Reward { index, step } => {
                            if step.reward_notice == Some(true)
                                && victory.and_then(|v| v.reward_notice(*index)).is_some_and(|n| n.is_money())
                            {
                                self.result_panel.money_notice = Some(*index);
                            }
                            if !step.finished {
                                self.result_panel.notice = Some(*index);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(if victory.is_some_and(|v| v.panel().visible()) {
                    EndingProgress::Panel
                } else {
                    EndingProgress::Waiting
                })
            }
            EndingGroupStep::Defeat(group) => {
                for event in &group.events {
                    if let EndingEvent::Ui(step) = event {
                        apply(step);
                    }
                }
                Ok(EndingProgress::Waiting)
            }
        }
    }

    // The field is widescreen, but cards still use the HUD pixel pitch.
    // Anchor the sliding rows to the top, not to a centered 800×600 menu.
    fn ending_canvas(ui: &Ui) -> Canvas {
        let mut c = super::ui::native::hud_canvas(ui);
        c.origin[1] = 0.;
        c
    }

    fn draw_ending_transition(&self, ui: &Ui, outcome: BattleOutcome, state: &GlobalState) {
        let [width, height] = ui.io().display_size;
        if self.ending_fade[3] > 0 {
            ui.get_background_draw_list()
                .add_rect([0., 0.], [width, height], self.ending_fade.map(|value| f32::from(value) / 255.))
                .filled(true)
                .build();
        }
        if self.ending_banner || !self.animated_ending {
            let key = if outcome == BattleOutcome::Victory { "result/bigwin" } else { "result/biglose" };
            if let Some(image) = tile(&state.asset_mgr(), key) {
                // ending_ui.rs: original y=-50 plus 163 transparent rows.
                Self::ending_canvas(ui).paint(ui, image, 150., 113.);
                return;
            }
            let banner = if outcome == BattleOutcome::Victory { "战斗胜利" } else { "战斗失败" };
            let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
                .map(|font| ui.push_font(font));
            ui.window("##PAL3 ending banner")
                .title_bar(false)
                .always_auto_resize(true)
                .no_inputs()
                .position([width * 0.5, height * 0.2], imgui::Condition::Always)
                .position_pivot([0.5, 0.5])
                .bg_alpha((self.ending_elapsed * 2.).min(0.8))
                .build(|| ui.text_colored([1., 0.85, 0.53, 1.], banner));
        }
    }

    fn draw_notice(ui: &Ui, state: &GlobalState, text: &str) {
        let canvas = Canvas::new(ui);
        let panel = tile(&state.asset_mgr(), "dialog");
        if let Some(image) = panel {
            canvas.paint(ui, image, 298., 82.);
        }
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|font| ui.push_font(font));
        ui.window("PAL3 combat notice")
            .bg_alpha(if panel.is_some() { 0. } else { 0.9 })
            .title_bar(false)
            .movable(false)
            .no_inputs()
            .always_auto_resize(true)
            .position(
                [ui.io().display_size[0] * 0.5, 92.],
                imgui::Condition::Always,
            )
            .position_pivot([0.5, 0.])
            .build(|| ui.text(text));
    }

    fn draw_result(
        &self,
        ui: &Ui,
        state: &GlobalState,
        outcome: BattleOutcome,
        settlement: &BattleSettlement,
        scroll_step: i32,
    ) -> bool {
        let [width, height] = ui.io().display_size;
        let victory = outcome == BattleOutcome::Victory;
        let game_over = !victory && self.game_over_on_defeat;
        let size: [f32; 2] = if victory { [680., 432.] } else { [500., 220.] };
        let age = self.result_panel.age.unwrap_or_default();
        let reveal = (age / ResultPanel::REVEAL).clamp(0., 1.);
        let animating = self.animated_ending && self.terminal.outcome().is_none();
        let presentation = animating
            .then(|| self.host.ending())
            .flatten()
            .and_then(|ending| ending.victory_presentation());
        let native_panel = presentation.map(|victory| victory.panel());
        let notice = presentation
            .and_then(|victory| {
                let index = self.result_panel.notice.or(self.result_panel.money_notice)?;
                victory
                    .gain_notice(index)
                    .map(|gain| gain.text())
                    .or_else(|| victory.reward_notice(index).map(|reward| reward.text()))
            })
            .or_else(|| self.host.theft_notice());
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|font| ui.push_font(font));
        if animating && self.ending_fade[3] > 0 {
            ui.get_foreground_draw_list()
                .add_rect(
                    [0., 0.],
                    [width, height],
                    self.ending_fade.map(|v| f32::from(v) / 255.),
                )
                .filled(true)
                .build();
        }
        let _alpha = ui.push_style_var(imgui::StyleVar::Alpha(reveal));
        if let (Some(panel), Some(cards), Some(art)) =
            (native_panel, &self.cards, state.asset_mgr().ui_art())
            && panel.visible()
            && let Ok(mut cache) = art.cache.try_borrow_mut()
        {
            let c = Self::ending_canvas(ui);
            if cards
                .draw(panel, ui, &mut *cache, c.origin, c.scale)
                .is_ok()
            {
                if let Some(text) = notice {
                    // The notice is centered on the field independently of party size.
                    let origin = [width * 0.5 - 400. * c.scale, height * 0.5 - 300. * c.scale];
                    let gain_shown = self.result_panel.notice.is_some_and(|index| {
                        presentation.is_some_and(|v| v.gain_notice(index).is_some())
                    }) && self.gains.as_ref().is_some_and(|g| {
                        g.draw(ui, &mut *cache, origin, c.scale).is_ok()
                    });
                    if !gain_shown && !self.rewards.as_ref().is_some_and(|r| {
                        r.draw_text(ui, &mut *cache, origin, c.scale, text).is_ok()
                    }) {
                        super::ending_rewards::draw_notice_fallback(ui, text, origin, c.scale);
                    }
                }
                // The same press edge as the keyboard/pad advances the group.
                return false;
            }
        }
        ui.get_background_draw_list()
            .add_rect([0., 0.], [width, height], [0.03, 0.04, 0.07, 0.78 * reveal])
            .filled(true)
            .build();
        ui.window("##PAL3 battle result")
            .position(
                [width * 0.5, height * 0.5 + (1. - reveal) * 28.],
                imgui::Condition::Always,
            )
            .position_pivot([0.5, 0.5])
            .size(
                [size[0].min(width * 0.94), size[1].min(height * 0.94)],
                imgui::Condition::Always,
            )
            .title_bar(false)
            .movable(false)
            .resizable(false)
            .collapsible(false)
            .scroll_bar(false)
            .build(|| {
                let title = if victory {
                    "战斗结算"
                } else {
                    "战斗失败"
                };
                ui.text_colored([1., 0.85, 0.53, 1.], notice.unwrap_or(title));
                ui.separator();
                if victory {
                    let report = settlement.report();
                    let data = state.asset_mgr().stats_data();
                    ui.child_window("##PAL3 rewards")
                        .size([0., -48.])
                        .build(|| {
                            if scroll_step != 0 {
                                ui.set_scroll_y(
                                    (ui.scroll_y() + scroll_step as f32 * 64.)
                                        .clamp(0., ui.scroll_max_y()),
                                );
                            }
                            ui.text(format!("获得金钱  {}", report.money_gained));
                            ui.separator();
                            for (role, card) in report.result_cards.iter().enumerate() {
                                let Some(card) = card else { continue };
                                let level = report.levels[role];
                                let row = native_panel.and_then(|panel| {
                                    panel.rows().iter().find(|row| row.role == role)
                                });
                                // The card animates the pending award even for a KO
                                // killer. Only settlement writes applied_experience.
                                let experience = row.map_or(card.earned_experience, |row| {
                                    row.experience.unwrap_or(0)
                                });
                                let condition = [
                                    (2, "水毒"),
                                    (3, "火毒"),
                                    (1, "雷毒"),
                                    (0, "风毒"),
                                    (4, "土毒"),
                                ]
                                .into_iter()
                                .find_map(|(index, name)| card.conditions[index].then_some(name))
                                .unwrap_or("");
                                let resources = row.map_or(
                                    [card.current.hp, card.current.qi, card.current.mp],
                                    |row| row.gauges.map(|gauge| gauge.displayed_value()),
                                );
                                ui.text(format!(
                                    "{}   {}级   经验 +{}{}",
                                    self.names[role],
                                    level,
                                    experience,
                                    if self
                                        .host
                                        .commands()
                                        .battle()
                                        .actor(role)
                                        .is_some_and(|actor| level > actor.level)
                                    {
                                        "   升级"
                                    } else {
                                        ""
                                    },
                                ));
                                ui.text_disabled(format!(
                                    "精 {}/{}    气 {}/{}    神 {}/{}    {}",
                                    resources[0],
                                    card.maximum.hp,
                                    resources[1],
                                    card.maximum.qi,
                                    resources[2],
                                    card.maximum.mp,
                                    condition,
                                ));
                            }
                            ui.separator();
                            ui.text("获得道具");
                            if report.items.is_empty() {
                                ui.text_disabled("无");
                            }
                            for (id, count) in &report.items {
                                let name = data
                                    .item(*id)
                                    .map_or_else(|| id.to_string(), |item| item.name.clone());
                                ui.text(format!("{name} ×{count}"));
                            }
                            for (role, id) in &report.learned_spells {
                                let name = data
                                    .magic(*id)
                                    .map_or_else(|| id.to_string(), |spell| spell.name.clone());
                                ui.text(format!("{} 习得 {name}", self.names[*role as usize]));
                            }
                        });
                } else if game_over {
                    ui.dummy([0., 18.]);
                    ui.text("胜败乃兵家常事，大侠请重新再来");
                    ui.dummy([0., 18.]);
                }
                let _disabled = ui.begin_disabled(reveal < 1.);
                let label = if game_over {
                    "返回标题"
                } else if self.result_panel.confirmed {
                    "加快演出"
                } else {
                    "继续"
                };
                #[cfg(target_os = "vita")]
                let label = format!("{label} ○");
                ui.button_with_size(label, [136., 36.])
            })
            .unwrap_or(false)
    }

    fn show_damage(&mut self, slot: usize, value: DamageValue) {
        let numbers = &mut self.damage_numbers[slot];
        if numbers.len() == 5 {
            numbers.pop_front();
        }
        numbers.push_back(DamageNumber { value, elapsed: 0. });
    }

    fn draw_combat_feedback(&self, ui: &Ui) {
        if !self
            .impacts
            .iter()
            .chain(&self.spell_flashes)
            .any(|&time| time > 0.)
            && self.damage_numbers.iter().all(VecDeque::is_empty)
            && self.host.commands().battle().feedback.occupied() == 0
        {
            return;
        }
        let arena = self.host.arena();
        let camera = arena.scene.camera();
        let matrix = Mat44::multiplied(
            camera.projection_matrix(),
            &Mat44::inversed(&camera.transform().matrix()),
        );
        let draw = ui.get_background_draw_list();
        for (slot, &time) in self
            .spell_flashes
            .iter()
            .enumerate()
            .filter(|(_, time)| **time > 0.)
        {
            let Some(actor) = arena.actor(slot) else {
                continue;
            };
            let mut position: Vec3 = actor.world_transform().position();
            position.y += 36.;
            let Some(center) =
                crate::scripting::sce::project_world_point(&matrix, position, ui.io().display_size)
            else {
                continue;
            };
            let alpha = time / 0.45;
            draw.add_circle(center, 14. + (1. - alpha) * 26., [0.44, 0.86, 1., alpha])
                .thickness(2.5)
                .build();
        }
        for (slot, &time) in self
            .impacts
            .iter()
            .enumerate()
            .filter(|(_, time)| **time > 0.)
        {
            let Some(actor) = arena.actor(slot) else {
                continue;
            };
            let mut position: Vec3 = actor.world_transform().position();
            position.y += 48.;
            let Some([x, y]) =
                crate::scripting::sce::project_world_point(&matrix, position, ui.io().display_size)
            else {
                continue;
            };
            let alpha = time / 0.26;
            let radius = 8. + (1. - alpha) * 22.;
            draw.add_circle([x, y], radius, [1., 0.68, 0.22, alpha])
                .thickness(2.)
                .build();
            for [dx, dy] in [[-1., -0.7], [0.8, -1.], [1., 0.55], [-0.5, 1.]] {
                draw.add_line(
                    [x + dx * radius * 0.32, y + dy * radius * 0.32],
                    [x + dx * radius, y + dy * radius],
                    [1., 0.94, 0.64, alpha],
                )
                .thickness(2.)
                .build();
            }
        }
        let draw = ui.get_foreground_draw_list();
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|font| ui.push_font(font));
        // Numbers retain the world point sampled at their first display
        // scan. A later replacement, turn or return cannot drag them along.
        for label in self.host.commands().battle().feedback.labels() {
            let Some([x, y]) = crate::scripting::sce::project_world_point(
                &matrix,
                label.position,
                ui.io().display_size,
            ) else {
                continue;
            };
            let position = [
                x.trunc() + label.offset[0] as f32,
                y.trunc() + label.offset[1] as f32,
            ];
            draw.add_text(
                position,
                label.color.map(|v| f32::from(v) / 255.),
                &label.text,
            );
        }
        for (slot, numbers) in self
            .damage_numbers
            .iter()
            .enumerate()
            .filter(|(_, list)| !list.is_empty())
        {
            let Some(actor) = arena.actor(slot) else {
                continue;
            };
            let mut position = actor.world_transform().position();
            let height = crate::openpal3::scene::RoleController::get_role_controller(actor)
                .and_then(|role| {
                    role.inner::<crate::openpal3::scene::RoleController>()
                        .collision_bounds()
                })
                .map_or(75., |(_, top)| top.y);
            position.y += height + 16.;
            let Some([x, y]) =
                crate::scripting::sce::project_world_point(&matrix, position, ui.io().display_size)
            else {
                continue;
            };
            for (index, number) in numbers.iter().rev().enumerate() {
                let (label, [r, g, b]) = number.value.label();
                let alpha = ((DAMAGE_NUMBER_SECS - number.elapsed) / 0.35).clamp(0., 1.);
                let [width, line] = ui.calc_text_size(&label);
                let x = x - width * 0.5;
                let y = y - line * (1. + index as f32) - 24. * number.elapsed;
                for [dx, dy] in [[-1., 0.], [1., 0.], [0., -1.], [0., 1.]] {
                    draw.add_text([x + dx, y + dy], [0.04, 0.025, 0.018, alpha], &label);
                }
                draw.add_text([x, y], [r, g, b, alpha], &label);
            }
        }
    }

    // Text controls remain available when the installation lacks a panel.
    fn draw_battle_items(&mut self, state: &mut GlobalState, ui: &Ui, page_step: i32) {
        let Some(source) = self.host.trial_item_source() else {
            return;
        };
        let data = state.asset_mgr().stats_data();
        let mut choice = None;
        let [width, height] = ui.io().display_size;
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|font| ui.push_font(font));
        let size = [width.min(960.) * 0.4, height.min(544.) * 0.53];
        ui.window("战斗道具##battle-items")
            .position([12., 102.], imgui::Condition::Always)
            .size(size, imgui::Condition::Always)
            .resizable(false)
            .movable(false)
            .collapsible(false)
            .bg_alpha(0.96)
            .build(|| {
                // 0x4f95f0 and 0x40d6b0(3) sort a working copy of the
                // live battle bag. Keep zero-use pearls and signed stacks.
                let battle = self.host.commands().battle();
                let rows = battle.party_item_rows(&data);
                if rows.is_empty() {
                    ui.text("当前没有可用的战斗道具");
                    return;
                }
                const ITEMS_PER_PAGE: usize = 2;
                let pages = rows.len().div_ceil(ITEMS_PER_PAGE);
                let mut step = page_step;
                let wheel = ui.io().mouse_wheel;
                if ui.is_window_hovered() && wheel != 0. {
                    step -= wheel.signum() as i32;
                }
                if ui.button("上一页") {
                    step -= 1;
                }
                ui.same_line();
                if ui.button("下一页") {
                    step += 1;
                }
                let controls_bottom = ui.item_rect_max()[1];
                let pointer_y = ui.io().mouse_pos[1];
                if ui.is_window_hovered()
                    && pointer_y > controls_bottom
                    && ui.is_mouse_clicked(imgui::MouseButton::Left)
                {
                    self.item_touch_y = Some(pointer_y);
                }
                let swipe = if ui.is_mouse_released(imgui::MouseButton::Left) {
                    self.item_touch_y.take().map_or(0, |start| {
                        let distance = start - pointer_y;
                        if distance.abs() >= 28. {
                            distance.signum() as i32
                        } else {
                            0
                        }
                    })
                } else {
                    0
                };
                step += swipe;
                if step != 0 {
                    self.list_focus = Default::default();
                }
                self.item_page = self
                    .item_page
                    .saturating_add_signed(step as isize)
                    .min(pages - 1);
                ui.same_line();
                ui.text(format!("{}/{}", self.item_page + 1, pages));
                for row in rows
                    .into_iter()
                    .skip(self.item_page * ITEMS_PER_PAGE)
                    .take(ITEMS_PER_PAGE)
                {
                    ui.separator();
                    let item = row.item;
                    let id = item.id;
                    let category = ["恢复", "攻击", "状态"][row.page];
                    let _row = ui.begin_disabled(!row.enabled);
                    if let Some(left) = row.remaining {
                        ui.text(format!("{category}  {}  剩余 {left} 次", item.name));
                    } else {
                        ui.text(format!("{category}  {}  数量 {}", item.name, row.count));
                    }
                    let Some(targets) = battle.party_item_targets(source, item) else {
                        ui.text_disabled("当前无法使用");
                        continue;
                    };
                    let enabled = row.enabled && row.count > 0
                        && battle.item_bag.usable_item(id)
                        && self.host.has_party_spell_timing(id);
                    let _buttons = ui.begin_disabled(!enabled);
                    if matches!(item.use_scope, 2 | 4) {
                        let clicked = ui.button(format!("敌方全体##item-{}-{id}", row.page));
                        if (clicked || self.list_focus.item(ui, (id, None), enabled)) && swipe == 0
                        {
                            choice = Some((item, None));
                        }
                        continue;
                    }
                    for (index, target) in
                        (0..ACTOR_SLOTS).filter(|&slot| targets[slot]).enumerate()
                    {
                        if index % 3 != 0 {
                            ui.same_line();
                        }
                        let clicked = ui.button(format!(
                            "{}##{}-{id}-{target}",
                            self.names[target], row.page
                        ));
                        if (clicked || self.list_focus.item(ui, (id, Some(target)), enabled)) && swipe == 0
                        {
                            choice = Some((item, Some(target)));
                        }
                    }
                }
            });
        if let Some((item, target)) = choice
            && let Err(error) = self.host.use_trial_item(item, target)
        {
            log::warn!("PAL3 item {} rejected for {source}: {error:?}", item.id);
        }
    }

    fn draw_party_actions(&mut self, state: &GlobalState, ui: &Ui) {
        let Some((source, skill)) = self.host.trial_party_action_source() else {
            return;
        };
        let persistent = state.persistent_state();
        let data = state.asset_mgr().stats_data();
        let battle = self.host.commands().battle();
        let [width, height] = ui.io().display_size;
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|font| ui.push_font(font));
        let mut choice = None;
        let size = [width.min(960.) * 0.4, height.min(544.) * 0.42];
        ui.window(if skill {
            "特技##battle-party-action"
        } else {
            "仙术##battle-party-action"
        })
        .position([12., 102.], imgui::Condition::Always)
        .size(size, imgui::Condition::Always)
        .resizable(false)
        .movable(false)
        .collapsible(false)
        .bg_alpha(0.96)
        .build(|| {
            let rows = battle.party_spell_rows(&data, persistent.magic(), source, skill);
            if rows.is_empty() {
                ui.text("当前没有可用招式");
            }
            for (index, row) in rows.into_iter().enumerate() {
                if index != 0 {
                    ui.separator();
                }
                let spell = row.spell;
                let rank = row.rank;
                let _row = ui.begin_disabled(!row.enabled);
                if skill {
                    ui.text(format!("{}  气 {}", spell.name, spell.qi_cost));
                } else {
                    let element = ["水", "火", "雷", "风", "土", "双系"][row.page];
                    ui.text(format!(
                        "{element}  {}  神 {}  {rank}级  {}次",
                        spell.name, spell.mp_cost, row.uses
                    ));
                }
                let mask = battle.manual_spell_targets(spell);
                let enabled = row.enabled && mask.contains(&true)
                    && self.host.has_party_spell_timing(spell.id);
                let _buttons = ui.begin_disabled(!enabled);
                if matches!(spell.target_mode, 2 | 4) {
                    if ui.button(format!(
                        "{}##party-spell-{}",
                        if spell.target_mode == 2 {
                            "我方全体"
                        } else {
                            "敌方全体"
                        },
                        spell.id
                    )) || self.list_focus.item(ui, (spell.id, None), enabled) {
                        choice = Some((spell, rank, SpellTargets::Group(mask)));
                    }
                    continue;
                }
                let mut visible = 0;
                for (slot, name) in self
                    .names
                    .iter()
                    .enumerate()
                    .filter(|(slot, _)| mask[*slot])
                {
                    if visible % 3 != 0 {
                        ui.same_line();
                    }
                    visible += 1;
                    if ui.button(format!("{name}##party-spell-{}-{slot}", spell.id))
                        || self.list_focus.item(ui, (spell.id, Some(slot)), enabled)
                    {
                        choice = Some((spell, rank, SpellTargets::Single(slot)));
                    }
                }
                if visible == 0 {
                    ui.text_disabled("当前没有适用目标");
                }
            }
        });
        if let Some((spell, rank, targets)) = choice
            && let Err(error) = self.host.use_trial_party_spell(spell, rank, targets)
        {
            log::warn!("PAL3 party action {} rejected: {error:?}", spell.id);
        }
    }
}

#[cfg(test)]
fn recovery_effect(item: &ItemDefinition) -> Option<RecoveryEffect> {
    if item.category != 1
        || item.use_kind != 0
        || item.use_scope != 1
        || item.use_context & 1 == 0
        || item.modes[..3].iter().any(|&mode| !matches!(mode, 0 | 1))
        || item.amounts[3..].iter().any(|&amount| amount != 0)
        || item.conditions[..5].iter().any(|&value| !matches!(value, 0 | 2))
        || item.conditions.iter().enumerate().skip(5).any(|(index, &value)| match index {
            13..=18 => !matches!(value, 0 | 2),
            23 => false,
            _ => value != 0,
        })
    {
        return None;
    }
    let amounts = [item.amounts[0], item.amounts[1], item.amounts[2]].map(i32::from);
    let clear_poison = std::array::from_fn(|index| item.conditions[index] == 2);
    let clear_control = std::array::from_fn(|index| item.conditions[13 + index] == 2);
    (amounts.iter().all(|&amount| amount >= 0)
        && (amounts.iter().any(|&amount| amount > 0)
            || clear_poison.contains(&true)
            || clear_control.contains(&true)))
        .then_some(RecoveryEffect {
            amounts,
            clear_poison,
            clear_control,
            percent_of_maximum: std::array::from_fn(|index| item.modes[index] == 1),
            revive: matches!(item.id, 6211..=6213),
        })
}

// Only one ImGui context may be current across the scene trials.
#[cfg(test)]
pub(crate) static TRIAL_UI: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) use tests::save_bishan_encounter_return;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        asset_manager::AssetManager,
        combat::lifecycle::{BattleSettings, StoryBattleLifecycle},
        scene::{RoleController, mechanism_tests::UnusedFactory},
        states::{persistent_state::PersistentState, stats::Resource},
    };
    use radiance::{
        audio::{
            AudioCustomDecoderSource, AudioEngine, AudioMemorySource, AudioSource,
            AudioSourceState, Codec,
        },
        scene::DefaultSceneManager,
    };
    use std::cell::RefCell;

    mod ending_screen_tests {
        include!("ending_screen_tests.rs");
    }

    fn synthetic_pad() -> radiance::input::SyntheticInputBridge {
        use radiance::input::{Axis, AxisState, InputEngine, Key, KeyState, SyntheticInputBridge};

        struct Idle;
        impl InputEngine for Idle {
            fn get_key_state(&self, _: Key) -> KeyState { KeyState::default() }
            fn get_axis_state(&self, _: Axis) -> AxisState { AxisState::default() }
        }
        SyntheticInputBridge::new(Rc::new(RefCell::new(Idle)))
    }

    #[test]
    fn pad_shortcuts_sample_hold_and_release_once() {
        use super::super::tactics::{TacticShortcuts, TacticsKeys};
        use radiance::input::Key;
        let pad = synthetic_pad();
        let mut keys = TacticsKeys::default();
        let mut sample = || {
            let input = TrialInput::read(&pad);
            pad.end_frame();
            keys.sample(input.shortcuts, false)
        };
        let none = TacticShortcuts::default();
        for (key, expected) in [
            (Key::GamePadL, TacticShortcuts { clear: true, ..none }),
            (Key::GamePadR, TacticShortcuts { repeat: true, ..none }),
            (Key::GamePadWest, TacticShortcuts { quick: true, ..none }),
        ] {
            pad.press_down(key);
            assert_eq!(sample(), none);
            assert_eq!(sample(), expected);
            assert_eq!(sample(), none);
            pad.release(key);
            assert_eq!(sample(), none);
            pad.tap(key);
            assert_eq!(sample(), none);
            assert_eq!(sample(), expected);
        }
        pad.tap(Key::GamePadDPadLeft);
        pad.tap(Key::GamePadNorth);
        let input = TrialInput::read(&pad);
        assert!(input.defend && input.target_step == -1 && input.page == 0);
        pad.tap(Key::GamePadSouth);
        pad.tap(Key::GamePadEast);
        let input = TrialInput::read(&pad);
        assert!(input.cancel && !input.confirm && !input.defend);
    }

    #[test]
    #[ignore = "requires local PAL3_ASSET_PATH"]
    fn shipped_pad_trial_lists_page_cancel_and_queue_once() {
        for display in [[960., 544.], [1280., 768.]] {
            check_trial_lists(display);
        }
    }

    fn check_trial_lists(display: [f32; 2]) {
        use radiance::input::Key::*;
        let _lock = TRIAL_UI.lock().unwrap_or_else(|e| e.into_inner());
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let data = assets.stats_data();
        let mut save = PersistentState::new("test-pad".into());
        for item in [6101, 6110, 6121, 6201, 6202, 6204, 6205, 6208, 6209, 6210] {
            let count = match item {
                6201 => 55,
                6202 => 48,
                6203.. => 50,
                _ => 1,
            };
            assert!(save.add_item(item, count, &data));
        }
        for _ in 0..20 {
            assert!(save.advance_level(0, &data));
        }
        for def in data
            .magics()
            .filter(|def| def.kind == 0 && def.usable_by[0])
        {
            save.magic_mut().learn(0, def.id, &data);
        }
        save.stats_mut().fill_all_resources(&data);
        let persistent = Rc::new(RefCell::new(save));
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), persistent.clone());
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let adventure = assets.load_scn("q01", "x");
        scenes.push_scene(adventure.clone());
        adventure.set_active(true);
        state.set_adv_input_enabled(true);
        state
            .request_encounter(250, [7301, 7301, 0, 0, 0, 0], Opening::PartyReady)
            .unwrap();
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.io_mut().display_size = display;
        let face = crate::load_game_font(
            crate::GameType::PAL3,
            &std::env::var("PAL3_ASSET_PATH").unwrap(),
        );
        if let Some(face) = face.as_deref() {
            ctx.fonts().add_font(&[imgui::FontSource::TtfData {
                data: face,
                size_pixels: 17.,
                config: Some(imgui::FontConfig {
                    glyph_ranges: imgui::FontGlyphRanges::chinese_full(),
                    ..Default::default()
                }),
            }]);
        }
        let font = ctx.fonts().build_rgba32_texture();
        let font = image::RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
        let action_seen = std::cell::Cell::new(false);
        let checking_action = std::cell::Cell::new(false);
        let mut captures = std::collections::HashSet::new();
        let simultaneous = std::cell::Cell::new(false);
        let pointer = std::cell::Cell::new(([-100., -100.], false));
        let enemy_pos = std::cell::Cell::new([[0.; 2]; ACTOR_SLOTS]);
        let pad = synthetic_pad();
        let mut driver = StoryBattleTrial::default();
        let mut frame = |driver: &mut StoryBattleTrial, key| {
            if let Some(key) = key {
                pad.tap(key);
            }
            if simultaneous.replace(false) {
                pad.tap(GamePadEast);
            }
            ctx.io_mut().mouse_pos = pointer.get().0;
            ctx.io_mut().mouse_down[0] = pointer.get().1;
            let ui = ctx.frame();
            driver.update(&mut state, &scenes, ui, 1. / 60., TrialInput::read(&pad));
            if let Some(active) = &driver.active {
                enemy_pos.set(std::array::from_fn(|slot| {
                    super::super::ui::aim::head(ui, active.host.arena(), slot)
                        .map(|([x, y], [fx, fy])| [(x + fx) * 0.5, (y + fy) * 0.5])
                        .unwrap_or_default()
                }));
            }
            pad.end_frame();
            let draw = ctx.render();
            let drawn = |key| {
                let tile = tile(&assets, key).unwrap();
                draw.draw_lists().flat_map(|l|l.commands()).any(|cmd|
                    matches!(cmd,imgui::DrawCmd::Elements{count,cmd_params:p} if count>0 && p.texture_id==tile.id))
            };
            if checking_action.get() && drawn("pointer/01") {
                assert!(!driver.active.as_ref().unwrap().host.command_ui().is_open());
                assert!(!drawn("control/back"));
                action_seen.set(true);
                crate::openpal3::ui_art::fixture::capture("action", draw, &font);
            }
            if let Some(active) = driver
                .active
                .as_ref()
                .filter(|a| a.host.command_ui().is_open())
            {
                let page = if active.host.trial_item_source().is_some() {
                    if active.native_list.tab == Some(1) {
                        "items-target"
                    } else if active.native_list.offset > 0 {
                        "items-scroll"
                    } else if active.native_list.focus.is_some_and(|c| c.id == 6202) {
                        "items-selected"
                    } else {
                        "items"
                    }
                } else if let Some((_, skill)) = active.host.trial_party_action_source() {
                    if skill { "skill" } else { "magic" }
                } else if active.host.command_ui().focused_target.is_some() {
                    "target"
                } else {
                    "command"
                };
                if page.starts_with("items") || matches!(page, "skill" | "magic") {
                    assert!(!drawn("control/back"), "stale command wheel on {page}");
                }
                if page == "skill" {
                    assert!(!drawn("control/scrollbar/scrollbar0"));
                    assert!(!drawn("control/scrollbar/scrollbar4"));
                }
                if captures.insert(page) {
                    crate::openpal3::ui_art::fixture::capture(page, draw, &font);
                }
            }
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            let active = driver.active.as_ref().unwrap();
            active.host.arena().scene.set_active(true);
            scenes.scene().unwrap().update(1. / 60.);
        };
        for _ in 0..600 {
            frame(&mut driver, None);
            if driver.active.as_ref().unwrap().host.command_ui().is_open() {
                break;
            }
        }
        let target = |driver: &StoryBattleTrial| {
            driver
                .active
                .as_ref()
                .unwrap()
                .host
                .command_ui()
                .focused_target
        };
        frame(&mut driver, Some(GamePadEast));
        frame(&mut driver, None);
        let enemy = target(&driver).unwrap();
        frame(&mut driver, Some(GamePadDPadRight));
        let other = target(&driver).unwrap();
        assert_ne!(other, enemy);
        pointer.set((enemy_pos.get()[enemy], false));
        frame(&mut driver, None);
        assert_eq!(target(&driver), Some(enemy));
        pointer.set((enemy_pos.get()[other], true));
        frame(&mut driver, None);
        assert_eq!(target(&driver), Some(other));
        // Release over a different body must not submit either target.
        pointer.set((enemy_pos.get()[enemy], false));
        frame(&mut driver, None);
        assert_eq!(target(&driver), Some(enemy));
        pointer.set(([-100., -100.], false));
        frame(&mut driver, Some(GamePadSouth));
        assert_eq!(target(&driver), None);
        for skill in [false, true] {
            frame(&mut driver, Some(GamePadDPadRight));
            frame(&mut driver, Some(GamePadEast));
            assert_eq!(
                driver
                    .active
                    .as_ref()
                    .unwrap()
                    .host
                    .trial_party_action_source(),
                Some((0, skill))
            );
            if !skill {
                let focus =
                    |d: &StoryBattleTrial| d.active.as_ref().unwrap().native_list.focus.unwrap();
                let initial = focus(&driver);
                assert_eq!(initial.id, 301);
                frame(&mut driver, Some(GamePadDPadRight));
                let next = focus(&driver);
                assert_eq!(initial.id, next.id);
                assert_ne!(initial.target, next.target);
            }
            frame(&mut driver, Some(GamePadDPadDown));
            frame(&mut driver, Some(GamePadSouth));
            assert_eq!(
                driver
                    .active
                    .as_ref()
                    .unwrap()
                    .host
                    .trial_party_action_source(),
                None
            );
        }
        frame(&mut driver, Some(GamePadDPadRight));
        frame(&mut driver, Some(GamePadEast));
        assert_eq!(
            driver.active.as_ref().unwrap().host.trial_item_source(),
            Some(0)
        );
        frame(&mut driver, Some(GamePadDPadRight));
        assert_eq!(
            driver
                .active
                .as_ref()
                .unwrap()
                .native_list
                .focus
                .unwrap()
                .id,
            6202
        );
        let scale = display[1] / 768.;
        let point = |x: f32, y: f32| {
            [
                display[0] * 0.1 + (6. + x) * scale,
                display[1] + (y - 322.) * scale,
            ]
        };
        for (y, offset) in [(167., 1), (86., 0)] {
            for down in [true, false] {
                pointer.set((point(232., y), down));
                frame(&mut driver, None);
            }
            assert_eq!(driver.active.as_ref().unwrap().native_list.offset, offset);
        }
        for (y, down) in [(106., true), (145., true), (145., false)] {
            pointer.set((point(222., y), down));
            frame(&mut driver, None);
        }
        assert_eq!(driver.active.as_ref().unwrap().native_list.offset, 2);
        pointer.set(([-100., -100.], false));
        frame(&mut driver, Some(GamePadDPadUp));
        simultaneous.set(true);
        frame(&mut driver, Some(GamePadDPadDown));
        let active = driver.active.as_ref().unwrap();
        assert!(active.native_list.offset > 0);
        assert_eq!(active.host.trial_item_source(), Some(0));
        simultaneous.set(true);
        frame(&mut driver, Some(GamePadDPadDown));
        let active = driver.active.as_ref().unwrap();
        assert_eq!(active.native_list.tab, Some(1));
        assert_eq!(active.host.trial_item_source(), Some(0));
        let choice = active.native_list.focus.unwrap();
        assert!(choice.target.is_some_and(|s| s >= 5));
        frame(&mut driver, Some(GamePadDPadRight));
        let other = driver.active.as_ref().unwrap().native_list.focus.unwrap();
        assert_eq!(other.id, choice.id);
        assert_ne!(other.target, choice.target);
        frame(&mut driver, Some(GamePadSouth));
        assert_eq!(driver.active.as_ref().unwrap().native_list.focus, None);
        frame(&mut driver, Some(GamePadEast));
        frame(&mut driver, Some(GamePadDPadDown));
        frame(&mut driver, Some(GamePadDPadDown));
        frame(&mut driver, None);
        if display[0] == 960. {
            frame(&mut driver, Some(GamePadEast));
        } else {
            for down in [true, false] {
                pointer.set((enemy_pos.get()[other.target.unwrap()], down));
                frame(&mut driver, None);
            }
        }
        assert_eq!(
            driver.active.as_ref().unwrap().host.trial_item_source(),
            None
        );
        assert_eq!(persistent.borrow().inventory().quantity(6121), 1);
        checking_action.set(true);
        for _ in 0..180 {
            frame(&mut driver, None);
            if action_seen.get() {
                break;
            }
        }
        assert!(
            action_seen.get(),
            "no projected marker while executing the queued item"
        );
    }

    #[test]
    fn control_cures_use_one_based_status_ids_and_reject_mixed_unsupported_effects() {
        let mut herb = ItemDefinition {
            id: 6216, category: 1, use_scope: 1, use_context: 3, ..Default::default()
        };
        herb.conditions[15] = 2;
        assert_eq!(recovery_effect(&herb).unwrap().clear_control, [false, false, true, false, false, false]);
        herb.id = 6223;
        herb.conditions[13..=15].fill(2);
        assert_eq!(recovery_effect(&herb).unwrap().clear_control, [true, true, true, false, false, false]);
        herb.conditions[20] = 2;
        assert!(recovery_effect(&herb).is_none());
    }

    #[test]
    fn result_confirmation_waits_for_the_victory_group_and_sends_only_input_edges() {
        use crate::openpal3::{
            combat::{battle::BattleState, battle::PhysicalActor, lifecycle::TerminalSignals},
            states::stats::{Attributes, Resources},
        };

        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(PhysicalActor::new(
            1,
            Attributes {
                hp: 10,
                ..Default::default()
            },
            Resources {
                hp: 10,
                ..Default::default()
            },
        ));
        let battle = BattleState::new(actors, Opening::PartyReady, 1, 0);
        let mut terminal = BattleTerminal::new(BattleSettings::default());
        let mut signals = TerminalSignals {
            rounds: 0,
            blocking_hit_group: false,
            victory_group_active: true,
            active_presentations: 2,
        };
        assert_eq!(
            terminal.select(&battle, signals),
            Some(TerminalPhase::Victory)
        );

        let mut panel = ResultPanel::default();
        assert!(panel.animation_input(true, true));
        panel.advance(true, 0.);
        assert!(panel.animation_input(true, true));
        assert!(!panel.animation_input(false, true));
        panel.advance(true, ResultPanel::REVEAL);
        panel.click();
        assert!(panel.animation_input(false, true));
        assert!(!panel.animation_input(false, true));
        assert_eq!(terminal.finish(signals), None);
        assert!(!panel.can_commit(true, &terminal, BattleOutcome::Victory));
        signals.victory_group_active = false;
        signals.active_presentations = 1;
        assert_eq!(terminal.finish(signals), Some(BattleOutcome::Victory));
        assert!(panel.can_commit(true, &terminal, BattleOutcome::Victory));
        assert!(ResultPanel::default().can_commit(true, &terminal, BattleOutcome::Victory));
        assert!(!panel.can_commit(true, &terminal, BattleOutcome::Defeat));
        assert_eq!(terminal.finish(signals), None);
    }

    #[test]
    fn static_result_still_needs_confirmation_after_reveal() {
        let mut panel = ResultPanel::default();
        let terminal = BattleTerminal::new(BattleSettings::default());
        panel.advance(true, 0.);
        panel.advance(false, ResultPanel::REVEAL);
        assert!(!panel.can_commit(false, &terminal, BattleOutcome::Defeat));
        assert!(panel.animation_input(true, false));
        assert!(!panel.animation_input(false, false));
        assert!(!panel.can_commit(true, &terminal, BattleOutcome::Defeat));
        assert!(panel.can_commit(false, &terminal, BattleOutcome::Defeat));
    }

    struct SilentAudio;
    struct SilentSource;

    impl AudioEngine for SilentAudio {
        fn create_source(&self) -> Box<dyn AudioMemorySource> {
            Box::new(SilentSource)
        }
        fn create_custom_decoder_source(&self) -> Box<dyn AudioCustomDecoderSource> {
            unreachable!()
        }
    }

    impl AudioSource for SilentSource {
        fn update(&mut self) {}
        fn play(&mut self, _: bool) {}
        fn restart(&mut self) {}
        fn pause(&mut self) {}
        fn resume(&mut self) {}
        fn stop(&mut self) {}
        fn state(&self) -> AudioSourceState {
            AudioSourceState::Stopped
        }
    }

    impl AudioMemorySource for SilentSource {
        fn set_data(&mut self, _: Vec<u8>, _: Codec) {}
    }

    struct StoryCase {
        scene: &'static str,
        area: &'static str,
        procedure: u32,
        offset: u32,
        boss: i32,
        attack: u32,
        level: i32,
        reward: i32,
    }

    #[test]
    #[ignore = "requires original assets via PAL3_ASSET_PATH; CPU scene and battle callbacks"]
    fn shipped_m15_mogu_settles_once_and_routes_both_outcomes() {
        check_story_case(StoryCase {
            scene: "m15", area: "a", procedure: 1004, offset: 2866,
            boss: 717, attack: 928, level: 70, reward: 1100,
        });
    }

    #[test]
    #[ignore = "requires original assets via PAL3_ASSET_PATH; CPU scene and battle callbacks"]
    fn shipped_m24_attack_929_reaches_both_endings() {
        check_story_case(StoryCase {
            scene: "m24", area: "4", procedure: 1001, offset: 1826,
            boss: 732, attack: 929, level: 99, reward: 4500,
        });
    }

    #[test]
    #[ignore = "requires original assets via PAL3_ASSET_PATH; CPU scene and battle callbacks"]
    fn shipped_m25_zhonglou_changes_once_and_returns_both_results() {
        check_story_case(StoryCase {
            scene: "m25", area: "3", procedure: 1004, offset: 1645,
            boss: 738, attack: 924, level: 99, reward: 9999,
        });
    }

    fn check_story_case(case: StoryCase) {
        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        for outcome in [BattleOutcome::Victory, BattleOutcome::Defeat] {
            let trained = outcome == BattleOutcome::Victory || case.boss == 738;
            run_story_case(&case, outcome, trained, 60., false);
        }
        if case.boss == 717 {
            // A natural seal is probabilistic. Exercise both the untouched
            // roster and an extra positive control through the same scene.
            run_story_case(&case, BattleOutcome::Victory, true, 30., false);
            run_story_case(&case, BattleOutcome::Victory, true, 30., true);
        }
        if case.boss == 732 {
            // Keep the original level-99 attack-only run without weapons.
            // Native prompt rolls change this deterministic route to a loss.
            run_story_case(&case, BattleOutcome::Defeat, true, 60., false);
        }
    }

    fn run_story_case(
        case: &StoryCase,
        expected: BattleOutcome,
        trained: bool,
        hz: f32,
        force_928: bool,
    ) {
        let victory = expected == BattleOutcome::Victory;
        let m25 = case.boss == 738;
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        let persistent = Rc::new(RefCell::new(PersistentState::new("OpenPAL3".into())));
        // Exercise the actual battle scene with a controlled roster and stats.
        // Keep the M15 roster across fixtures to isolate the enemy change.
        for slot in [0, 1, 4] {
            let mut save = persistent.borrow_mut();
            save.party_mut().set_in_team(slot, true);
            if trained {
                let level = save.stats().character(slot).unwrap().level();
                for _ in level..case.level {
                    assert!(save.advance_level(slot, &data));
                }
                // Equip through the regular inventory path. AddItem already
                // equips Jing Tian's weapon.
                if case.boss == 732 && victory {
                    let weapon = match slot {
                        0 => 6602,
                        1 => 82220,
                        4 => 82009,
                        _ => unreachable!(),
                    };
                    assert!(save.add_item(weapon, 1, &data));
                    if slot != 0 {
                        assert!(save.equip_item(slot, 5, weapon, &data));
                    }
                    assert_eq!(
                        save.stats().character(slot).unwrap().equipment()[5],
                        Some(weapon as u32)
                    );
                }
                if m25 {
                    use crate::openpal3::states::stats::Attributes;
                    assert!(save.stats_mut().add_base_attributes(
                        slot,
                        Attributes {
                            hp: if victory { 5000 } else { 1000 },
                            attack: 500,
                            ..Default::default()
                        },
                        &data,
                    ));
                }
            }
        }
        persistent
            .borrow_mut()
            .stats_mut()
            .fill_all_resources(&data);
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), persistent.clone());
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let adventure = assets.load_scn(case.scene, case.area);
        scenes.push_scene(adventure.clone());
        adventure.set_active(true);
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [960., 544.];
        context.fonts().build_rgba32_texture();
        state.set_adv_input_enabled(false);
        // Decode the actual combat command and resume point. The CPU harness
        // submits its six slots directly, without the director or dialog UI.
        let mut script = crate::scripting::sce::vm::SceExecutionContext::new(
            Rc::new(assets.load_sce(case.scene)),
            case.scene.into(),
            None,
        );
        script.call_proc(case.procedure, &mut state);
        let returned = victory || m25;
        if m25 {
            script.jump_to(1618);
            assert!(
                script
                    .get_next_cmd(&mut state)
                    .unwrap()
                    .debug()
                    .contains("NotGameOver")
            );
            state
                .story_battle_mut()
                .configure(BattleSettings {
                    game_over_enabled: false,
                    ..Default::default()
                })
                .unwrap();
        }
        script.jump_to(case.offset);
        let boss_command = script.get_next_cmd(&mut state).unwrap();
        assert!(boss_command.blocks_script());
        let enemies = [0, 0, 0, 0, 0, case.boss];
        assert_eq!(
            boss_command.debug(),
            format!("SceCommandCombatBoss {{ enemies: {enemies:?}, waiting: false, error: None }}")
        );
        let before = persistent.borrow().battle_fields();
        let id = state.request_story_battle(enemies).unwrap();
        let mut driver = StoryBattleTrial::default();
        let mut confirmed = false;
        let mut money = None;
        let mut opening_checked = false;
        let mut barrier_expired = false;
        let mut normal_attack = false;
        let mut sealed = false;
        let mut attacks = 0;
        let dt = 1. / hz;
        let mut transformed = false;
        let mut heart_wave = false;
        for frame in 0..36000 {
            let mut press = false;
            if let Some(active) = &mut driver.active {
                active.host.arena().scene.set_active(true);
                assert!(state.story_battle().suspended());
                assert!(!adventure.is_active());
                assert_eq!(persistent.borrow().battle_fields(), before);
                if force_928 && !opening_checked {
                    let b = active.host.commands_mut_for_test().battle_mut_for_test();
                    assert_eq!(b.actor(10).unwrap().normal_attack, 928);
                    b.actor_mut_for_test(10).attributes.luck = 200;
                }
                let battle = active.host.commands().battle();
                let boss = battle.actor(10).unwrap();
                if m25 && boss.role_id == Some(739) {
                    if !transformed {
                        eprintln!("Changed form at frame {frame}");
                        assert_eq!(active.names[10], data.combat_role(739).unwrap().name);
                        assert_eq!(boss.vitals.maximum.hp, 35000);
                        assert_eq!(boss.vitals.current.mp, 500);
                        assert!(boss.death_credit.is_none());
                        assert!(active.result.is_none());
                        assert_eq!(
                            active.host.arena().actor(10).unwrap().name(),
                            "trial-zhonglou-739-10"
                        );
                        transformed = true;
                    }
                    if !heart_wave && boss.vitals.current.mp != 500 {
                        assert_eq!(boss.vitals.current.mp, 420);
                        heart_wave = true;
                        eprintln!("Heart wave at frame {frame}");
                    }
                } else {
                    assert!(!transformed);
                    assert_eq!(boss.role_id, Some(case.boss as u32));
                }
                assert_eq!(boss.normal_attack, case.attack);
                if !opening_checked {
                    assert_eq!(boss.has_magic_barrier(), case.boss == 717);
                    opening_checked = true;
                }
                barrier_expired |=
                    case.boss == 717 && boss.vitals.enabled && !boss.has_magic_barrier();
                let role =
                    RoleController::get_role_controller(active.host.arena().actor(10).unwrap())
                        .unwrap();
                normal_attack |= role.inner::<RoleController>().active_animation_name() == "g";
                sealed |= [0, 1, 4]
                    .iter()
                    .any(|&slot| battle.actor(slot).unwrap().item_sealed());
                if let Some((outcome, plan)) = &active.result {
                    assert_eq!(
                        *outcome, expected,
                        "frame {frame}, attacks {attacks}, boss {:?}",
                        boss.role_id
                    );
                    assert_eq!(boss.vitals.enabled, !victory);
                    if victory {
                        assert!(active.animated_ending);
                    }
                    money = Some(plan.report().money_gained);
                    if active.result_panel.interactive() && !confirmed {
                        eprintln!(
                            "{} {expected:?}, frame {frame}, attacks {attacks}, money {money:?}",
                            case.scene
                        );
                        press = true;
                        confirmed = true;
                    }
                } else if active.host.entry_finished() && boss.vitals.enabled {
                    for slot in [0, 1, 4] {
                        if !active.host.select_source(slot) {
                            continue;
                        }
                        // The 1000 HP bonus no longer guarantees a loss under
                        // native hit rolls. Play defensively after the swap so
                        // both script branches use a real 739 and Heart Wave.
                        if m25 && transformed && !victory {
                            assert!(active.host.select_defend(), "F{frame} defend slot {slot}");
                            break;
                        }
                        if active.host.select_attack_target(10) {
                            attacks += 1;
                            break;
                        }
                    }
                }
            }
            let handled = driver.update(&mut state, &scenes, context.frame(), dt, TrialInput::confirmation(press));
            context.render();
            assert!(
                driver.blocked.is_none(),
                "frame {frame}: {:?}",
                driver.blocked
            );
            assert!(handled);
            if driver.active.is_none() {
                break;
            }
            scenes.scene().unwrap().update(dt);
        }
        assert!(
            driver.active.is_none(),
            "{} still active after {attacks} attacks",
            case.scene
        );
        assert_eq!(
            confirmed, victory,
            "only the victory card offers a confirmation"
        );
        assert!(m25 || normal_attack);
        if m25 {
            assert!(transformed && heart_wave);
        }
        assert_eq!(adventure.is_active(), returned);
        assert_eq!(
            std::ptr::eq(&*scenes.scene().unwrap(), &*adventure),
            returned
        );
        assert!(!state.adv_input_enabled());
        assert_eq!(state.story_battle().suspended(), !returned);
        assert_eq!(state.story_battle().script_result(), Some(victory));
        assert_eq!(money, Some(if victory { case.reward } else { 0 }));
        assert_eq!(persistent.borrow().money(), before.money + money.unwrap());
        if returned {
            assert!(!victory || attacks > 0);
            if case.boss == 717 {
                assert!(barrier_expired, "opening magic barrier lasted until death");
            } else {
                assert!(!sealed);
            }
            let next = script.get_next_cmd(&mut state).unwrap();
            if m25 {
                assert_eq!(next.debug(), "SceCommandGetCombat { var: 0 }");
                script.set_local(0, i32::from(state.story_battle().script_result().unwrap()));
                script.jump_to(1731);
                for command in [
                    "SceCommandFop { op: 0 }",
                    "SceCommandCmp { var: 0, value: 1 }",
                    "SceCommandTestGoto { addr: 1773 }",
                ] {
                    assert_eq!(script.get_next_cmd(&mut state).unwrap().debug(), command);
                }
                if script.get_local(0) != Some(1) {
                    script.jump_to(1773);
                }
                let proc_id = if victory { 1005 } else { 1006 };
                assert_eq!(
                    script.get_next_cmd(&mut state).unwrap().debug(),
                    format!("SceCommandCall {{ proc_id: {proc_id} }}")
                );
                script.call_proc(proc_id, &mut state);
                let endings: &[(u32, &str)] = if victory {
                    &[(3540, "END5")]
                } else {
                    &[(3297, "END1"), (3371, "END2")]
                };
                for &(offset, clip) in endings {
                    script.jump_to(offset);
                    for movie in [clip, "END"] {
                        let debug = script.get_next_cmd(&mut state).unwrap().debug();
                        assert!(debug.starts_with("SceCommandMovie"));
                        assert!(debug.contains(&format!("name: \"{movie}\"")));
                    }
                    let menu = script.get_next_cmd(&mut state).unwrap();
                    assert_eq!(menu.debug(), "SceCommandSwitch2Menu");
                    assert!(menu.blocks_script());
                }
            } else {
                assert!(next.debug().starts_with("SceCommandStopMusic"));
            }
            assert!(state.take_battle_return(id).is_err());
        } else {
            assert_eq!(state.take_battle_return(id).unwrap(), None);
            assert!(driver.game_over);
        }
        let settled = persistent.borrow().battle_fields();
        assert_eq!(
            driver.update(&mut state, &scenes, context.frame(), dt, TrialInput::default()),
            !returned
        );
        context.render();
        assert_eq!(persistent.borrow().battle_fields(), settled);
        assert_eq!(driver.take_return_to_title(), !returned);
        scenes.unload_all_scenes();
        eprintln!(
            "{} {hz} Hz {expected:?} 928 control={force_928} seal={sealed}",
            case.scene
        );
        if force_928 {
            assert!(sealed, "928 did not seal an item in the positive control");
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; two confused party members and the last dart"]
    fn shipped_confused_party_shares_last_dart_without_double_debit() {
        run_confused_item_trial(6101, 46, false, [10000, 9960, 9960], (2054, 3718557788));
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; two confused party members and the last water pearl use"]
    fn shipped_confused_party_shares_last_water_pearl_use_without_losing_the_pearl() {
        run_confused_item_trial(6121, 788, false, [10000, 10000, 6000], (2052, 1092330008));
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; a manual prompt between two confused party members"]
    fn shipped_confused_party_waits_for_the_middle_slot_to_choose() {
        run_confused_item_trial(6101, 46, true, [10000, 10000, 9960], (1028, 1038898002));
    }

    fn run_confused_item_trial(
        item: u32,
        seed: u32,
        manual_middle: bool,
        final_hp: [i32; 3],
        final_rng: (u32, u32),
    ) {
        use super::super::battle::BattleState;
        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        let mut save = PersistentState::new("OpenPAL3".into());
        save.party_mut().set_in_team(1, true);
        if manual_middle {
            save.party_mut().set_in_team(4, true);
        }
        assert!(save.add_item(item as i32, 1, &data));
        if item == 6121 {
            assert!(save.spend_attack_item(item));
            assert!(save.spend_attack_item(item));
        }
        assert!(save.add_item(6110, 1, &data));
        let persistent = Rc::new(RefCell::new(save));
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), persistent.clone());
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let adventure = assets.load_scn("q01", "x");
        scenes.push_scene(adventure.clone());
        adventure.set_active(true);
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [960., 544.];
        context.fonts().build_rgba32_texture();
        state.request_story_battle([0, 0, 0, 0, 0, 7359]).unwrap();
        let mut driver = StoryBattleTrial::default();
        for _ in 0..600 {
            driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default());
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            let host = &driver.active.as_ref().unwrap().host;
            if host.entry_finished() {
                break;
            }
            host.arena().scene.set_active(true);
            scenes.scene().unwrap().update(1. / 60.);
        }
        let host = &mut driver.active.as_mut().unwrap().host;
        assert!(host.entry_finished());
        let battle = host.commands_mut_for_test().battle_mut_for_test();
        let time = battle.timeline().time();
        let mut actors = std::array::from_fn(|i| battle.actor(i).cloned());
        for actor in actors.iter_mut().flatten() {
            actor.vitals.maximum.hp = 10000;
            actor.vitals.current.hp = 10000;
            actor.cannot_evade = true;
        }
        let enemy = actors[10].as_mut().unwrap();
        assert_eq!(enemy.normal_attack, 910);
        enemy.attributes.luck = 200;
        *battle = BattleState::new(actors, Opening::PartyReady, 1, 0);
        for slot in [0, if manual_middle { 4 } else { 1 }] {
            battle.resolve_physical(10, slot).unwrap();
            assert_eq!(battle.actor(slot).unwrap().control_label(), Some("乱"));
        }
        let mut actors = std::array::from_fn(|i| battle.actor(i).cloned());
        for actor in actors.iter_mut().flatten() {
            actor.vitals.current.hp = 10000;
        }
        *battle = BattleState::new(actors, Opening::PartyReady, seed, 0);
        battle.item_bag.load(persistent.borrow().inventory(), &data);
        battle.timeline_mut().advance_to(time, [false; ACTOR_SLOTS]);
        battle.timeline_mut().set_running(true);
        battle.timeline_mut().hold_actor(10, true);
        let magic = persistent.borrow().magic().clone();
        let mut threw = [false; 2];
        // The pre-feedback seeds describe selection and impact. Each
        // successful throw then starts one damage-number callback.
        let mut after_labels = crate::openpal3::combat::CombatRng::new(final_rng.1);
        for _ in 0..if manual_middle { 1 } else { 2 } {
            after_labels.next_u15();
        }
        let expected_rng = (final_rng.0 + after_labels.draws(), after_labels.state());
        for frame in 0..240 {
            driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default());
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            let host = &driver.active.as_ref().unwrap().host;
            let b = host.commands().battle();
            let bag = persistent.borrow();
            if manual_middle {
                assert_eq!(host.command_ui().selected_source(), Some(1));
                assert_eq!(
                    b.timeline().meter(4).unwrap().ready,
                    super::super::timeline::READY_THRESHOLD
                );
                let resolved = b.actor(10).unwrap().vitals.current.hp != 10000;
                assert_eq!(b.rng().draws(), 1028 + u32::from(resolved));
            }
            if item == 6121 {
                assert_eq!(bag.inventory().quantity(item), 1);
                assert_eq!(bag.inventory().pearl_uses.remaining(item), Some(0));
            } else {
                assert_eq!(bag.inventory().quantity(item), 0);
            }
            assert_eq!(bag.inventory().quantity(6110), 1);
            assert_eq!(bag.magic(), &magic);
            assert_eq!(b.actor(0).unwrap().vitals.current.hp, 10000);
            let hp = [0, 1, 10].map(|slot| b.actor(slot).unwrap().vitals.current.hp);
            if item == 6121 {
                // 0x513840 and 0x514fe0 run in the same command scan.
                // Name and debit on tick 1, strict delay on 2, movies on 4.
                let tick = ((b.timeline().time() - time) * 60.).round() as i32;
                if tick < 5 {
                    assert_eq!(hp, [10000; 3], "early hit at tick {tick}");
                } else {
                    assert_eq!(hp, final_hp, "missing hit at tick {tick}");
                }
            }
            for (slot, seen) in threw.iter_mut().enumerate() {
                let role =
                    RoleController::get_role_controller(host.arena().actor(slot).unwrap()).unwrap();
                *seen |= role.inner::<RoleController>().active_animation_name() == "z12";
            }
            if frame == 0 || (item == 6101 && frame <= 79) {
                assert_eq!(hp, [10000; 3]);
            }
            if frame > 90 && !host.has_pending_presentations() {
                assert_eq!(hp, final_hp);
                assert_eq!(threw, [item == 6101, item == 6101 && !manual_middle]);
                assert_eq!((b.rng().draws(), b.rng().state()), expected_rng);
                drop(bag);
                scenes.unload_all_scenes();
                return;
            }
        }
        panic!("item actions did not retire");
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; CPU scene with controlled turn crossings"]
    fn shipped_special_turns_install_two_independent_enemies_in_the_arena() {
        use super::super::{battle::BattleState, timeline::READY_THRESHOLD};
        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        let persistent = Rc::new(RefCell::new(PersistentState::new("OpenPAL3".into())));
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), persistent.clone());
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let adventure = assets.load_scn("q01", "x");
        scenes.push_scene(adventure.clone());
        adventure.set_active(true);
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [960., 544.];
        context.fonts().build_rgba32_texture();
        state
            .request_story_battle([7302, 7378, 7395, 7372, 0, 0])
            .unwrap();
        let mut driver = StoryBattleTrial::default();
        for _ in 0..600 {
            driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default());
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            let host = &driver.active.as_ref().unwrap().host;
            if host.entry_finished() {
                break;
            }
            host.arena().scene.set_active(true);
            scenes.scene().unwrap().update(1. / 60.);
        }
        let host = &mut driver.active.as_mut().unwrap().host;
        assert!(host.entry_finished());
        let old = host.arena().actor(5).unwrap().name();
        assert!(host.arena().actor(9).is_none());
        let battle = host.commands_mut_for_test().battle_mut_for_test();
        let time = battle.timeline().time();
        let mut actors = std::array::from_fn(|i| battle.actor(i).cloned());
        let hero = &mut actors[0].as_mut().unwrap().vitals;
        hero.current.hp = 10000;
        hero.maximum.hp = 10000;
        let ko = &mut actors[5].as_mut().unwrap().vitals;
        ko.current.hp = 0;
        ko.enabled = false;
        // Seed 1 gives 41 then 35. Accumulate crossings without issuing
        // orders, then let the rendered host accept one per slot per frame.
        *battle = BattleState::new(actors, Opening::EnemiesReady, 1, battle.money());
        let timeline = battle.timeline_mut();
        timeline.set_running(true);
        for i in 1..=3 {
            for slot in 6..=8 {
                timeline.set_progress(slot, READY_THRESHOLD - 1, 0, false);
            }
            assert!(timeline.advance_to(
                i as f32 * 0.01,
                std::array::from_fn(|s| (6..=8).contains(&s))
            ));
        }
        for slot in 5..=8 {
            timeline.reset_progress(slot);
        }
        for slot in [0, 6, 7, 8] {
            timeline.hold_actor(slot, true);
        }
        assert!(timeline.advance_to(time, [false; ACTOR_SLOTS]));
        for _ in 0..3 {
            driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default());
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
        }
        let active = driver.active.as_mut().unwrap();
        let host = &mut active.host;
        assert_ne!(host.arena().actor(5).unwrap().name(), old);
        assert_eq!(
            host.commands()
                .battle()
                .actor(8)
                .unwrap()
                .effective_attributes()
                .attack,
            288
        );
        assert_eq!(host.commands().battle().rng().draws(), 2);
        for (slot, id, ordinal) in [(5, 7378, 1), (9, 7395, 2)] {
            assert!(host.arena().actor_at_rest(slot).unwrap());
            assert_eq!(
                active.names[slot],
                format!("{} {ordinal}", data.combat_role(id).unwrap().name)
            );
            assert_eq!(
                host.commands().battle().actor(slot).unwrap().role_id,
                Some(id)
            );
            assert_eq!(host.commands().processed_turns()[slot], 0);
            host.commands_mut_for_test()
                .battle_mut_for_test()
                .timeline_mut()
                .set_progress(slot, READY_THRESHOLD, 0, false);
        }
        assert_eq!(host.commands().ready_actors().collect::<Vec<_>>(), [5, 9]);
        let mut acted = [false; ACTOR_SLOTS];
        host.arena().scene.set_active(true);
        for _ in 0..600 {
            host.queue_ready_trial_orders(persistent.borrow().magic())
                .unwrap();
            let step = host
                .advance_trial(1. / 60., &mut active.terminal, persistent.borrow().magic())
                .unwrap();
            host.update_models(1. / 60.);
            for (slot, melee) in step.melees {
                acted[slot] |= !melee.hits.is_empty();
            }
            for (slot, cast) in step.casts {
                acted[slot] |= cast.callback.is_some_and(|step| step.effect.is_some());
            }
            if acted[5] && acted[9] {
                break;
            }
        }
        let b = host.commands().battle();
        assert!(
            acted[5] && acted[9],
            "summoned actors {acted:?}, ready {:?}, bars {:?}, input {:?}, RNG {:?}, pending {}, phase {:?}",
            host.commands().ready_actors().collect::<Vec<_>>(),
            [5, 9].map(|i| b.timeline().meter(i)),
            host.command_ui().selected_source(),
            b.rng(),
            host.has_pending_presentations(),
            active.terminal.phase()
        );
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; 0x51571c vs defeat, round_cast moving[6]"]
    fn shipped_escape_supersedes_defeat_before_commit() {
        use super::super::presentation_host::PresentationHostStep;
        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let mut save = PersistentState::new("OpenPAL3".into());
        assert!(save.add_item(6001, 2, &assets.stats_data()));
        let before = save.battle_fields();
        let persistent = Rc::new(RefCell::new(save));
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), persistent.clone());
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let adventure = assets.load_scn("q01", "x");
        scenes.push_scene(adventure.clone());
        adventure.set_active(true);
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [800., 600.];
        context.fonts().build_rgba32_texture();
        state.set_adv_input_enabled(true);
        let id = state
            .request_encounter(250, [7301, 0, 0, 0, 0, 0], Opening::Normal)
            .unwrap();
        let mut driver = StoryBattleTrial::default();
        let mut step = |driver: &mut StoryBattleTrial, state: &mut GlobalState| {
            driver.update(state, &scenes, context.frame(), 1. / 30., TrialInput::default());
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
        };
        for _ in 0..300 {
            step(&mut driver, &mut state);
            if driver.active.as_ref().unwrap().host.entry_finished() {
                break;
            }
        }
        let host = &mut driver.active.as_mut().unwrap().host;
        assert!(host.entry_finished());
        let cmd = host.commands_mut_for_test();
        let target = (5..ACTOR_SLOTS)
            .find(|&i| cmd.battle().actor(i).is_some())
            .unwrap();
        cmd.battle_mut_for_test()
            .timeline_mut()
            .hold_actor(target, true);
        cmd.queue_ghost_escape(0, target).unwrap();
        step(&mut driver, &mut state); // F1: 515200, group 20.
        driver
            .active
            .as_mut()
            .unwrap()
            .host
            .commands_mut_for_test()
            .battle_mut_for_test()
            .silent_knockout_for_test(0);
        for frame in 2..=5 {
            step(&mut driver, &mut state);
            let active = driver.active.as_mut().unwrap();
            assert_eq!(active.terminal.phase(), TerminalPhase::Defeat, "F{frame}");
            assert!(active.animated_ending);
            if frame == 3 {
                // A controlled late bag write checks the additional world
                // transaction. It must survive the switch of outcome.
                let mut late = PresentationHostStep::default();
                late.spent_items.push(6001);
                active
                    .result
                    .as_mut()
                    .unwrap()
                    .1
                    .apply_late_inventory(&late)
                    .unwrap();
            }
            assert_eq!(persistent.borrow().battle_fields(), before);
        }
        step(&mut driver, &mut state); // F6: 51571c wins before result 3.
        assert!(driver.active.is_none() && !driver.game_over && state.adv_input_enabled());
        assert!(std::ptr::eq(&*scenes.scene().unwrap(), &*adventure));
        assert_eq!(state.story_battle().script_result(), Some(true));
        assert!(state.take_battle_return(id).is_err());
        let saved = persistent.borrow();
        assert_eq!(saved.inventory().quantity(6001), 1);
        assert_eq!(saved.stats().character(0).unwrap().current().hp, 0);
        assert_eq!(saved.battle_fields().favor, before.favor);
        scenes.unload_all_scenes();
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; CPU scene and a forced enemy attack"]
    fn shipped_7394_attack_914_removes_one_stack_before_defeat_and_returns_to_scene() {
        use super::super::battle::BattleState;
        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        let mut save = PersistentState::new("OpenPAL3".into());
        assert!(save.add_item(6001, 7, &data));
        assert!(save.add_item(6201, 8, &data));
        let persistent = Rc::new(RefCell::new(save));
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), persistent.clone());
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let adventure = assets.load_scn("q01", "x");
        scenes.push_scene(adventure.clone());
        adventure.set_active(true);
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [800., 600.];
        context.fonts().build_rgba32_texture();
        state
            .story_battle_mut()
            .configure(BattleSettings {
                game_over_enabled: false,
                ..Default::default()
            })
            .unwrap();
        state.request_story_battle([7394, 0, 0, 0, 0, 0]).unwrap();
        let mut driver = StoryBattleTrial::default();
        driver.update(&mut state, &scenes, context.frame(), 0., TrialInput::default());
        context.render();
        assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
        for _ in 0..600 {
            let active = driver.active.as_mut().unwrap();
            if active.host.entry_finished() {
                break;
            }
            active.host.arena().scene.set_active(true);
            driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default());
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            scenes.scene().unwrap().update(1. / 60.);
        }
        let host = &mut driver.active.as_mut().unwrap().host;
        assert!(host.entry_finished());
        let commands = host.commands_mut_for_test();
        let b = commands.battle_mut_for_test();
        let mut actors = std::array::from_fn(|i| b.actor(i).cloned());
        let hero = actors[0].as_mut().unwrap();
        hero.vitals.current.hp = 1;
        hero.attributes.speed = 1;
        let thief = actors[5].as_mut().unwrap();
        assert_eq!(thief.normal_attack, 914);
        thief.attributes.luck = 200;
        thief.vitals.current.mp = 0;
        let bag = std::mem::take(&mut b.item_bag);
        *b = BattleState::new(actors, Opening::EnemiesReady, 0, b.money());
        b.item_bag = bag;
        host.queue_ready_trial_orders(persistent.borrow().magic())
            .unwrap();
        let mut saw_loss = false;
        for _ in 0..3600 {
            let Some(active) = driver.active.as_mut() else {
                break;
            };
            active.host.arena().scene.set_active(true);
            let confirm = active.result_panel.interactive();
            driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::confirmation(confirm));
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            scenes.scene().unwrap().update(1. / 60.);
            if let Some(active) = &driver.active
                && !active.loss_notices.is_empty()
                && active.result.is_none()
            {
                saw_loss = true;
                assert_eq!(persistent.borrow().inventory().quantity(6001), 0);
            }
            assert_eq!(persistent.borrow().inventory().quantity(6201), 8);
        }
        assert!(saw_loss && driver.active.is_none());
        assert_eq!(state.story_battle().script_result(), Some(false));
        assert_eq!(persistent.borrow().inventory().quantity(6001), 0);
        assert!(std::ptr::eq(&*scenes.scene().unwrap(), &*adventure));
        scenes.unload_all_scenes();
    }

    #[test]
    #[ignore = "requires original assets via PAL3_ASSET_PATH; CPU scenes and silent audio"]
    fn shipped_7301_prepares_the_effect_table_once_even_if_unavailable() {
        use mini_fs::{Entries, MiniFs, Store};
        use std::{cell::Cell, io, path::Path};

        struct WatchEffects {
            inner: MiniFs,
            opens: Rc<Cell<usize>>,
            hit_sounds: Rc<Cell<usize>>,
            fail: bool,
        }
        impl Store for WatchEffects {
            type File = mini_fs::File;

            fn open_path(&self, path: &Path) -> io::Result<Self::File> {
                if path.ends_with("wd123.wav") || path.ends_with("we015.wav") {
                    self.hit_sounds.set(self.hit_sounds.get() + 1);
                }
                if path.ends_with("flexeff.data") {
                    self.opens.set(self.opens.get() + 1);
                    if self.fail {
                        return Err(io::ErrorKind::NotConnected.into());
                    }
                }
                self.inner.open_path(&Path::new("/").join(path))
            }

            fn entries_path(&self, path: &Path) -> io::Result<Entries<'_>> {
                self.inner.entries_path(&Path::new("/").join(path))
            }
        }

        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        for fail in [false, true] {
            let opens = Rc::new(Cell::new(0));
            let hit_sounds = Rc::new(Cell::new(0));
            let watch = WatchEffects {
                inner: packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None),
                opens: opens.clone(),
                hit_sounds: hit_sounds.clone(),
                fail,
            };
            let vfs = MiniFs::new(false).mount("/", watch);
            let assets = Rc::new(AssetManager::new(Rc::new(UnusedFactory), Rc::new(vfs)));
            let mut save = PersistentState::new("OpenPAL3".into());
            save.set_scene_name("M01".into(), "1".into());
            save.stats_mut().fill_all_resources(&assets.stats_data());
            let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
            scenes.push_scene(assets.load_scn("M01", "1"));
            let mut state = GlobalState::new(
                assets.clone(),
                Rc::new(SilentAudio),
                Rc::new(RefCell::new(save)),
            );
            state.set_adv_input_enabled(true);
            state
                .request_encounter(12, [7301, 7301, 0, 0, 0, 0], Opening::Normal)
                .unwrap();
            let mut context = imgui::Context::create();
            context.set_ini_filename(None);
            context.io_mut().display_size = [800., 600.];
            context.fonts().build_rgba32_texture();
            let request = *state.story_battle().current().unwrap();
            let mut trial = ActiveTrial::prepare(&state, &scenes, context.frame(), request).unwrap();
            context.render();
            trial.prepare_hit_sounds(&mut state);
            assert_eq!(hit_sounds.get(), 2, "prepare wd123 and we015 once each");
            assert_eq!(opens.get(), 1, "load the effect table during preparation");
            let host = &mut trial.host;
            host.arena().scene.set_active(true);
            let mut hp = Vec::new();
            for _ in 0..900 {
                if host.commands().ready_actors().any(|slot| slot == 0)
                    && !host.has_pending_presentations()
                    && host.select_source(0)
                {
                    assert!((5..ACTOR_SLOTS).any(|slot| host.select_attack_target(slot)));
                }
                let step = host
                    .advance_trial(1. / 30., &mut trial.terminal, state.persistent_state().magic())
                    .unwrap();
                step.play_motion_audio(&mut state).unwrap();
                host.queue_ready_trial_orders(state.persistent_state().magic()).unwrap();
                host.update_models(1. / 30.);
                assert_eq!(opens.get(), 1, "never reopen on impact");
                assert_eq!(hit_sounds.get(), 2, "no sound I/O at the attack or reaction");
                let current = host.commands().battle().actor(0).unwrap().vitals.current.hp;
                if hp.last() != Some(&current) {
                    hp.push(current);
                }
                if hp.len() == 3 {
                    break;
                }
            }
            assert_eq!(hp, [88, 78, 68]);
            if !fail {
                assert!(assets.try_combat_effect_catalog().is_ok());
                assert_eq!(opens.get(), 1);
            }
            scenes.unload_all_scenes();
        }
    }

    pub(crate) fn save_bishan_encounter_return(
        escape: bool,
        path: &std::path::Path,
    ) -> PersistentState {
        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let mut save = PersistentState::new("OpenPAL3".into());
        save.set_scene_name("M01".into(), "1".into());
        let data = assets.stats_data();
        for _ in 0..39 {
            assert!(save.advance_level(0, &data));
        }
        save.stats_mut().fill_all_resources(&data);
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        scenes.push_scene(assets.load_scn("M01", "1"));
        let component = scenes.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let position = scene.get_role_entity(11).unwrap().transform().borrow().position();
        save.set_position(position);
        scene.bind_current_roles(&mut save);
        scene.snapshot_mechanisms(&mut save);
        let money = save.money();
        let active = |s: &PersistentState| s.scene_encounters("M01", "1").unwrap()[&11];
        assert!(active(&save));
        let saved = Rc::new(RefCell::new(save));
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), saved.clone());
        state.set_adv_input_enabled(true);
        state
            .request_encounter(11, [7301, 0, 0, 0, 0, 0], Opening::PartyReady)
            .unwrap();
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [800., 600.];
        context.fonts().build_rgba32_texture();
        let mut driver = StoryBattleTrial::default();
        for _ in 0..12000 {
            let mut confirm = false;
            if let Some(trial) = &mut driver.active {
                let host = &mut trial.host;
                host.arena().scene.set_active(true);
                if trial.result.is_none()
                    && host.commands().ready_actors().any(|slot| slot == 0)
                    && !host.has_pending_presentations()
                    && host.select_source(0)
                {
                    if escape {
                        assert!(host.queue_escape_for_test());
                    } else {
                        let target = (5..ACTOR_SLOTS)
                            .find(|&i| {
                                host.commands().battle().actor(i).is_some_and(|enemy| {
                                    enemy.vitals.enabled && enemy.vitals.current.hp > 0
                                })
                            })
                            .unwrap();
                        assert!(host.select_attack_target(target));
                    }
                }
                confirm = trial.result_panel.interactive();
            }
            assert!(active(&saved.borrow()));
            assert_eq!(saved.borrow().money(), money);
            assert!(driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::confirmation(confirm)));
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            if driver.active.is_none() {
                break;
            }
            scenes.scene().unwrap().update(1. / 60.);
        }
        assert!(driver.active.is_none() && state.adv_input_enabled());
        // The field director has not resumed yet. A save on this frame
        // must contain both the correct balance and the disabled role.
        let settled = saved.borrow();
        if escape {
            assert_eq!(settled.money(), money);
            assert_eq!(scene.take_mechanism_notices(), ["逃跑成功"]);
            assert!(scene.take_mechanism_notices().is_empty());
        } else {
            assert!(settled.money() > money);
        }
        assert!(!scene.get_role_entity(11).unwrap().visible());
        assert!(!active(&settled));
        assert!(settled.scene_encounters("M01", "1").unwrap()[&13]);
        settled.save_to_path(path).unwrap();
        let expected = settled.clone();
        scenes.unload_all_scenes();
        expected
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; CPU scenes and controlled enemy-first order"]
    fn shipped_binhua_repeated_fire_returns_to_the_same_scene() {
        use crate::openpal3::combat::timeline::READY_THRESHOLD;
        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        crate::openpal3::ui_art::fixture::install(&assets);
        let data = assets.stats_data();
        let catalog = assets.combat_effect_catalog();
        let persistent = Rc::new(RefCell::new(PersistentState::new("OpenPAL3".into())));
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), persistent.clone());
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let adventure = assets.load_scn("q02", "q02");
        scenes.push_scene(adventure.clone());
        adventure.set_active(true);
        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [800., 600.];
        context.fonts().build_rgba32_texture();
        persistent.borrow_mut().party_mut().set_in_team(1, true);
        for _ in 0..39 {
            for slot in 0..2 {
                assert!(persistent.borrow_mut().advance_level(slot, &data));
            }
        }
        let mut driver = StoryBattleTrial::default();
        let mut warm = None;
        let art = assets.ui_art().unwrap();
        for pass in 0..6 {
            persistent
                .borrow_mut()
                .stats_mut()
                .fill_all_resources(&data);
            let refs = Rc::strong_count(&catalog);
            state.request_story_battle([0, 0, 0, 701, 701, 0]).unwrap();
            let mut queued = false;
            let mut paid = false;
            let mut visible = false;
            let mut mp = 0;
            let mut attacks = 0;
            for _ in 0..9000 {
                let mut enter = false;
                if let Some(active) = driver.active.as_mut() {
                    active.host.arena().scene.set_active(true);
                    let host = &mut active.host;
                    if host.entry_finished() && !queued {
                        mp = host.commands().battle().actor(9).unwrap().vitals.current.mp;
                        let timeline = host
                            .commands_mut_for_test()
                            .battle_mut_for_test()
                            .timeline_mut();
                        for slot in [0, 1, 8] {
                            timeline.hold_actor(slot, true);
                        }
                        timeline.set_progress(9, READY_THRESHOLD, 0, false);
                        host.queue_enemy_spell_for_test(
                            9,
                            210,
                            SpellTargets::Group(std::array::from_fn(|slot| slot < 2)),
                        );
                        queued = true;
                    }
                    visible |= Rc::strong_count(&catalog) > refs;
                    if queued
                        && !paid
                        && host.commands().battle().actor(9).unwrap().vitals.current.mp < mp
                    {
                        paid = true;
                        let timeline = host
                            .commands_mut_for_test()
                            .battle_mut_for_test()
                            .timeline_mut();
                        for slot in [0, 1, 8] {
                            timeline.hold_actor(slot, false);
                        }
                    }
                    if active.result.is_some() {
                        assert_eq!(active.result.as_ref().unwrap().0, BattleOutcome::Victory);
                        enter = active.result_panel.interactive() && !active.result_panel.confirmed;
                    } else if paid && !host.has_pending_presentations() {
                        let source = host.commands().ready_actors().find(|&slot| slot < 2);
                        if let Some(source) = source
                            && host.select_source(source)
                        {
                            let target = (8..=9)
                                .find(|&slot| {
                                    host.commands().battle().actor(slot).is_some_and(|a| {
                                        a.vitals.enabled && a.vitals.current.hp > 0
                                    })
                                })
                                .unwrap();
                            assert!(host.select_attack_target(target));
                            attacks += 1;
                        }
                    }
                }
                context.io_mut().add_key_event(imgui::Key::Enter, enter);
                // This headless test has no ImguiUiFrameRenderer to advance deferred frees.
                art.cache.borrow_mut().advance_frame();
                driver.update(
                    &mut state,
                    &scenes,
                    context.frame(),
                    1. / 60.,
                    TrialInput::default(),
                );
                context.render();
                assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
                if driver.active.is_none() && !state.story_battle().suspended() {
                    break;
                }
                scenes.scene().unwrap().update(1. / 60.);
            }
            // Let the final settlement texture batch age past the three-frame grace period.
            for _ in 0..4 {
                art.cache.borrow_mut().advance_frame();
            }
            eprintln!(
                "Binhua pass {pass}: queued={queued} paid={paid} visual={visible} attacks={attacks} catalog_refs={} asset_refs={}",
                Rc::strong_count(&catalog),
                Rc::strong_count(&assets)
            );
            assert!(queued && paid && visible && attacks > 0);
            assert!(driver.active.is_none() && !state.story_battle().suspended());
            assert_eq!(state.story_battle().script_result(), Some(true));
            assert!(adventure.is_active() && std::ptr::eq(&*scenes.scene().unwrap(), &*adventure));
            assert_eq!(Rc::strong_count(&catalog), refs);
            let count = Rc::strong_count(&assets);
            assert_eq!(*warm.get_or_insert(count), count);
        }
        scenes.unload_all_scenes();
    }

    #[test]
    #[ignore = "requires original assets via PAL3_ASSET_PATH; CPU scenes, not GPU rendering"]
    fn shipped_trial_fights_settles_once_and_restores_the_original_scene() {
        use radiance::input::Key::{GamePadEast, GamePadSouth};

        let _ui = TRIAL_UI.lock().unwrap_or_else(|error| error.into_inner());
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        crate::openpal3::ui_art::fixture::install(&assets);
        let data = assets.stats_data();
        let persistent = PersistentState::new("OpenPAL3".into());
        let initial_stats = persistent.stats().clone();
        let persistent = Rc::new(RefCell::new(persistent));
        let mut state = GlobalState::new(assets.clone(), Rc::new(SilentAudio), persistent.clone());
        let scenes: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let adventure = assets.load_scn("q01", "x");
        scenes.push_scene(adventure.clone());
        adventure.set_active(true);
        let original_camera = adventure.camera().transform().position();

        let mut context = imgui::Context::create();
        context.set_ini_filename(None);
        context.io_mut().display_size = [800., 600.];
        context.fonts().build_rgba32_texture();

        // Unknown role IDs must leave the adventure intact. 739 is a valid actor.
        let mut rejected = StoryBattleLifecycle::default();
        rejected.request([999, 0, 0, 0, 0, 0], true).unwrap();
        let error = ActiveTrial::prepare(
            &state,
            &scenes,
            context.frame(),
            *rejected.current().unwrap(),
        )
        .err()
        .expect("Unknown role must not enter trial execution");
        context.render();
        assert!(
            error.to_string().to_lowercase().contains("unsupported"),
            "{error:#}"
        );
        assert!(adventure.is_active());
        assert!(std::ptr::eq(&*scenes.scene().unwrap(), &*adventure));
        for (enemy, outcome, restore_input, game_over, max_rounds, cast_stage) in [
            (7301, BattleOutcome::Victory, true, true, i32::MAX, None),
            (7301, BattleOutcome::Victory, false, true, i32::MAX, None),
            (706, BattleOutcome::Defeat, true, false, i32::MAX, None),
            (7301, BattleOutcome::Defeat, true, false, i32::MAX, None),
            (706, BattleOutcome::Victory, true, true, 0, None),
            (
                706,
                BattleOutcome::Victory,
                true,
                true,
                1,
                Some("preparing"),
            ),
            (706, BattleOutcome::Victory, true, true, 1, Some("casting")),
            (
                706,
                BattleOutcome::Victory,
                true,
                true,
                1,
                Some("after_effect"),
            ),
            // With group 6 drawing from the same CRT stream Xue Jian
            // lands her authored hits but loses to the two B06s. Exercise
            // the defeat return without game over and keep the hit check.
            (
                706,
                BattleOutcome::Defeat,
                true,
                false,
                i32::MAX,
                Some("xue_jian"),
            ),
            (7301, BattleOutcome::Defeat, false, true, i32::MAX, None),
        ] {
            // Keep the first 7301 victory as a direct-command reference. In
            // the second, drive both the command wheel and settlement by pad.
            let pad_run = enemy == 7301 && outcome == BattleOutcome::Victory && !restore_input;
            let pad = synthetic_pad();
            let mut cancel_once = [GamePadEast, GamePadSouth].into_iter();
            let mut release = false;
            let mut choosing_target = false;
            let xue_trial = cast_stage == Some("xue_jian");
            let cast_stage = cast_stage.filter(|stage| *stage != "xue_jian");
            let enemy_slot = if xue_trial { 8 } else { 5 };
            let source = if xue_trial { 1 } else { 0 };
            persistent
                .borrow_mut()
                .party_mut()
                .set_in_team(1, xue_trial);
            *persistent.borrow_mut().stats_mut() = initial_stats.clone();
            if outcome == BattleOutcome::Victory || enemy == 706 {
                for _ in 0..39 {
                    assert!(persistent.borrow_mut().advance_level(0, &data));
                    if xue_trial {
                        assert!(persistent.borrow_mut().advance_level(1, &data));
                    }
                }
                persistent
                    .borrow_mut()
                    .stats_mut()
                    .fill_all_resources(&data);
            }
            if outcome == BattleOutcome::Defeat && enemy != 706 {
                assert!(persistent.borrow_mut().stats_mut().set_resource(
                    0,
                    Resource::Hp,
                    1,
                    &data,
                ));
            }
            state
                .story_battle_mut()
                .configure(BattleSettings {
                    game_over_enabled: game_over,
                    max_rounds,
                    ..Default::default()
                })
                .unwrap();
            state.set_adv_input_enabled(restore_input);
            let before = persistent.borrow().battle_fields();
            let id = state
                .request_story_battle(if xue_trial {
                    [0, 0, 0, 706, 706, 0]
                } else {
                    [
                        enemy as i32,
                        0,
                        0,
                        0,
                        0,
                        if cast_stage.is_some() { 7301 } else { 0 },
                    ]
                })
                .unwrap();
            let mut driver = StoryBattleTrial::default();
            assert!(driver.update(&mut state, &scenes, context.frame(), 0., TrialInput::default()));
            context.render();
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            assert!(!adventure.is_active());
            assert!(!std::ptr::eq(&*scenes.scene().unwrap(), &*adventure));
            let mut attacks = 0;
            let mut enemy_acted = false;
            let initial_enemy_hp = driver
                .active
                .as_ref()
                .unwrap()
                .host
                .commands()
                .battle()
                .actor(enemy_slot)
                .unwrap()
                .vitals
                .current
                .hp;
            let initial_enemy_mp = driver
                .active
                .as_ref()
                .unwrap()
                .host
                .commands()
                .battle()
                .actor(enemy_slot)
                .unwrap()
                .vitals
                .current
                .mp;
            let mut enemy_cast = false;
            let mut cast_queued = false;
            let mut round_armed = false;
            let mut checked_pause = false;
            // Start from a reproducible enemy-first turn. The automatic
            // player prompt pauses time if the hero wins the opening race.
            let mut opening_armed = false;
            for _ in 0..18000 {
                if let Some(active) = &mut driver.active {
                    active.host.arena().scene.set_active(true);
                    if !opening_armed && max_rounds == i32::MAX {
                        use crate::openpal3::combat::timeline::READY_THRESHOLD;
                        let timeline = active
                            .host
                            .commands_mut_for_test()
                            .battle_mut_for_test()
                            .timeline_mut();
                        timeline.set_progress(enemy_slot, READY_THRESHOLD - 1, 0, false);
                        for slot in [0, 1] {
                            timeline.set_progress(slot, 0, 0, false);
                        }
                        // Only the scripted participant can answer a prompt.
                        if outcome == BattleOutcome::Defeat || xue_trial {
                            timeline.hold_actor(0, true);
                        }
                        opening_armed = true;
                    }
                    if let Some(stage) = cast_stage {
                        use crate::openpal3::combat::timeline::READY_THRESHOLD;
                        if active.host.entry_finished() && !cast_queued {
                            let timeline = active
                                .host
                                .commands_mut_for_test()
                                .battle_mut_for_test()
                                .timeline_mut();
                            timeline.hold_actor(10, true);
                            timeline.set_progress(5, READY_THRESHOLD, 0, false);
                            active.host.queue_enemy_spell_for_test(5, 207, SpellTargets::Single(0));
                            cast_queued = true;
                        }
                        if cast_queued
                            && !round_armed
                            && match stage {
                                "preparing" => true,
                                "casting" => enemy_acted,
                                "after_effect" => {
                                    active
                                        .host
                                        .commands()
                                        .battle()
                                        .actor(5)
                                        .unwrap()
                                        .vitals
                                        .current
                                        .mp
                                        < initial_enemy_mp
                                }
                                _ => unreachable!(),
                            }
                        {
                            let timeline = active
                                .host
                                .commands_mut_for_test()
                                .battle_mut_for_test()
                                .timeline_mut();
                            timeline.hold_actor(10, false);
                            timeline.set_progress(10, READY_THRESHOLD - 1, 0, false);
                            round_armed = true;
                        }
                    }
                    let enemy_role = RoleController::get_role_controller(
                        active.host.arena().actor(enemy_slot).unwrap(),
                    )
                    .unwrap();
                    enemy_acted |= matches!(
                        enemy_role
                            .inner::<RoleController>()
                            .active_animation_name()
                            .as_str(),
                        "g" | "x1" | "x2"
                    );
                    enemy_cast |= active
                        .host
                        .commands()
                        .battle()
                        .actor(enemy_slot)
                        .unwrap()
                        .vitals
                        .current
                        .mp
                        < initial_enemy_mp;
                    if !pad_run
                        && active.result.is_none()
                        && (outcome == BattleOutcome::Victory || xue_trial)
                        && max_rounds == i32::MAX
                        && enemy_acted
                        && active
                            .host
                            .commands()
                            .ready_actors()
                            .any(|slot| slot == source)
                        && (xue_trial || !active.host.has_pending_presentations())
                        && active.host.select_source(source)
                    {
                        let target =
                            (5..ACTOR_SLOTS)
                                .find(|&slot| {
                                    active.host.commands().battle().actor(slot).is_some_and(
                                        |actor| actor.vitals.enabled && actor.vitals.current.hp > 0,
                                    )
                                })
                                .unwrap();
                        assert!(active.host.select_attack_target(target));
                        attacks += 1;
                    }
                    if pad_run && enemy_acted && !active.host.has_pending_presentations()
                        && active.host.command_ui().selected_source() == Some(source)
                    {
                        if !release {
                            if let Some(key) = cancel_once.next() {
                                pad.tap(key);
                            } else {
                                pad.tap(GamePadEast);
                                if choosing_target {
                                    attacks += 1;
                                }
                                choosing_target = !choosing_target;
                            }
                        }
                        release = !release;
                    }
                }
                driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::read(&pad));
                pad.end_frame();
                context.render();
                assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
                scenes.scene().unwrap().update(1. / 60.);
                if !checked_pause {
                    let active = driver.active.as_ref().unwrap();
                    let role = RoleController::get_role_controller(
                        active.host.arena().actor(source).unwrap(),
                    )
                    .unwrap();
                    let role = role.inner::<RoleController>();
                    let animation = role.active_animation();
                    let mesh =
                        animation.inner::<radiance::components::mesh::AnimatedMeshComponent>();
                    if role.active_animation_name() == "z01" && !mesh.is_to_end() {
                        for _ in 0..3 {
                            driver.update(&mut state, &scenes, context.frame(), 0., TrialInput::default());
                            context.render();
                            scenes.scene().unwrap().update(10.);
                        }
                        assert!(
                            !mesh.is_to_end(),
                            "Paused trial playback advanced on the renderer clock"
                        );
                        checked_pause = true;
                    }
                }
                if driver.active.as_ref().unwrap().result.is_some() {
                    break;
                }
            }
            let active = driver.active.as_ref().unwrap();
            assert_eq!(
                active.result.as_ref().map(|result| result.0),
                Some(outcome),
                "enemy {enemy}, source {source}, attacks {attacks}, actor {:?}",
                active.host.commands().battle().actor(source)
            );
            assert!(active.host.entry_finished());
            if max_rounds == i32::MAX {
                assert!(enemy_acted);
            }
            if enemy == 706
                && !xue_trial
                && (max_rounds == i32::MAX || cast_stage == Some("after_effect"))
            {
                assert!(
                    enemy_cast,
                    "B06 never applied its actual AI-selected spell; source {source}"
                );
            }
            if max_rounds != i32::MAX {
                assert_eq!(attacks, 0);
                assert_eq!(active.host.commands().rounds(), max_rounds);
                assert!(
                    active
                        .host
                        .commands()
                        .battle()
                        .actor(enemy_slot)
                        .unwrap()
                        .vitals
                        .enabled
                );
                if cast_stage.is_some() {
                    assert!(
                        !active.host.commands().battle().timeline().paused(),
                        "{cast_stage:?}"
                    );
                    assert!(round_armed);
                    assert_eq!(
                        active
                            .host
                            .commands()
                            .battle()
                            .actor(5)
                            .unwrap()
                            .vitals
                            .current
                            .mp,
                        initial_enemy_mp
                            - if cast_stage == Some("after_effect") {
                                20
                            } else {
                                0
                            }
                    );
                    assert!(active.animated_ending);
                }
                let resources = active
                    .host
                    .commands()
                    .battle()
                    .actor(0)
                    .unwrap()
                    .vitals
                    .current;
                let poison = active
                    .host
                    .commands()
                    .battle()
                    .actor(0)
                    .unwrap()
                    .poison
                    .clone();
                let snapshot = active.result.as_ref().unwrap().1.report().clone();
                for _ in 0..360 {
                    driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default());
                    context.render();
                    scenes.scene().unwrap().update(1. / 60.);
                    assert!(
                        driver.blocked.is_none(),
                        "{cast_stage:?} {:?}",
                        driver.blocked
                    );
                }
                let ending = driver.active.as_ref().unwrap();
                assert_eq!(ending.result.as_ref().unwrap().1.report(), &snapshot);
                assert_eq!(persistent.borrow().battle_fields(), before);
                if cast_stage.is_some() {
                    assert_eq!(
                        ending
                            .host
                            .commands()
                            .battle()
                            .actor(5)
                            .unwrap()
                            .vitals
                            .current
                            .mp,
                        initial_enemy_mp - 20,
                        "{cast_stage:?}"
                    );
                }
                assert_eq!(
                    ending
                        .host
                        .commands()
                        .battle()
                        .actor(0)
                        .unwrap()
                        .vitals
                        .current,
                    resources
                );
                let late = &ending.host.commands().battle().actor(0).unwrap().poison;
                if matches!(cast_stage, Some("preparing" | "casting")) {
                    assert!(
                        !poison.active[0] && late.active[0],
                        "{cast_stage:?} {poison:?} -> {late:?}"
                    );
                    assert!(!snapshot.result_cards[0].as_ref().unwrap().conditions[0]);
                } else {
                    assert_eq!(*late, poison);
                }
            } else if outcome == BattleOutcome::Victory {
                assert!(attacks > 0);
                assert!(checked_pause);
                assert!(
                    !active
                        .host
                        .commands()
                        .battle()
                        .actor(enemy_slot)
                        .unwrap()
                        .vitals
                        .enabled
                );
            } else {
                if xue_trial {
                    assert!(attacks > 0);
                    assert!(
                        active
                            .host
                            .commands()
                            .battle()
                            .actor(enemy_slot)
                            .unwrap()
                            .vitals
                            .current
                            .hp
                            < initial_enemy_hp,
                        "Xue Jian's authored attack markers never damaged the enemy"
                    );
                } else {
                    assert_eq!(attacks, 0);
                }
                assert!(
                    !active
                        .host
                        .commands()
                        .battle()
                        .actor(0)
                        .unwrap()
                        .vitals
                        .enabled
                );
            }
            assert_eq!(
                persistent.borrow().battle_fields(),
                before,
                "settlement preceded confirmation"
            );
            let expected = driver
                .active
                .as_ref()
                .unwrap()
                .result
                .as_ref()
                .unwrap()
                .1
                .report()
                .clone();
            let automatic_defeat =
                outcome == BattleOutcome::Defeat && driver.active.as_ref().unwrap().animated_ending;
            if automatic_defeat {
                assert!(driver.active.as_ref().unwrap().result_panel.age.is_none());
            } else {
                for _ in 0..600 {
                    if driver.active.as_ref().unwrap().result_panel.interactive() {
                        break;
                    }
                    driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default());
                    context.render();
                }
                let active = driver.active.as_ref().unwrap();
                assert!(active.result_panel.interactive());
                let waiting = active.animated_ending && active.terminal.outcome().is_none();
                if restore_input {
                    context.io_mut().add_key_event(imgui::Key::Enter, true);
                } else {
                    pad.tap(GamePadEast);
                }
                driver.update(
                    &mut state, &scenes, context.frame(), 1. / 60.,
                    TrialInput::read(&pad),
                );
                pad.end_frame();
                context.render();
                if restore_input {
                    context.io_mut().add_key_event(imgui::Key::Enter, false);
                }
                if waiting && outcome == BattleOutcome::Victory {
                    assert!(
                        driver.active.is_some(),
                        "confirmation skipped the victory group"
                    );
                }
            }
            for _ in 0..3600 {
                let Some(active) = driver.active.as_ref() else {
                    break;
                };
                assert!(
                    active.animated_ending && (automatic_defeat || active.result_panel.confirmed)
                );
                assert!(active.terminal.outcome().is_none());
                assert!(state.story_battle().suspended());
                assert_eq!(persistent.borrow().battle_fields(), before);
                driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default());
                context.render();
            }
            assert!(driver.blocked.is_none(), "{:?}", driver.blocked);
            assert!(driver.active.is_none());
            let returned = outcome == BattleOutcome::Victory || !game_over;
            assert_eq!(
                std::ptr::eq(&*scenes.scene().unwrap(), &*adventure),
                returned
            );
            assert_eq!(adventure.is_active(), returned);
            assert_eq!(state.adv_input_enabled(), restore_input && returned);
            assert_eq!(state.story_battle().suspended(), !returned);
            assert_eq!(
                state.story_battle().script_result(),
                Some(outcome == BattleOutcome::Victory)
            );
            assert_eq!(
                persistent.borrow().money(),
                before.money + expected.money_gained
            );
            let settled = persistent.borrow().battle_fields();
            if matches!(cast_stage, Some("preparing" | "casting")) {
                assert_eq!(
                    persistent.borrow().stats().character(0).unwrap().poisons()[0],
                    0
                );
            }
            assert_eq!(
                driver.update(&mut state, &scenes, context.frame(), 1. / 60., TrialInput::default()),
                !returned
            );
            context.render();
            assert_eq!(persistent.borrow().battle_fields(), settled);
            if returned {
                assert!(state.take_battle_return(id).is_err());
            } else {
                assert_eq!(state.take_battle_return(id).unwrap(), None);
                assert!(driver.game_over);
            }
            assert_eq!(driver.take_return_to_title(), !returned);
            assert_eq!(state.story_battle().settings(), BattleSettings::default());
        }
        let camera = adventure.camera().transform().position();
        assert_eq!(
            (camera.x, camera.y, camera.z),
            (original_camera.x, original_camera.y, original_camera.z)
        );
        scenes.unload_all_scenes();
    }
}
