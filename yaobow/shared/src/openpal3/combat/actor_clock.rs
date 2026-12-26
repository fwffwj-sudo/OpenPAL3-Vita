//! PAL3 0x5099a0 -> 0x536d00 -> gbActor::Update (0x100032e0).
//! Battle models sample the previous motion's rate before processing
//! the actor queue. The engine then advances the NEW clip in whole ticks.
//! Its work/over messages are observed at the following actor scan.
use super::*;
use crate::openpal3::combat::actor_animation::BattlePlayback;
use crate::openpal3::{asset_manager::pal3_actor_frame_delta, scene::RoleAnimationRepeatMode};
use crosscom::ComRc;
use radiance::components::mesh::event::AnimationEvent;
use radiance::{comdef::IAnimatedMeshComponent, components::mesh::MorphAnimationState};

// The scene's MV3 loader expresses key and marker coordinates in these
// units. This conversion does not set the engine's rate of progression.
const KEY_UNITS: f32 = 4580.;

#[derive(Clone, Copy, Default)]
struct Track {
    playback: Option<(u64, u64)>,
    ticks: u32,
    length: u32,
}

#[derive(Clone, Copy)]
struct TickRange {
    start: u32,
    end: u32,
    length: u32,
    looping: bool,
}

impl TickRange {
    fn timestamp(self) -> f32 {
        if self.end < self.length {
            return self.end as f32 / KEY_UNITS;
        }
        if self.looping {
            let last = self.length.saturating_sub(1) as f32 / KEY_UNITS;
            (last + (self.end % self.length) as f32 / KEY_UNITS).max(last.next_up())
        } else {
            // The renderer requires strictly more than the last key.
            self.length as f32 / KEY_UNITS
        }
    }

    // A completed single play only posts OVER (0x100032e0). The looping
    // path calls 0x1000a630, posts OVER first and enumerates all authored
    // keys in (previous % length, previous % length + step], across wraps.
    fn post(self, keys: &[AnimationEvent], mut emit: impl FnMut(&AnimationEvent)) {
        if self.end >= self.length {
            emit(&AnimationEvent::new("over".into(), 0.));
            if !self.looping {
                return;
            }
        }
        if keys.is_empty() {
            return;
        }
        for cycle in 0..=self.end / self.length {
            for key in keys {
                let at = cycle * self.length + (key.tick * KEY_UNITS).round() as u32;
                if at > self.end {
                    return;
                }
                if at > self.start {
                    emit(key);
                }
            }
        }
    }
}

impl Track {
    fn advance(
        &mut self,
        key: (u64, u64),
        rate: f32,
        raw: f64,
        length: u32,
        looping: bool,
    ) -> TickRange {
        if self.playback != Some(key) {
            self.playback = Some(key);
            self.ticks = 0;
        }
        self.length = length;
        // FST keeps the product on the x87 stack. No fractional carry.
        let raw = if raw >= 0.5 { f64::from(0.1f32) } else { raw };
        let step = (raw * f64::from(rate) * 4800.) as u32;
        let start = self.ticks % length;
        let end = start.saturating_add(step);
        self.ticks = if !looping && end >= length {
            length.saturating_sub(4)
        } else {
            self.ticks.wrapping_add(step)
        };
        TickRange {
            start,
            end,
            length,
            looping,
        }
    }
}

#[derive(Default)]
pub(super) struct ActorClock {
    tracks: [Track; ACTOR_SLOTS],
    rates: [Option<f32>; ACTOR_SLOTS],
    // 0x5099a0 +17c. Independent of the actor task count at +188.
    actions: [bool; ACTOR_SLOTS],
    // +19f0 is still the last model scan's message during 0x4c0c10.
    pub(super) over: u16,
    #[cfg(test)]
    pub(super) injected_scale: Option<f32>,
}

fn rate(role: &RoleController) -> f32 {
    let active = role.active_animation_name();
    let name = BattlePlayback::requested(role).map_or(active.as_str(), |name| name);
    base_rate(name)
}

fn base_rate(name: &str) -> f32 {
    if matches!(name, "z04" | "z1") {
        0.65
    } else {
        1.3
    }
}

impl ActorClock {
    pub(super) fn reset(&mut self, slot: usize) {
        self.tracks[slot] = Track::default();
        self.rates[slot] = None;
        self.actions[slot] = false;
        self.over &= !(1 << slot);
    }

    pub(super) fn has_action(&self, slot: usize) -> bool {
        self.actions[slot]
    }

    pub(super) fn capture(&mut self, arena: &BattleArena) {
        self.over = 0;
        self.rates = std::array::from_fn(|slot| {
            let ctl = RoleController::get_role_controller(arena.actor(slot)?)?;
            let role = ctl.inner::<RoleController>();
            if BattlePlayback::bind(role).scan() {
                self.over |= 1 << slot;
            }
            Some(if self.actions[slot] { 1.3 } else { rate(role) })
        });
    }

    #[cfg(test)]
    pub(super) fn ticks(&self, slot: usize) -> u32 {
        let track = self.tracks[slot];
        track.ticks % track.length.max(1)
    }
}

impl BattlePresentationHost {
    /// 0x4c0c10 runs in manager order before group and model scans.
    /// The track can move a participant without changing its rest point.
    pub(super) fn apply_actor_tracks(&mut self) -> Result<()> {
        use crate::openpal3::combat::{
            effect_world::ActorTrack,
            movement::{finite, heading, normalize, reflected},
        };
        use radiance::math::Vec3;

        for event in self.cast_effects.actor_tracks() {
            let ActorTrack::Step {
                slot,
                clip,
                position,
                interpolate,
                face_travel,
                end_yaw,
                alpha_step,
            } = event
            else {
                if let ActorTrack::Release(slot) = event {
                    self.actor_clock.actions[*slot] = false;
                }
                continue;
            };
            let slot = *slot;
            let Some(entity) = self.arena.actor(slot) else {
                continue;
            };
            let controller = RoleController::get_role_controller(entity.clone())
                .context("Missing effect actor controller")?;
            let role = controller.inner::<RoleController>();
            if let Some(clip) = clip {
                // Unlike 0x50a210, 0x50ac50 calls GotoAction with force=1.
                // 501 rewinds z5014 on three consecutive authored tracks.
                self.actor_clock.actions[slot] = true;
                let name = format!("z{clip:02}");
                if !role.try_play_anim(&name, RoleAnimationRepeatMode::Repeat(1)) {
                    // 0x50acd8 also calls the model's rewind entry when
                    // the name lookup fails (727 / 7703 keeps x1).
                    log::warn!("Missing effect clip {name} for actor {slot}");
                    role.replay_anim();
                }
                if let Some(cast) = self.casts[slot].as_mut() {
                    cast.adopt_action_playback()?;
                } else if let Some(melee) = self.melees[slot].as_mut() {
                    melee.adopt_action_playback()?;
                } else if let Some(guard) = self.guards[slot].as_mut() {
                    guard.adopt_action_playback()?;
                } else {
                    self.actor_tasks[slot].adopt_effect_clip()?;
                    if let Some(hit) = &mut self.idle_reactions[slot] {
                        hit.adopt_effect_clip()?;
                    }
                    if self.reaction_playback[slot].is_some() {
                        self.reaction_playback[slot] = Some(self.actor_playback(slot)?);
                    }
                    if self.guard_idle_playback[slot].is_some() {
                        self.guard_idle_playback[slot] = Some(self.actor_playback(slot)?);
                    }
                }
            }
            let transform = entity.transform();
            let mut pose = transform.borrow_mut();
            let previous = reflected(pose.position());
            let here = [previous.x, previous.y, previous.z];
            let next: [f32; 3] = if let Some((origin, factor)) = interpolate {
                let first = origin.get().unwrap_or(here);
                origin.set(Some(first));
                std::array::from_fn(|i| (position[i] - first[i]).mul_add(*factor, first[i]))
            } else {
                std::array::from_fn(|i| here[i] + position[i])
            };
            let point = Vec3::new(next[0], next[1], next[2]);
            if !finite(point) {
                bail!("Invalid effect actor coordinates");
            }
            pose.set_position(&reflected(point));
            if let Some(yaw) = end_yaw {
                apply_heading(&mut pose, *yaw);
            } else if *face_travel && here != next {
                apply_heading(&mut pose, heading(normalize(Vec3::sub(&point, &previous))));
            }
            drop(pose);
            if *alpha_step != 0. {
                let alpha = (role.model_alpha().unwrap_or(1.) + *alpha_step).clamp(0., 1.);
                if !role.set_model_alpha((alpha < 1.).then_some(alpha)) {
                    bail!("Cannot update effect actor opacity");
                }
            }
        }
        Ok(())
    }

    /// Drive the arena once. The ordinary scene clock is unchanged outside
    /// this call, including for adventure actors sharing the same assets.
    pub(in crate::openpal3::combat) fn update_models(&mut self, delta: f32) {
        self.update_models_precise(f64::from(delta));
    }

    pub(super) fn update_models_precise(&mut self, delta: f64) {
        if delta <= 0. || !delta.is_finite() {
            return;
        }
        let raw = if delta >= 0.5 {
            f64::from(0.1f32)
        } else {
            delta
        };
        let scale = self.cast_effects.scale();
        #[cfg(test)]
        let scale = self.actor_clock.injected_scale.unwrap_or(scale);
        let prepared: [Option<ComRc<IAnimatedMeshComponent>>; ACTOR_SLOTS] =
            std::array::from_fn(|slot| {
                let controller = RoleController::get_role_controller(self.arena.actor(slot)?)?;
                let role = controller.inner::<RoleController>();
                let anim = role.active_animation();
                let mesh = anim.inner::<AnimatedMeshComponent>();
                if !role.is_active()
                    || !matches!(
                        mesh.morph_animation_state(),
                        MorphAnimationState::Playing | MorphAnimationState::Finished
                    )
                {
                    return None;
                }
                let last = (mesh.morph_animation_length()? * KEY_UNITS).round() as u32;
                let base = self.actor_clock.rates[slot]
                    .take()
                    .unwrap_or_else(|| rate(role));
                // 0x513600 updates the actor scale at +10c. Only the sword
                // caster is exempt (+10b) while 0x4fff60 freezes the group.
                let factor = if self.casts[slot]
                    .as_ref()
                    .is_some_and(CastingPresentation::ignores_time_scale)
                {
                    1.
                } else {
                    scale
                };
                let span = self.actor_clock.tracks[slot].advance(
                    (role.playback_id(), mesh.playback_id()),
                    base * factor,
                    raw,
                    last.saturating_add(1),
                    matches!(role.repeat_mode(), RoleAnimationRepeatMode::Loop),
                );
                let mut stream = BattlePlayback::bind(role);
                if !stream.driven {
                    mesh.set_capture_animation_events(false);
                    stream.driven = true;
                }
                span.post(&mesh.animation_events(), |event| stream.post(event));
                if mesh.morph_animation_state() == MorphAnimationState::Finished {
                    return None;
                }
                mesh.reset_morph_last_time();
                mesh.add_morph_last_time(span.timestamp());
                // Preserve the scene's pose sampler and its independent event observers.
                mesh.set_frame_delta(|_| 0.);
                Some(anim)
            });
        self.arena.scene.update(raw as f32);
        for mesh in prepared.iter().flatten() {
            mesh.inner::<AnimatedMeshComponent>()
                .set_frame_delta(pal3_actor_frame_delta);
        }
    }
}

#[cfg(test)]
#[path = "actor_clock_tests.rs"]
mod clock_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tick_rate_truncates_each_frame_and_restarts_on_playback_change() {
        let mut track = Track::default();
        let key = (1, 1);
        track.advance(key, 0.65, f64::from(1.0f32 / 30.), 6721, false);
        assert_eq!(track.ticks, 104);
        for _ in 0..31 {
            track.advance(key, 1.3, f64::from(1.0f32 / 30.), 6721, false);
        }
        assert_eq!(track.ticks, 6552);
        track.advance(key, 1.3, f64::from(1.0f32 / 30.), 6721, false);
        assert_eq!(track.ticks, 6717);
        track.advance((2, 2), 1.3, f64::from(1.0f32 / 30.), 4161, false);
        assert_eq!(track.ticks, 208);
        track.advance((2, 2), 0., f64::from(1.0f32 / 30.), 4161, false);
        assert_eq!(track.ticks, 208);
        for _ in 0..6 {
            track.advance((3, 1), 1.3, 1. / 71., 4161, false);
        }
        assert_eq!(track.ticks, 6 * 87);
    }
}
