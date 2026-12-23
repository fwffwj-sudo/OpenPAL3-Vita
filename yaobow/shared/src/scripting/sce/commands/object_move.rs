use crate::{
    GameType,
    openpal3::{directors::SceneManagerExtensions, scene::ScnScene},
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::{comdef::ISceneManager, math::Vec3};

#[derive(Clone, Debug)]
pub struct SceCommandObjectMove {
    id: i32,
    delta: Vec3,
    duration: f32,
}

impl SceCommandObjectMove {
    pub fn new(id: i32, x: f32, y: f32, z: f32, duration: f32) -> Self {
        Self {
            id,
            delta: Vec3::new(x, y, z),
            duration,
        }
    }
}

impl SceCommand for SceCommandObjectMove {
    fn update(
        &mut self,
        manager: ComRc<ISceneManager>,
        _: &Ui,
        state: &mut SceState,
        _: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3
            && let Some(component) = manager.scn_scene()
        {
            component
                .inner::<ScnScene>()
                .move_object(self.id, self.delta, self.duration);
        }
        // 0x4378E0 schedules the object action without registering an SCE waiter.
        true
    }
}

#[derive(Clone, Debug)]
pub struct SceCommandCameraFree(i32);

impl SceCommandCameraFree {
    pub fn new(enabled: i32) -> Self {
        Self(enabled)
    }
}

impl SceCommand for SceCommandCameraFree {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            // 0x435380 toggles tracking, leaving the target intact.
            state.field.tracking = self.0 != 0;
        }
        true
    }
}

#[derive(Clone, Debug)]
pub struct SceCommandCameraFocusObject(i32);

impl SceCommandCameraFocusObject {
    pub fn new(id: i32) -> Self {
        Self(id)
    }
}

impl SceCommand for SceCommandCameraFocusObject {
    fn update(
        &mut self,
        manager: ComRc<ISceneManager>,
        _: &Ui,
        state: &mut SceState,
        _: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            state.field.object = manager
                .scn_scene()
                .and_then(|c| c.inner::<ScnScene>().get_root_object(self.0));
        }
        true
    }
}
