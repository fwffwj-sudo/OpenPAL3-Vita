//! Group 18 runs the protector's actor task before the incoming enemy's
//! strike. A mode-3 hit reaction can interrupt and later restart that task.
use super::*;
use crate::openpal3::combat::{
    actor_animation::ActorAnimation,
    battle::protection::{ProtectionAnimation, ProtectionFrame},
    reaction_presentation::idle_clip,
    weapons::PROTECT_CLIP,
};

impl BattlePresentationHost {
    pub(super) fn advance_protector(
        &mut self,
        delta: f64,
        report: &mut PresentationHostStep,
    ) -> Result<()> {
        let state = self.commands.battle();
        if state.protect_target().is_none() && !state.protection_active() {
            return Ok(());
        }
        let external_owner = self.escape.owns(0)
            || self.escape.moving(0)
            || self.melees[0].is_some()
            || self.guards[0].is_some()
            || self.revivals[0].is_some()
            || self.casts[0].is_some()
            || self.commands.combination_active();
        let mut frame = ProtectionFrame {
            positions: std::array::from_fn(|slot| {
                self.arena
                    .actor(slot)
                    .map(|actor| actor.transform().borrow().position())
            }),
            rest: self.arena.rest_positions,
            hero_idle: !external_owner
                && self.actor_tasks[0].is_idle()
                && self.idle_reactions[0].is_none(),
            hero_protected: external_owner,
            hold_marker: false,
            incoming_mask: self.melees[5..].iter().flatten().fold(0, |mask, attack| {
                mask | attack.incoming_attack_mask(&self.commands)
            }),
        };
        if !state.protection_owns_actor() && frame.hero_idle {
            for attack in self.melees[5..].iter_mut().flatten() {
                attack.try_protection(&mut self.commands, &frame);
            }
        }
        if !self.commands.battle().protection_active() {
            return Ok(());
        }
        if let Some(animation) = &mut self.protection_pose {
            let sample = animation
                .poll()
                .map_err(|e| anyhow::anyhow!("Invalid protection pose: {e:?}"))?;
            frame.hold_marker =
                sample.finished || sample.events.iter().any(|event| event.name == "over");
        }
        let step = self.commands.scan_protection(&frame, delta)?;
        if step.released {
            self.protection_pose = None;
        }
        if step.acquired {
            self.guard_idle_playback[0] = None;
        }
        let entity = self.arena.actor(0).context("Missing protection actor")?;
        if let Some(kind) = step.animation {
            let controller = RoleController::get_role_controller(entity.clone())
                .context("Missing protection controller")?;
            self.protection_pose = None;
            if kind == ProtectionAnimation::Guard {
                self.protection_pose = Some(
                    ActorAnimation::start(controller, PROTECT_CLIP)
                        .map_err(|error| anyhow::anyhow!("Cannot start protection: {error:?}"))?,
                );
            } else {
                let clip = if kind == ProtectionAnimation::Rest {
                    idle_clip(
                        0,
                        self.commands
                            .battle()
                            .actor(0)
                            .context("Missing protector")?,
                    )
                } else {
                    "z03"
                };
                if !controller
                    .inner::<RoleController>()
                    .try_play_anim(clip, crate::openpal3::scene::RoleAnimationRepeatMode::Loop)
                {
                    bail!("Missing protection motion {clip}");
                }
            }
        }
        let transform = entity.transform();
        let mut transform = transform.borrow_mut();
        if let Some(yaw) = step.yaw_degrees {
            apply_heading(&mut transform, yaw);
        }
        if let Some(point) = step.position {
            transform.set_position(&point);
        }
        report.protection_travel = step.travel;
        Ok(())
    }
}
