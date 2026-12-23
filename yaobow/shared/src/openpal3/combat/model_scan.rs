//! 0x5099a0 tracks the actor task's HP feedback flag separately from
//! drawing the mesh. A downed party member still draws and may be revived.
use super::*;
use crate::openpal3::{combat::reaction_presentation::idle_clip, scene::RoleAnimationRepeatMode};

impl BattlePresentationHost {
    pub(super) fn scan_entry_models(&mut self, report: &mut PresentationHostStep) -> Result<()> {
        // The camera still owns input. PC runs 0x4f7880 and 0x5099a0
        // even while the ATB clocks are paused. The outgoing motion sets
        // the rate, so the first z17/z18 step still uses the z04 rate.
        report.disabled = self.commands.normalize_resources();
        self.actor_clock.capture(&self.arena);
        self.scan_idle_models()
    }

    pub(super) fn scan_idle_models(&mut self) -> Result<()> {
        let idle = self.actor_idle();
        for (slot, &available) in idle.iter().enumerate() {
            if !available
                || self.idle_reactions[slot].is_some()
                || self.actor_clock.has_action(slot)
            {
                continue;
            }
            let Some(actor) = self.commands.battle().actor(slot) else {
                continue;
            };
            if actor.vitals.removed {
                continue;
            }
            let enabled = actor.vitals.enabled;
            // 0x50bbd0 tests death, casting mode 4, defence, control
            // and low HP in that order. Only the party uses z061.
            let clip = if slot < 5
                && actor.vitals.current.hp > 0
                && self.queued[slot].is_some_and(|id| self.commands.preparing_magic(id))
            {
                "z061"
            } else {
                idle_clip(slot, actor)
            };
            if !enabled {
                self.commands.feedback_model(slot, false);
            }
            // 0x509e28 still draws party members after the flag clears.
            // Owned groups and ending actions supply their own poses.
            if slot >= 5 {
                if !enabled && let Some(entity) = self.arena.actor(slot) {
                    entity.set_visible(false);
                    let controller = RoleController::get_role_controller(entity)
                        .context("Missing enemy controller")?;
                    let role = controller.inner::<RoleController>();
                    if role.active_animation_name() != clip
                        && !role.try_play_anim(clip, RoleAnimationRepeatMode::Loop)
                    {
                        bail!("Missing enemy idle {clip}");
                    }
                }
                continue;
            }
            if self.selected_ending.is_some()
                || self.ending.is_some()
                || self.melees[slot].is_some()
                || self.guards[slot].is_some()
                || self.casts[slot].is_some()
                || self.guard_idle_playback[slot].is_some()
            {
                continue;
            }
            let entity = self.arena.actor(slot).context("Missing idle party model")?;
            let controller =
                RoleController::get_role_controller(entity).context("Missing idle controller")?;
            let role = controller.inner::<RoleController>();
            if role.active_animation_name() != clip
                && !role.try_play_anim(clip, RoleAnimationRepeatMode::Loop)
            {
                bail!("Missing battle idle {clip}");
            }
        }
        Ok(())
    }
}
