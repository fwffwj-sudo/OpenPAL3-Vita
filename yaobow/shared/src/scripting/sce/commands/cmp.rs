use super::gameplay::read_script_var;
use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Clone)]
pub struct SceCommandCmp<FCmp: Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> {
    var: i16,
    value: i32,
    cmp: FCmp,
}

impl<FCmp: Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> std::fmt::Debug
    for SceCommandCmp<FCmp>
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SceCommandCmp")
            .field("var", &self.var)
            .field("value", &self.value)
            .finish()
    }
}

impl<FCmp: Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> SceCommand for SceCommandCmp<FCmp> {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        let lhs = read_script_var(state, self.var);

        let value = (self.cmp)(&lhs, &self.value);
        state.global_state_mut().fop_state_mut().push_value(value);

        true
    }
}

impl<FCmp: Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> SceCommandCmp<FCmp> {
    pub fn new(var: i16, value: i32, cmp: FCmp) -> Self {
        Self { var, value, cmp }
    }
}

#[allow(non_snake_case)]
pub mod SceCommandEq {
    use super::SceCommandCmp;

    pub fn new(
        var: i16,
        value: i32,
    ) -> SceCommandCmp<impl Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> {
        SceCommandCmp::new(var, value, i32::eq)
    }
}

#[allow(non_snake_case)]
pub mod SceCommandNeq {
    use super::SceCommandCmp;

    pub fn new(
        var: i16,
        value: i32,
    ) -> SceCommandCmp<impl Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> {
        SceCommandCmp::new(var, value, i32::ne)
    }
}

#[derive(Clone, Debug)]
pub struct SceCommandLs(i16, i32);

impl SceCommandLs {
    pub fn new(var: i16, value: i32) -> Self {
        Self(var, value)
    }

    fn compare(&self, lhs: i32, pal3: bool) -> bool {
        if pal3 {
            // PAL3 0x4367cb uses the carry from CMP (SBB, NEG).
            (lhs as u32) < self.1 as u32
        } else {
            lhs < self.1
        }
    }
}

impl SceCommand for SceCommandLs {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        let lhs = read_script_var(state, self.0);
        let result = self.compare(lhs, state.asset_mgr().game() == crate::GameType::PAL3);
        state.global_state_mut().fop_state_mut().push_value(result);
        true
    }
}

#[test]
fn pal3_counter_takes_the_increment_path_only_for_zero_through_two() {
    let ls = SceCommandLs::new(-32720, 3);
    for lhs in [i32::MIN, -1, 0, 1, 2, 3, 4, i32::MAX] {
        assert_eq!(ls.compare(lhs, true), (0..3).contains(&lhs));
        assert_eq!(ls.compare(lhs, false), lhs < 3);
    }
}

#[allow(non_snake_case)]
pub mod SceCommandGt {
    use super::SceCommandCmp;

    pub fn new(
        var: i16,
        value: i32,
    ) -> SceCommandCmp<impl Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> {
        SceCommandCmp::new(var, value, i32::gt)
    }
}

#[allow(non_snake_case)]
pub mod SceCommandLeq {
    use super::SceCommandCmp;

    pub fn new(
        var: i16,
        value: i32,
    ) -> SceCommandCmp<impl Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> {
        SceCommandCmp::new(var, value, i32::le)
    }
}

#[allow(non_snake_case)]
pub mod SceCommandGeq {
    use super::SceCommandCmp;

    pub fn new(
        var: i16,
        value: i32,
    ) -> SceCommandCmp<impl Clone + for<'a, 'b> Fn(&'a i32, &'b i32) -> bool> {
        SceCommandCmp::new(var, value, i32::ge)
    }
}

#[derive(Clone, Debug)]
pub struct SceCommandGeq2(i16, i16);

impl SceCommandGeq2 {
    pub fn new(lhs: i16, rhs: i16) -> Self {
        Self(lhs, rhs)
    }
}

impl SceCommand for SceCommandGeq2 {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        // SCE 10 with two variable operands compares unsigned words (0x436890).
        let lhs = read_script_var(state, self.0) as u32;
        let rhs = read_script_var(state, self.1) as u32;
        state.global_state_mut().fop_state_mut().push_value(lhs >= rhs);
        true
    }
}
