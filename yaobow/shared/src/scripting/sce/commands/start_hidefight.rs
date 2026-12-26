//! Timed field searches in the Yuzhou pawnshop and the Leizhou mansion.
use crate::openpal3::{scene::ScnScene, states::persistent_state::PersistentState};
use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::{comdef::ISceneManager, math::Vec3};

const OUTFITS: [u32; 3] = [6308, 6309, 6310];

fn outfit(state: &PersistentState) -> Option<(usize, usize, i32)> {
    OUTFITS.iter().enumerate().find_map(|(choice, &id)| {
        state.inventory().stacks().iter().enumerate()
            .find(|(_, stack)| stack.id == id && stack.count > 0)
            .map(|(slot, stack)| (choice, slot, stack.count))
    })
}

fn hand_over_outfit(state: &mut PersistentState) -> Option<i32> {
    let (choice, slot, count) = outfit(state)?;
    state.inventory_mut().remove_matching_stack(slot, OUTFITS[choice], count)
        .then_some(choice as i32)
}

#[derive(Debug, Clone)]
pub struct SceCommandStartHideFight;

impl SceCommandStartHideFight {
    pub fn new() -> Self {
        Self
    }
}

impl SceCommand for SceCommandStartHideFight {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3 {
            // 0x4072d0 starts mode 8. Loading a save in Q09/fa reruns
            // 1515, including this command. Only a new attempt starts at
            // zero. Failure clears the previous timer before calling 1702.
            state.global_state_mut().persistent_state_mut().hide_fight_elapsed.get_or_insert(0.);
        } else {
            state.call_proc(1701);
        }
        true
    }
}

impl SceState {
    pub(crate) fn update_hide_fight(
        &mut self,
        scene: &ScnScene,
        layer: usize,
        pos: &Vec3,
        dt: f32,
    ) -> bool {
        // 0x4057bf checks the goal (0x407640) before timeout or detection.
        // 1701 and 1702 own the transfer, story variables and restart.
        let success = {
            let state = self.global_state().persistent_state();
            if state.hide_fight_elapsed.is_none() {
                return false;
            }
            match state.get_global(i16::MIN) {
                Some(30901) if scene.name().eq_ignore_ascii_case("Q01") => outfit(&state).is_some(),
                Some(71000..=71099) if scene.name().eq_ignore_ascii_case("Q09")
                    && scene.sub_name().eq_ignore_ascii_case("fa") =>
                {
                    matches!(scene.nav().cell_at(layer, pos), Some((23..=30, 93..=96)))
                }
                _ => return false,
            }
        };
        let timed_out = {
            let mut state = self.global_state_mut().persistent_state_mut();
            let elapsed = state.hide_fight_elapsed.get_or_insert(0.);
            *elapsed += dt.max(0.);
            *elapsed >= 180.
        };
        if !success && !timed_out && scene.detect_warehouse_guard(layer, pos).is_none() {
            return false;
        }
        self.global_state_mut().persistent_state_mut().hide_fight_elapsed = None;
        if !success {
            self.show_mechanism_notice(if timed_out {
                "时间到了，重新来过。".into()
            } else {
                "被巡守发现了，重新来过。".into()
            });
        }
        self.call_proc(if success { 1701 } else { 1702 });
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandGiveCloth {
    var: i16,
}

impl SceCommandGiveCloth {
    pub fn new(var: i16) -> Self {
        Self { var }
    }
}

impl SceCommand for SceCommandGiveCloth {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3 {
            // 0x438a30. The script awards favor from the returned index.
            let found = hand_over_outfit(&mut state.global_state_mut().persistent_state_mut());
            if let Some(choice) = found {
                super::gameplay::write_script_var(state, self.var, choice);
            }
        }
        true
    }
}

#[test]
fn give_cloth_uses_script_order_and_removes_the_selected_stack_only() {
    let mut state = PersistentState::new("wardrobe".into());
    for id in [6310, 6309, 6307, 6308] {
        state.inventory_mut().add_stack(id, 2);
    }
    for choice in 0..=2 {
        assert_eq!(hand_over_outfit(&mut state), Some(choice));
        assert_eq!(state.inventory().quantity(OUTFITS[choice as usize]), 0);
    }
    assert_eq!(hand_over_outfit(&mut state), None);
    assert_eq!(state.inventory().quantity(6307), 2);
}
