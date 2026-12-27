use crate::openpal3::directors::SceneManagerExtensions;
use crate::scripting::sce::{SceCommand, SceState};

use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::IEntityExt;
use radiance::comdef::ISceneManager;
use radiance::math::Vec3;

#[derive(Debug, Clone)]
pub struct SceCommandRoleSetFace {
    role_id: i32,
    face_to: Option<Vec3>,
}

impl SceCommand for SceCommandRoleSetFace {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        let Some(face_to) = self.face_to else {
            return true;
        };
        scene_manager.resolve_role_mut_do(state, self.role_id, |e, _r| {
            let position = e.transform().borrow().position();
            let target = Vec3::add(&position, &face_to);

            e.transform().borrow_mut().look_at(&target);
        });
        state.snapshot_if_controlled(&scene_manager, self.role_id);
        true
    }
}

impl SceCommandRoleSetFace {
    pub fn new(role_id: i32, direction: i32) -> Self {
        let face_to = match direction {
            0 => super::Direction::SOUTH,
            1 => super::Direction::SOUTHEAST,
            2 => super::Direction::EAST,
            3 => super::Direction::NORTHEAST,
            4 => super::Direction::NORTH,
            5 => super::Direction::NORTHWEST,
            6 => super::Direction::WEST,
            7 => super::Direction::SOUTHWEST,
            // Both 23 and 210 check 0..=7 before looking up the actor
            // (PAL3 0x436190 / 0x436130). Q05/1006 passes -180 twice.
            _ => return Self { role_id, face_to: None },
        };

        Self {
            role_id,
            face_to: Some(face_to),
        }
    }
}

#[test]
fn script_face_ignores_invalid_octants_including_q05_1006() {
    for direction in [-180, -1, 8, 360] {
        assert!(SceCommandRoleSetFace::new(11, direction).face_to.is_none());
    }
    for direction in 0..8 {
        assert!(SceCommandRoleSetFace::new(11, direction).face_to.is_some());
    }
}
