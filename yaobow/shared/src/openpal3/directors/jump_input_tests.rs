//! One actual controller and pointer crossing in each direction per gap.
use super::*;
use crate::openpal3::{comdef::IScnSceneComponent, scene::ClickTarget};

fn ground_tap(route: &Route, scene: &ScnScene, layer: usize, from: Vec3, to: Vec3) -> Option<[f32; 2]> {
    let world = route.manager.scene().unwrap();
    let camera = world.camera();
    let vp = Mat44::multiplied(camera.projection_matrix(), &Mat44::inversed(camera.transform().matrix()));
    let size = route.ui.imgui_context().context_mut().io().display_size;
    let tap = crate::scripting::sce::project_world_point(&vp, to, size)?.map(f32::floor);
    let ClickTarget::Ground(dest) = scene.pick_field(layer, 0, tap, size)? else { return None };
    let landing = scene.click_jump(layer, from, dest)?;
    (Vec3::sub(&landing, &to).norm() < 24. && Vec3::sub(&landing, &dest).norm() <= 24.
        && scene.test_nav_trigger(layer, &landing).is_none()
        && !scene.test_nav_layer_trigger(layer, &landing)).then_some(tap)
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_jump_all_inputs_both_directions() {
    with_scene_assets(|assets, ui| {
        let mut visited = 0;
        let mut flights = 0;
        let mut failures = vec![];
        for (area, room, layer) in [
            ("M01","1",0), ("M01","2",0), ("M02","1",0), ("M08","1b",0),
            ("M10","2",1), ("M15","3",0), ("M15","b1",0), ("M17","5",0),
            ("M20","1",0), ("M20","3",0),
        ] {
            let slot = TestSlot::new();
            let mut state = PersistentState::new(slot.app().into());
            state.set_scene_name(area.into(), room.into());
            state.set_nav_layer(layer);
            state.set_global(i16::MIN, 10600);
            state.stats_mut().fill_all_resources(&assets.stats_data());
            let samples = {
                let core = assets.load_scn_deferred(area, room);
                let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
                    .query_interface::<IScnSceneComponent>().unwrap();
                let scene = comp.inner::<ScnScene>();
                scene.load_objects_for_test();
                scene.restore_mechanisms(&state);
                let samples = scene.input_jump_samples(layer);
                core.unload();
                samples
            };
            state.set_position(samples.iter().flat_map(|(_,pairs)| pairs).next().unwrap().0);
            state.try_save(1).unwrap();
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), Entrances::default(),
            );
            route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let role = route.manager.get_resolved_role(route.director.sce_vm().state(), -1).unwrap();
            let rc = RoleController::get_role_controller(role.clone()).unwrap();
            let pos = || route.director.controlled_role_position().unwrap();
            let jumping = || route.director.props.borrow().field_jump.is_some();
            assert_eq!(rc.inner::<RoleController>().nav_layer(), layer);
            for (id, pairs) in samples {
                visited += 1;
                // Each side is staged independently. Select visible ground,
                // not the model of a chest or a nearby NPC.
                for (mouse, dt) in [(false, 1. / 30.), (true, 1. / 60.)] {
                    for reverse in [false,true] {
                        let label = format!("{area}/{room} #{id} mouse {mouse} reverse {reverse}");
                        let mut passed = false;
                        for &(a,b) in &pairs {
                            let (from, to) = if reverse { (b,a) } else { (a,b) };
                            assert!(route.director.teleport_controlled_role(from));
                            route.tick(dt);
                            if mouse {
                                let Some(tap) = ground_tap(&route, scene, layer, from, to) else { continue };
                                pointer_tests::click_with_delta(&route, tap, dt);
                            } else {
                                role.transform().borrow_mut().look_at(&Vec3::new(to.x, from.y, to.z));
                                route.input.borrow().tap(Key::GamePadNorth);
                                route.tick(dt);
                                route.input.borrow().end_frame();
                            }
                            assert!(jumping(), "no takeoff {label} {from:?} -> {to:?} at {:?}", pos());
                            let mut airborne = false;
                            for _ in 0..180 {
                                if !jumping() { break; }
                                if scene.get_distance_to_border_by_scene_coord(layer, &pos()) == 0. {
                                    assert_eq!(rc.inner::<RoleController>().active_animation_name(), "c04");
                                    airborne = true;
                                }
                                route.tick(dt);
                            }
                            assert!(airborne && !jumping(), "no flight {label}");
                            assert!(scene.get_distance_to_border_by_scene_coord(layer, &pos()) > 0.);
                            assert!(Vec3::sub(&pos(), &to).norm() <= 24.1, "{label} {to:?} vs {:?}",pos());
                            let saved = route.director.sce_vm().global_state().persistent_state().position();
                            assert!(Vec3::sub(&pos(), &saved).norm() < 0.1);
                            assert!(route.director.sce_vm().global_state().adv_input_enabled());
                            assert!(!scene.mechanism_input_locked());
                            // An unlocked input flag alone does not prove the
                            // player can actually take a step after landing.
                            let walked = [(1.,0.), (-1.,0.), (0.,1.), (0.,-1.)].into_iter().any(|(x, z)| {
                                let goal = Vec3::new(saved.x + 12. * x, saved.y, saved.z + 12. * z);
                                let next = scene.walk_player(layer, saved, goal);
                                if (next.x-saved.x).hypot(next.z-saved.z) < 6.
                                    || scene.test_nav_trigger(layer, &next).is_some()
                                    || scene.test_nav_layer_trigger(layer, &next)
                                {
                                    return false;
                                }
                                route.step_toward(x, z, 12.);
                                (pos().x-saved.x).hypot(pos().z-saved.z) > 5.
                            });
                            assert!(walked, "no exit {label} at {saved:?}");
                            flights += 1;
                            passed = true;
                            break;
                        }
                        if !passed { failures.push(label); }
                    }
                }
            }
        }
        assert!(failures.is_empty(), "skipped {failures:?}");
        assert_eq!((visited, flights), (101, 404));
    });
}
