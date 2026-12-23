//! Actor tasks enqueued by the PC skill group (0x4ff840, 0x4ffcb0).
use anyhow::{Context, Result, bail};
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt},
    math::Vec3,
};

use crate::openpal3::scene::{RoleAnimationRepeatMode, RoleController};

use super::super::{
    arena::{BattleArena, rest_yaw},
    battle::BattleState,
    blink_travel::ActorBlinkTravel,
    magic::SpellTargets,
    movement::{ActorTravel, TravelStep, apply_heading},
    timeline::ACTOR_SLOTS,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Route {
    Blink,
    Walk,
    Flight,
}

impl Route {
    fn approach(spell: u32) -> Option<Self> {
        match spell {
            4101 | 4304 => Some(Self::Blink),
            4205 => Some(Self::Flight),
            4505 => Some(Self::Walk),
            _ => None,
        }
    }

    fn home(source: usize) -> Result<Self> {
        match source {
            0 | 4 => Ok(Self::Walk),
            1 | 3 => Ok(Self::Flight),
            2 => Ok(Self::Blink),
            _ => bail!("Invalid skill return source"),
        }
    }
}

enum Travel {
    Blink(ActorBlinkTravel),
    Other(ActorTravel),
}

#[derive(Clone, Copy)]
enum Stage {
    Approach,
    Return,
    Turn((u64, u64)),
    Done,
}

pub(in crate::openpal3::combat) struct SkillMotion {
    entity: ComRc<IEntity>,
    source: usize,
    travel: Travel,
    stage: Stage,
}

#[derive(Default)]
pub(in crate::openpal3::combat) struct SkillMotionStep {
    pub(in crate::openpal3::combat) finished: bool,
    pub(in crate::openpal3::combat) travel: Option<TravelStep>,
    pub(in crate::openpal3::combat) particle: Option<(u32, Vec3)>,
}

impl SkillMotion {
    pub(super) fn approach(
        arena: &BattleArena,
        battle: &BattleState,
        source: usize,
        spell: u32,
        targets: SpellTargets,
    ) -> Result<Option<Self>> {
        let Some(route) = Route::approach(spell) else {
            return Ok(None);
        };
        // Forced 0x4d9130 repeats can retain -1 and an empty mask.
        // 0x5032fe would index the controller preceding the actor table.
        // Stay in place rather than invent a victim or dereference -1.
        // Keep the skill callback and its resource cost.
        if matches!(targets, SpellTargets::Group(mask) if !mask.contains(&true)) {
            return Ok(None);
        }
        let SpellTargets::Single(target) = targets else {
            bail!("Skill approach requires a single target");
        };
        if source >= 5 || target >= ACTOR_SLOTS {
            bail!("Invalid skill approach slot");
        }
        // 0x503020 uses the target's rest position and both current OBBoxes.
        let destination = arena.melee_contact(battle, source, target)?;
        Self::to_point(
            arena.actor(source).context("Missing skill source")?,
            source,
            destination,
            route,
            Stage::Approach,
        )
        .map(Some)
    }

    pub(in crate::openpal3::combat) fn return_home(
        arena: &BattleArena,
        battle: &BattleState,
        source: usize,
    ) -> Result<Self> {
        let route = Route::home(source)?;
        battle.actor(source).context("Missing skill return actor")?;
        Self::to_point(
            arena.actor(source).context("Missing skill return source")?,
            source,
            arena.rest_positions[source].context("Missing skill rest position")?,
            route,
            Stage::Return,
        )
    }

    fn to_point(
        entity: ComRc<IEntity>,
        source: usize,
        destination: Vec3,
        route: Route,
        stage: Stage,
    ) -> Result<Self> {
        let travel = match route {
            Route::Blink => Travel::Blink(ActorBlinkTravel::new(
                entity.clone(),
                source,
                destination,
                rest_yaw(source),
            )?),
            Route::Flight | Route::Walk if route == Route::home(source)? => {
                Travel::Other(ActorTravel::for_skill(entity.clone(), source, destination)?)
            }
            _ => bail!("Unexpected actor for skill movement"),
        };
        Ok(Self {
            entity,
            source,
            travel,
            stage,
        })
    }

    pub(in crate::openpal3::combat) fn reinitialize(&mut self) -> Result<()> {
        match self.stage {
            Stage::Approach | Stage::Return => match &mut self.travel {
                Travel::Blink(motion) => motion.reinitialize(),
                Travel::Other(motion) => motion.reinitialize(),
            },
            Stage::Turn(_) => {
                self.stage = Stage::Turn(super::CastingPresentation::playback(&self.entity)?);
                Ok(())
            }
            Stage::Done => Ok(()),
        }
    }

    pub(in crate::openpal3::combat) fn advance(
        &mut self,
        delta: f64,
        enabled: bool,
        invulnerable: bool,
    ) -> Result<SkillMotionStep> {
        if !delta.is_finite() || delta < 0. {
            bail!("Invalid skill movement clock");
        }
        let mut step = SkillMotionStep::default();
        match self.stage {
            Stage::Done => step.finished = true,
            Stage::Turn(playback) => {
                // 0x50e0d0 is a second task, even on an in-place return.
                if super::CastingPresentation::playback(&self.entity)? != playback {
                    bail!("Invalidated skill return playback");
                }
                let controller = RoleController::get_role_controller(self.entity.clone())
                    .context("Missing skill return controller")?;
                let role = controller.inner::<RoleController>();
                // 0x50a210 preserves a running loop when the requested
                // name is unchanged, including a zero-length return.
                if (role.active_animation_name() != "z04"
                    || role.repeat_mode() != RoleAnimationRepeatMode::Loop)
                    && !role.try_play_anim("z04", RoleAnimationRepeatMode::Loop)
                {
                    bail!("Missing skill rest animation");
                }
                apply_heading(
                    &mut self.entity.transform().borrow_mut(),
                    rest_yaw(self.source),
                );
                self.stage = Stage::Done;
                step.finished = true;
            }
            Stage::Approach | Stage::Return => {
                let travel = match &mut self.travel {
                    Travel::Blink(motion) => {
                        let blink = motion.advance(delta, enabled, invulnerable)?;
                        step.particle = blink.particle;
                        blink.travel
                    }
                    Travel::Other(motion) => motion.advance(delta, enabled)?,
                };
                step.travel = Some(travel);
                if travel.finished {
                    if matches!(self.stage, Stage::Approach) {
                        // 0x50a1b0 re-reads condition 23 on approach completion.
                        let controller = RoleController::get_role_controller(self.entity.clone())
                            .context("Missing skill approach controller")?;
                        let role = controller.inner::<RoleController>();
                        if !role.set_model_alpha(invulnerable.then_some(0.44)) {
                            bail!("Cannot restore skill approach alpha");
                        }
                        self.stage = Stage::Done;
                        step.finished = true;
                    } else {
                        self.stage =
                            Stage::Turn(super::CastingPresentation::playback(&self.entity)?);
                    }
                }
            }
        }
        Ok(step)
    }
}
