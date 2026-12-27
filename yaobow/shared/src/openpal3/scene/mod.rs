mod actor_tags;
mod bee;
mod collision;
mod cvd_entity;
mod effect;
mod error;
mod field_jump;
mod mechanism;
#[cfg(test)]
pub(crate) mod mechanism_tests;
mod msh_actor;
mod object_motion;
mod path;
mod role_controller;
mod scene;
mod shadow;
mod treasure_mouse;

pub use cvd_entity::create_entity_from_cvd_model;
pub use effect::build_effect;
pub(crate) use effect::{build_campfire, build_snow_barrier};
pub(crate) use field_jump::FieldJump;
pub use mechanism::MechanismState;
pub(crate) use msh_actor::create_animation_from_msh;
#[cfg(test)]
pub(crate) use role_controller::actor_animation_tests::{alpha_test_factory, blink_melee_fixture};
pub(crate) use role_controller::load_mv3_clip;
pub use role_controller::{
    RoleAnimationRepeatMode, RoleController, RoleState, create_animated_mesh_from_mv3,
    create_mv3_entity,
};
pub use scene::{LadderTestResult, ScnScene};
pub(crate) use scene::ClickTarget;
pub use shadow::build_role_shadow;
