use crate::scripting::sce::{SceCommand, SceState};

use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandMusic {
    name: String,
    before_battle: bool,
}

impl SceCommand for SceCommandMusic {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if self.name.to_uppercase() == "NONE" {
            state.global_state_mut().bgm_source().stop();
        } else {
            state.global_state_mut().play_script_bgm(&self.name, self.before_battle);
        }

        true
    }
}

impl SceCommandMusic {
    pub fn new(name: String, _unknown: i32) -> Self {
        Self {
            name,
            before_battle: false,
        }
    }

    pub(crate) fn before(mut self, next: &[u8]) -> Self {
        let next = next.strip_prefix(&[2, 0, 0, 0, 1, 0, 0, 0]).unwrap_or(next);
        self.before_battle = next.starts_with(&80u16.to_le_bytes()) && next.len() >= 28;
        self
    }
}

#[test]
fn script_music_only_claims_an_immediately_following_boss() {
    let mut code = vec![2, 0, 0, 0, 1, 0, 0, 0, 80];
    code.resize(36, 0);
    let cue = SceCommandMusic::new("test".into(), 0);
    assert!(cue.clone().before(&code).before_battle);
    assert!(cue.clone().before(&code[8..]).before_battle);
    assert!(!cue.clone().before(&code[..10]).before_battle);
    code[0] = 1;
    assert!(!cue.before(&code).before_battle);
}
