use anyhow::{Context, Result, bail};
use crosscom::ComRc;
use fileformats::pal3::effect_link::{EffectLinks, EffectStage};
use radiance::{
    comdef::{IEntity, IEntityExt},
    components::mesh::AnimatedMeshComponent,
};

use crate::openpal3::{
    asset_manager::AssetManager,
    loaders::stats::StatsData,
    scene::{RoleAnimationRepeatMode, RoleController},
};

use super::{
    actor_tasks::{ActorTaskCallback, ActorTaskMode, ActorTaskQueue},
    arena::rest_yaw,
    casting::{CastingAnimation, SpellAnimationSignals, SpellPresentationPlan},
    commands::{ActionId, BattleCommands, CastingReport},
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
    attack_item: bool,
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
        let attack_item = commands.is_attack_item(id);
        let group = if attack_item {
            // 0x514fe0 group 17: acquire, name, timed item, return, release.
            EndingGroup::new(now, &[-1., -1., 0., -1., -1.])?
        } else {
            EndingGroup::new(now, &[-1., -1., 0., 0., -1., -1., -1.])?
        };
        let plan = commands
            .start_authored_spell_presentation(id, links, data)
            .map_err(|error| anyhow::anyhow!("Cannot start authored casting: {error:?}"))?;
        Ok(Self {
            id,
            source,
            spell_id,
            attack_item,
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
        assets: Option<&AssetManager>,
    ) -> Result<CastingStep> {
        self.validate(commands)?;
        let mut report = CastingStep {
            spell_id: self.spell_id,
            attack_item: self.attack_item,
            ..Default::default()
        };
        if !self.attack_item
            && data.magic(self.spell_id).is_some_and(|spell| {
                super::magic::SpellStatus::from_magic(spell).is_some() || super::magic::poison_spell(spell)
            })
        {
            report.status_targets = commands.spell_targets(self.id);
        }
        let source = self.source;
        let id = self.id;
        let attack_item = self.attack_item;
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
        let cancelled = ending_cancelled || commands.battle().actor(source).unwrap().vitals.current.hp <= 0;
        self.group
            .advance_to(now, cancelled, true, |index, start, cancelled| {
                let index = if attack_item { [0, 1, 4, 5, 6][index] } else { index };
                match index {
                    0 => {
                        *acquired = tasks.acquire_group(id.task_owner());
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
                        if !*initialized && tasks.is_idle() {
                            let controller =
                                RoleController::get_role_controller(entity.clone()).unwrap();
                            let actor = commands.battle().actor(source).unwrap();
                            if !controller.inner::<RoleController>().try_play_anim(
                                idle_clip(source, actor),
                                RoleAnimationRepeatMode::Loop,
                            ) {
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
                        if ending_cancelled {
                            return Ok(true);
                        }
                        let callback = commands
                            .advance_cast_with_visual(
                                id,
                                now - start,
                                SpellAnimationSignals {
                                    group_valid: tasks.owner() == Some((id.task_owner(), true)),
                                    actor_idle: tasks.is_idle(),
                                    aborted: cancelled,
                                },
                                at_rest,
                                data,
                                |start_visual| {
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
                        if callback.presentation.start_animation && !pearl {
                            let controller =
                                RoleController::get_role_controller(entity.clone()).unwrap();
                            let animation = CastingAnimation::prepare_optional(controller, plan.animation)
                            .map_err(|error| anyhow::anyhow!("Cannot queue casting pose: {error:?}"))?;
                            if let Some(animation) = animation {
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
                        }
                        for (requested, stage) in [
                            (callback.presentation.first_visual, plan.stages[0]),
                            (callback.presentation.second_visual, plan.stages[1]),
                        ] {
                            if let Some(stage) = requested.then_some(stage).flatten() {
                                report.visuals.push(stage);
                            }
                        }
                        let done = callback.presentation.ended;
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
                .inject(ActorTaskMode::Interrupt, Phase::Reaction(None))
                .map_err(|error| anyhow::anyhow!("Cannot queue caster death: {error:?}"))?;
            self.death_reaction = false;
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
                    Phase::Reaction(reaction) => {
                        if !*initialized {
                            *reaction = Some(HitReaction::start(
                                commands.battle(),
                                source,
                                entity.clone(),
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
        self.playback = Self::playback(&self.entity)?;
        report.finished = !self.group.active();
        if report.finished {
            commands
                .complete(self.id)
                .map_err(|error| anyhow::anyhow!("Cannot retire casting group: {error:?}"))?;
        }
        Ok(report)
    }

    pub(super) fn receive_damage(&mut self, commands: &BattleCommands) -> Result<()> {
        self.validate(commands)?;
        HitReaction::preflight(commands.battle(), self.source, &self.entity)?;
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
                .inject(ActorTaskMode::Interrupt, Phase::Reaction(None))
                .map_err(|error| anyhow::anyhow!("Cannot interrupt casting pose: {error:?}"))?;
        }
        Ok(())
    }

    pub(super) fn action_name<'a>(&self, data: &'a StatsData) -> Option<&'a str> {
        if !self.name_visible {
            return None;
        }
        if self.attack_item {
            Some(&data.item(self.spell_id)?.name)
        } else {
            Some(&data.magic(self.spell_id)?.name)
        }
    }

    pub(super) fn actor_idle(&self) -> bool {
        self.tasks.is_idle()
    }

    pub(super) fn take_tasks(&mut self) -> ActorTaskQueue<Phase> {
        std::mem::take(&mut self.tasks)
    }
}
