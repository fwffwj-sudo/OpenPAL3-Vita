mod _let;
mod between;
mod call;
mod camera_default;
mod camera_move;
mod camera_rotate;
mod camera_set;
mod cmp;
mod combat;
mod recipe;
pub use recipe::SceCommandRecipe;
mod dlg;
mod dlg_face;
mod dlg_sel;
mod dlg_time;
mod encamp;
pub use encamp::SceCommandEncamp;
mod entry_row;
mod fade_in;
mod fade_in_white;
mod fade_out;
mod fade_out_white;
mod fop;
mod gameplay;
mod get_appr;
mod get_combat;
mod get_dlg_sel;
mod get_money;
mod get_time_sel;
mod goto;
mod guide_bee;
mod have_item;
mod hy_fly;
mod idle;
mod if_in_team;
mod lk_ghost;
mod load_scene;
mod mechanism;
mod movie;
mod music;
mod nop;
mod object_active;
mod object_move;
mod play_sound;
mod quake;
mod rnd;
mod role_act_auto_stand;
mod role_active;
mod role_ctrl;
mod role_end_action;
mod role_face_role;
mod role_input;
mod role_move_back;
mod role_move_to;
mod role_path_out;
mod role_path_to;
mod role_script;
mod role_set_face;
mod role_set_layer;
mod role_set_pos;
mod role_show_action;
mod role_stop;
mod role_turn_face;
mod script_run_mode;
mod set_bigmap_element;
mod world_map;
mod show_chat_rest;
mod pawnshop;
mod pawnshop_ui;
pub use pawnshop_ui::SceCommandOpenPawnshop;
mod shop;
mod start_hidefight;
mod stop_music;
mod team;
mod testgoto;

pub use _let::SceCommandLet;
pub use between::SceCommandBetween;
pub use call::SceCommandCall;
pub use camera_default::SceCommandCameraDefault;
pub use camera_move::SceCommandCameraMove;
pub use camera_rotate::{SceCommandCameraRotate, SceCommandCameraWag, SceCommandCameraYaw};
pub use camera_set::SceCommandCameraSet;
pub use cmp::{
    SceCommandEq, SceCommandGeq, SceCommandGeq2, SceCommandGt, SceCommandLeq, SceCommandLs,
    SceCommandNeq,
};
pub use combat::{SceCommandCombatBoss, SceCommandCombatSetting};
pub use dlg::SceCommandDlg;
pub use dlg_face::SceCommandDlgFace;
pub use dlg_sel::SceCommandDlgSel;
pub use dlg_time::SceCommandDlgTime;
pub use entry_row::SceCommandEntryRow;
pub use fade_in::SceCommandFadeIn;
pub use fade_in_white::SceCommandFadeInWhite;
pub use fade_out::SceCommandFadeOut;
pub use fade_out_white::SceCommandFadeOutWhite;
pub use fop::SceCommandFop;
pub use gameplay::{
    SceAddOperand, SceCommandAdd, SceCommandFavorRank,
    SceCommandAddItem, SceCommandAddMoney, SceCommandAddSkill, SceCommandAverageLv,
    SceCommandFavorAdd, SceCommandFullRoleAtt, SceCommandFullTeamAtt, SceCommandGetFavor,
    SceCommandPawnshopQuery, SceCommandInTeam, SceCommandLocationNote,
    SceCommandRemoveItem, SceCommandSkiEntry, SceCommandScriptNotice, SceCommandSetRoleAtt, SceCommandDist,
    SceCommandSwitch2Menu, SceCommandMenuEnable, SceCommandUnavailableActivity,
};
pub use get_appr::SceCommandGetAppr;
pub use get_combat::SceCommandGetCombat;
pub use get_dlg_sel::SceCommandGetDlgSel;
pub use get_money::SceCommandGetMoney;
pub use get_time_sel::SceCommandGetTimeSel;
pub use goto::SceCommandGoto;
pub use guide_bee::SceCommandGuideBee;
pub use have_item::SceCommandHaveItem;
pub use hy_fly::{SceCommandHyFly, SceCommandHyMode};
pub use idle::SceCommandIdle;
pub use if_in_team::SceCommandIfInTeam;
pub use lk_ghost::SceCommandLkGhost;
pub use load_scene::{SceCommandLoadScene, SceCommandObjNotLoad};
pub use mechanism::{SceCommandGetSwitch, SceCommandOpenDoor, SceCommandTrigger};
pub use movie::SceCommandMovie;
pub use music::SceCommandMusic;
pub use nop::SceCommandNop;
pub use object_active::SceCommandObjectActive;
pub use object_move::{SceCommandCameraFocusObject, SceCommandCameraFree, SceCommandObjectMove};
pub use play_sound::SceCommandPlaySound;
pub use quake::SceCommandQuake;
pub use rnd::SceCommandRnd;
pub use role_act_auto_stand::SceCommandRoleActAutoStand;
pub use role_active::SceCommandRoleActive;
pub use role_ctrl::SceCommandRoleCtrl;
pub use role_end_action::SceCommandRoleEndAction;
pub use role_face_role::SceCommandRoleFaceRole;
pub use role_input::SceCommandRoleInput;
pub use role_move_back::SceCommandRoleMoveBack;
pub use role_move_to::SceCommandRoleMoveTo;
pub use role_path_out::SceCommandRolePathOut;
pub use role_path_to::SceCommandRolePathTo;
pub use role_script::SceCommandRoleScript;
pub use role_set_face::SceCommandRoleSetFace;
pub use role_set_layer::SceCommandRoleSetLayer;
pub use role_set_pos::SceCommandRoleSetPos;
pub use role_show_action::SceCommandRoleShowAction;
pub use role_stop::SceCommandRoleStop;
pub use role_turn_face::SceCommandRoleTurnFace;
pub use script_run_mode::SceCommandScriptRunMode;
pub use set_bigmap_element::SceCommandSetBigMapElement;
pub(crate) use world_map::{SceCommandSwitchRs, city_flight};
pub use show_chat_rest::SceCommandShowChatRest;
pub use shop::SceCommandOpenShop;
pub use start_hidefight::{SceCommandGiveCloth, SceCommandStartHideFight};
pub use stop_music::SceCommandStopMusic;
pub use team::SceCommandTeam;
pub use testgoto::SceCommandTestGoto;

use radiance::math::{Transform, Vec3};

struct Direction;
impl Direction {
    fn face_target(pose: &mut Transform, target: Vec3, backwards: bool) {
        let at = pose.position();
        // TeamOpen may stack actors. A repeated waypoint or a different
        // floor at the same XZ also gives no yaw. Looking at our own
        // position would zero all three basis vectors, including up.
        let mut aim = Vec3::new(target.x, at.y, target.z);
        if backwards {
            aim.x = at.x + (at.x - target.x);
            aim.z = at.z + (at.z - target.z);
        }
        // PAL3 0x416550 compares the horizontal length against 0x56a9d4.
        // Reuse that tolerance at the end of scripted movement as well.
        const MIN_DISTANCE: f32 = 0.005;
        let (dx, dz) = (aim.x - at.x, aim.z - at.z);
        if dx * dx + dz * dz >= MIN_DISTANCE * MIN_DISTANCE {
            pose.look_at(&aim);
        }
    }

    const NORTH: Vec3 = Vec3 {
        x: 0.,
        y: 0.,
        z: -1.,
    };
    const NORTHEAST: Vec3 = Vec3 {
        x: 1.,
        y: 0.,
        z: -1.,
    };
    const EAST: Vec3 = Vec3 {
        x: 1.,
        y: 0.,
        z: 0.,
    };
    const SOUTHEAST: Vec3 = Vec3 {
        x: 1.,
        y: 0.,
        z: 1.,
    };
    const SOUTH: Vec3 = Vec3 {
        x: 0.,
        y: 0.,
        z: 1.,
    };
    const SOUTHWEST: Vec3 = Vec3 {
        x: -1.,
        y: 0.,
        z: 1.,
    };
    const WEST: Vec3 = Vec3 {
        x: -1.,
        y: 0.,
        z: 0.,
    };
    const NORTHWEST: Vec3 = Vec3 {
        x: -1.,
        y: 0.,
        z: -1.,
    };
}
#[test]
fn role_yaw_uses_the_pc_horizontal_distance_threshold() {
    let mut pose = Transform::new();
    for dx in [0., 0.00499, -0.00499] {
        Direction::face_target(&mut pose, Vec3::new(dx, 50., 0.), false);
        assert_eq!(pose.matrix()[2][2], 1.);
    }
    Direction::face_target(&mut pose, Vec3::new(0.005, -50., 0.), false);
    assert_eq!(pose.matrix()[0][2], -1.);
    assert_eq!(pose.matrix()[1][1], 1.);
    Direction::face_target(&mut pose, Vec3::new(12., -16., 0.), true);
    assert_eq!(pose.matrix()[0][2], 1.);
    assert_eq!(pose.matrix()[1][1], 1.);
}

mod appraisal;
pub use appraisal::SceCommandAppraisal;
