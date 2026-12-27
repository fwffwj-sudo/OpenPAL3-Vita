use crate::{
    GameType,
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

/// SCE 107 supplies the continuation after the skiing activity. PAL3 has
/// no skiing renderer here yet. Run the supplied callback without awarding
/// any activity rewards or setting the story counters ourselves.
#[derive(Clone, Debug)]
pub struct SceCommandSkiEntry(i32);

impl SceCommandSkiEntry {
    pub fn new(return_proc: i32) -> Self {
        Self(return_proc)
    }
}

impl SceCommand for SceCommandSkiEntry {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3
            && let Ok(id) = u32::try_from(self.0)
            && id != 0
            && state.context().has_proc(id)
            && state.context().current_proc_id() != Some(id)
        {
            state.call_proc(id);
        }
        true
    }
}

/// SCE 147 follows the ending movies. The adventure director owns the
/// current scene until the menu service consumes this one-shot request.
#[derive(Clone, Debug)]
pub struct SceCommandSwitch2Menu;

impl SceCommandSwitch2Menu {
    pub fn new() -> Self {
        Self
    }
}

impl SceCommand for SceCommandSwitch2Menu {
    fn blocks_script(&self) -> bool {
        true
    }

    fn initialize(&mut self, _: ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() == GameType::PAL3 {
            state.global_state_mut().set_adv_input_enabled(false);
            state.request_menu_exit();
        }
    }

    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        state.asset_mgr().game() != GameType::PAL3
    }
}

pub(super) fn read_script_var(state: &mut SceState, var: i16) -> i32 {
    if var < 0 {
        state.global_state().persistent_state().get_global(var)
    } else {
        state.context_mut().get_local(var)
    }.unwrap_or(0)
}

pub(super) fn write_script_var(state: &mut SceState, var: i16, value: i32) {
    if var < 0 {
        state.global_state_mut().persistent_state_mut().set_global(var, value);
    } else {
        state.context_mut().set_local(var, value);
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SceAddOperand {
    Immediate(i32),
    Variable(i16),
}

#[derive(Clone, Debug)]
pub struct SceCommandAdd(pub i16, pub SceAddOperand);

impl SceCommandAdd {
    fn sum(&self, mut read: impl FnMut(i16) -> i32) -> i32 {
        let lhs = read(self.0);
        let rhs = match self.1 {
            SceAddOperand::Immediate(value) => value,
            SceAddOperand::Variable(var) => read(var),
        };
        lhs.wrapping_add(rhs)
    }
}

impl SceCommand for SceCommandAdd {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let sum = self.sum(|var| read_script_var(state, var));
            write_script_var(state, self.0, sum);
        }
        true
    }
}

#[test]
fn add_reads_both_operands_before_the_wrapping_write() {
    use SceAddOperand::*;
    let increment = SceCommandAdd(-32722, Immediate(1));
    assert_eq!(increment.sum(|_| i32::MAX), i32::MIN);
    let mixed = SceCommandAdd(1, Variable(-32720));
    assert_eq!(mixed.sum(|var| if var == 1 { 2 } else { 5 }), 7);
    assert_eq!(SceCommandAdd(0, Variable(0)).sum(|_| i32::MIN), 0);
}

#[derive(Clone, Debug)]
pub struct SceCommandDist(i16, i16);

impl SceCommandDist {
    pub fn new(dest: i16, other: i16) -> Self {
        Self(dest, other)
    }
}

impl SceCommand for SceCommandDist {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            // SCE 130 overwrites the first variable. M24 reloads its favor
            // before comparing the two original values a second time.
            let lhs = read_script_var(state, self.0);
            let rhs = read_script_var(state, self.1);
            write_script_var(state, self.0, lhs.wrapping_sub(rhs).wrapping_abs());
        }
        true
    }
}

#[derive(Clone, Debug)]
pub struct SceCommandGetFavor(i16, i32);

impl SceCommandGetFavor {
    pub fn new(var: i16, role: i32) -> Self { Self(var, role) }
}

impl SceCommand for SceCommandGetFavor {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let favor = state.global_state().persistent_state().favor(self.1);
            write_script_var(state, self.0, favor);
        }
        true
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SceCommandFavorRank {
    Highest(i16),
    Lowest(i16),
}

impl SceCommandFavorRank {
    fn result(self, favor: impl Fn(i32) -> i32) -> (i16, i32) {
        // 0x4376a0 / 0x4376f0 use signed comparisons and keep the first tie.
        // The initial role also survives when nobody beats the sentinel.
        let (var, mut role, mut best) = match self {
            Self::Highest(var) => (var, 1, -10000),
            Self::Lowest(var) => (var, 0, 10000),
        };
        for candidate in [1, 2, 3, 5] {
            let value = favor(candidate);
            if match self {
                Self::Highest(_) => value > best,
                Self::Lowest(_) => value < best,
            } {
                role = candidate;
                best = value;
            }
        }
        (var, role)
    }
}

impl SceCommand for SceCommandFavorRank {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let (var, role) = self.result(|id| state.global_state().persistent_state().favor(id));
            write_script_var(state, var, role);
        }
        true
    }
}

#[test]
fn favor_rank_skips_roles_zero_and_four_and_preserves_native_ties_and_limits() {
    use SceCommandFavorRank::*;
    for (values, high, low) in [
        ([0; 6], 1, 1),
        ([i32::MIN, 0, -4, 8, i32::MAX, -4], 3, 2),
        ([0, -2, 5, 5, -9, -3], 2, 5),
        ([0, 1, 2, 3, 10, 4], 5, 1),
        ([0, -10001, -10000, -10000, 0, i32::MIN], 1, 5),
        ([10000; 6], 1, 0),
    ] {
        assert_eq!(Highest(0).result(|id| values[id as usize]), (0, high));
        assert_eq!(Lowest(-5).result(|id| values[id as usize]), (-5, low));
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SceCommandMenuEnable {
    Sword(i32),
    Handbook(i32),
}

impl SceCommand for SceCommandMenuEnable {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let mut saved = state.global_state_mut().persistent_state_mut();
            match *self {
                Self::Sword(value) => saved.set_sword_enabled(value != 0),
                Self::Handbook(value) => saved.set_handbook_enabled(value != 0),
            }
        }
        true
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SceCommandPawnshopQuery {
    Rank(i16),
    Policy(i16),
    Term(i16),
    Interest(i16),
    Forfeiture(i16),
}

impl SceCommandPawnshopQuery {
    fn read(self, shop: &super::pawnshop::PawnshopState) -> Option<(i16, i32)> {
        let (var,value,max) = match self {
            Self::Rank(_) if !(0..=crate::openpal3::states::pawnshop::MAX_PRINCIPAL).contains(&shop.principal) => return None,
            Self::Rank(var) => (var, shop.grade(), 4),
            Self::Policy(var) => (var, shop.policy, 3),
            Self::Term(var) => (var, shop.term, 2),
            Self::Interest(var) => (var, shop.interest, 2),
            Self::Forfeiture(var) => (var, shop.forfeiture, 2),
        };
        (value <= max).then_some((var, value as i32))
    }
}

impl SceCommand for SceCommandPawnshopQuery {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        let value = self.read(&state.global_state().persistent_state().pawnshop);
        if let Some((var, value)) = value {
            write_script_var(state, var, value);
        }
        true
    }
}

/// Temporary exits until the corresponding PAL3 activities are playable.
/// Never synthesize a win, loss, fee, reward or UI event.
#[derive(Clone, Copy, Debug)]
pub enum SceCommandUnavailableActivity {
    Flies,
    Cave,
    Forge(i32),
    Encamp(i32),
    Investment,
}

impl SceCommandUnavailableActivity {
    pub(crate) fn resume(self, ctx: &mut crate::scripting::sce::vm::SceProcContext) -> bool {
        match self {
            // Skip the post-game boast. Both choices end at RoleInput(1).
            Self::Flies => ctx.resume_at_checked_exit(681, 224, 316, 308, &[27, 1]),
            // The decline branch leaves the cave via 122, then restores input.
            Self::Cave => ctx.resume_at_checked_exit(
                1001, 832, 1236, 1096, &[26, 16, 122, 27, 1, 3, 1236],
            ),
            // The operand is only dispatched by a specific event in UI 3.
            Self::Forge(_) | Self::Investment | Self::Encamp(_) => true,
        }
    }
}

impl SceCommand for SceCommandUnavailableActivity {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() != GameType::PAL3 {
            return true;
        }
        if !self.resume(state.context_mut().current_proc_context_mut()) {
            log::warn!("PAL3 {self:?} exit did not match this script, keeping the next PC");
        }
        let notice = match self {
            Self::Flies => "打苍蝇暂未开放。",
            Self::Investment => "新安当投资暂未开放。",
            Self::Encamp(direction) => {
                log::info!("PAL3 encampment activity unavailable, site {direction}");
                "宿营小游戏暂未开放。"
            }
            Self::Cave => {
                // FadeOut immediately precedes Start_Wolf.
                state.set_curtain(0.);
                "山洞之狼暂未开放。"
            }
            Self::Forge(callback) => {
                log::info!("PAL3 forge UI unavailable, skipping event callback {callback}");
                "冶炼暂未开放。"
            }
        };
        state.show_mechanism_notice(notice.into());
        true
    }
}

#[test]
fn pawnshop_queries_read_each_destination_and_skip_unknown_values() {
    use SceCommandPawnshopQuery::*;
    let mut shop = super::pawnshop::PawnshopState::default();
    assert_eq!(Rank(-4).read(&shop), Some((-4, 0)));
    assert_eq!(Term(1).read(&shop), Some((1, 1)));
    assert_eq!(Interest(2).read(&shop), Some((2, 1)));
    assert_eq!(Forfeiture(3).read(&shop), Some((3, 1)));
    assert_eq!(Policy(4).read(&shop), Some((4, 0)));
    shop.principal = 375_000;
    shop.policy = 2;
    shop.interest = 0;
    shop.forfeiture = 2;
    shop.term = 3;
    assert_eq!(Rank(-4).read(&shop), Some((-4, 3)));
    assert_eq!(Policy(4).read(&shop), Some((4, 2)));
    assert_eq!(Interest(2).read(&shop), Some((2, 0)));
    assert_eq!(Forfeiture(3).read(&shop), Some((3, 2)));
    assert_eq!(Term(1).read(&shop), None);
    shop.principal = -1;
    assert_eq!(Rank(-4).read(&shop), None);
}

#[derive(Clone, Debug)]
pub struct SceCommandLocationNote(String);

impl SceCommandLocationNote {
    pub fn new(text: String) -> Self { Self(text) }
}

impl SceCommand for SceCommandLocationNote {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            state.show_location_note(&self.0);
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandAddSkill {
    role_id: i32,
    skill_id: i32,
}

impl SceCommandAddSkill {
    pub fn new(role_id: i32, skill_id: i32) -> Self {
        Self { role_id, skill_id }
    }
}

impl SceCommand for SceCommandAddSkill {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let data = state.asset_mgr().stats_data();
            if !state
                .global_state_mut()
                .persistent_state_mut()
                .magic_mut()
                .learn(self.role_id, self.skill_id as u32, &data)
            {
                log::warn!(
                    "AddSkill: unsupported PAL3 role/skill {}/{}",
                    self.role_id,
                    self.skill_id
                );
            }
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandInTeam {
    role_id: i32,
    enabled: i32,
}

impl SceCommandInTeam {
    pub fn new(role_id: i32, enabled: i32) -> Self {
        Self { role_id, enabled }
    }
}

impl SceCommand for SceCommandInTeam {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let valid = state
                .global_state_mut()
                .persistent_state_mut()
                .party_mut()
                .set_in_team(self.role_id, self.enabled != 0);
            if !valid {
                log::warn!("InTeam: invalid PAL3 party role {}", self.role_id);
            }
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandAddMoney {
    amount: i32,
}

#[derive(Debug, Clone)]
pub struct SceCommandFavorAdd {
    role_id: i32,
    amount: i32,
}

impl SceCommandFavorAdd {
    pub fn new(role_id: i32, amount: i32) -> Self {
        Self { role_id, amount }
    }
}

impl SceCommand for SceCommandFavorAdd {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            state
                .global_state_mut()
                .persistent_state_mut()
                .add_favor(self.role_id, self.amount);
        }
        true
    }
}

impl SceCommandAddMoney {
    pub fn new(amount: i32) -> Self {
        Self { amount }
    }
}

impl SceCommand for SceCommandAddMoney {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            state
                .global_state_mut()
                .persistent_state_mut()
                .add_money(self.amount);
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandSetRoleAtt(i32, i32, i32);

impl SceCommandSetRoleAtt {
    pub fn new(role: i32, selector: i32, value: i32) -> Self { Self(role, selector, value) }
}

impl SceCommand for SceCommandSetRoleAtt {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let Self(role, selector, value) = *self;
            let applied = state.global_state_mut().persistent_state_mut().stats_mut()
                .set_script_resource(role, selector, value);
            log::info!("PAL3 SCE 41: role {role}, resource {selector}, value {value}, applied {applied}");
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandScriptNotice(String);

impl SceCommandScriptNotice {
    pub fn new(text: String) -> Self { Self(text) }
}

impl SceCommand for SceCommandScriptNotice {
    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        // 0x410360 appends type-1 notices at 24-pixel intervals. Q12/1302
        // issues three in the same frame, so a single popup loses two lines.
        if state.asset_mgr().game() == GameType::PAL3 {
            state.show_reward_notices(vec![self.0.clone()]);
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandFullRoleAtt {
    role_id: i32,
    attribute: i32,
}

impl SceCommandFullRoleAtt {
    pub fn new(role_id: i32, attribute: i32) -> Self {
        Self { role_id, attribute }
    }
}

impl SceCommand for SceCommandFullRoleAtt {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let data = state.asset_mgr().stats_data();
            if !state
                .global_state_mut()
                .persistent_state_mut()
                .restore_attribute(self.role_id, self.attribute, &data)
            {
                log::warn!(
                    "FullRoleAtt: invalid role/attribute {}/{}",
                    self.role_id,
                    self.attribute
                );
            }
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandFullTeamAtt;

impl SceCommandFullTeamAtt {
    pub fn new() -> Self {
        Self
    }
}

impl SceCommand for SceCommandFullTeamAtt {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let data = state.asset_mgr().stats_data();
            state
                .global_state_mut()
                .persistent_state_mut()
                .restore_team_attributes(&data);
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandAverageLv {
    role_id: i32,
    offset: i32,
}

impl SceCommandAverageLv {
    pub fn new(role_id: i32, offset: i32) -> Self {
        Self { role_id, offset }
    }
}

impl SceCommand for SceCommandAverageLv {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let data = state.asset_mgr().stats_data();
            if !state
                .global_state_mut()
                .persistent_state_mut()
                .average_level(self.role_id, self.offset, &data)
            {
                log::warn!("AverageLv: invalid PAL3 party role {}", self.role_id);
            }
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandAddItem {
    item_id: i32,
    count: i32,
}

impl SceCommandAddItem {
    pub fn new(item_id: i32, count: i32) -> Self {
        Self { item_id, count }
    }
}

impl SceCommand for SceCommandAddItem {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let data = state.asset_mgr().stats_data();
            if !state.global_state_mut().persistent_state_mut().add_item(
                self.item_id,
                self.count,
                &data,
            ) {
                log::warn!("AddItem: unknown PAL3 item {}", self.item_id);
            }
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct SceCommandRemoveItem {
    item_id: i32,
}

impl SceCommandRemoveItem {
    pub fn new(item_id: i32) -> Self {
        Self { item_id }
    }
}

impl SceCommand for SceCommandRemoveItem {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == GameType::PAL3 {
            let data = state.asset_mgr().stats_data();
            if !state
                .global_state_mut()
                .persistent_state_mut()
                .remove_item(self.item_id, &data)
            {
                log::warn!("RemoveItem: unknown PAL3 item {}", self.item_id);
            }
        }
        true
    }
}
