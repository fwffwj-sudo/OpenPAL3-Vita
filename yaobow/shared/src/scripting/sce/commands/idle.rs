use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandIdle {
    idle_sec: f32,
    cur_sec: f32,
    registered: bool,
}

impl SceCommand for SceCommandIdle {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3 {
            return state.fast_forward() || self.poll(delta_sec);
        }
        self.cur_sec += delta_sec;
        self.cur_sec > self.idle_sec
    }
}

impl SceCommandIdle {
    // 0x434CE0 registers an empty timer. Subsequent task ticks check
    // 0x434D20 before 0x434D40 advances it, including a zero-length wait.
    fn poll(&mut self, dt: f32) -> bool {
        if !self.registered {
            self.registered = true;
        } else if self.cur_sec < self.idle_sec {
            self.cur_sec += dt;
        } else {
            return true;
        }
        false
    }

    pub fn new(idle_sec: f32) -> Self {
        Self {
            idle_sec,
            cur_sec: 0.,
            registered: false,
        }
    }
}

#[test]
fn native_timer_removal_matches_task_ticks() {
    for (seconds, dt, tick) in [
        (0.5, 0.25, 4),
        (0.4, 0.25, 4),
        (0., 0.25, 2),
        (1.5, 1. / 60., 93),
        (4.2, 1. / 30., 129),
        (4.2, 1. / 60., 255),
    ] {
        let mut wait = SceCommandIdle::new(seconds);
        for i in 1..=tick {
            assert_eq!(wait.poll(dt), i == tick, "{seconds} at {dt}, tick {i}");
        }
    }
}
