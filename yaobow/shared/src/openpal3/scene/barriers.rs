//! PAL3 type 12. A leader's field skill clears just one obstacle.
//! 425581..425787 accepts the interaction, 42837f..428447 performs it.
use super::*;

const LEADERS: [&str; 5] = ["景天", "雪见", "龙葵", "紫萱", "长卿"];

impl ScnScene {
    pub(super) fn apply_barrier_pose(&self, m: &Mechanism) {
        // A use is reserved on acceptance. The footprint stays until
        // both the player's action and the object's clip have finished.
        let present = m.active && (m.state.remaining != 0 || m.action_locked());
        self.nav.set_box_active(m.id, present);
        if let Some(entity) = self.get_root_object(m.id.into()) {
            entity.set_visible(present);
            if present {
                cvd_entity::set_animation_time(&entity, m.animation_time().unwrap_or(0.));
            }
        }
    }

    pub(super) fn barrier_reachable(&self, m: &Mechanism, from: Vec3) -> bool {
        Vec3::sub(&from, &m.position).norm2() < 600. * 600.
            && self
                .nav
                .chest_line_clear(m.layer.into(), from, m.position, m.id)
    }

    pub(super) fn begin_barrier(&self, m: &mut Mechanism, from: Vec3) {
        let Some((player, layer)) = self.mechanism_player.borrow().clone() else {
            return;
        };
        if !m.active || m.state.remaining == 0 || m.action_locked() || layer != usize::from(m.layer)
        {
            return;
        }
        let required = m.mode() as usize;
        let Some(name) = LEADERS.get(required) else {
            return;
        };
        let Some(entity) = self.get_root_object(m.id.into()).filter(|e| e.visible()) else {
            return;
        };
        if Self::chest_role(&player.name()) != Some(required) {
            self.mechanism_notices
                .borrow_mut()
                .push(format!("需要{name}带队。按 R 切换在队角色。"));
            return;
        }
        if !self.barrier_reachable(m, from) {
            self.mechanism_notices
                .borrow_mut()
                .push("走不到障碍旁边。".into());
            return;
        }
        let (x, z) = (from.x - m.position.x, from.z - m.position.z);
        let distance = x.hypot(z);
        let radius = if required == 2 {
            Self::interaction_radius(&entity)
        } else {
            12.
        };
        let (target, phase) = if distance < 37. || distance <= radius {
            (from, SwitchPhase::Action { started: false })
        } else {
            let scale = radius / distance;
            (
                Vec3::new(m.position.x + x * scale, from.y, m.position.z + z * scale),
                SwitchPhase::Approach,
            )
        };
        if m.state.remaining != u8::MAX {
            m.state.remaining -= 1;
        }
        m.state.interaction = Some(SwitchInteraction {
            player: player.name(),
            target,
            direct_from: Some(from),
            phase,
        });
    }

    pub(super) fn advance_barrier(&self, m: &mut Mechanism, dt: f32) {
        let Some(mut job) = m.state.interaction.take() else {
            return;
        };
        let player = self
            .mechanism_player
            .borrow()
            .as_ref()
            .filter(|(p, layer)| p.name() == job.player && *layer == usize::from(m.layer))
            .map(|(p, _)| p.clone());
        let entity = self.get_root_object(m.id.into());
        let (Some(player), Some(entity)) = (player, entity) else {
            // A scene change or a scripted handoff can abort the approach.
            // Do not spend the only use or leave the player locked.
            m.state.remaining = m.state.remaining.saturating_add(1);
            m.state.animation_time = None;
            self.apply_barrier_pose(m);
            return;
        };
        match job.phase {
            SwitchPhase::Approach => {
                // Keep the barrier in the grid: stop on its near edge.
                let step = self.advance_object_approach(
                    &player,
                    m.layer.into(),
                    job.direct_from.unwrap_or(job.target),
                    job.target,
                    dt,
                );
                if !matches!(step, PickupWalk::Moving) {
                    Self::idle_mechanism_role(player);
                    job.phase = SwitchPhase::Action { started: false };
                }
            }
            SwitchPhase::Action { started } => {
                let pos = player.transform().borrow().position();
                if pos.x != m.position.x || pos.z != m.position.z {
                    player.transform().borrow_mut().look_at(&Vec3::new(
                        m.position.x,
                        pos.y,
                        m.position.z,
                    ));
                }
                let playing =
                    RoleController::get_role_controller(player.clone()).is_some_and(|ctrl| {
                        let ctrl = ctrl.inner::<RoleController>();
                        ctrl.is_active()
                            && if started {
                                matches!(
                                    ctrl.state(),
                                    RoleState::PlayingAnimation | RoleState::AnimationHolding
                                )
                            } else {
                                ctrl.try_play_anim("c07", RoleAnimationRepeatMode::Repeat(1))
                            }
                    });
                if playing {
                    job.phase = SwitchPhase::Action { started: true };
                } else {
                    Self::idle_mechanism_role(player);
                    job.phase = SwitchPhase::Animating;
                    m.state.animation_time = Some(0.);
                }
            }
            SwitchPhase::Animating => {
                let time = m.state.animation_time.get_or_insert(0.);
                *time += f64::from(dt) * 2.;
                let duration = cvd_entity::animation_duration(&entity);
                if !duration.is_finite() || *time >= f64::from(duration) {
                    m.state.animation_time = None;
                    m.set_active(false);
                    self.apply_barrier_pose(m);
                    return;
                }
                cvd_entity::set_animation_time(&entity, *time as f32);
            }
        }
        m.state.interaction = Some(job);
    }
}

#[cfg(test)]
#[path = "barriers_tests.rs"]
mod tests;
