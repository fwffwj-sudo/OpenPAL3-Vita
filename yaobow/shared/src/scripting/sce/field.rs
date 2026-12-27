//! PAL3 scene work which runs independently of the script wait list.
use crate::openpal3::{directors::SceneManagerExtensions, scene::ScnScene};
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt, ISceneExt, ISceneManager},
    math::Vec3,
};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct ScriptedField {
    pub camera: Option<CameraPose>,
    pub tracking: bool,
    pub pending_yaw: Option<f32>,
    pub object: Option<ComRc<IEntity>>,
    pub fades: Fades,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CameraPose {
    pub pivot: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub radius: f32,
}

impl CameraPose {
    fn offset(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::scalar_mul(self.radius, &Vec3::new(sy * cp, sp, -cy * cp))
    }

    pub fn from_eye(eye: Vec3, yaw: f32, pitch: f32, radius: f32) -> Self {
        let mut pose = Self {
            pivot: eye,
            yaw,
            pitch,
            radius,
        };
        pose.pivot = Vec3::add(&eye, &pose.offset());
        pose
    }

    pub fn eye(&self) -> Vec3 {
        Vec3::sub(&self.pivot, &self.offset())
    }

    pub fn apply(&self, manager: &ComRc<ISceneManager>) {
        if let Some(scene) = manager.scene() {
            let eye = self.eye();
            scene
                .camera_mut()
                .transform_mut()
                .set_position(&eye)
                .look_at(&self.pivot);
        }
    }

    fn follow(&mut self, target: Vec3, dt: f32) {
        // 0x41C280 keeps a 20-unit separation in either direction.
        let diff = Vec3::sub(&self.pivot, &target);
        let distance = diff.norm();
        if distance <= 0.05 {
            return;
        }
        let step = (20. - distance) * 4.6 * dt;
        self.pivot = if distance + step <= 0. {
            target
        } else {
            Vec3::add(&self.pivot, &Vec3::scalar_mul(step / distance, &diff))
        };
    }
}

// 0x41CC50: all three motions register on the first update. The waiter
// retires one tick after presenting the final sample. Orbit keeps the live
// pivot, pan keeps the eye, and translation keeps the current view angles.
#[derive(Debug, Clone)]
pub(super) struct CameraMotion {
    pub duration: f32,
    pub spent: f32,
    easing: i32,
    start: Option<CameraPose>,
}

impl CameraMotion {
    pub fn new(duration: f32, easing: i32) -> Self {
        Self {
            duration,
            spent: 0.,
            easing,
            start: None,
        }
    }

    pub fn update(
        &mut self,
        pose: &mut CameraPose,
        dt: f32,
        fast: bool,
        sample: impl FnOnce(&mut CameraPose, CameraPose, f32),
    ) -> bool {
        let registering = self.start.is_none();
        let start = *self.start.get_or_insert(*pose);
        if fast || self.duration <= 0. {
            sample(pose, start, 1.);
            return true;
        }
        if registering {
            return false;
        }
        if self.spent >= self.duration {
            return true;
        }
        self.spent = (self.spent + dt).min(self.duration);
        let mut t = self.spent / self.duration;
        if self.easing == 1 {
            t = 0.5 * (1. - (std::f32::consts::PI * t).cos());
        }
        sample(pose, start, t);
        false
    }
}

impl ScriptedField {
    pub fn snap_object(&mut self) {
        if self.tracking
            && let (Some(pose), Some(target)) = (&mut self.camera, &self.object)
        {
            pose.pivot = target.transform().borrow().position();
        }
    }

    pub fn update(
        &mut self,
        manager: &ComRc<ISceneManager>,
        dt: f32,
        fast: bool,
        curtain: &mut f32,
    ) {
        // The native camera tick sees the object's position before this frame's scene tick.
        if self.tracking
            && let (Some(pose), Some(target)) = (&mut self.camera, &self.object)
        {
            pose.follow(target.transform().borrow().position(), dt);
            pose.apply(manager);
        }
        if let Some(component) = manager.scn_scene() {
            component
                .inner::<ScnScene>()
                .advance_object_motion(dt, fast);
        }
        self.fades.advance(dt, fast, curtain);
    }
}

// 0x4BE1A0 registers separate waiters, but 0x4BE460 advances only the
// front fade. In Q05/1602 both black fades are submitted in one batch.
#[derive(Default)]
pub(super) struct Fades {
    queue: VecDeque<Fade>,
    completed: usize,
}

struct Fade {
    fade_in: bool,
    skip_first: bool,
    elapsed: f32,
}

impl Fades {
    pub fn poll(&mut self, ticket: &mut Option<usize>, fade_in: bool) -> bool {
        let seq = ticket.get_or_insert_with(|| {
            let fade = Fade {
                fade_in,
                skip_first: fade_in,
                elapsed: 0.,
            };
            // Repeated requests for the same black transition share the
            // effect and restart it. M04 and Q03 both submit FadeIn.
            if let Some(last) = self.queue.back_mut()
                && last.fade_in == fade_in
            {
                *last = fade;
            } else {
                self.queue.push_back(fade);
            }
            self.completed + self.queue.len()
        });
        *seq <= self.completed
    }

    fn advance(&mut self, dt: f32, fast: bool, curtain: &mut f32) {
        let Some(fade) = self.queue.front_mut() else {
            return;
        };
        if fast {
            *curtain = if self.queue.back().unwrap().fade_in {
                0.
            } else {
                1.
            };
            self.completed += self.queue.len();
            self.queue.clear();
            return;
        }
        // 0x4BE9C0 holds the first black frame. 0x4BDF30 tests the
        // unrounded sum strictly against 2.5, storing elapsed as f32.
        if fade.skip_first {
            *curtain = 1.;
            fade.skip_first = false;
            return;
        }
        let next = f64::from(fade.elapsed) + f64::from(dt);
        fade.elapsed = next.min(2.5) as f32;
        let t = fade.elapsed / 2.5;
        *curtain = if fade.fade_in { 1. - t } else { t };
        if next > 2.5 {
            self.queue.pop_front();
            self.completed += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_uses_native_pivot_and_follow_distance() {
        let mut shot = CameraPose::from_eye(
            Vec3::new(1004.30, 944.67, 3653.38),
            1.20_f32.to_radians(),
            (-23.77_f32).to_radians(),
            2344.,
        );
        shot.follow(Vec3::new(1080.1118, -108.40945, 1858.7703), 1. / 30.);
        let eye = Vec3::sub(&shot.pivot, &shot.offset());
        assert!(Vec3::sub(&eye, &Vec3::new(1008.7784, 928.9682, 3704.1394)).norm() < 0.002);
        for (d, dt, end) in [
            (0.05, 0.1, 0.05),
            (10., 0.1, 14.6),
            (20., 0.1, 20.),
            (80., 0.1, 52.4),
            (80., 0.5, 0.),
        ] {
            shot.pivot = Vec3::new(d, 0., 0.);
            shot.follow(Vec3::new(0., 0., 0.), dt);
            assert!((shot.pivot.x - end).abs() < 0.001);
        }
    }

    #[test]
    fn concurrent_fade_in_waiters_finish_together() {
        for (hz, finish) in [(30, 79), (60, 154)] {
            let mut fades = Fades::default();
            let (mut caller, mut child, mut curtain) = (None, None, 1.);
            for tick in 1..=finish {
                assert_eq!(fades.poll(&mut caller, true), tick == finish);
                if tick >= 2 {
                    assert_eq!(fades.poll(&mut child, true), tick == finish);
                }
                fades.advance(1. / hz as f32, false, &mut curtain);
            }
            assert_eq!(curtain, 0.);
        }
    }

    #[test]
    fn queued_black_fades_match_native_completion_ticks() {
        for (hz, first, second) in [(4, 12, 23), (30, 77, 153), (60, 152, 303)] {
            let mut fades = Fades::default();
            let (mut a, mut b, mut curtain) = (None, None, 1.);
            for i in 1..=second + 1 {
                assert_eq!(fades.poll(&mut a, true), i > first);
                assert_eq!(fades.poll(&mut b, false), i > second);
                fades.advance(1. / hz as f32, false, &mut curtain);
                if i == first {
                    assert_eq!(curtain, 0.);
                }
                if i == second {
                    assert_eq!(curtain, 1.);
                }
            }
        }
    }
}
