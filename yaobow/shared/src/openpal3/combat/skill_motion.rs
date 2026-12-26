//! Actor tasks enqueued by the PC skill group (0x4ff840, 0x4ffcb0).
use anyhow::{Context, Result, bail};
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt},
    math::Vec3,
};

use crate::openpal3::scene::{RoleAnimationRepeatMode, RoleController};

use super::super::{
    arena::{BattleArena, rest_yaw},
    battle::BattleState,
    blink_travel::ActorBlinkTravel,
    magic::SpellTargets,
    movement::{ActorTravel, TravelStep, apply_heading},
    timeline::ACTOR_SLOTS,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Route {
    Blink,
    Walk,
    Flight,
}

impl Route {
    fn approach(spell: u32) -> Option<Self> {
        match spell {
            4101 | 4304 => Some(Self::Blink),
            4205 => Some(Self::Flight),
            4505 => Some(Self::Walk),
            _ => None,
        }
    }

    fn home(source: usize) -> Result<Self> {
        match source {
            // 0x4ff1b0 dispatches by actor slot, also for a confused
            // revival of an enemy. Only slots 1, 2 and 3 use special motion.
            0 | 4..=10 => Ok(Self::Walk),
            1 | 3 => Ok(Self::Flight),
            2 => Ok(Self::Blink),
            _ => bail!("Invalid skill return source"),
        }
    }
}

enum Travel {
    Blink(ActorBlinkTravel),
    Other(ActorTravel),
}

#[derive(Clone, Copy)]
enum Stage {
    Approach,
    Return,
    Turn((u64, u64)),
    Done,
}

pub(in crate::openpal3::combat) struct SkillMotion {
    entity: ComRc<IEntity>,
    source: usize,
    travel: Travel,
    stage: Stage,
}

#[derive(Default)]
pub(in crate::openpal3::combat) struct SkillMotionStep {
    pub(in crate::openpal3::combat) finished: bool,
    pub(in crate::openpal3::combat) travel: Option<TravelStep>,
    pub(in crate::openpal3::combat) particle: Option<(u32, Vec3)>,
}

impl SkillMotion {
    pub(super) fn approach(
        arena: &BattleArena,
        battle: &BattleState,
        source: usize,
        spell: u32,
        targets: SpellTargets,
    ) -> Result<Option<Self>> {
        let Some(route) = Route::approach(spell) else {
            return Ok(None);
        };
        // Forced 0x4d9130 repeats can retain -1 and an empty mask.
        // 0x5032fe would index the controller preceding the actor table.
        // Stay in place rather than invent a victim or dereference -1.
        // Keep the skill callback and its resource cost.
        if matches!(targets, SpellTargets::Group(mask) if !mask.contains(&true)) {
            return Ok(None);
        }
        let SpellTargets::Single(target) = targets else {
            bail!("Skill approach requires a single target");
        };
        if source >= 5 || target >= ACTOR_SLOTS {
            bail!("Invalid skill approach slot");
        }
        // 0x503020 uses the target's rest position and both current OBBoxes.
        let destination = arena.melee_contact(battle, source, target)?;
        Self::to_point(
            arena.actor(source).context("Missing skill source")?,
            source,
            destination,
            route,
            Stage::Approach,
        )
        .map(Some)
    }

    pub(in crate::openpal3::combat) fn return_home(
        arena: &BattleArena,
        battle: &BattleState,
        source: usize,
    ) -> Result<Self> {
        let route = Route::home(source)?;
        battle.actor(source).context("Missing skill return actor")?;
        Self::to_point(
            arena.actor(source).context("Missing skill return source")?,
            source,
            arena.rest_positions[source].context("Missing skill rest position")?,
            route,
            Stage::Return,
        )
    }

    fn to_point(
        entity: ComRc<IEntity>,
        source: usize,
        destination: Vec3,
        route: Route,
        stage: Stage,
    ) -> Result<Self> {
        let travel = match route {
            Route::Blink => Travel::Blink(ActorBlinkTravel::new(
                entity.clone(),
                source,
                destination,
                rest_yaw(source),
            )?),
            Route::Flight | Route::Walk if route == Route::home(source)? => {
                Travel::Other(ActorTravel::for_skill(entity.clone(), source, destination)?)
            }
            _ => bail!("Unexpected actor for skill movement"),
        };
        Ok(Self {
            entity,
            source,
            travel,
            stage,
        })
    }

    pub(in crate::openpal3::combat) fn reinitialize(&mut self) -> Result<()> {
        match self.stage {
            Stage::Approach | Stage::Return => match &mut self.travel {
                Travel::Blink(motion) => motion.reinitialize(),
                Travel::Other(motion) => motion.reinitialize(),
            },
            Stage::Turn(_) => {
                self.stage = Stage::Turn(super::CastingPresentation::playback(&self.entity)?);
                Ok(())
            }
            Stage::Done => Ok(()),
        }
    }

    pub(in crate::openpal3::combat) fn advance(
        &mut self,
        delta: f64,
        enabled: bool,
        invulnerable: bool,
    ) -> Result<SkillMotionStep> {
        if !delta.is_finite() || delta < 0. {
            bail!("Invalid skill movement clock");
        }
        let mut step = SkillMotionStep::default();
        match self.stage {
            Stage::Done => step.finished = true,
            Stage::Turn(playback) => {
                // 0x50e0d0 is a second task, even on an in-place return.
                if super::CastingPresentation::playback(&self.entity)? != playback {
                    bail!("Invalidated skill return playback");
                }
                let controller = RoleController::get_role_controller(self.entity.clone())
                    .context("Missing skill return controller")?;
                let role = controller.inner::<RoleController>();
                // 0x50a210 preserves a running loop when the requested
                // name is unchanged, including a zero-length return.
                let clip = if self.source < 5 { "z04" } else { "z1" };
                if (role.active_animation_name() != clip
                    || role.repeat_mode() != RoleAnimationRepeatMode::Loop)
                    && !role.try_play_anim(clip, RoleAnimationRepeatMode::Loop)
                {
                    bail!("Missing skill rest animation");
                }
                apply_heading(
                    &mut self.entity.transform().borrow_mut(),
                    rest_yaw(self.source),
                );
                self.stage = Stage::Done;
                step.finished = true;
            }
            Stage::Approach | Stage::Return => {
                let travel = match &mut self.travel {
                    Travel::Blink(motion) => {
                        let blink = motion.advance(delta, enabled, invulnerable)?;
                        step.particle = blink.particle;
                        blink.travel
                    }
                    Travel::Other(motion) => motion.advance(delta, enabled)?,
                };
                step.travel = Some(travel);
                if travel.finished {
                    if matches!(self.stage, Stage::Approach) {
                        // 0x50a1b0 re-reads condition 23 on approach completion.
                        let controller = RoleController::get_role_controller(self.entity.clone())
                            .context("Missing skill approach controller")?;
                        let role = controller.inner::<RoleController>();
                        if !role.set_model_alpha(invulnerable.then_some(0.44)) {
                            bail!("Cannot restore skill approach alpha");
                        }
                        self.stage = Stage::Done;
                        step.finished = true;
                    } else {
                        self.stage =
                            Stage::Turn(super::CastingPresentation::playback(&self.entity)?);
                    }
                }
            }
        }
        Ok(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::scene::blink_melee_fixture;

    fn check_point(position: Vec3, expected: Vec3) {
        for (x, y) in [
            (position.x, expected.x),
            (position.y, expected.y),
            (position.z, expected.z),
        ] {
            assert!((x - y).abs() < 0.0002, "{x} != {y}");
        }
    }

    #[test]
    fn all_party_slots_return_in_place_then_face_home_on_a_second_scan() {
        let rest = Vec3::new(0., 0., 0.);
        for slot in 0..5 {
            let (entity, controller) = blink_melee_fixture();
            let role = controller.inner::<RoleController>();
            assert!(role.try_play_anim("z01", RoleAnimationRepeatMode::Loop));
            let mut motion = SkillMotion::to_point(
                entity.clone(),
                slot,
                rest,
                Route::home(slot).unwrap(),
                Stage::Return,
            )
            .unwrap();
            let step = motion.advance(0., true, false).unwrap();
            assert!(step.travel.unwrap().finished);
            assert!(!step.finished);
            assert_eq!(role.active_animation_name(), "z01");
            assert!(step.particle.is_none());
            let turn = motion.advance(0., true, false).unwrap();
            assert!(turn.finished && turn.travel.is_none());
            assert_eq!(role.active_animation_name(), "z04");
            let transform = entity.transform();
            let transform = transform.borrow();
            let yaw = transform.matrix()[0][2].atan2(transform.matrix()[2][2]);
            assert!((yaw.to_degrees() - rest_yaw(slot)).abs() < 0.001);
            let playback = role.playback_id();
            assert!(motion.advance(1., true, false).unwrap().finished);
            assert_eq!(role.playback_id(), playback);
        }
        assert_eq!(Route::home(5).unwrap(), Route::Walk);
        assert_eq!(Route::home(10).unwrap(), Route::Walk);
        assert!(Route::home(ACTOR_SLOTS).is_err());
    }

    #[test]
    fn theft_approach_blinks_restores_hidden_alpha_then_walks_back() {
        let (entity, controller) = blink_melee_fixture();
        let role = controller.inner::<RoleController>();
        let contact = Vec3::new(100., 0., 0.);
        let mut approach = SkillMotion::to_point(
            entity.clone(),
            0,
            contact,
            Route::approach(4101).unwrap(),
            Stage::Approach,
        )
        .unwrap();
        let start = approach.advance(0.25, true, false).unwrap();
        assert_eq!(start.particle.unwrap().0, 222);
        assert_eq!(start.travel.unwrap().start_sound.unwrap().name, "we014");
        assert!(!start.finished);
        assert_eq!(role.model_alpha(), Some(0.375));
        let next = approach.advance(0.25, true, true).unwrap();
        assert!(next.particle.is_none());
        assert!(!next.finished);
        check_point(entity.transform().borrow().position(), contact);
        let final_step = approach.advance(0.3, true, true).unwrap();
        assert!(final_step.finished);
        assert_eq!(role.model_alpha(), Some(0.44));
        let mut home = SkillMotion::to_point(
            entity.clone(),
            0,
            Vec3::new(0., 0., 0.),
            Route::home(0).unwrap(),
            Stage::Return,
        )
        .unwrap();
        let walk = home.advance(0.1, true, true).unwrap();
        assert_eq!(walk.travel.unwrap().start_sound.unwrap().name, "we011");
        assert_eq!(role.active_animation_name(), "z03");
        assert!(walk.particle.is_none());
        assert!(!walk.finished);
        check_point(
            entity.transform().borrow().position(),
            Vec3::new(62., 0., 0.),
        );
        assert!(
            home.advance(0.2, true, true)
                .unwrap()
                .travel
                .unwrap()
                .finished
        );
        assert!(home.advance(0., true, true).unwrap().finished);
        assert_eq!(role.active_animation_name(), "z04");
    }

    #[test]
    fn return_turn_will_not_replace_an_intervening_animation_without_resumption() {
        let (entity, controller) = blink_melee_fixture();
        let role = controller.inner::<RoleController>();
        let mut motion = SkillMotion::to_point(
            entity,
            3,
            Vec3::new(0., 0., 0.),
            Route::home(3).unwrap(),
            Stage::Return,
        )
        .unwrap();
        assert!(!motion.advance(0., true, false).unwrap().finished);
        assert!(role.try_play_anim("z05", RoleAnimationRepeatMode::Repeat(1)));
        assert!(motion.advance(0., true, false).is_err());
        assert_eq!(role.active_animation_name(), "z05");
        motion.reinitialize().unwrap();
        assert!(motion.advance(0., true, false).unwrap().finished);
        assert_eq!(role.active_animation_name(), "z04");
    }

    #[test]
    #[ignore = "requires PAL3_MOTION_ORACLE from tools/pal3_party_motion.py"]
    fn pc_party_motion_commands_match_x86() {
        use crate::openpal3::combat::movement::{attack_contact_point, reflected};
        use serde_json::{Value, json};
        use std::collections::BTreeSet;
        let oracle: Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_MOTION_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let callback = |route| match route {
            Route::Blink => "0x50c970",
            Route::Walk => "0x50bcd0",
            Route::Flight => "0x50cde0",
        };
        let mut ids = BTreeSet::new();
        let mut approaches = 0;
        let rows = oracle["skills"].as_array().unwrap();
        for row in rows {
            let spell = row["id"].as_u64().unwrap() as u32;
            let source = row["slot"].as_u64().unwrap() as usize;
            ids.insert(spell);
            if let Some(route) = Route::approach(spell) {
                approaches += 1;
                assert_eq!(row["approach"]["callback"], callback(route), "{spell}");
                let contact = attack_contact_point(
                    Vec3::new(0., 0., 0.),
                    reflected(Vec3::new(300., 0., 400.)),
                    if source == 1 { 15. } else { 25. },
                    35.,
                    false,
                )
                .unwrap();
                let point = reflected(contact);
                assert_eq!(
                    row["approach"]["destination"],
                    json!([point.x, point.y, point.z])
                );
            } else {
                assert!(row["approach"].is_null());
            }
            assert_eq!(
                row["home"]["callback"],
                callback(Route::home(source).unwrap())
            );
            assert_eq!(row["turn"]["motion"], 32);
            assert_eq!(
                row["turn"]["yaw"].as_f64().unwrap() as f32,
                rest_yaw(source)
            );
            assert_eq!(row["cast"]["motion"], if spell == 4101 { 37 } else { 36 });
            let hit = if spell == 4101 {
                [0, 0, 0, 1]
            } else if row["timing"].as_f64().unwrap() == 0. {
                [1, 0, 0, 0]
            } else {
                [0, 1, 0, 0]
            };
            assert_eq!(row["hits"], json!(hit), "{spell}");
        }
        assert_eq!((rows.len(), ids.len(), approaches), (61, 26, 12));
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and the controlled CPU alpha backend"]
    fn pc_party_skill_motion_uses_the_five_battle_models() {
        use crate::openpal3::{
            asset_manager::AssetManager,
            combat::arena::party_battle_model,
            scene::{alpha_test_factory, create_mv3_entity},
        };
        use std::rc::Rc;
        let assets = Rc::new(AssetManager::new(
            alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        for (slot, id) in [(0, 4101), (1, 4205), (2, 4304), (3, 4401), (4, 4505)] {
            let model = party_battle_model(slot).unwrap();
            let entity =
                create_mv3_entity(assets.clone(), model, "z04", format!("body-{model}"), true)
                    .unwrap();
            let controller = RoleController::get_role_controller(entity.clone()).unwrap();
            let role = controller.inner::<RoleController>();
            role.set_active(true);
            role.set_auto_play_idle(false);
            let scene = radiance::scene::CoreScene::create();
            scene.add_entity(entity.clone());
            scene.load();
            let contact = Vec3::new(264., 0., -352.);
            let rest = Vec3::new(0., 0., 0.);
            let mut legs = vec![];
            if let Some(route) = Route::approach(id) {
                legs.push((route, Stage::Approach, contact));
            } else {
                // Slot 3 has no native approach. Exercise a displaced return
                // as well as the zero-distance case in the regular test.
                assert_eq!(slot, 3);
                entity.transform().borrow_mut().set_position(&contact);
            }
            legs.push((Route::home(slot).unwrap(), Stage::Return, rest));
            for (route, stage, destination) in legs {
                let mut motion =
                    SkillMotion::to_point(entity.clone(), slot, destination, route, stage).unwrap();
                let mut finished = false;
                let mut particles = Vec::new();
                let mut starts = Vec::new();
                let mut stops = Vec::new();
                let mut partial = 0;
                for _ in 0..300 {
                    let step = motion.advance(1. / 60., true, false).unwrap();
                    if let Some((id, _)) = step.particle {
                        particles.push(id);
                    }
                    if let Some(travel) = step.travel {
                        starts.extend(travel.start_sound.map(|s| s.name));
                        stops.extend(travel.stop_sound);
                        if (0.01..263.99).contains(&travel.position.x) {
                            partial += 1;
                        }
                    }
                    scene.update(1. / 60.);
                    if step.finished {
                        finished = true;
                        break;
                    }
                }
                assert!(finished, "{model} {route:?}");
                assert_eq!(starts, stops, "{model} {route:?}");
                assert_eq!(starts.len(), 1, "{model} {route:?}");
                if route == Route::Blink {
                    assert_eq!(particles, [if slot == 0 { 222 } else { 221 }]);
                    assert_eq!(partial, 0);
                } else {
                    assert!(particles.is_empty());
                    assert!(partial > 0, "missing moving frames for {model} {route:?}");
                }
                check_point(entity.transform().borrow().position(), destination);
                assert_eq!(role.model_alpha(), None);
            }
            assert_eq!(role.active_animation_name(), "z04");
            scene.unload();
        }
    }
}
