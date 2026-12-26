//! PAL3 SCE 22 and 221. Timer and phase handling adapted from Yaobow
//! 99ff2c94, openpal3/scene/script_action.rs. The scene update runs after
//! the VM. A finished action is observable on the next dispatch.
use super::{
    AnimatedMeshComponent, MV3_MESH_RATE, RoleAnimationRepeatMode, RoleController, RoleState,
};
use crate::openpal3::asset_manager::pal3_actor_frame_delta;
use binrw::BinRead;
use fileformats::mv3::Mv3ActionDesc;
use mini_fs::StoreExt;
use std::io::Read;

const TICKS_PER_SECOND: f64 = 4800.;

#[derive(Clone, Copy)]
pub(super) struct ScriptClip {
    duration: u32,
    hold: Option<u32>,
}

impl ScriptClip {
    fn read(role: &RoleController, name: &str) -> Option<Self> {
        // The last geometry timestamp is not the file's duration. Read
        // only the header and the action table, once per model and clip.
        let path = role.asset_mgr.mv3_path(&role.model_name(), name);
        let mut file = role.asset_mgr.vfs().open(path).ok()?;
        let mut header = [0; 28];
        file.read_exact(&mut header).ok()?;
        if &header[..4] != b"MV3\0" {
            return None;
        }
        let duration = u32::from_le_bytes(header[8..12].try_into().unwrap());
        let count = u32::from_le_bytes(header[24..].try_into().unwrap());
        let mut hold = None;
        for _ in 0..count {
            let event = Mv3ActionDesc::read_le(&mut file).ok()?;
            if event.name.as_str().ok()? == "hold" && event.tick > 0 && event.tick < duration {
                hold = Some(event.tick);
                break;
            }
        }
        Some(Self { duration, hold })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Repeat(i32),
    UntilHold,
    Held,
    Continuing,
    Finished,
}

#[derive(Clone, Copy)]
pub(super) struct ScriptAction {
    clip: ScriptClip,
    phase: Phase,
    elapsed: f32,
    tick: u32,
}

impl ScriptAction {
    fn new(clip: ScriptClip, mode: RoleAnimationRepeatMode) -> Self {
        let phase = match mode {
            RoleAnimationRepeatMode::Repeat(n) => Phase::Repeat(n),
            RoleAnimationRepeatMode::Hold => Phase::UntilHold,
            RoleAnimationRepeatMode::Loop => unreachable!(),
        };
        Self {
            clip,
            phase,
            elapsed: 0.,
            tick: 0,
        }
    }

    fn resume(&mut self) {
        debug_assert_eq!(self.phase, Phase::Held);
        self.phase = Phase::Continuing;
        self.elapsed = 0.;
    }

    fn advance(&mut self, dt: f32) {
        if matches!(self.phase, Phase::Held | Phase::Finished) {
            return;
        }
        // GB+32E0 truncates each scene update to integer animation ticks.
        let step = (f64::from(pal3_actor_frame_delta(dt)) * TICKS_PER_SECOND) as u32;
        self.tick = self.tick.saturating_add(step);
        match self.phase {
            Phase::Repeat(n) => {
                // 0x415E12 uses a separate, unquantized timer for positive
                // repeats, including clips with a hold marker (101/j02).
                let duration = (f64::from(self.clip.duration) / TICKS_PER_SECOND) as f32;
                let duration = f64::from(duration.min(10.));
                let elapsed = f64::from(self.elapsed) + f64::from(dt);
                self.elapsed = elapsed as f32;
                if elapsed >= duration {
                    self.elapsed = (elapsed - duration) as f32;
                    self.phase = if n <= 1 {
                        Phase::Finished
                    } else {
                        Phase::Repeat(n - 1)
                    };
                    self.tick = self.tick.saturating_sub(self.clip.duration);
                }
            }
            Phase::UntilHold => {
                if let Some(hold) = self.clip.hold
                    && self.tick >= hold
                {
                    self.tick = hold;
                    self.phase = Phase::Held;
                } else if self.tick >= self.clip.duration {
                    self.phase = Phase::Finished;
                }
            }
            Phase::Continuing => {
                self.elapsed += dt;
                if self.tick >= self.clip.duration || self.elapsed > 10. {
                    self.phase = Phase::Finished;
                }
            }
            _ => unreachable!(),
        }
    }
}

impl RoleController {
    pub(crate) fn play_script_action(&self, name: &str, mode: RoleAnimationRepeatMode) {
        if !self.is_active() {
            self.set_active(true);
        }
        if !self.try_play_anim(name, mode) {
            // A missing clip must not keep waiting on a previous script.
            self.idle();
            return;
        }
        if mode == RoleAnimationRepeatMode::Loop {
            return;
        }
        let name = self.active_animation_name();
        let clip = *self
            .script_clips
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| ScriptClip::read(self, &name));
        let Some(clip) = clip else { return };
        let mesh = self.active_animation();
        let component = mesh.inner::<AnimatedMeshComponent>();
        component.set_hold_enabled(false);
        // Only this script playback drives the mesh cursor. Other callers
        // (walking, combat, MSH and PAL3A) retain their ordinary clock.
        component.set_frame_delta(|_| 0.);
        self.script_action.set(Some(ScriptAction::new(clip, mode)));
    }

    pub(crate) fn end_script_action(&self) {
        if let Some(mut action) = self.script_action.get()
            && action.phase == Phase::Held
        {
            action.resume();
            self.script_action.set(Some(action));
            self.state.replace(RoleState::PlayingAnimation);
        } else if self.state() == RoleState::AnimationHolding {
            self.continue_anim();
        } else if self.is_active() {
            self.idle();
        }
    }

    pub(super) fn clear_script_action(&self) {
        if self.script_action.take().is_some() {
            self.active_animation()
                .inner::<AnimatedMeshComponent>()
                .set_frame_delta(pal3_actor_frame_delta);
        }
    }

    pub(super) fn advance_script_action(&self, dt: f32) -> bool {
        let Some(mut action) = self.script_action.get() else {
            return false;
        };
        let previous = action.phase;
        action.advance(dt);
        if action.phase == Phase::Finished && self.auto_play_idle() {
            self.idle();
            return true;
        }
        if matches!(previous, Phase::Held | Phase::Finished) {
            return true;
        }
        match action.phase {
            Phase::Finished => {
                self.state.replace(RoleState::AnimationFinished);
            }
            Phase::Held => {
                self.state.replace(RoleState::AnimationHolding);
            }
            Phase::Repeat(n) if action.phase != previous => {
                self.anim_repeat_mode
                    .replace(RoleAnimationRepeatMode::Repeat(n));
                self.replay_anim();
            }
            _ => {}
        }
        let mesh = self.active_animation();
        let component = mesh.inner::<AnimatedMeshComponent>();
        let end = component.morph_animation_length().unwrap_or(0.);
        // With automatic idle off, pin the final pose until the next clip.
        // Returning it to the generic clock here would run its repeats twice.
        let time = if action.phase == Phase::Finished {
            end
        } else {
            (action.tick as f32 / MV3_MESH_RATE).min(end)
        };
        component.reset_morph_last_time();
        component.add_morph_last_time(time);
        self.script_action.set(Some(action));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_repeat_ignores_hold_and_keeps_timer_remainder() {
        // 101/j02. The role updates on the issue tick, before the first poll.
        let clip = ScriptClip {
            duration: 8001,
            hold: Some(5600),
        };
        for hz in [30, 60] {
            let mut action = ScriptAction::new(clip, RoleAnimationRepeatMode::Repeat(2));
            let dt = 1. / hz as f32;
            for age in 1..=(10 * hz / 3 + 1) {
                action.advance(dt);
                let expected = if age <= 5 * hz / 3 {
                    Phase::Repeat(2)
                } else if age <= 10 * hz / 3 {
                    Phase::Repeat(1)
                } else {
                    Phase::Finished
                };
                assert_eq!(action.phase, expected, "{hz} Hz step {age}");
            }
        }
    }

    #[test]
    fn hold_and_resume_use_integer_frame_steps() {
        // Original GB engine, 101/j05. At 25 Hz a float32 dt gives
        // 191 ticks per update, so carrying fractional time would fail.
        let clip = ScriptClip {
            duration: 8001,
            hold: Some(6080),
        };
        for (hz, hold, tail) in [
            (15, 19, 7),
            (24, 31, 10),
            (25, 32, 11),
            (30, 38, 13),
            (40, 51, 17),
            (50, 64, 21),
            (59, 76, 24),
            (60, 76, 25),
            (75, 95, 31),
            (90, 115, 37),
            (120, 152, 49),
            (144, 185, 59),
            (300, 380, 121),
        ] {
            let mut action = ScriptAction::new(clip, RoleAnimationRepeatMode::Hold);
            let dt = 1. / hz as f32;
            for _ in 0..hold {
                assert_eq!(action.phase, Phase::UntilHold);
                action.advance(dt);
            }
            assert_eq!(action.phase, Phase::Held);
            action.advance(12.);
            assert_eq!(action.tick, 6080);
            action.resume();
            for _ in 0..tail {
                assert_eq!(action.phase, Phase::Continuing);
                action.advance(dt);
            }
            assert_eq!(action.phase, Phase::Finished);
        }
    }

    #[test]
    fn variable_steps_discard_frame_fractions_and_restart_at_the_hold_marker() {
        let clip = ScriptClip {
            duration: 8001,
            hold: Some(6080),
        };
        let cases: &[(&[f32], usize, usize)] = &[
            (&[1. / 30., 1. / 60., 0.025, 0.017, 0.0125], 61, 19),
            (&[0.016, 0.017, 0.016, 0.016, 0.017, 0.030], 69, 22),
            (&[0.15, 0.033, 0.01, 0.045], 21, 7),
        ];
        for &(steps, hold, tail) in cases {
            let mut action = ScriptAction::new(clip, RoleAnimationRepeatMode::Hold);
            let mut frames = steps.iter().copied().cycle();
            for dt in frames.by_ref().take(hold) {
                assert_eq!(action.phase, Phase::UntilHold);
                action.advance(dt);
            }
            assert_eq!((action.phase, action.tick), (Phase::Held, 6080));
            // One poll discards the held wait before +803 can resume it.
            action.advance(frames.next().unwrap());
            action.resume();
            for dt in frames.take(tail) {
                assert_eq!(action.phase, Phase::Continuing);
                action.advance(dt);
            }
            assert_eq!(action.phase, Phase::Finished);
        }
    }

    #[test]
    fn missing_hold_finishes_at_end_and_only_resume_has_a_timeout() {
        let clip = ScriptClip {
            duration: 8001,
            hold: None,
        };
        let mut action = ScriptAction::new(clip, RoleAnimationRepeatMode::Hold);
        for _ in 0..50 {
            action.advance(1. / 30.);
        }
        assert_eq!(action.phase, Phase::UntilHold);
        action.advance(1. / 30.);
        assert_eq!(action.phase, Phase::Finished);

        let clip = ScriptClip {
            duration: 120_000,
            hold: Some(480),
        };
        let mut action = ScriptAction::new(clip, RoleAnimationRepeatMode::Hold);
        action.advance(0.1);
        action.resume();
        for _ in 0..40 {
            action.advance(0.25);
        }
        assert_eq!(action.phase, Phase::Continuing);
        action.advance(0.01);
        assert_eq!(action.phase, Phase::Finished);
    }
}
