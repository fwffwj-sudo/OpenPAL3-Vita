#[path = "skill_motion.rs"]
pub(super) mod skill_motion;
use anyhow::{Context, Result, bail};
use crosscom::ComRc;
use fileformats::pal3::effect_link::{EffectLinks, EffectStage};
use radiance::{
    comdef::{IEntity, IEntityExt},
    components::mesh::AnimatedMeshComponent,
};
use skill_motion::SkillMotion;

use crate::openpal3::{
    asset_manager::AssetManager,
    loaders::stats::StatsData,
    scene::{RoleAnimationRepeatMode, RoleController},
};

use super::{
    actor_tasks::{ActorTaskCallback, ActorTaskMode, ActorTaskQueue},
    arena::{BattleArena, rest_yaw},
    cast_effects::{CastEffects, CastVisuals},
    casting::{CastingAnimation, SpellAnimationSignals, SpellPresentationPlan},
    commands::{ActionId, BattleCommands, CastKind, CastingReport},
    ending_group::EndingGroup,
    melee_presentation::Phase,
    movement::apply_heading,
    pearl_movie::PearlEffects,
    reaction_presentation::{HitReaction, ReactionStep, idle_clip},
    timeline::ACTOR_SLOTS,
};

#[derive(Default)]
pub struct CastingStep {
    pub spell_id: u32,
    pub status_targets: Option<super::magic::SpellTargets>,
    pub attack_item: bool,
    pub animation_started: bool,
    pub travel: Option<super::movement::TravelStep>,
    pub travel_particle: Option<(u32, radiance::math::Vec3)>,
    pub visuals: Vec<EffectStage>,
    pub callback: Option<CastingReport>,
    pub reaction: Option<ReactionStep>,
    pub finished: bool,
}

/// Trial driver for spells, skills and thrown items. Uses authored timing
/// without the full tint, visual effects or audio.
pub(super) struct CastingPresentation {
    id: ActionId,
    source: usize,
    spell_id: u32,
    kind: CastKind,
    visuals: CastVisuals,
    motion: Option<SkillMotion>,
    resume_motion: bool,
    pearl_group: Option<u32>,
    role_id: Option<u32>,
    entity: ComRc<IEntity>,
    playback: (u64, u64),
    tasks: ActorTaskQueue<Phase>,
    group: EndingGroup,
    plan: SpellPresentationPlan,
    acquired: bool,
    released: bool,
    reset: [bool; 2],
    death_reaction: bool,
    ending_cancelled: bool,
    name_visible: bool,
}

impl CastingPresentation {
    pub(super) fn new(
        commands: &mut BattleCommands,
        id: ActionId,
        entity: ComRc<IEntity>,
        tasks: ActorTaskQueue<Phase>,
        now: f32,
        links: &EffectLinks,
        data: &StatsData,
    ) -> Result<Self> {
        let (source, spell_id) = commands
            .spell_action(id)
            .map_err(|error| anyhow::anyhow!("Missing casting command: {error:?}"))?;
        let playback = Self::playback(&entity)?;
        // Original 0x514ae0: acquire, name, tint, idle, timed spell, idle, release.
        // Zero delays overlap, but activate strictly after predecessor activation.
        let kind = commands.cast_kind(id).context("Missing casting kind")?;
        let delays: &[f32] = match kind {
            CastKind::Item => &[-1., -1., 0., -1., -1.], // 0x514fe0
            CastKind::Sword => &[-1., -1., 0., -1., -1., -1.], // 0x514610
            CastKind::Skill => &[-1., -1., 0.05, -1., -1., -1.], // 0x514d60
            CastKind::Combined => &[
                -1., -1., -1., -1., -1., -1., 0., -1., -1., -1., -1., -1., -1.,
            ], // 0x514220
            CastKind::Magic => &[-1., -1., 0., 0., -1., -1., -1.],
        };
        let group = EndingGroup::new(now, delays)?;
        let plan = commands
            .start_authored_spell_presentation(id, links, data)
            .map_err(|error| anyhow::anyhow!("Cannot start authored casting: {error:?}"))?;
        Ok(Self {
            id,
            source,
            spell_id,
            kind,
            visuals: CastVisuals::default(),
            motion: None,
            resume_motion: false,
            pearl_group: None,
            role_id: commands.battle().actor(source).unwrap().role_id,
            entity,
            playback,
            tasks,
            group,
            plan,
            acquired: false,
            released: false,
            reset: [false; 2],
            death_reaction: false,
            ending_cancelled: false,
            name_visible: false,
        })
    }

    fn playback(entity: &ComRc<IEntity>) -> Result<(u64, u64)> {
        let controller = RoleController::get_role_controller(entity.clone())
            .context("Missing casting controller")?;
        let role = controller.inner::<RoleController>();
        if !role.is_active() || role.auto_play_idle() {
            bail!("Invalidated casting role");
        }
        Ok((
            role.playback_id(),
            role.active_animation()
                .inner::<AnimatedMeshComponent>()
                .playback_id(),
        ))
    }

    fn validate(&self, commands: &BattleCommands) -> Result<()> {
        let actor = commands
            .battle()
            .actor(self.source)
            .context("Missing caster")?;
        if actor.role_id != self.role_id
            || actor.vitals.removed
            || commands.spell_action(self.id) != Ok((self.source, self.spell_id))
            || Self::playback(&self.entity)? != self.playback
            || (self.acquired
                && self.tasks.owner() != (!self.released).then_some((self.id.task_owner(), true)))
        {
            bail!("Invalidated casting ownership or playback");
        }
        Ok(())
    }

    // The group exists, but 0x4fe550 has not yet acquired the actor.
    // Keep its task clock and captured spell. The reset model supplies
    // fresh playback handles and the new role's x1/x2/x3 selector.
    pub(super) fn rebind_unclaimed(
        &mut self,
        entity: ComRc<IEntity>,
        role_id: u32,
        data: &StatsData,
    ) -> Result<()> {
        if self.acquired || self.kind != CastKind::Magic {
            bail!("Unexpected casting owner at slot replacement");
        }
        self.playback = Self::playback(&entity)?;
        self.entity = entity;
        self.role_id = Some(role_id);
        self.plan.animation = super::casting::enemy_cast_animation(data, role_id, self.spell_id)
            .map_err(|err| anyhow::anyhow!("Cannot select replacement clip: {err:?}"))?;
        self.tasks = ActorTaskQueue::default();
        self.death_reaction = false;
        Ok(())
    }

    pub(super) fn cancel_for_ending(&mut self) {
        self.ending_cancelled = true;
    }

    pub(super) fn advance(
        &mut self,
        commands: &mut BattleCommands,
        now: f32,
        at_rest: [bool; ACTOR_SLOTS],
        data: &StatsData,
        effects: &mut PearlEffects,
        cast_effects: &mut CastEffects,
        arena: &BattleArena,
        delta: f64,
        assets: Option<&AssetManager>,
        action_active: bool,
    ) -> Result<CastingStep> {
        self.validate(commands)?;
        let mut report = CastingStep {
            spell_id: self.spell_id,
            attack_item: self.kind == CastKind::Item,
            ..Default::default()
        };
        if self.kind == CastKind::Magic
            && data
                .magic(self.spell_id)
                .is_some_and(super::magic::condition_packet)
        {
            report.status_targets = commands.spell_targets(self.id);
        }
        let source = self.source;
        let id = self.id;
        let kind = self.kind;
        let attack_item = kind == CastKind::Item;
        let visuals = &mut self.visuals;
        let motion = &mut self.motion;
        let spell_id = self.spell_id;
        let pearl = attack_item && (6119..=6125).contains(&self.spell_id);
        let pearl_group = &mut self.pearl_group;
        let entity = &self.entity;
        let tasks = &mut self.tasks;
        let acquired = &mut self.acquired;
        let released = &mut self.released;
        let reset = &mut self.reset;
        let name_visible = &mut self.name_visible;
        let plan = self.plan;
        // Native 0x5136d0 -> 0x4fcd50 cancels groups belonging to a dead source.
        let ending_cancelled = self.ending_cancelled;
        let cancelled = ending_cancelled
            || commands.cancelled_before_claim(id)
            || commands.battle().actor(source).unwrap().vitals.current.hp <= 0;
        // The command scan polls 0x4fc700 before 0x4fca80 advances the
        // group. An inactive group is observed by its command one scan later.
        report.finished = !self.group.active();
        self.group
            .advance_to(now, cancelled, true, |index, start, cancelled| {
                // Share identical callbacks, keeping the PC group's original
                // delay relationships and independently running title task.
                let index = match kind {
                    CastKind::Item => [0, 1, 4, 5, 6][index],
                    CastKind::Magic => index,
                    CastKind::Skill | CastKind::Sword => [0, 1, 3, 4, 5, 6][index],
                    CastKind::Combined => match index {
                        1 | 4 | 9 | 11 => {
                            return Ok(cancelled || f64::from(now) - f64::from(start) > 1.);
                        }
                        2 => return Ok(true),
                        3 => {
                            if !cancelled {
                                let target = match commands.spell_targets(id) {
                                    Some(super::magic::SpellTargets::Single(slot)) => Some(slot),
                                    _ => None,
                                };
                                arena.stage_combination(commands.battle(), target)?;
                            }
                            return Ok(true);
                        }
                        6 | 8 => return Ok(cancelled || tasks.is_idle()),
                        10 => {
                            arena.restore_combination(commands.battle());
                            return Ok(true);
                        }
                        0 => 0,
                        5 => 1,
                        7 => 4,
                        12 => 6,
                        _ => unreachable!(),
                    },
                };
                match index {
                    0 => {
                        *acquired = tasks.acquire_group(id.task_owner());
                        if *acquired {
                            commands.claim_cast(id);
                        }
                        Ok(*acquired)
                    }
                    1 => {
                        // 0x4fd880 uses a strict duration comparison; 0x4fcfb0 does not.
                        let duration = if attack_item { 1.5 } else { 1. };
                        let done = cancelled || f64::from(now) - f64::from(start) > duration;
                        *name_visible = !done;
                        Ok(done)
                    }
                    2 => Ok(cancelled || f64::from(now) - f64::from(start) >= 2.),
                    3 | 5 => {
                        if index == 5 && ending_cancelled {
                            tasks.clear(id.task_owner()).map_err(|error| {
                                anyhow::anyhow!("Cannot clear ending casting task: {error:?}")
                            })?;
                        }
                        let initialized = &mut reset[usize::from(index == 5)];
                        if kind == CastKind::Skill {
                            if cancelled {
                                *motion = None;
                                return Ok(true);
                            }
                            if !*initialized && tasks.is_idle() {
                                let battle = commands.battle();
                                *motion = if index == 3 {
                                    let approach = SkillMotion::approach(
                                        arena,
                                        battle,
                                        source,
                                        spell_id,
                                        commands
                                            .spell_targets(id)
                                            .context("Missing skill targets")?,
                                    )?;
                                    if approach.is_none() {
                                        super::reaction_presentation::restore_status_opacity(
                                            entity,
                                            battle.actor(source).unwrap().vitals.invulnerable,
                                        )?;
                                    }
                                    approach
                                } else {
                                    Some(SkillMotion::return_home(arena, battle, source)?)
                                };
                                *initialized = true;
                            }
                            return Ok(*initialized && tasks.is_idle() && motion.is_none());
                        }
                        if !*initialized && tasks.is_idle() {
                            let controller =
                                RoleController::get_role_controller(entity.clone()).unwrap();
                            let actor = commands.battle().actor(source).unwrap();
                            let role = controller.inner::<RoleController>();
                            let idle = idle_clip(source, actor);
                            if (role.active_animation_name() != idle
                                || role.repeat_mode() != RoleAnimationRepeatMode::Loop
                                || super::actor_animation::BattlePlayback::requested(role)
                                    .is_some())
                                && !role.try_play_anim(idle, RoleAnimationRepeatMode::Loop)
                            {
                                bail!("Cannot restore casting idle");
                            }
                            if index == 3 {
                                apply_heading(
                                    &mut entity.transform().borrow_mut(),
                                    rest_yaw(source),
                                );
                            }
                            *initialized = true;
                        }
                        Ok(cancelled || tasks.is_idle())
                    }
                    4 => {
                        // 0x4ffa90, 0x500220 and 0x500550 consume a due
                        // packet before inspecting +2b, even when 0x4f8af0
                        // just selected victory in this very frame.
                        if ending_cancelled && matches!(kind, CastKind::Sword | CastKind::Combined)
                        {
                            if kind == CastKind::Sword {
                                visuals.release_sword(cast_effects)
                            }
                            return Ok(true);
                        }
                        if visuals.ended {
                            return Ok(cancelled
                                || (tasks.is_idle() && visuals.finished(kind, cast_effects)));
                        }
                        let mut plan = plan;
                        let target = match commands.spell_targets(id) {
                            Some(super::magic::SpellTargets::Single(slot)) => Some(slot),
                            _ => None,
                        };
                        let offensive = match kind {
                            // 0x4f6a20, 0x4f6a80, 0x4f6bb0, 0x4f6ab0.
                            CastKind::Magic => data.magic(spell_id).is_some_and(|m| m.kind == 2),
                            CastKind::Skill | CastKind::Sword => {
                                data.magic(spell_id).is_some_and(|m| m.target_mode > 2)
                            }
                            CastKind::Item => data.item(spell_id).is_some_and(|i| i.category == 2),
                            CastKind::Combined => data
                                .combined_actions()
                                .iter()
                                .find(|a| a.id == spell_id)
                                .is_some_and(|a| a.amounts[0] < 0),
                        };
                        let anchors = arena.spell_anchors();
                        for stage in &mut plan.stages {
                            if let Some(s) = stage {
                                *stage = anchors
                                    .position_for_packet(*s, source, target, offensive)
                                    .ok()
                                    .flatten()
                                    .map(|p| EffectStage {
                                        position: p.position,
                                        ..*s
                                    });
                            }
                        }
                        let catalog = if !pearl {
                            assets.and_then(|a| a.try_combat_effect_catalog().ok())
                        } else {
                            None
                        };
                        let callback = commands
                            .advance_cast_with_visual(
                                id,
                                // 0x50040b and the skill, combined and item
                                // callbacks compare the x87 difference directly.
                                f64::from(now) - f64::from(start),
                                SpellAnimationSignals {
                                    group_valid: tasks.owner() == Some((id.task_owner(), true)),
                                    actor_idle: tasks.is_idle(),
                                    aborted: cancelled,
                                },
                                at_rest,
                                data,
                                |start_visual| {
                                    if kind == CastKind::Sword && !cancelled {
                                        return visuals.sword_wait(
                                            start_visual,
                                            cast_effects,
                                            catalog.as_deref(),
                                            plan.stages[0],
                                        );
                                    }
                                    if !pearl || cancelled {
                                        return false;
                                    }
                                    // 0x500550 stores the first handle even if creation
                                    // failed (zero), then polls it before applying damage.
                                    if start_visual {
                                        *pearl_group = Some(effects.start(assets, plan.stages[0]));
                                    }
                                    pearl_group.is_none_or(|id| effects.active(id))
                                },
                            )
                            .map_err(|error| {
                                anyhow::anyhow!("Cannot advance casting callback: {error:?}")
                            })?;
                        if callback.presentation.start_animation
                            && !pearl
                            && !plan.animation.is_empty()
                        {
                            let controller =
                                RoleController::get_role_controller(entity.clone()).unwrap();
                            let animation =
                                CastingAnimation::prepare_task(controller, plan.animation)
                                    .map_err(|error| {
                                        anyhow::anyhow!("Cannot queue casting pose: {error:?}")
                                    })?;
                            tasks
                                .push(
                                    id.task_owner(),
                                    ActorTaskMode::Append,
                                    Phase::Casting(animation),
                                )
                                .map_err(|error| {
                                    anyhow::anyhow!("Cannot queue casting actor task: {error:?}")
                                })?;
                        }
                        for (requested, stage) in [
                            (callback.presentation.first_visual, plan.stages[0]),
                            (callback.presentation.second_visual, plan.stages[1]),
                        ] {
                            if let Some(stage) = requested.then_some(stage).flatten() {
                                report.visuals.push(stage);
                            }
                        }
                        let done = if !pearl {
                            visuals.consume(
                                kind,
                                &callback.presentation,
                                cast_effects,
                                catalog.as_deref(),
                                plan.stages,
                            );
                            (cancelled && kind == CastKind::Combined)
                                || visuals.finished(kind, cast_effects)
                        } else {
                            callback.presentation.ended
                        };
                        report.callback = Some(callback);
                        Ok(done)
                    }
                    6 => {
                        tasks.release(id.task_owner()).map_err(|error| {
                            anyhow::anyhow!("Cannot release casting actor: {error:?}")
                        })?;
                        *released = true;
                        Ok(true)
                    }
                    _ => unreachable!(),
                }
            })?;
        if self.released && self.death_reaction {
            self.tasks
                .inject(ActorTaskMode::Interrupt, Phase::Reaction(None, false))
                .map_err(|error| anyhow::anyhow!("Cannot queue caster death: {error:?}"))?;
            self.death_reaction = false;
        }
        // Group timers and payment still run during an Action object.
        // 0x5099a0 skips just the actor's 0x50a180 while +17c is set.
        if !action_active {
            if self.tasks.is_idle()
                && let Some(moving) = self.motion.as_mut()
            {
                if std::mem::take(&mut self.resume_motion) {
                    moving.reinitialize()?;
                }
                let vitals = &commands.battle().actor(source).unwrap().vitals;
                let step = moving.advance(delta, vitals.enabled, vitals.invulnerable)?;
                report.travel = step.travel;
                report.travel_particle = step.particle;
                if step.finished {
                    self.motion = None;
                }
            }
            // 0x5099a0 requests the ordinary idle on the first empty
            // actor scan. The group's timers can run much longer than x1.
            if matches!(kind, CastKind::Magic | CastKind::Skill | CastKind::Sword)
                && self.tasks.is_idle()
                && self.acquired
                && self.motion.is_none()
                && report.travel.is_none()
            {
                let controller = RoleController::get_role_controller(entity.clone()).unwrap();
                let role = controller.inner::<RoleController>();
                let actor = commands.battle().actor(source).unwrap();
                let idle = idle_clip(source, actor);
                if actor.vitals.enabled
                    && actor.vitals.current.hp > 0
                    && (role.active_animation_name() != idle
                        || role.repeat_mode() != RoleAnimationRepeatMode::Loop
                        || super::actor_animation::BattlePlayback::requested(role).is_some())
                    && !role.try_play_anim(idle, RoleAnimationRepeatMode::Loop)
                {
                    bail!("Missing casting idle {idle}");
                }
            }
            self.tasks
                .dispatch_event(|phase, initialized| -> Result<_> {
                    match phase {
                        Phase::Casting(animation) => {
                            let step = animation
                                .advance(
                                    initialized,
                                    commands.battle().actor(source).unwrap().vitals.enabled,
                                )
                                .map_err(|error| {
                                    anyhow::anyhow!("Invalidated casting pose: {error:?}")
                                })?;
                            report.animation_started |= step.started;
                            Ok(step.callback)
                        }
                        Phase::Reaction(reaction, dodge) => {
                            if !*initialized {
                                *reaction = Some(HitReaction::start_for(
                                    commands.battle(),
                                    source,
                                    entity.clone(),
                                    *dodge,
                                )?);
                                *initialized = true;
                            }
                            let step = reaction
                                .as_mut()
                                .context("Missing casting reaction")?
                                .advance_task(commands.battle(), true)?;
                            let finished = step.over || step.finished;
                            report.reaction = Some(step);
                            Ok(ActorTaskCallback {
                                finished,
                                ..Default::default()
                            })
                        }
                        _ => bail!("Unexpected casting actor task"),
                    }
                })?;
        }
        self.playback = Self::playback(&self.entity)?;
        if report.finished {
            commands
                .complete(self.id)
                .map_err(|error| anyhow::anyhow!("Cannot retire casting group: {error:?}"))?;
        }
        Ok(report)
    }

    #[cfg(test)]
    pub(super) fn receive_damage(&mut self, commands: &BattleCommands) -> Result<()> {
        self.receive_reaction(commands, false)
    }

    pub(super) fn receive_reaction(
        &mut self,
        commands: &BattleCommands,
        dodge: bool,
    ) -> Result<()> {
        self.validate(commands)?;
        HitReaction::preflight(commands.battle(), self.source, &self.entity)?;
        self.resume_motion = self.motion.is_some();
        if commands
            .battle()
            .actor(self.source)
            .unwrap()
            .vitals
            .current
            .hp
            <= 0
            && !self.released
        {
            self.death_reaction = true;
        } else {
            self.tasks
                .inject(ActorTaskMode::Interrupt, Phase::Reaction(None, dodge))
                .map_err(|error| anyhow::anyhow!("Cannot interrupt casting pose: {error:?}"))?;
        }
        Ok(())
    }

    pub(super) fn action_name<'a>(&self, data: &'a StatsData) -> Option<&'a str> {
        if !self.name_visible {
            return None;
        }
        match self.kind {
            CastKind::Item => Some(&data.item(self.spell_id)?.name),
            CastKind::Combined => Some(
                &data
                    .combined_actions()
                    .iter()
                    .find(|r| r.id == self.spell_id)?
                    .name,
            ),
            _ => Some(&data.magic(self.spell_id)?.name),
        }
    }

    pub(super) fn ignores_time_scale(&self) -> bool {
        self.kind == CastKind::Sword && self.visuals.sword_active() && !self.ending_cancelled
    }

    pub(super) fn action_id(&self) -> ActionId {
        self.id
    }

    pub(super) fn group_state(&self) -> (bool, bool) {
        (self.group.active(), self.tasks.owner().is_some())
    }

    // Only called after a successful 0x4c0c10 request from the effect
    // scheduler. Unrelated playback still fails validate().
    pub(super) fn adopt_action_playback(&mut self) -> Result<()> {
        self.playback = Self::playback(&self.entity)?;
        self.tasks.adopt_effect_clip()?;
        self.resume_motion |= self.motion.is_some();
        Ok(())
    }

    pub(super) fn actor_idle(&self) -> bool {
        self.tasks.is_idle() && self.motion.is_none()
    }

    pub(super) fn take_tasks(&mut self) -> ActorTaskQueue<Phase> {
        std::mem::take(&mut self.tasks)
    }
}
