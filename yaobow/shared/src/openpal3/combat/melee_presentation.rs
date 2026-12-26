use anyhow::{Context, Result, bail};
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt},
    components::mesh::AnimatedMeshComponent,
    math::Vec3,
};

use crate::openpal3::scene::RoleController;

use super::{
    actor_animation::ActorAnimation,
    actor_tasks::{ActorTaskCallback, ActorTaskMode, ActorTaskQueue},
    battle::{AttackReport, BattleState, PhysicalActor},
    blink_travel::ActorBlinkTravel,
    commands::{ActionId, AttackMarkers, BattleCommands, CommandError},
    movement::{ActorTravel, TravelStep, apply_heading, spin_facings},
    reaction_presentation::{HitReaction, ReactionStep, idle_clip},
};

pub(super) enum Phase {
    Queued,
    PendingBlinkApproach(ActorBlinkTravel, ActorTravel),
    PendingSpinApproach(ActorTravel, Vec3),
    FaceTarget,
    FaceContact(f32),
    TurnAtContact(f32),
    BlinkApproach(ActorBlinkTravel),
    Approach(ActorTravel),
    TravelComplete,
    StartAttack,
    Attack(ActorAnimation),
    StartReturn,
    BlinkReturn(ActorBlinkTravel),
    TurnHome,
    Return(ActorTravel),
    Reaction(Option<HitReaction>, bool),
    Guard(Option<super::guard_presentation::GuardPose>),
    Casting(super::casting::CastingAnimation),
    SourceDeath,
    Done,
    Cancelled,
}

// Native 0x4fefb0 checks ownership, allocated actor tasks, then cancellation/HP.
fn return_callback_finished(owner_matches: bool, idle: bool, cancelled: bool, hp: i32) -> bool {
    !owner_matches || idle || (cancelled && hp == 0)
}

fn party_attack_clip(source: usize, weapon_subtype: u8) -> &'static str {
    if matches!((source, weapon_subtype), (2, 7) | (3, 4) | (4, 2)) {
        "z02"
    } else {
        "z01"
    }
}

pub(super) fn party_travel_sound(slot: usize) -> Option<&'static str> {
    match slot {
        0 => Some("we011"),
        1 => Some("we012"),
        3 => Some("we013"),
        4 => Some("we011b"),
        _ => None,
    }
}

pub(super) fn party_attack_sound(
    source: usize,
    weapon_subtype: u8,
    magic_sword: bool,
    frame: i32,
    markers: AttackMarkers,
) -> Option<&'static str> {
    if frame != markers.primary && frame != markers.secondary {
        return None;
    }
    match source {
        0 => Some(if magic_sword { "wd023" } else { "wd025" }),
        1 => Some("wd028"),
        2 if weapon_subtype == 7 => Some("wd030"),
        2 if frame == markers.secondary => Some("wd024"),
        3 => Some(if weapon_subtype == 4 {
            "wd027"
        } else {
            "wd026"
        }),
        4 => Some(if weapon_subtype == 2 {
            "wd025"
        } else {
            "wd029"
        }),
        _ => None,
    }
}

#[derive(Default)]
pub struct MeleeStep {
    pub hits: Vec<AttackReport>,
    pub intended_target: Option<usize>,
    pub attack_sounds: Vec<&'static str>,
    /// (effect, captured target slot), resolved at its rest X/Z and Y=0.
    pub attack_particles: Vec<(u32, usize)>,
    pub travel: Option<TravelStep>,
    pub travel_particle: Option<(u32, Vec3)>,
    pub footstep_volume: Option<f32>,
    pub stop_sound: Option<&'static str>,
    pub released_reaction: Option<usize>,
    pub(super) restored: Option<ActionId>,
    /// Source death already released the actor owner. The host still
    /// advances group 11 to state 4 before the command can be retired.
    pub(super) released_death: Option<ActionId>,
    // 0x50ea82 also promotes the bow's first, non-damaging work.
    marker_consumed: bool,
    pub reaction: Option<(usize, ReactionStep)>,
    pub finished: bool,
    pub cancelled: bool,
    pub failure: Option<String>,
}

impl MeleeStep {
    pub fn play_motion_audio(
        &self,
        state: &mut crate::openpal3::states::global_state::GlobalState,
    ) -> std::io::Result<()> {
        if let Some(travel) = self.travel {
            travel.play_audio(state)?;
        }
        if let Some(name) = self.stop_sound {
            state.stop_combat_sound(name);
        }
        for name in &self.attack_sounds {
            state.play_combat_sound(name)?;
        }
        Ok(())
    }
}

pub struct MeleePresentation {
    id: ActionId,
    source: usize,
    target: usize,
    aim_position: Option<Vec3>,
    entity: ComRc<IEntity>,
    enemy_role: Option<u32>,
    attack_clip: &'static str,
    rest: Vec3,
    rest_yaw: f32,
    playback_id: u64,
    mesh_playback_id: u64,
    // Central transitions are separate from actor-owned playback and cancellation.
    phase: Phase,
    protection_started: bool,
    managed: bool,
    death_reaction: bool,
    tasks: ActorTaskQueue<Phase>,
}

impl ActorTaskQueue<Phase> {
    /// The native queue is not re-created by a track GotoAction. It
    /// observes subsequent messages from that clip once +17c is clear.
    pub(super) fn adopt_effect_clip(&mut self) -> Result<()> {
        match self.running_mut() {
            Some(Phase::Casting(cast)) => cast.adopt_effect_clip(),
            Some(Phase::Reaction(Some(hit), _)) => hit.adopt_effect_clip(),
            Some(Phase::Attack(attack)) => attack.adopt_effect_clip(),
            Some(Phase::Guard(Some(guard))) => guard.adopt_effect_clip(),
            Some(Phase::Approach(travel) | Phase::Return(travel)) => travel.adopt_effect_clip(),
            Some(Phase::BlinkApproach(blink) | Phase::BlinkReturn(blink)) => {
                blink.adopt_effect_clip()
            }
            _ => Ok(()),
        }
    }
}

impl MeleePresentation {
    pub(super) fn adopt_action_playback(&mut self) -> Result<()> {
        self.capture_playback();
        self.tasks.adopt_effect_clip()
    }

    /// Only the post-attack ordinary party return is verified for ending overlap.
    /// No remaining attack marker may mutate an already-staged settlement.
    pub(super) fn victory_return_slot(&self, commands: &BattleCommands) -> Option<usize> {
        if self.source >= 5
            || !matches!(
                self.active_phase(),
                Phase::StartReturn | Phase::Return(_) | Phase::BlinkReturn(_) | Phase::TurnHome
            )
            || self
                .tasks
                .tasks()
                .iter()
                .any(|task| matches!(task.payload, Phase::Reaction(..)))
        {
            return None;
        }
        let actor = commands.battle().actor(self.source)?;
        let owner_matches = self.tasks.owner() == Some((self.id.task_owner(), true))
            && commands.melee_presentation_slots(self.id) == Ok((self.source, self.target))
            && self.playback_valid();
        (actor.vitals.enabled
            && actor.vitals.current.hp > 0
            && !actor.vitals.removed
            && !return_callback_finished(owner_matches, false, true, actor.vitals.current.hp))
        .then_some(self.source)
    }

    fn clips(
        source: usize,
        actor: &PhysicalActor,
    ) -> Result<(&'static str, &'static str, &'static str)> {
        Ok(match source {
            0 | 1 | 4 => (
                party_attack_clip(source, actor.weapon_subtype),
                "z03",
                "z04",
            ),
            3 if matches!(actor.weapon_subtype, 3 | 4) && !actor.unsupported_turn_effects => (
                party_attack_clip(source, actor.weapon_subtype),
                "z03",
                "z04",
            ),
            2 if actor.weapon_subtype == 5 && !actor.unsupported_turn_effects => {
                ("z01", "z04", "z04")
            }
            2 if actor.weapon_subtype == 7 && !actor.unsupported_turn_effects => {
                ("z02", "z03", "z04")
            }
            5..=10 if actor.role_id == Some(720) => ("g", "z1", "z1"),
            5..=10 if actor.role_id.is_some() => ("g", "z3", "z1"),
            _ => bail!("Unsupported melee presentation actor {source}"),
        })
    }

    pub(super) fn entry_clips(source: usize, actor: &PhysicalActor) -> Result<[&'static str; 4]> {
        let (attack, approach, retreat) = Self::clips(source, actor)?;
        Ok([attack, approach, retreat, idle_clip(source, actor)])
    }

    pub(super) fn preflight_actor(
        battle: &BattleState,
        source: usize,
        entity: &ComRc<IEntity>,
    ) -> Result<()> {
        let actor = battle.actor(source).context("Missing melee actor")?;
        let clips = Self::entry_clips(source, actor)?;
        let controller = RoleController::get_role_controller(entity.clone())
            .context("Missing melee role controller")?;
        let role = controller.inner::<RoleController>();
        if !role.is_active() || role.auto_play_idle() {
            bail!("Melee requires a battle-owned active role");
        }
        for clip in clips {
            if !role.prepare_anim(clip) {
                bail!("Missing melee animation {clip}");
            }
        }
        Ok(())
    }

    /// Contact coordinates and rest yaw come from native entry/geometry setup.
    /// Preflight all clips without changing the current actor animation.
    pub fn start(
        commands: &mut BattleCommands,
        id: ActionId,
        entity: ComRc<IEntity>,
        contact: Vec3,
        rest: Vec3,
        rest_yaw: f32,
    ) -> Result<Self> {
        Self::start_with_tasks(
            commands,
            id,
            entity,
            contact,
            rest,
            rest_yaw,
            ActorTaskQueue::default(),
        )
    }

    pub(super) fn start_with_tasks(
        commands: &mut BattleCommands,
        id: ActionId,
        entity: ComRc<IEntity>,
        contact: Vec3,
        rest: Vec3,
        rest_yaw: f32,
        tasks: ActorTaskQueue<Phase>,
    ) -> Result<Self> {
        let (source, target) = commands
            .melee_presentation_slots(id)
            .map_err(|error| anyhow::anyhow!("Invalid melee command: {error:?}"))?;
        let result = Self::prepare(
            commands, id, entity, source, target, contact, rest, rest_yaw, tasks,
        );
        if result.is_err() {
            let _ = commands.cancel(id);
        }
        result
    }

    fn prepare(
        commands: &BattleCommands,
        id: ActionId,
        entity: ComRc<IEntity>,
        source: usize,
        target: usize,
        contact: Vec3,
        rest: Vec3,
        rest_yaw: f32,
        tasks: ActorTaskQueue<Phase>,
    ) -> Result<Self> {
        let mut tasks = tasks;
        if !rest_yaw.is_finite() {
            bail!("Invalid melee rest yaw");
        }
        Self::preflight_actor(commands.battle(), source, &entity)?;
        let actor = commands.battle().actor(source).unwrap();
        let (attack_clip, _, _) = Self::clips(source, actor)?;
        if commands
            .battle()
            .actor(target)
            .is_some_and(|actor| actor.reflects_physical() || actor.counter)
        {
            HitReaction::preflight(commands.battle(), source, &entity)?;
        }
        let controller = RoleController::get_role_controller(entity.clone())
            .ok_or_else(|| anyhow::anyhow!("Missing melee role controller"))?;
        let role = controller.inner::<RoleController>();
        let aim_position = Self::aims_from_rest(source, actor).then_some(contact);
        let phase = if aim_position.is_some() {
            Phase::FaceTarget
        } else {
            Self::approach_phase(entity.clone(), source, actor.role_id, contact, rest_yaw)?
        };
        // Validate the return destination before the first movement/hit.
        if source == 2 {
            ActorBlinkTravel::new(entity.clone(), source, rest, rest_yaw)?;
        } else if actor.role_id == Some(720) {
            ActorBlinkTravel::for_enemy_720(entity.clone(), source, rest, rest_yaw)?;
        } else {
            ActorTravel::new(entity.clone(), source, actor.role_id, rest)?;
        }
        if !tasks.acquire_group(id.task_owner()) {
            bail!("Melee actor queue is already protected");
        }
        let mut presentation = Self {
            id,
            source,
            target,
            aim_position,
            entity,
            enemy_role: actor.role_id,
            attack_clip,
            rest,
            rest_yaw,
            playback_id: role.playback_id(),
            mesh_playback_id: role
                .active_animation()
                .inner::<AnimatedMeshComponent>()
                .playback_id(),
            phase,
            protection_started: false,
            managed: false,
            death_reaction: false,
            tasks,
        };
        presentation.queue_pending_phase()?;
        Ok(presentation)
    }

    pub(super) fn aims_from_rest(source: usize, actor: &PhysicalActor) -> bool {
        (source == 2 && actor.weapon_subtype == 5) || actor.role_id == Some(7366)
    }

    /// 0x50e160 and the bow's second facing at 0x50a2b0 read +19b8 on
    /// the current target, even when it moved after command submission.
    pub(super) fn aim_target(&self) -> Option<usize> {
        self.aim_position.map(|_| self.target)
    }

    pub(super) fn update_aim(&mut self, position: Vec3) {
        self.aim_position = Some(position);
    }

    fn face_target(&self) {
        if let Some(target) = self.aim_position {
            let transform = self.entity.transform();
            let mut transform = transform.borrow_mut();
            let (yaw, _) = spin_facings(transform.position(), target);
            apply_heading(&mut transform, yaw);
        }
    }

    fn approach_phase(
        entity: ComRc<IEntity>,
        source: usize,
        enemy_role: Option<u32>,
        contact: Vec3,
        rest_yaw: f32,
    ) -> Result<Phase> {
        if enemy_role == Some(720) {
            return Ok(Phase::BlinkApproach(ActorBlinkTravel::for_enemy_720(
                entity, source, contact, rest_yaw,
            )?));
        }
        let standard = ActorTravel::new(entity.clone(), source, enemy_role, contact)?;
        Ok(if source == 2 {
            Phase::PendingBlinkApproach(
                ActorBlinkTravel::new(entity, source, contact, rest_yaw)?,
                standard,
            )
        } else if source == 3 {
            Phase::PendingSpinApproach(standard, contact)
        } else {
            Phase::Approach(standard)
        })
    }

    /// After 0x4f7880 a dead actor can no longer dispatch markers.
    /// A later model may have killed this owner after its last dispatch,
    /// so its local phase alone cannot tell us whether to release it.
    pub(super) fn releasing_source_death(&mut self, commands: &BattleCommands) -> bool {
        if commands
            .battle()
            .actor(self.source)
            .is_some_and(|a| !a.vitals.enabled && !a.vitals.removed && a.vitals.current.hp == 0)
        {
            self.phase = Phase::SourceDeath;
        }
        matches!(self.phase, Phase::SourceDeath)
    }

    /// The group scan precedes every actor scan. A later HP group can
    /// insert a reaction in front of the newly allocated return tasks.
    pub(super) fn queue_pending_return(&mut self, commands: &BattleCommands) -> Result<()> {
        if matches!(self.phase, Phase::StartReturn)
            && commands.battle().actor(self.source).is_some_and(|actor| {
                actor.vitals.enabled && actor.vitals.current.hp > 0 && !actor.vitals.removed
            })
        {
            self.queue_pending_phase()?;
        }
        Ok(())
    }

    fn queue_pending_phase(&mut self) -> Result<()> {
        if !self.tasks.is_idle() || matches!(self.phase, Phase::Queued) {
            return Ok(());
        }
        // All actor callbacks of the current group stage are allocated at
        // once, but only one of them runs per 0x50b430 scan.
        let phases = match std::mem::replace(&mut self.phase, Phase::Queued) {
            Phase::PendingBlinkApproach(blink, standard) => {
                vec![Phase::BlinkApproach(blink), Phase::Approach(standard)]
            }
            Phase::PendingSpinApproach(travel, contact) => {
                let source = self.entity.transform().borrow().position();
                let (before, after) = spin_facings(source, contact);
                vec![
                    Phase::FaceContact(before),
                    Phase::Approach(travel),
                    Phase::TurnAtContact(after),
                ]
            }
            Phase::StartReturn if self.source == 2 => vec![
                Phase::BlinkReturn(ActorBlinkTravel::new(
                    self.entity.clone(),
                    self.source,
                    self.rest,
                    self.rest_yaw,
                )?),
                Phase::TurnHome,
            ],
            Phase::StartReturn if self.enemy_role == Some(720) => vec![
                Phase::BlinkReturn(ActorBlinkTravel::for_enemy_720(
                    self.entity.clone(),
                    self.source,
                    self.rest,
                    self.rest_yaw,
                )?),
                Phase::TurnHome,
            ],
            // 0x4fefb0 enqueues movement AND 0x50e0d0 in the same scan.
            // On arrival the rest-facing task still occupies the actor,
            // even for 7366 whose return movement finishes immediately.
            Phase::StartReturn => vec![
                Phase::Return(ActorTravel::new(
                    self.entity.clone(),
                    self.source,
                    self.enemy_role,
                    self.rest,
                )?),
                Phase::TurnHome,
            ],
            phase => vec![phase],
        };
        for phase in phases {
            self.tasks
                .push(self.id.task_owner(), ActorTaskMode::Append, phase)
                .map_err(|error| anyhow::anyhow!("Cannot queue melee phase: {error:?}"))?;
        }
        Ok(())
    }

    pub fn advance(
        &mut self,
        commands: &mut BattleCommands,
        delta_sec: f64,
        group_valid: bool,
        allocate_theft_notice: impl FnMut() -> bool,
    ) -> Result<MeleeStep> {
        if !delta_sec.is_finite() || delta_sec < 0. {
            bail!("Invalid melee presentation delta");
        }
        if matches!(self.phase, Phase::Done | Phase::Cancelled) {
            return Ok(MeleeStep {
                finished: true,
                cancelled: matches!(self.phase, Phase::Cancelled),
                ..Default::default()
            });
        }
        let slots = commands.melee_presentation_slots(self.id);
        if !group_valid
            || self.tasks.owner() != Some((self.id.task_owner(), true))
            || !self.playback_valid()
            || slots != Ok((self.source, self.target))
        {
            return Ok(self.cancel(commands));
        }
        if matches!(self.phase, Phase::SourceDeath) {
            if commands
                .battle()
                .actor(self.source)
                .is_none_or(|actor| actor.vitals.current.hp != 0 || actor.vitals.removed)
            {
                bail!("Invalidated source-death handoff");
            }
            // 0x5136d0 cancels group11; the next central scan runs attack,
            // return and release before damage group6 admits its unowned reaction.
            let stop_sound = self
                .tasks
                .tasks()
                .iter()
                .find_map(|task| self.phase_travel_sound(&task.payload));
            self.tasks
                .release(self.id.task_owner())
                .map_err(|error| anyhow::anyhow!("Cannot release dying melee actor: {error:?}"))?;
            // 0x4fefb0 skips the walk and releases the owner. The
            // command still passes through group states 3 and 4.
            let released_death = self.managed.then_some(self.id);
            if released_death.is_none() {
                commands.cancel(self.id).map_err(|error| {
                    anyhow::anyhow!("Cannot retire dying melee command: {error:?}")
                })?;
            }
            self.phase = Phase::Done;
            return Ok(MeleeStep {
                finished: true,
                released_reaction: self.death_reaction.then_some(self.source),
                released_death,
                stop_sound,
                ..Default::default()
            });
        }
        if !commands
            .battle()
            .actor(self.source)
            .is_some_and(|actor| actor.vitals.enabled)
        {
            return Ok(self.cancel(commands));
        }
        if commands
            .battle()
            .actor(self.source)
            .unwrap()
            .vitals
            .current
            .hp
            == 0
            && !matches!(self.active_phase(), Phase::Attack(_))
        {
            self.phase = Phase::SourceDeath;
            return Ok(MeleeStep::default());
        }
        let stop_sound = self.travel_sound();
        let mut report = MeleeStep::default();
        let result = self.advance_phase(commands, delta_sec, allocate_theft_notice, &mut report);
        let source_died = commands
            .battle()
            .actor(self.source)
            .is_some_and(|actor| actor.vitals.current.hp == 0);
        let result = if source_died && (result.is_ok() || !report.hits.is_empty()) {
            // Original 0x50e550 still dispatches same-scan attack markers after
            // source death. Preserve their hits before next-scan cancellation.
            self.phase = Phase::SourceDeath;
            Ok(())
        } else {
            result
        };
        if let Err(error) = result {
            // Preserve already-applied hit reports so the host can still
            // schedule their resource/death presentation after cancellation.
            let _ = commands.cancel(self.id);
            let _ = self.tasks.release(self.id.task_owner());
            self.phase = Phase::Cancelled;
            report.finished = true;
            report.cancelled = true;
            report.stop_sound = stop_sound;
            report.failure = Some(error.to_string());
        }
        Ok(report)
    }

    /// Native 0x50b430 invokes one actor task per update. Do not fast-forward
    /// through approach, attack, return and rest inside one frame.
    fn advance_phase(
        &mut self,
        commands: &mut BattleCommands,
        delta_sec: f64,
        mut allocate_theft_notice: impl FnMut() -> bool,
        result: &mut MeleeStep,
    ) -> Result<()> {
        self.queue_pending_phase()?;
        let pending = std::mem::replace(&mut self.phase, Phase::Queued);
        let mut tasks = std::mem::take(&mut self.tasks);
        let event = tasks.dispatch_event(|task, initialized| {
            self.phase = std::mem::replace(task, Phase::Cancelled);
            let step: Result<ActorTaskCallback> = (|| {
                if !*initialized {
                    match &mut self.phase {
                        Phase::Approach(travel) | Phase::Return(travel) => {
                            travel.reinitialize()?;
                        }
                        Phase::BlinkApproach(travel) | Phase::BlinkReturn(travel) => {
                            travel.reinitialize()?;
                        }
                        Phase::Attack(_) => self.phase = Phase::StartAttack,
                        Phase::Reaction(reaction, _) => *reaction = None,
                        _ => {}
                    }
                    *initialized = true;
                }
                self.advance_task(commands, delta_sec, &mut allocate_theft_notice, result)?;
                Ok(ActorTaskCallback {
                    finished: matches!(
                        self.phase,
                        Phase::StartAttack
                            | Phase::TravelComplete
                            | Phase::StartReturn
                            | Phase::Done
                    ) || result
                        .reaction
                        .as_ref()
                        .is_some_and(|(_, step)| step.finished),
                    promote_front: result.marker_consumed,
                    ..Default::default()
                })
            })();
            *task = std::mem::replace(&mut self.phase, Phase::Queued);
            step
        });
        self.tasks = tasks;
        self.phase = pending;
        let event = event?;
        if event.dispatched.is_some() {
            self.capture_playback();
        }
        if let Some(next) = event.completed {
            if !matches!(next, Phase::Reaction(..) | Phase::TravelComplete) {
                self.phase = next;
            }
        }
        if event
            .abandoned
            .iter()
            .any(|phase| matches!(phase, Phase::Attack(_)))
        {
            self.phase = Phase::StartReturn;
        }
        if matches!(self.phase, Phase::Done) && !self.managed {
            self.tasks
                .release(self.id.task_owner())
                .map_err(|error| anyhow::anyhow!("Cannot release melee tasks: {error:?}"))?;
        }
        Ok(())
    }

    fn advance_task(
        &mut self,
        commands: &mut BattleCommands,
        delta_sec: f64,
        mut allocate_theft_notice: impl FnMut() -> bool,
        result: &mut MeleeStep,
    ) -> Result<()> {
        let phase = std::mem::replace(&mut self.phase, Phase::Cancelled);
        let returning_blink = matches!(&phase, Phase::BlinkReturn(_));
        match phase {
            Phase::FaceTarget => {
                self.face_target();
                self.phase = Phase::StartAttack;
            }
            Phase::FaceContact(yaw) => {
                // 0x50e360 only changes the facing. It does not select a clip.
                apply_heading(&mut self.entity.transform().borrow_mut(), yaw);
                self.phase = Phase::TravelComplete;
            }
            Phase::TurnAtContact(yaw) => {
                // The appended 0x50e0d0 task restores the attack heading
                // captured before the spin, independently of the rest yaw.
                let controller = RoleController::get_role_controller(self.entity.clone()).unwrap();
                ActorAnimation::start_loop(controller, "z04")
                    .map_err(|error| anyhow::anyhow!("Cannot turn after flight: {error:?}"))?;
                apply_heading(&mut self.entity.transform().borrow_mut(), yaw);
                self.phase = Phase::StartAttack;
            }
            Phase::BlinkApproach(mut travel) | Phase::BlinkReturn(mut travel) => {
                let actor = commands.battle().actor(self.source).unwrap();
                let enabled = actor.vitals.enabled;
                let step = travel.advance(delta_sec, enabled, actor.vitals.invulnerable)?;
                if !enabled {
                    bail!("Disabled melee blink source");
                }
                self.phase =
                    if step.travel.finished && !returning_blink && self.enemy_role == Some(720) {
                        Phase::StartAttack
                    } else if step.travel.finished {
                        Phase::TravelComplete
                    } else if returning_blink {
                        Phase::BlinkReturn(travel)
                    } else {
                        Phase::BlinkApproach(travel)
                    };
                result.travel = Some(step.travel);
                result.travel_particle = step.particle;
            }
            Phase::Approach(mut travel) => {
                let enabled = commands.battle().actor(self.source).unwrap().vitals.enabled;
                let step = travel.advance(delta_sec, enabled)?;
                if !enabled {
                    bail!("Disabled melee approach source");
                }
                if step.start_animation {
                    self.capture_playback();
                }
                self.phase = if step.finished && self.source == 3 {
                    Phase::TravelComplete
                } else if step.finished {
                    Phase::StartAttack
                } else {
                    Phase::Approach(travel)
                };
                result.travel = Some(step);
            }
            Phase::StartAttack => {
                if self.source == 2 {
                    self.face_target();
                }
                let controller = RoleController::get_role_controller(self.entity.clone()).unwrap();
                let animation = ActorAnimation::start(controller, self.attack_clip)
                    .map_err(|error| anyhow::anyhow!("Cannot start melee animation: {error:?}"))?;
                result.footstep_volume = (self.source < 5).then_some(0.25);
                self.capture_playback();
                self.phase = Phase::Attack(animation);
            }
            Phase::Attack(mut animation) => {
                let step = animation
                    .poll()
                    .map_err(|error| anyhow::anyhow!("Invalidated melee animation: {error:?}"))?;
                for event in step.events {
                    if let Some(marker) = AttackMarkers::event_id(&event.name) {
                        result.marker_consumed = true;
                        let actor = commands.battle().actor(self.source).unwrap();
                        if self.source >= 5 {
                            if let Some(cue) = super::enemy_cues::enemy_melee_cue(actor, marker) {
                                result.attack_sounds.push(cue.sound);
                                if let Some(effect) = cue.effect {
                                    result.attack_particles.push((effect, self.target));
                                }
                            }
                        } else if let Some(sound) = party_attack_sound(
                            self.source,
                            actor.weapon_subtype,
                            actor.magic_sword,
                            marker,
                            AttackMarkers::NATIVE,
                        ) {
                            result.attack_sounds.push(sound);
                        }
                        let hits = commands
                            .hit_frame_with_theft_notice(
                                self.id,
                                marker,
                                &mut allocate_theft_notice,
                            )
                            .map_err(|error| {
                                anyhow::anyhow!("Melee hit callback failed: {error:?}")
                            })?;
                        if !hits.is_empty() {
                            result.intended_target = Some(self.target);
                            result.hits.extend(hits);
                        }
                    }
                }
                self.phase = if step.finished {
                    Phase::StartReturn
                } else {
                    Phase::Attack(animation)
                };
            }
            Phase::Return(mut travel) => {
                let enabled = commands.battle().actor(self.source).unwrap().vitals.enabled;
                let step = travel.advance(delta_sec, enabled)?;
                if !enabled {
                    bail!("Disabled melee return source");
                }
                self.phase = if step.finished {
                    Phase::TravelComplete
                } else {
                    Phase::Return(travel)
                };
                result.travel = Some(step);
            }
            Phase::TurnHome => {
                let controller = RoleController::get_role_controller(self.entity.clone()).unwrap();
                // 0x50e101 asks 0x4ed040 only for the party flag (+243).
                // Low HP selects z17 on the next idle scan, not on arrival.
                let clip = if self.source < 5 { "z04" } else { "z1" };
                // 0x536c50 retains the loop cursor when the request is
                // unchanged. The scythe blink already started z04.
                let role = controller.inner::<RoleController>();
                if role.active_animation_name() != clip
                    || role.repeat_mode() != crate::openpal3::scene::RoleAnimationRepeatMode::Loop
                    || super::actor_animation::BattlePlayback::requested(role).is_some()
                {
                    ActorAnimation::start_loop(controller, clip)
                        .map_err(|error| anyhow::anyhow!("Cannot restore rest pose: {error:?}"))?;
                }
                apply_heading(&mut self.entity.transform().borrow_mut(), self.rest_yaw);
                self.restore_complete(commands, result)?;
            }
            Phase::Reaction(mut reaction, dodge) => {
                let current = match &mut reaction {
                    Some(current) => current,
                    None => reaction.insert(HitReaction::start_for(
                        commands.battle(),
                        self.source,
                        self.entity.clone(),
                        dodge,
                    )?),
                };
                result.reaction =
                    Some((self.source, current.advance_task(commands.battle(), true)?));
                self.phase = Phase::Reaction(reaction, dodge);
            }
            Phase::Queued
            | Phase::StartReturn
            | Phase::PendingBlinkApproach(_, _)
            | Phase::PendingSpinApproach(_, _)
            | Phase::TravelComplete
            | Phase::SourceDeath
            | Phase::Done
            | Phase::Cancelled
            | Phase::Guard(_)
            | Phase::Casting(_) => unreachable!(),
        }
        Ok(())
    }

    pub(super) fn managed(&mut self) {
        self.managed = true;
    }

    fn restore_complete(
        &mut self,
        commands: &mut BattleCommands,
        result: &mut MeleeStep,
    ) -> Result<()> {
        if self.managed {
            result.restored = Some(self.id);
        } else {
            commands
                .complete(self.id)
                .map_err(|error| anyhow::anyhow!("Cannot finish melee command: {error:?}"))?;
        }
        self.phase = Phase::Done;
        result.finished = true;
        Ok(())
    }

    fn admit_reaction_for(&mut self, commands: &BattleCommands, dodge: bool) -> Result<()> {
        if !commands.battle().actor(self.source).is_some_and(|actor| {
            actor.vitals.enabled && actor.vitals.current.hp > 0 && !actor.vitals.removed
        }) {
            bail!("Invalidated living source reaction");
        }
        HitReaction::preflight(commands.battle(), self.source, &self.entity)?;
        self.tasks
            .inject(ActorTaskMode::Interrupt, Phase::Reaction(None, dodge))
            .map_err(|error| anyhow::anyhow!("Cannot queue source reaction: {error:?}"))?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn receive_damage(&mut self, commands: &BattleCommands) -> Result<()> {
        self.receive_reaction(commands, false)
    }

    pub(super) fn receive_reaction(
        &mut self,
        commands: &BattleCommands,
        dodge: bool,
    ) -> Result<()> {
        if self.tasks.owner() != Some((self.id.task_owner(), true))
            || commands.melee_presentation_slots(self.id) != Ok((self.source, self.target))
            || !self.playback_valid()
        {
            bail!("Invalidated incoming melee reaction");
        }
        let actor = commands.battle().actor(self.source).unwrap();
        if actor.vitals.removed {
            bail!("Removed incoming melee reaction actor");
        }
        if actor.vitals.current.hp == 0 {
            // The current attack may still dispatch a queued work marker
            // before +242 is cleared. Remember only the group 6 callback.
            self.death_reaction = true;
            return Ok(());
        }
        self.admit_reaction_for(commands, dodge)
    }

    pub(super) fn incoming_attack_mask(&self, commands: &BattleCommands) -> u16 {
        if self.source >= 5
            && matches!(
                self.active_phase(),
                Phase::Approach(_) | Phase::StartAttack | Phase::Attack(_)
            )
        {
            commands.attack_targets_for_protection(self.id)
        } else {
            0
        }
    }

    pub(super) fn try_protection(
        &mut self,
        commands: &mut BattleCommands,
        frame: &super::battle::protection::ProtectionFrame,
    ) {
        if self.source >= 5
            && !self.protection_started
            && matches!(self.active_phase(), Phase::Approach(_))
        {
            self.protection_started = commands.protection_approach(self.id, frame);
        }
    }

    fn active_phase(&self) -> &Phase {
        if matches!(self.phase, Phase::Queued) {
            self.tasks
                .tasks()
                .first()
                .map(|task| &task.payload)
                .unwrap_or(&self.phase)
        } else {
            &self.phase
        }
    }

    fn travel_sound(&self) -> Option<&'static str> {
        self.phase_travel_sound(self.active_phase())
    }

    fn phase_travel_sound(&self, phase: &Phase) -> Option<&'static str> {
        match phase {
            Phase::BlinkApproach(_) | Phase::BlinkReturn(_) => Some("we014"),
            Phase::Approach(_) | Phase::Return(_) => party_travel_sound(self.source),
            _ => None,
        }
    }

    fn capture_playback(&mut self) {
        let controller = RoleController::get_role_controller(self.entity.clone()).unwrap();
        let role = controller.inner::<RoleController>();
        self.playback_id = role.playback_id();
        self.mesh_playback_id = role
            .active_animation()
            .inner::<AnimatedMeshComponent>()
            .playback_id();
    }

    fn playback_valid(&self) -> bool {
        RoleController::get_role_controller(self.entity.clone()).is_some_and(|controller| {
            let role = controller.inner::<RoleController>();
            role.is_active()
                && role.playback_id() == self.playback_id
                && role
                    .active_animation()
                    .inner::<AnimatedMeshComponent>()
                    .playback_id()
                    == self.mesh_playback_id
        })
    }

    pub(super) fn take_tasks(&mut self) -> ActorTaskQueue<Phase> {
        std::mem::take(&mut self.tasks)
    }

    pub(super) fn actor_idle(&self) -> bool {
        self.tasks.is_idle()
    }

    pub(super) fn pending_approach(&self) -> Option<(usize, usize)> {
        (self.tasks.is_idle()
            && matches!(
                self.phase,
                Phase::Approach(_)
                    | Phase::BlinkApproach(_)
                    | Phase::PendingBlinkApproach(_, _)
                    | Phase::PendingSpinApproach(_, _)
            ))
        .then_some((self.source, self.target))
    }

    pub(super) fn contact_mask(&self, commands: &BattleCommands) -> Option<u16> {
        commands.melee_contact_mask(self.id)
    }

    pub(super) fn refresh_approach(&mut self, contact: Vec3) -> Result<()> {
        self.phase = Self::approach_phase(
            self.entity.clone(),
            self.source,
            self.enemy_role,
            contact,
            self.rest_yaw,
        )?;
        Ok(())
    }

    pub fn cancel(&mut self, commands: &mut BattleCommands) -> MeleeStep {
        if matches!(self.phase, Phase::Done) {
            return MeleeStep {
                finished: true,
                ..Default::default()
            };
        }
        let stop_sound = self.travel_sound();
        if !matches!(self.phase, Phase::Done | Phase::Cancelled) {
            match commands.cancel(self.id) {
                Ok(()) | Err(CommandError::UnknownAction) => {}
                Err(error) => log::warn!("Cannot cancel melee presentation: {error:?}"),
            }
            self.phase = Phase::Cancelled;
            let _ = self.tasks.release(self.id.task_owner());
        }
        MeleeStep {
            finished: true,
            cancelled: true,
            stop_sound,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        comdef::IRoleController,
        scene::blink_melee_fixture,
        states::stats::{Attributes, Resources},
    };

    fn spin_melee(
        entity: ComRc<IEntity>,
        subtype: u8,
        contact: Vec3,
    ) -> (BattleCommands, MeleePresentation) {
        controlled_melee(entity, 3, subtype, 1, None, contact)
    }

    fn controlled_melee(
        entity: ComRc<IEntity>,
        source: usize,
        subtype: u8,
        divisor: i32,
        role: Option<u32>,
        contact: Vec3,
    ) -> (BattleCommands, MeleePresentation) {
        controlled_melee_with_cues(
            entity,
            source,
            subtype,
            divisor,
            role,
            contact,
            Default::default(),
        )
    }

    fn controlled_melee_with_cues(
        entity: ComRc<IEntity>,
        source: usize,
        subtype: u8,
        divisor: i32,
        role: Option<u32>,
        contact: Vec3,
        cues: super::super::enemy_cues::EnemyCues,
    ) -> (BattleCommands, MeleePresentation) {
        use super::super::timeline::Opening;
        let actor = || {
            PhysicalActor::new(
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
                    ..Default::default()
                },
            )
        };
        let mut actors = std::array::from_fn(|_| None);
        let mut attacker = actor();
        attacker.weapon_subtype = subtype;
        attacker.hit_divisor = divisor;
        attacker.role_id = role;
        attacker.enemy_cues = cues;
        let (target, opening, yaw) = if source < 5 {
            (5, Opening::PartyReady, 45.)
        } else {
            (0, Opening::EnemiesReady, -135.)
        };
        actors[source] = Some(attacker);
        actors[target] = Some(actor());
        let mut commands = BattleCommands::new(BattleState::new(actors, opening, 1, 0));
        let id = commands
            .queue_attack_with_markers(source, target, AttackMarkers::NATIVE)
            .unwrap();
        commands.advance_to(0.).unwrap();
        let melee = MeleePresentation::start(
            &mut commands,
            id,
            entity,
            contact,
            Vec3::new(0., 0., 0.),
            yaw,
        )
        .unwrap();
        (commands, melee)
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from pal3_enemy_reaction.py --lzo"]
    fn native_enemy_melee_motion() {
        use crate::openpal3::{
            asset_manager::AssetManager,
            combat::setup::BattleSetup,
            scene::{alpha_test_factory, create_mv3_entity},
        };
        use std::{path::PathBuf, rc::Rc};
        let path = PathBuf::from(std::env::var_os("PAL3_ENEMY_ORACLE").unwrap());
        let read = |name: &str| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(path.join(name)).unwrap()).unwrap()
        };
        let clips = read("clips.json");
        let requests = read("reactions.json");
        let assets = Rc::new(AssetManager::new(
            alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        let mut count = 0;
        let mut total_markers = 0;
        for request in requests["attacks"].as_array().unwrap() {
            let id = request["role"].as_u64().unwrap() as u32;
            let model = &data.combat_role(id).unwrap().model;
            let cue = BattleSetup::build_enemy(&data, id).unwrap().0.enemy_cues;
            let entity = create_mv3_entity(
                assets.clone(),
                model,
                "z1",
                format!("enemy-melee-{id}"),
                true,
            )
            .unwrap();
            let controller = RoleController::get_role_controller(entity.clone()).unwrap();
            let role = controller.inner::<RoleController>();
            role.set_active(true);
            role.set_auto_play_idle(false);
            let scene = radiance::scene::CoreScene::create();
            scene.add_entity(entity.clone());
            scene.load();
            // Keep a single controlled recipient. The packet/formation suite
            // separately checks all damage rolls and masks for each weapon.
            let (mut commands, mut melee) = controlled_melee_with_cues(
                entity,
                9,
                0,
                1,
                Some(id),
                Vec3::new(-264., 0., -352.),
                cue,
            );
            let mut finished = false;
            let mut hits = 0;
            let mut sounds = vec![];
            let mut particles = vec![];
            for _ in 0..600 {
                let step = melee
                    .advance(&mut commands, 1. / 60., true, || true)
                    .unwrap();
                assert!(!step.cancelled, "{id}: {:?}", step.failure);
                scene.update(1. / 60.);
                hits += step.hits.len();
                sounds.extend(step.attack_sounds);
                particles.extend(step.attack_particles);
                if step.finished {
                    finished = true;
                    break;
                }
            }
            assert!(finished, "role {id}");
            assert_eq!(hits, 1, "role {id}");
            let markers = clips[id.to_string()]["g"]["markers"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|m| matches!(m[1].as_str(), Some("work" | "work1")))
                .count();
            total_markers += markers;
            let sound = request["sound"].as_u64().unwrap();
            let effect = request["effect"].as_u64().unwrap() as u32;
            assert_eq!(
                sounds.len(),
                if sound == 0 { 0 } else { markers },
                "role {id}"
            );
            assert!(
                sounds.iter().all(|&s| s == format!("wd{sound:03}")),
                "role {id}"
            );
            assert_eq!(
                particles,
                vec![(effect, 0); if effect == 0 { 0 } else { markers }],
                "role {id}"
            );
            assert_eq!(role.active_animation_name(), "z1", "role {id}");
            scene.unload();
            count += 1;
        }
        eprintln!("Checked {count} enemy models, {total_markers} work/work1 markers");
        assert_eq!((count, total_markers), (152, 170));
    }

    #[test]
    fn bow_updates_target_facing_twice_without_an_approach_or_an_early_hit() {
        let (entity, controller) = blink_melee_fixture();
        let (mut commands, mut melee) =
            controlled_melee(entity.clone(), 2, 5, 3, None, Vec3::new(0., 0., -100.));
        assert_eq!(melee.aim_target(), Some(5));
        assert!(matches!(melee.active_phase(), Phase::FaceTarget));
        assert_eq!(melee.tasks.tasks().len(), 1);
        let facing = || {
            let transform = entity.transform();
            let transform = transform.borrow();
            transform.matrix()[0][2]
                .atan2(transform.matrix()[2][2])
                .to_degrees()
        };
        melee.update_aim(Vec3::new(100., 0., 0.));
        let step = melee.advance(&mut commands, 0.1, true, || true).unwrap();
        assert!(step.travel.is_none() && step.hits.is_empty());
        assert!((facing() + 90.).abs() < 0.001);
        melee.update_aim(Vec3::new(-100., 0., 0.));
        let step = melee.advance(&mut commands, 0.1, true, || true).unwrap();
        assert!(step.travel.is_none() && step.hits.is_empty());
        assert!((facing() - 90.).abs() < 0.001);
        assert_eq!(
            controller.inner::<RoleController>().active_animation_name(),
            "z01"
        );
        assert_eq!(entity.transform().borrow().position().x, 0.);
        let markers = AttackMarkers::NATIVE;
        assert!(
            commands
                .hit_frame(melee.id, markers.primary)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            commands
                .hit_frame(melee.id, markers.secondary)
                .unwrap()
                .len(),
            3
        );
        melee.cancel(&mut commands);
    }

    #[test]
    #[ignore = "requires PAL3_MOTION_ORACLE from tools/pal3_party_motion.py"]
    fn pc_party_motion_long_kui_hits_and_moving_targets_match_x86() {
        use super::super::movement::reflected;
        use serde_json::Value;
        let oracle: Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_MOTION_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let vector = |v: &Value| {
            reflected(Vec3::new(
                v[0].as_f64().unwrap() as f32,
                v[1].as_f64().unwrap() as f32,
                v[2].as_f64().unwrap() as f32,
            ))
        };
        let rows = oracle["long_kui"].as_array().unwrap();
        for row in rows {
            let (entity, _) = blink_melee_fixture();
            let subtype = row["subtype"].as_u64().unwrap() as u8;
            let (mut commands, mut melee) = controlled_melee(
                entity.clone(),
                2,
                subtype,
                row["count"].as_i64().unwrap() as i32,
                None,
                vector(&row["at_face"]),
            );
            if subtype == 5 {
                assert!(matches!(melee.active_phase(), Phase::FaceTarget));
                assert_eq!(melee.attack_clip, "z01");
                for (position, expected) in [
                    (&row["at_face"], &row["face"]),
                    (&row["at_attack"], &row["attack"][0]),
                ] {
                    melee.update_aim(vector(position));
                    let step = melee.advance(&mut commands, 0., true, || true).unwrap();
                    assert!(step.travel.is_none() && step.hits.is_empty());
                    let transform = entity.transform();
                    let transform = transform.borrow();
                    let got = transform.matrix()[0][2].atan2(transform.matrix()[2][2]);
                    let yaw = expected["yaw"].as_f64().unwrap() as f32;
                    let error = (got.to_degrees() - yaw + 180.).rem_euclid(360.) - 180.;
                    assert!(error.abs() < 0.0002, "{yaw}: {error}");
                }
            } else {
                assert_eq!(melee.attack_clip, "z02");
                assert!(matches!(
                    melee.tasks.tasks()[0].payload,
                    Phase::BlinkApproach(_)
                ));
                assert!(matches!(melee.tasks.tasks()[1].payload, Phase::Approach(_)));
                assert_eq!(row["approach"]["callback"], "0x50c970");
                assert_eq!(row["follow"]["callback"], "0x50bcd0");
            }
            for frame in &row["attack"].as_array().unwrap()[1..3] {
                let marker = AttackMarkers::event_id(frame["event"].as_str().unwrap()).unwrap();
                let count = commands.hit_frame(melee.id, marker).unwrap().len();
                assert_eq!(frame["hits"], count, "{}", row["weapon"]);
                let sound = party_attack_sound(2, subtype, false, marker, AttackMarkers::NATIVE);
                let expected = match frame["audio"][0][0].as_str() {
                    Some("0x5dbf00") => Some("wd024"),
                    Some("0x5dbf08") => Some("wd030"),
                    None => None,
                    _ => unreachable!(),
                };
                assert_eq!(sound, expected);
            }
            assert_eq!(row["home"]["callback"], "0x50c970");
            melee.cancel(&mut commands);
        }
        assert_eq!(rows.len(), 40);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; controlled B20, B38, B39 and 366 bodies"]
    fn pc_party_motion_special_enemies_complete_their_own_travel_route() {
        use crate::openpal3::{
            asset_manager::AssetManager,
            scene::{alpha_test_factory, create_mv3_entity},
        };
        use std::rc::Rc;
        let assets = Rc::new(AssetManager::new(
            alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        for id in [720, 738, 739, 7366] {
            let model = &data.combat_role(id).unwrap().model;
            let entity =
                create_mv3_entity(assets.clone(), model, "z1", format!("special-{id}"), true)
                    .unwrap();
            let controller = RoleController::get_role_controller(entity.clone()).unwrap();
            let role = controller.inner::<RoleController>();
            role.set_active(true);
            role.set_auto_play_idle(false);
            let scene = radiance::scene::CoreScene::create();
            scene.add_entity(entity.clone());
            scene.load();
            let (mut commands, mut melee) = controlled_melee(
                entity.clone(),
                9,
                0,
                1,
                Some(id),
                Vec3::new(-264., 0., -352.),
            );
            HitReaction::preflight(commands.battle(), 9, &entity).unwrap();
            let first_playback = role.playback_id();
            let mut finished = false;
            let mut particles = 0;
            let mut hits = 0;
            for n in 0..600 {
                let step = melee
                    .advance(&mut commands, 1. / 60., true, || true)
                    .unwrap();
                assert!(!step.cancelled, "{id}: {:?}", step.failure);
                scene.update(1. / 60.);
                if n == 0 {
                    match id {
                        720 => {
                            assert_eq!(role.playback_id(), first_playback);
                            assert_eq!(role.active_animation_name(), "z1");
                            assert_eq!(step.travel_particle.unwrap().0, 221);
                        }
                        738 | 739 => {
                            let p = step.travel.unwrap().position;
                            assert!((p.x + 5.7).abs() < 0.0001, "{id}");
                            assert!((p.z + 7.6).abs() < 0.0001, "{id}");
                        }
                        7366 => assert!(step.travel.is_none()),
                        _ => unreachable!(),
                    }
                }
                particles += usize::from(step.travel_particle.is_some());
                hits += step.hits.len();
                if step.finished {
                    finished = true;
                    break;
                }
            }
            assert!(finished && hits > 0, "{id}: {hits}");
            assert_eq!(particles, if id == 720 { 2 } else { 0 });
            assert_eq!(role.active_animation_name(), "z1");
            let p = entity.transform().borrow().position();
            assert_eq!((p.x, p.y, p.z), (0., 0., 0.));
            scene.unload();
        }
    }

    #[test]
    fn zi_xuan_faces_before_flight_and_turns_before_attacking_even_at_zero_distance() {
        let (entity, controller) = blink_melee_fixture();
        let role = controller.inner::<RoleController>();
        let (mut commands, mut melee) = spin_melee(entity.clone(), 4, Vec3::new(0., 0., 0.));
        assert_eq!(melee.attack_clip, "z02");
        assert_eq!(melee.tasks.tasks().len(), 3);
        assert!(matches!(
            melee.tasks.tasks()[0].payload,
            Phase::FaceContact(_)
        ));
        assert!(matches!(melee.tasks.tasks()[1].payload, Phase::Approach(_)));
        assert!(matches!(
            melee.tasks.tasks()[2].payload,
            Phase::TurnAtContact(_)
        ));
        let facing = || {
            let transform = entity.transform();
            let transform = transform.borrow();
            transform.matrix()[0][2]
                .atan2(transform.matrix()[2][2])
                .to_degrees()
        };
        let first = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(first.travel.is_none() && first.hits.is_empty());
        assert!((facing() - 90.).abs() < 0.001);
        assert!(matches!(melee.active_phase(), Phase::Approach(_)));
        let second = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(second.travel.unwrap().finished);
        assert!(second.travel.unwrap().start_sound.is_none());
        assert!(matches!(melee.active_phase(), Phase::TurnAtContact(_)));
        let turn = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(turn.travel.is_none() && turn.hits.is_empty());
        assert!(facing().abs() < 0.001);
        assert_eq!(role.active_animation_name(), "z04");
        assert!(matches!(melee.active_phase(), Phase::StartAttack));
        assert!(
            melee
                .advance(&mut commands, 0., true, || true)
                .unwrap()
                .hits
                .is_empty()
        );
        assert_eq!(role.active_animation_name(), "z02");
        assert!(melee.cancel(&mut commands).cancelled);
    }

    #[test]
    fn zi_xuan_lost_group_stops_the_spin_and_never_enqueues_the_attack() {
        let (entity, _) = blink_melee_fixture();
        let (mut commands, mut melee) = spin_melee(entity, 3, Vec3::new(80., 0., -120.));
        assert_eq!(melee.attack_clip, "z01");
        melee.advance(&mut commands, 0., true, || true).unwrap();
        let movement = melee.advance(&mut commands, 0.25, true, || true).unwrap();
        assert_eq!(movement.travel.unwrap().start_sound.unwrap().name, "we013");
        assert_eq!(movement.travel.unwrap().footstep_volume, Some(0.4));
        let abort = melee.advance(&mut commands, 0.25, false, || true).unwrap();
        assert!(abort.finished && abort.cancelled && abort.hits.is_empty());
        assert_eq!(abort.stop_sound, Some("we013"));
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
    }

    #[test]
    #[ignore = "requires PAL3_MOTION_ORACLE from tools/pal3_party_motion.py"]
    fn pc_party_motion_spin_routes_match_x86() {
        use super::super::movement::{attack_contact_point, reflected};
        use serde_json::Value;
        let oracle: Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_MOTION_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let rows = oracle["physical"].as_array().unwrap();
        let vector = |v: &Value| {
            reflected(Vec3::new(
                v[0].as_f64().unwrap() as f32,
                v[1].as_f64().unwrap() as f32,
                v[2].as_f64().unwrap() as f32,
            ))
        };
        for row in rows {
            assert_eq!(row["approach"]["callback"], "0x50d440");
            if row["mode"] == "disabled" {
                continue;
            }
            let start = Vec3::new(0., 0., 0.);
            let contact =
                attack_contact_point(start, vector(&row["target"]), 25., 35., false).unwrap();
            let expected = vector(&row["approach"]["destination"]);
            let (before, after) = spin_facings(start, contact);
            for (got, value) in [
                (contact.x, expected.x),
                (contact.y, expected.y),
                (contact.z, expected.z),
                (before, row["face"]["yaw"].as_f64().unwrap() as f32),
                (after, row["arrive"]["yaw"].as_f64().unwrap() as f32),
            ] {
                assert!(
                    (got - value).abs() < 0.0002,
                    "{got} != {value} in {}",
                    row["mode"]
                );
            }
            assert_eq!(row["home"]["callback"], "0x50d440");
            let subtype = row["subtype"].as_u64().unwrap() as u8;
            let clip = party_attack_clip(3, subtype);
            assert_eq!(
                row["attack"][0]["motion"],
                if clip == "z01" { 29 } else { 30 }
            );
            for frame in &row["attack"].as_array().unwrap()[1..3] {
                assert_eq!(frame["hits"], 1);
                let marker = AttackMarkers::event_id(frame["event"].as_str().unwrap()).unwrap();
                let sound = party_attack_sound(3, subtype, false, marker, AttackMarkers::NATIVE);
                let expected = match frame["audio"][0][0].as_str().unwrap() {
                    "0x5dbef0" => Some("wd026"),
                    "0x5dbef8" => Some("wd027"),
                    _ => panic!("Unknown slot 3 attack cue"),
                };
                assert_eq!(sound, expected);
            }
        }
        assert_eq!(rows.len(), 28);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; controlled CPU geometry and animation clock"]
    fn pc_party_motion_long_kui_and_zi_xuan_weapons_complete_a_physical_attack() {
        use crate::openpal3::{
            asset_manager::AssetManager,
            scene::{alpha_test_factory, create_mv3_entity},
        };
        use mini_fs::StoreExt;
        use std::rc::Rc;
        let assets = Rc::new(AssetManager::new(
            alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        for id in (82101..=82119).chain(82301..=82316) {
            let source = if id < 82300 { 2 } else { 3 };
            let model = super::super::arena::party_battle_model(source).unwrap();
            let weapon = data.item(id).unwrap();
            let expected_clip = party_attack_clip(source, weapon.subtype);
            let bow = weapon.subtype == 5;
            let clip = fileformats::mv3::read_mv3(
                &mut assets
                    .vfs()
                    .open(assets.mv3_path(model, expected_clip))
                    .unwrap(),
            )
            .unwrap();
            let markers = clip
                .action_desc
                .iter()
                .filter_map(|event| AttackMarkers::event_id(&event.name.as_str().unwrap()))
                .filter(|&marker| !bow || marker == AttackMarkers::NATIVE.secondary)
                .count();
            assert!(markers > 0);
            let entity = create_mv3_entity(
                assets.clone(),
                model,
                "z04",
                format!("party-weapon-{id}"),
                true,
            )
            .unwrap();
            let controller = RoleController::get_role_controller(entity.clone()).unwrap();
            let role = controller.inner::<RoleController>();
            role.set_active(true);
            role.set_auto_play_idle(false);
            let scene = radiance::scene::CoreScene::create();
            scene.add_entity(entity.clone());
            super::super::weapons::attach(&assets, &scene, source, entity.clone(), weapon).unwrap();
            scene.load();
            let weapons: Vec<_> = entity
                .children()
                .into_iter()
                .filter(|node| node.name().starts_with("battle-weapon-"))
                .collect();
            assert_eq!(weapons.len(), 2);
            let contact = Vec3::new(-264., 0., -352.);
            let divisor = weapon.hit_divisor.max(1);
            let (mut commands, mut melee) = controlled_melee(
                entity.clone(),
                source,
                weapon.subtype,
                divisor,
                None,
                contact,
            );
            HitReaction::preflight(commands.battle(), source, &entity).unwrap();
            assert_eq!(melee.attack_clip, expected_clip);
            let mut hit_count = 0;
            let mut cues = vec![];
            let mut starts = 0;
            let mut stops = 0;
            let mut moving = 0;
            let mut done = false;
            let mut particles = 0;
            let travel_sound = if source == 3 { "we013" } else { "we014" };
            for _ in 0..600 {
                let step = melee
                    .advance(&mut commands, 1. / 60., true, || true)
                    .unwrap();
                assert!(!step.cancelled, "{id}: {:?}", step.failure);
                scene.update(1. / 60.);
                assert!(weapons[0].visible());
                assert_eq!(weapons[1].visible(), source == 3);
                particles += usize::from(step.travel_particle.is_some());
                if let Some(travel) = step.travel {
                    if let Some(sound) = travel.start_sound {
                        assert_eq!(sound.name, travel_sound);
                        assert_eq!(
                            travel.footstep_volume,
                            Some(if source == 3 { 0.4 } else { 0.01 })
                        );
                        starts += 1;
                    }
                    stops += usize::from(travel.stop_sound == Some(travel_sound));
                    if (-263.99..-0.01).contains(&travel.position.x) {
                        moving += 1;
                    }
                }
                hit_count += step.hits.len();
                cues.extend(step.attack_sounds);
                if step.finished {
                    done = true;
                    break;
                }
            }
            assert!(done, "{id}");
            assert_eq!(moving > 0, source == 3);
            assert_eq!(particles, if weapon.subtype == 7 { 2 } else { 0 });
            assert_eq!((starts, stops), if bow { (0, 0) } else { (2, 2) });
            assert_eq!(hit_count, markers * divisor as usize, "{id}");
            let sound = match weapon.subtype {
                3 => "wd026",
                4 => "wd027",
                5 => "wd024",
                7 => "wd030",
                _ => unreachable!(),
            };
            assert_eq!(cues, vec![sound; markers]);
            assert!(commands.battle().actor(5).unwrap().vitals.current.hp < 10000);
            assert_eq!(melee.tasks.owner(), None);
            assert_eq!(role.active_animation_name(), "z04");
            let position = entity.transform().borrow().position();
            assert_eq!((position.x, position.y, position.z), (0., 0., 0.));
            scene.unload();
        }
    }

    fn blink_melee(
        source: usize,
        invulnerable: bool,
    ) -> (
        BattleCommands,
        MeleePresentation,
        ComRc<IEntity>,
        ComRc<IRoleController>,
    ) {
        let (entity, controller) = blink_melee_fixture();
        blink_melee_on_entity(source, invulnerable, entity, controller)
    }

    fn blink_melee_on_entity(
        source: usize,
        invulnerable: bool,
        entity: ComRc<IEntity>,
        controller: ComRc<IRoleController>,
    ) -> (
        BattleCommands,
        MeleePresentation,
        ComRc<IEntity>,
        ComRc<IRoleController>,
    ) {
        let actor = || {
            PhysicalActor::new(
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
                    ..Default::default()
                },
            )
        };
        let mut actors = std::array::from_fn(|_| None);
        let mut attacker = actor();
        attacker.weapon_subtype = 7;
        attacker.hit_divisor = 2;
        attacker.normal_attack = 924;
        attacker.vitals.invulnerable = invulnerable;
        actors[source] = Some(attacker);
        actors[5] = Some(actor());
        let mut commands = BattleCommands::new(BattleState::new(
            actors,
            super::super::timeline::Opening::PartyReady,
            1,
            0,
        ));
        let id = commands
            .queue_attack_with_markers(source, 5, AttackMarkers::NATIVE)
            .unwrap();
        commands.advance_to(0.).unwrap();
        let melee = MeleePresentation::prepare(
            &commands,
            id,
            entity.clone(),
            source,
            5,
            Vec3::new(100., 0., 0.),
            Vec3::new(0., 0., 0.),
            37.,
            ActorTaskQueue::default(),
        )
        .unwrap();
        (commands, melee, entity, controller)
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; controlled alpha backend, not native GPU"]
    fn shipped_long_kui_body_and_weapons_complete_scythe_blink_attack_and_return() {
        use std::rc::Rc;

        use mini_fs::StoreExt;

        use crate::openpal3::{
            asset_manager::AssetManager,
            scene::{alpha_test_factory, create_mv3_entity},
        };
        let assets = Rc::new(AssetManager::new(
            alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let model = super::super::arena::party_battle_model(2).unwrap();
        let clip = fileformats::mv3::read_mv3(
            &mut assets.vfs().open(assets.mv3_path(model, "z02")).unwrap(),
        )
        .unwrap();
        let markers: Vec<_> = clip
            .action_desc
            .iter()
            .filter_map(|event| {
                let name = event.name.as_str().unwrap();
                AttackMarkers::event_id(&name).map(|_| name)
            })
            .collect();
        let entity =
            create_mv3_entity(assets.clone(), model, "z04", "long-kui-body".into(), true).unwrap();
        let controller = RoleController::get_role_controller(entity.clone()).unwrap();
        let role = controller.inner::<RoleController>();
        role.set_active(true);
        role.set_auto_play_idle(false);
        let scene = radiance::scene::CoreScene::create();
        scene.add_entity(entity.clone());
        super::super::weapons::attach(
            &assets,
            &scene,
            2,
            entity.clone(),
            assets.stats_data().item(82111).unwrap(),
        )
        .unwrap();
        scene.load();
        let weapons: Vec<_> = entity
            .children()
            .into_iter()
            .filter(|node| node.name().starts_with("battle-weapon-"))
            .collect();
        assert_eq!(weapons.len(), 2);
        let (mut commands, mut melee, _, _) =
            blink_melee_on_entity(2, false, entity.clone(), controller.clone());
        MeleePresentation::preflight_actor(commands.battle(), 2, &entity).unwrap();
        let mut particles = 0;
        let mut hits = 0;
        let mut sounds = vec![];
        let mut finished = false;
        for _ in 0..1200 {
            let step = melee
                .advance(&mut commands, 1. / 60., true, || true)
                .unwrap();
            scene.update(1. / 60.);
            assert!(!step.cancelled, "{:?}", step.failure);
            assert!(weapons[0].visible());
            assert!(!weapons[1].visible());
            assert_eq!(
                weapons[0].transform().borrow().matrix().floats(),
                role.attachment_transform("tag_weapon1").unwrap().floats(),
            );
            particles += usize::from(step.travel_particle.is_some());
            hits += step.hits.len();
            sounds.extend(step.attack_sounds);
            if step.finished {
                finished = true;
                break;
            }
        }
        assert!(finished);
        assert_eq!(particles, 2);
        assert_eq!(hits, markers.len() * 2, "{markers:?}");
        assert_eq!(hits, 2);
        assert_eq!(sounds, ["wd030"]);
        assert!(commands.battle().actor(5).unwrap().vitals.current.hp < 10000);
        assert_eq!(melee.tasks.owner(), None);
        assert!(commands.melee_presentation_slots(melee.id).is_err());
        assert_eq!(role.active_animation_name(), "z04");
        assert_eq!(role.model_alpha(), None);
        let position = entity.transform().borrow().position();
        assert_eq!((position.x, position.y, position.z), (0., 0., 0.));
        scene.unload();
    }

    #[test]
    fn blink_melee_dispatches_followup_and_rest_on_separate_scans_and_hits_only_at_markers() {
        let (mut commands, mut melee, entity, controller) = blink_melee(2, false);
        let role = controller.inner::<RoleController>();
        MeleePresentation::preflight_actor(commands.battle(), 2, &entity).unwrap();
        assert_eq!(melee.tasks.tasks().len(), 2);
        assert!(matches!(
            melee.tasks.tasks()[0].payload,
            Phase::BlinkApproach(_)
        ));
        assert!(matches!(melee.tasks.tasks()[1].payload, Phase::Approach(_)));
        assert!(
            melee
                .tasks
                .tasks()
                .iter()
                .all(|task| { task.mode == ActorTaskMode::Append && !task.initialized })
        );
        let mut particles = 0;
        for frame in 0..20 {
            let step = melee.advance(&mut commands, 0.2, true, || true).unwrap();
            assert!(!step.cancelled, "{:?}", step.failure);
            assert!(step.hits.is_empty());
            assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
            particles += usize::from(step.travel_particle.is_some());
            if frame == 0 {
                let (effect, position) = step.travel_particle.unwrap();
                assert_eq!(effect, 221);
                assert_eq!((position.x, position.y, position.z), (0., -20., 0.));
                assert_eq!(step.travel.unwrap().start_sound.unwrap().name, "we014");
            }
            if step.travel.unwrap().finished {
                break;
            }
        }
        assert_eq!(particles, 1);
        assert_eq!(entity.transform().borrow().position().x, 100.);
        assert_eq!(role.model_alpha(), None);
        assert_eq!(melee.tasks.tasks().len(), 1);
        assert!(matches!(melee.tasks.tasks()[0].payload, Phase::Approach(_)));
        assert!(!melee.tasks.tasks()[0].initialized);
        let followup = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(followup.travel.unwrap().finished);
        assert!(!followup.travel.unwrap().start_animation);
        assert_eq!(role.active_animation_name(), "z04");
        assert!(matches!(melee.phase, Phase::StartAttack));
        let attack = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(attack.hits.is_empty());
        assert_eq!(role.active_animation_name(), "z02");
        entity.update(0.1);
        let hit = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert_eq!(hit.hits.len(), 4);
        assert_eq!(hit.attack_sounds, ["wd030", "wd030"]);
        assert!(commands.battle().actor(5).unwrap().vitals.current.hp < 10000);
        assert!(
            melee
                .advance(&mut commands, 0., true, || true)
                .unwrap()
                .hits
                .is_empty()
        );
        entity.update(0.1);
        let over = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(over.hits.is_empty() && !over.finished);
        assert!(matches!(melee.phase, Phase::StartReturn));
        for _ in 0..20 {
            assert_eq!(melee.victory_return_slot(&commands), Some(2));
            let step = melee.advance(&mut commands, 0.2, true, || true).unwrap();
            assert!(!step.cancelled, "{:?}", step.failure);
            assert!(step.hits.is_empty() && !step.finished);
            particles += usize::from(step.travel_particle.is_some());
            if step.travel.unwrap().finished {
                break;
            }
            assert!(matches!(
                melee.tasks.tasks()[0].payload,
                Phase::BlinkReturn(_)
            ));
            assert!(matches!(melee.tasks.tasks()[1].payload, Phase::TurnHome));
            assert!(!melee.tasks.tasks()[1].initialized);
        }
        assert_eq!(particles, 2);
        assert_eq!(entity.transform().borrow().position().x, 0.);
        assert_eq!(melee.tasks.tasks().len(), 1);
        assert!(matches!(melee.tasks.tasks()[0].payload, Phase::TurnHome));
        assert!(commands.melee_presentation_slots(melee.id).is_ok());
        let rest = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(rest.finished && !rest.cancelled);
        assert!(rest.travel.is_none() && rest.hits.is_empty());
        assert_eq!(melee.tasks.owner(), None);
        assert!(commands.melee_presentation_slots(melee.id).is_err());
        assert_eq!(role.active_animation_name(), "z04");
        assert_eq!(role.model_alpha(), None);
        let transform = entity.transform();
        let transform = transform.borrow();
        let yaw = transform.matrix()[0][2]
            .atan2(transform.matrix()[2][2])
            .to_degrees();
        assert!((yaw - 37.).abs() < 0.0001);
        drop(transform);
        entity.unload();
    }

    #[test]
    fn blink_melee_reaction_reinitializes_only_the_blink_and_cancellation_does_not_reset_alpha() {
        let (mut commands, mut melee, entity, controller) = blink_melee(2, false);
        let role = controller.inner::<RoleController>();
        melee.advance(&mut commands, 0.2, true, || true).unwrap();
        assert_eq!(role.model_alpha(), Some(0.5));
        melee.receive_damage(&commands).unwrap();
        assert_eq!(melee.tasks.tasks().len(), 3);
        assert!(!melee.tasks.tasks()[1].initialized);
        let reaction = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert_eq!(reaction.reaction.unwrap().1.sound, Some("we017"));
        assert_eq!(role.model_alpha(), Some(0.5));
        entity.update(0.1);
        entity.update(0.1);
        let over = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(over.reaction.unwrap().1.finished);
        assert_eq!(melee.tasks.tasks().len(), 2);
        assert!(matches!(
            melee.tasks.tasks()[0].payload,
            Phase::BlinkApproach(_)
        ));
        assert!(matches!(melee.tasks.tasks()[1].payload, Phase::Approach(_)));
        let resumed = melee.advance(&mut commands, 0.1, true, || true).unwrap();
        assert_eq!(resumed.travel.unwrap().start_sound.unwrap().name, "we014");
        assert_eq!(role.model_alpha(), Some(0.25));
        assert_eq!(entity.transform().borrow().position().x, 0.);
        assert!(!melee.tasks.tasks()[1].initialized);
        let cancelled = melee.cancel(&mut commands);
        assert!(cancelled.finished && cancelled.cancelled);
        assert_eq!(cancelled.stop_sound, Some("we014"));
        assert_eq!(role.model_alpha(), Some(0.25));
        assert_eq!(melee.tasks.owner(), None);
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
        entity.unload();
    }

    #[test]
    fn blink_melee_waits_for_unowned_reaction_and_refreshes_both_approach_tasks() {
        let (mut commands, mut melee, entity, _) = blink_melee(2, false);
        melee.tasks.release(melee.id.task_owner()).unwrap();
        melee
            .tasks
            .inject(ActorTaskMode::Interrupt, Phase::Reaction(None, false))
            .unwrap();
        assert!(melee.tasks.acquire_group(melee.id.task_owner()));
        melee.refresh_approach(Vec3::new(150., 0., 0.)).unwrap();
        melee.queue_pending_phase().unwrap();
        assert_eq!(melee.tasks.tasks().len(), 1);
        assert!(melee.pending_approach().is_none());
        melee.advance(&mut commands, 0., true, || true).unwrap();
        entity.update(0.1);
        entity.update(0.1);
        melee.advance(&mut commands, 0., true, || true).unwrap();
        assert_eq!(melee.pending_approach(), Some((2, 5)));
        melee.refresh_approach(Vec3::new(200., 0., 0.)).unwrap();
        for _ in 0..20 {
            let step = melee.advance(&mut commands, 0.2, true, || true).unwrap();
            assert!(!step.cancelled, "{:?}", step.failure);
            if step.travel.unwrap().finished {
                break;
            }
        }
        assert_eq!(entity.transform().borrow().position().x, 200.);
        assert_eq!(melee.tasks.tasks().len(), 1);
        let standard = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(standard.travel.unwrap().finished && !standard.travel.unwrap().start_animation);
        assert_eq!(entity.transform().borrow().position().x, 200.);
        melee.cancel(&mut commands);
        entity.unload();
    }

    #[test]
    #[ignore = "requires PAL3_BLINK_QUEUE_ORACLE from the original executable"]
    fn blink_composite_queues_match_original_callbacks() {
        let oracle: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_BLINK_QUEUE_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        for case in oracle["cases"].as_array().unwrap().iter().filter(|case| {
            case["subtype"] == 7
                && case["owner_matches"] == true
                && case["busy"] == false
                && (case["source"] == 2 || case["group_callback"] == 0x4FE660u32)
        }) {
            let source = case["source"].as_u64().unwrap() as usize;
            let (mut commands, mut melee, entity, _) = blink_melee(source, false);
            if case["group_callback"] == 0x4FEFB0u32 {
                melee.tasks.clear(melee.id.task_owner()).unwrap();
                melee.phase = Phase::StartReturn;
                melee.queue_pending_phase().unwrap();
            }
            let actual: Vec<_> = melee
                .tasks
                .tasks()
                .iter()
                .map(|task| {
                    assert_eq!(task.mode, ActorTaskMode::Append);
                    assert!(!task.initialized);
                    match task.payload {
                        Phase::BlinkApproach(_) | Phase::BlinkReturn(_) => 0x50C970,
                        Phase::Approach(_) | Phase::Return(_) => 0x50BCD0,
                        Phase::TurnHome => 0x50E0D0,
                        _ => unreachable!(),
                    }
                })
                .collect();
            let expected: Vec<_> = case["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|task| task["callback"].as_u64().unwrap() as u32)
                .collect();
            assert_eq!(actual, expected, "{case}");
            melee.cancel(&mut commands);
            entity.unload();
        }
    }

    #[test]
    fn blink_melee_uses_condition23_alpha_cap_through_standard_followup_and_attack() {
        let (mut commands, mut melee, entity, controller) = blink_melee(2, true);
        let role = controller.inner::<RoleController>();
        assert!(role.set_model_alpha(Some(0.44)));
        for _ in 0..20 {
            let step = melee.advance(&mut commands, 0.2, true, || true).unwrap();
            assert!(!step.cancelled, "{:?}", step.failure);
            if step.travel.unwrap().finished {
                break;
            }
        }
        assert_eq!(entity.transform().borrow().position().x, 100.);
        assert_eq!(role.model_alpha(), Some(0.44));
        let followup = melee.advance(&mut commands, 0., true, || true).unwrap();
        assert!(followup.travel.unwrap().finished);
        assert_eq!(role.model_alpha(), Some(0.44));
        melee.advance(&mut commands, 0., true, || true).unwrap();
        assert_eq!(role.active_animation_name(), "z02");
        assert_eq!(role.model_alpha(), Some(0.44));
        melee.cancel(&mut commands);
        assert_eq!(role.model_alpha(), Some(0.44));
        entity.unload();
    }

    #[test]
    fn attack_cues_follow_weapon_and_markers_without_changing_party_admission() {
        let markers = AttackMarkers::NATIVE;
        assert_eq!(party_attack_clip(2, 7), "z02");
        assert_eq!(party_attack_clip(2, 5), "z01");
        assert_eq!(
            party_attack_sound(2, 5, false, markers.primary, markers),
            None
        );
        assert_eq!(
            party_attack_sound(2, 5, false, markers.secondary, markers),
            Some("wd024"),
        );
        assert_eq!(
            party_attack_sound(2, 7, false, markers.primary, markers),
            Some("wd030"),
        );
        assert_eq!(
            party_attack_sound(0, 0, true, markers.primary, markers),
            Some("wd023"),
        );
        assert_eq!(party_attack_sound(1, 0, false, 0, markers), None);
        let actor = PhysicalActor::new(1, Default::default(), Default::default());
        assert!(MeleePresentation::clips(2, &actor).is_err());
        assert!(MeleePresentation::clips(3, &actor).is_err());
    }

    #[test]
    #[ignore = "requires PAL3_ATTACK_PRESENTATION_ORACLE from the original executable"]
    fn attack_cues_match_original_initialization_and_marker_callbacks() {
        let oracle: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_ATTACK_PRESENTATION_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        for case in oracle["cases"].as_array().unwrap() {
            let source = case["source"].as_u64().unwrap() as usize;
            let subtype = case["subtype"].as_u64().unwrap() as u8;
            let magic_sword = case["magic_sword"].as_bool().unwrap();
            let markers = AttackMarkers {
                primary: case["markers"][0].as_i64().unwrap() as i32,
                secondary: case["markers"][1].as_i64().unwrap() as i32,
            };
            let native_animation = case["initialization"]
                .as_array()
                .unwrap()
                .iter()
                .find(|event| event[0] == "animation")
                .unwrap()[1]
                .as_u64()
                .unwrap();
            assert_eq!(
                party_attack_clip(source, subtype),
                if native_animation == 30 {
                    "z02"
                } else {
                    assert_eq!(native_animation, 29, "{case}");
                    "z01"
                },
                "{case}",
            );
            for step in case["steps"].as_array().unwrap() {
                let frame = step["frame"].as_i64().unwrap() as i32;
                let expected: Vec<_> =
                    party_attack_sound(source, subtype, magic_sword, frame, markers)
                        .into_iter()
                        .map(|name| serde_json::json!(["play", name, 1]))
                        .collect();
                assert_eq!(
                    serde_json::json!(expected),
                    step["events"],
                    "{case}\n{step}",
                );
            }
        }
    }

    #[test]
    #[ignore = "requires PAL3_MELEE_CANCEL_ORACLE from the original executable"]
    fn return_cancellation_gates_match_original_callbacks() {
        let oracle: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_MELEE_CANCEL_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        for gate in oracle["gates"].as_array().unwrap() {
            assert_eq!(
                return_callback_finished(
                    gate["owner_matches"].as_bool().unwrap(),
                    gate["idle_after"].as_bool().unwrap(),
                    gate["cancelled"].as_bool().unwrap(),
                    gate["hp"].as_i64().unwrap() as i32,
                ),
                gate["finished"].as_bool().unwrap(),
                "{gate}",
            );
        }
    }
}
