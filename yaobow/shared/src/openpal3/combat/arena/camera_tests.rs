use super::*;
use crate::openpal3::{
    combat::{
        battle::{AttackPattern, BattleState, PhysicalActor},
        camera::{Ending, EndingCamera},
        presentation_host::lineup_tests::{hud_context, render},
        timeline::Opening,
        trial::TrialInput,
        ui::{BattleUi, BattleUiCommand, aim},
        weapons,
    },
    scene::create_mv3_entity,
    states::stats::{Attributes, Resources},
    ui_art::fixture,
};
use crate::scripting::sce::project_world_point;
use radiance::math::Mat44;

fn view(arena: &BattleArena) -> Mat44 {
    let camera = arena.scene.camera();
    Mat44::multiplied(
        camera.projection_matrix(),
        &Mat44::inversed(camera.transform().matrix()),
    )
}

fn preview(arena: &BattleArena, [w, h]: [f32; 2], stage: &str) {
    if std::env::var_os("PAL3_UI_PREVIEW").is_none() {
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui/previews");
    std::fs::create_dir_all(&dir).unwrap();
    render(arena, w as u32, h as u32, 0)
        .save(dir.join(format!("m02-{stage}-{w}x{h}.png")))
        .unwrap();
}

#[test]
#[ignore = "uses PAL3_ASSET_PATH and the shipped M02 combat scene"]
fn shipped_jiulong_battle_camera() {
    for size @ [w, h] in [[1280., 768.], [960., 544.]] {
        let (mut ctx, font) = hud_context(w);
        ctx.io_mut().display_size = size;
        let assets = fixture::shipped();
        let config = ArenaConfig::load(&assets).unwrap();
        let select = config.select("m02", "1", 7).unwrap();
        assert_eq!(select.name, "z08");
        let mut places = [None; ACTOR_SLOTS];
        // Match the two party positions in the PC reference on wind terrain.
        // Enemy seats follow the actual M02/1 Vita log, independent of that roll.
        for (slot, seat) in [(0, 1), (1, 2), (7, 3), (8, 4), (10, 6)] {
            places[slot] = Some(seat);
        }
        let (mut arena, mut entry) =
            BattleArena::load_ordinary_entry(&assets, &config, select, &places, w / h).unwrap();
        let data = assets.stats_data();
        let enemy = data.combat_role(7305).unwrap().model.as_str();
        for (slot, body) in [(0, "101"), (1, "104"), (7, enemy), (8, enemy), (10, enemy)] {
            let entity = create_mv3_entity(
                assets.clone(),
                body,
                if slot < 5 { "z04" } else { "z1" },
                format!("camera-{slot}"),
                true,
            )
            .unwrap();
            arena.add_actor(slot, entity.clone()).unwrap();
            if let Some(id) = [6603, 82201].get(slot) {
                weapons::attach(&assets, &arena.scene, slot, entity, data.item(*id).unwrap())
                    .unwrap();
            }
        }
        arena.scene.set_active(true);
        arena.scene.load();
        arena.scene.update(0.);
        weapons::synchronize(&arena.scene);
        arena.scene.update(0.);
        assert!(
            !entry
                .update_camera(&mut arena.scene.camera_mut(), 0.)
                .unwrap()
        );
        assert!(
            entry
                .update_camera(&mut arena.scene.camera_mut(), 1.)
                .unwrap()
        );
        let end = view(&arena);
        arena.frame_formation(true);
        let ordinary = view(&arena);
        assert_eq!(ordinary.floats(), end.floats());
        preview(&arena, size, "battle");
        let check = |p, x: f32, y: f32| {
            let [px, py] = project_world_point(&view(&arena), p, size).unwrap();
            eprintln!("{w} {px:.1} {py:.1}");
            assert!(
                (px - w * 0.5 - (x - 640.) * h / 768.).abs() < 4. && (py - y * h / 768.).abs() < 4.
            );
        };
        check(arena.rest_positions[0].unwrap(), 813., 411.);
        check(arena.rest_positions[1].unwrap(), 1034., 469.);
        // The PC screenshot rolled seats 1, 2 and 4. The Vita log used 3, 4 and 6.
        for (seat, x, y) in [(1, 206., 298.), (2, 322., 210.), (4, 404., 357.)] {
            check(arena.enemy_positions[seat - 1], x, y);
        }
        let actors = std::array::from_fn(|slot| {
            places[slot].map(|_| {
                let hp = if slot < 5 { 112 } else { 60 };
                let mut actor = PhysicalActor::new(
                    4,
                    Attributes {
                        hp,
                        attack: 45,
                        speed: 4,
                        ..Default::default()
                    },
                    Resources { hp, qi: 0, mp: 0 },
                );
                actor.normal_attack = 924;
                actor
            })
        });
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 0);
        battle.set_formation(places, [AttackPattern::Single; ACTOR_SLOTS]);
        let commands = BattleCommands::new(battle);
        for slot in [7, 8, 10] {
            let (top, feet) = aim::head(ctx.frame(), &arena, slot).unwrap();
            assert!(top[1] > 0. && top[1] < feet[1] && feet[1] < h);
            ctx.render();
            ctx.io_mut().mouse_pos = [(top[0] + feet[0]) * 0.5, (top[1] + feet[1]) * 0.5];
            let mut menu = BattleUi::default();
            menu.assets = Some(assets.clone());
            assert!(menu.select_source(&commands, 0) && menu.begin_attack(&commands));
            for down in [false, true, false] {
                ctx.io_mut().mouse_down[0] = down;
                let ui = ctx.frame();
                menu.target_markers(ui, &commands, &arena, None, &TrialInput::default());
                let draw = ctx.render();
                if down && slot == 8 && std::env::var_os("PAL3_UI_PREVIEW").is_some() {
                    fixture::capture_on(
                        "m02-target",
                        draw,
                        &font,
                        render(&arena, w as u32, h as u32, 0),
                    );
                }
            }
            assert_eq!(
                menu.take_pending(),
                Some(BattleUiCommand::Attack {
                    source: 0,
                    target: slot
                })
            );
        }
        for slot in [7, 8, 10] {
            let actor = arena.actor(slot).unwrap();
            actor.set_visible(false);
            for child in actor.children() {
                child.set_visible(false);
            }
        }
        arena.show_lineup(&assets);
        assert_ne!(view(&arena).floats(), ordinary.floats());
        arena.hide_lineup();
        arena.frame_formation(false);
        assert_eq!(view(&arena).floats(), ordinary.floats());
        let pose = |clip: &str| {
            for slot in [0, 1] {
                let role = RoleController::get_role_controller(arena.actor(slot).unwrap()).unwrap();
                role.inner::<RoleController>()
                    .play_anim(clip, RoleAnimationRepeatMode::Loop);
            }
            weapons::synchronize(&arena.scene);
            arena.scene.update(0.);
        };
        for outcome in [Ending::Defeat, Ending::Victory] {
            let mut ending = EndingCamera::load(&assets, outcome).unwrap();
            if outcome == Ending::Victory {
                ending =
                    ending.with_victory_party(std::array::from_fn(|i| arena.rest_positions[i]));
            }
            assert!(
                !ending
                    .update_camera(&mut arena.scene.camera_mut(), 0.)
                    .unwrap()
            );
            for slot in [0, 1] {
                let p = arena.rest_positions[slot].unwrap();
                let a = project_world_point(&ordinary, p, size).unwrap();
                let b = project_world_point(&view(&arena), p, size).unwrap();
                assert!((a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01);
            }
            if outcome == Ending::Victory {
                assert!(
                    !ending
                        .update_camera(&mut arena.scene.camera_mut(), 1.2)
                        .unwrap()
                );
                for (slot, x, y) in [(0, 663., 480.), (1, 916., 507.)] {
                    let [px, py] = project_world_point(
                        &view(&arena),
                        arena.rest_positions[slot].unwrap(),
                        size,
                    )
                    .unwrap();
                    assert!(
                        (px - w * 0.5 - (x - 640.) * h / 768.).abs() < 4.
                            && (py - y * h / 768.).abs() < 4.
                    );
                }
                pose("z20");
                preview(&arena, size, "victory");
                assert!(
                    ending
                        .update_camera(&mut arena.scene.camera_mut(), 5.)
                        .unwrap()
                );
                for (slot, x, y) in [(0, 403., 536.), (1, 680., 490.)] {
                    let [px, py] = project_world_point(
                        &view(&arena),
                        arena.rest_positions[slot].unwrap(),
                        size,
                    )
                    .unwrap();
                    assert!(
                        (px - w * 0.5 - (x - 640.) * h / 768.).abs() < 4.
                            && (py - y * h / 768.).abs() < 4.
                    );
                }
                pose("z04");
                preview(&arena, size, "experience");
            }
        }
    }
}
