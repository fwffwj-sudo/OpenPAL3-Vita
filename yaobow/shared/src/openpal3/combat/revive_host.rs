//! Group 9, created by 0x4f4578 after a successful revive away from home.
//! This group has no command, does not charge a second cost and never attacks.
use super::*;
use crate::openpal3::combat::casting_presentation::skill_motion::SkillMotion;
use crate::openpal3::combat::reaction_presentation::idle_clip;
use crate::openpal3::scene::RoleAnimationRepeatMode;

#[cfg(test)]
#[path = "party_revival_tests.rs"]
mod party_revival_tests;

#[derive(Default)]
pub(super) struct Revival {
    head: RevivalStage,
    // A second 4f4578 while the first return is still moving reserves a
    // separate group. Each reads the rest point only when it owns the slot.
    queued: usize,
    // 4fe600 and the next group's 4fe550 can run in the same group scan.
    // 4fc8f0 recycles the former group one scan later.
    retiring: bool,
}

#[derive(Default)]
enum RevivalStage {
    #[default]
    Acquire,
    Travel {
        motion: SkillMotion,
        interrupted: bool,
    },
    Release,
    Retire,
}

impl BattlePresentationHost {
    pub(super) fn revival_count(&self) -> usize {
        self.revivals
            .iter()
            .flatten()
            .map(|groups| 1 + groups.queued + usize::from(groups.retiring))
            .sum()
    }

    // 0x50b430 invokes 0x50bbd0 again as soon as no actor task remains.
    // In particular the turn itself sets z04, then a low-HP revive uses z17.
    fn restore_revival_idle(&mut self, slot: usize) -> Result<()> {
        if self.revival_has_presentation(slot) || !self.actor_tasks[slot].is_idle() {
            return Ok(());
        }
        let actor = self
            .commands
            .battle()
            .actor(slot)
            .context("Missing revived actor")?;
        if actor.vitals.removed {
            return Ok(());
        }
        let entity = self.arena.actor(slot).context("Missing revived model")?;
        let controller = RoleController::get_role_controller(entity)
            .context("Missing revived actor controller")?;
        let role = controller.inner::<RoleController>();
        let idle = idle_clip(slot, actor);
        if role.active_animation_name() != idle
            && !role.try_play_anim(idle, RoleAnimationRepeatMode::Loop)
        {
            bail!("Missing revival idle {idle}");
        }
        self.idle_reactions[slot] = None;
        self.guard_idle_playback[slot] = None;
        Ok(())
    }

    pub(super) fn collect_revivals(&mut self) -> Result<()> {
        for (slot, signalled) in self.commands.take_revivals().into_iter().enumerate() {
            if !signalled {
                continue;
            }
            let Some(entity) = self.arena.actor(slot) else {
                continue;
            };
            if slot >= 5 {
                // A confused rescue can target a hidden KO enemy. Reuse its
                // existing actor. A removed enemy has already left the arena.
                if !self
                    .commands
                    .battle()
                    .actor(slot)
                    .is_some_and(|actor| actor.vitals.enabled && !actor.vitals.removed)
                {
                    continue;
                }
                entity.set_visible(true);
            }
            // 0x4f451f / 0x4f4530 enable the revived model even if its
            // position then prevents the return group from being allocated.
            if !self.arena.actor_at_rest(slot)? && self.free_notice_groups() != 0 {
                if let Some(groups) = self.revivals[slot].as_mut() {
                    groups.queued += 1;
                } else {
                    self.revivals[slot] = Some(Revival::default());
                }
            } else if self.revivals[slot].is_none() {
                self.restore_revival_idle(slot)?;
            }
        }
        Ok(())
    }

    fn revival_has_presentation(&self, slot: usize) -> bool {
        self.melees[slot].is_some()
            || self.melee_tails[slot].is_some()
            || self.guards[slot].is_some()
            || self.casts[slot].is_some()
            || self.departures[slot]
                .as_ref()
                .is_some_and(departure_host::Departure::walking)
            || self.escape.owns(slot)
            || self.escape.moving(slot)
            || (slot == 0 && self.commands.battle().protection_owns_actor())
    }

    pub(super) fn advance_revivals(
        &mut self,
        delta: f64,
        report: &mut PresentationHostStep,
    ) -> Result<()> {
        for slot in 0..ACTOR_SLOTS {
            let Some(mut groups) = self.revivals[slot].take() else {
                continue;
            };
            let Some(actor) = self.commands.battle().actor(slot) else {
                continue;
            };
            // 2221 can re-enable a slot at zero HP. The travel task itself
            // handles a later disable and still leaves the turn in the queue.
            groups.retiring = false;
            if matches!(groups.head, RevivalStage::Retire) {
                if groups.queued == 0 {
                    continue;
                }
                groups.queued -= 1;
                groups.head = RevivalStage::Acquire;
            }
            if matches!(groups.head, RevivalStage::Release) && self.actor_tasks[slot].is_idle() {
                if groups.queued == 0 {
                    self.restore_revival_idle(slot)?;
                    groups.head = RevivalStage::Retire;
                    self.revivals[slot] = Some(groups);
                    continue;
                }
                groups.retiring = true;
                groups.queued -= 1;
                groups.head = RevivalStage::Acquire;
            }
            // 0x4fe550 clears unprotected ownership and its old tasks.
            if matches!(groups.head, RevivalStage::Acquire)
                && let Some((owner, false)) = self.actor_tasks[slot].owner()
            {
                self.actor_tasks[slot]
                    .release(owner)
                    .map_err(|e| anyhow::anyhow!("Cannot release stale actor: {e:?}"))?;
            }
            if self.revival_has_presentation(slot)
                || self.actor_tasks[slot].owner().is_some()
                || !self.actor_tasks[slot].is_idle()
            {
                if matches!(groups.head, RevivalStage::Acquire) {
                    self.restore_revival_idle(slot)?;
                }
                if let RevivalStage::Travel { interrupted, .. } = &mut groups.head {
                    *interrupted = true;
                }
                self.revivals[slot] = Some(groups);
                continue;
            }
            // 0x4fe550 acquires ownership. 0x4ff1b0 waits until the actor
            // queue is empty, then appends the role's home task and 0x50e0d0.
            self.idle_reactions[slot] = None;
            self.guard_idle_playback[slot] = None;
            if matches!(groups.head, RevivalStage::Acquire) {
                groups.head = RevivalStage::Travel {
                    motion: SkillMotion::return_home(&self.arena, self.commands.battle(), slot)?,
                    interrupted: false,
                };
            }
            if let RevivalStage::Travel {
                motion,
                interrupted,
            } = &mut groups.head
            {
                if *interrupted {
                    motion.reinitialize()?;
                    *interrupted = false;
                }
                let step =
                    motion.advance(delta, actor.vitals.enabled, actor.vitals.invulnerable)?;
                if let Some(travel) = step.travel {
                    report.revival_travel.push((slot, travel));
                }
                if let Some((id, position)) = step.particle {
                    report.revival_particles.push((slot, id, position));
                }
                if step.finished {
                    groups.head = RevivalStage::Release;
                }
            }
            self.revivals[slot] = Some(groups);
        }
        Ok(())
    }
}
