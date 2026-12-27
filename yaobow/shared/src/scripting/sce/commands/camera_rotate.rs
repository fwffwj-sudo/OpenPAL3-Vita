use crate::scripting::sce::{
    SceCommand, SceState,
    field::{CameraMotion, CameraPose},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneExt;
use radiance::comdef::ISceneManager;
use radiance::math::{Transform, Vec3};

#[derive(Debug, Clone)]
pub struct SceCommandCameraRotate {
    to_rot_x: f32,
    to_rot_y: f32,
    motion: CameraMotion,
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
            return self.motion.update(pose, delta_sec, fast, |pose, start, t| {
                pose.yaw = start.yaw + (self.to_rot_x.to_radians() - start.yaw) * t;
                pose.pitch = start.pitch + (self.to_rot_y.to_radians() - start.pitch) * t;
                pose.apply(&scene_manager);
            });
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

        let left = (self.motion.duration - self.motion.spent).abs();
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

        self.motion.spent += delta_sec;
        self.motion.spent > self.motion.duration
    }
}

impl SceCommandCameraRotate {
    pub fn new(to_rot_x: f32, to_rot_y: f32, duration: f32, easing: i32) -> Self {
        Self {
            to_rot_x,
            to_rot_y,
            motion: CameraMotion::new(duration, easing),
        }
    }
}

// op35 takes degree targets like op33, but turns the camera in place.
#[derive(Debug, Clone)]
pub struct SceCommandCameraWag {
    yaw: f32,
    pitch: f32,
    motion: CameraMotion,
}

impl SceCommandCameraWag {
    pub fn new(yaw: f32, pitch: f32, duration: f32, easing: i32) -> Self {
        Self {
            yaw: yaw.to_radians(),
            pitch: pitch.to_radians(),
            motion: CameraMotion::new(duration, easing),
        }
    }
}

impl SceCommand for SceCommandCameraWag {
    fn update(
        &mut self,
        manager: ComRc<ISceneManager>,
        _: &Ui,
        state: &mut SceState,
        dt: f32,
    ) -> bool {
        let fast = state.fast_forward();
        let Some(pose) = &mut state.field.camera else {
            return true;
        };
        self.motion.update(pose, dt, fast, |pose, start, t| {
            *pose = CameraPose::from_eye(
                start.eye(),
                start.yaw + (self.yaw - start.yaw) * t,
                start.pitch + (self.pitch - start.pitch) * t,
                pose.radius,
            );
            pose.apply(&manager);
        })
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandCameraYaw(f32);

impl SceCommandCameraYaw {
    pub fn new(yaw: f32) -> Self {
        Self(yaw)
    }
}

impl SceCommand for SceCommandCameraYaw {
    fn update(
        &mut self,
        manager: ComRc<ISceneManager>,
        _: &Ui,
        state: &mut SceState,
        _: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3 {
            // 0x438D00 writes radians directly. The field camera also needs
            // this heading when the next command releases input.
            if let Some(pose) = &mut state.field.camera {
                pose.yaw = self.0;
                pose.apply(&manager);
            }
            state.field.pending_yaw = Some(self.0);
        }
        true
    }
}
