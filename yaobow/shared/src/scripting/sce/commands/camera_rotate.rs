use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneExt;
use radiance::comdef::ISceneManager;
use radiance::math::{Transform, Vec3};

#[derive(Debug, Clone)]
pub struct SceCommandCameraRotate {
    to_rot_x: f32,
    to_rot_y: f32,
    duration: f32,
    spent: f32,
    easing: i32,
    start: Option<(f32, f32)>,
}

impl SceCommand for SceCommandCameraRotate {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        delta_sec: f32,
    ) -> bool {
        let fast = state.fast_forward();
        if let Some(pose) = &mut state.field.camera {
            // The original rotation waiter advances on later task ticks.
            // The focus can keep moving the pivot during this rotation.
            let registering = self.start.is_none();
            let (yaw, pitch) = *self.start.get_or_insert((pose.yaw, pose.pitch));
            if !fast && self.duration > 0. {
                if registering {
                    return false;
                }
                if self.spent >= self.duration {
                    return true;
                }
                self.spent = (self.spent + delta_sec).min(self.duration);
            }
            let mut t = if fast || self.duration <= 0. {
                1.
            } else {
                self.spent / self.duration
            };
            if self.easing == 1 {
                t = 0.5 * (1. - (std::f32::consts::PI * t).cos());
            }
            pose.yaw = yaw + (self.to_rot_x.to_radians() - yaw) * t;
            pose.pitch = pitch + (self.to_rot_y.to_radians() - pitch) * t;
            pose.apply(&scene_manager);
            return fast || self.duration <= 0.;
        }
        let scene = scene_manager.scene().unwrap();
        let cam_rot = scene.camera().transform().euler();

        // Agent fast-forward: snap straight to the target orientation and
        // finish this frame instead of easing over `duration`.
        if fast {
            let x_rot = (self.to_rot_x - cam_rot.x).to_radians();
            let y_rot = (self.to_rot_y - cam_rot.y).to_radians();
            let mut c = scene.camera_mut();
            c.transform_mut()
                .rotate_axis_angle(&Vec3::UP, -x_rot)
                .rotate_axis_angle(&Vec3::EAST, -y_rot);
            return true;
        }

        let left = (self.duration - self.spent).abs();
        let (x_rot, y_rot) = if left > Transform::EPS {
            let (mut x, mut y) = (
                (self.to_rot_x - cam_rot.x).to_radians() / left * delta_sec,
                (self.to_rot_y - cam_rot.y).to_radians() / left * delta_sec,
            );
            if x.abs() < Transform::EPS {
                x = 0.;
            }
            if y.abs() < Transform::EPS {
                y = 0.;
            }
            (x, y)
        } else {
            return true;
        };

        {
            let mut c = scene.camera_mut();
            c.transform_mut()
                .rotate_axis_angle(&Vec3::UP, -x_rot)
                .rotate_axis_angle(&Vec3::EAST, -y_rot);
        };

        self.spent += delta_sec;
        self.spent > self.duration
    }
}

impl SceCommandCameraRotate {
    pub fn new(to_rot_x: f32, to_rot_y: f32, duration: f32, easing: i32) -> Self {
        Self {
            to_rot_x,
            to_rot_y,
            duration,
            spent: 0.,
            start: None,
            easing,
        }
    }
}
