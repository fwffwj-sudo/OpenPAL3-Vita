//! Continuous journeys through jumps, moving platforms, story locks and boss exits.
use super::{
    entrance_tests::{walk_into, walk_to, WalkTarget::*},
    pointer_tests::{click, project},
    *,
};
use crate::openpal3::scene::ClickTarget;

const DT: f32 = 1. / 30.;

fn interact(route: &Route, id: u16, pointer: bool) {
    let comp = route.manager.scn_scene().unwrap();
    let scene = comp.inner::<ScnScene>();
    let object = scene.get_root_object(id.into()).unwrap();
    let at = object.transform().borrow().position();
    let layer = route.director.sce_vm().global_state().persistent_state().nav_layer();
    let from = route.director.controlled_role_position().unwrap();
    if pointer {
        let tap = project(route, at);
        let size = route.ui.imgui_context().context_mut().io().display_size;
        let picked = scene.pick_field(layer, 0, tap, size);
        assert!(matches!(picked, Some(ClickTarget::Object(i)) if i == id), "{id}: {picked:?}");
        click(route, tap);
    } else {
        let role = route.manager.get_resolved_role(route.director.sce_vm().state(), -1).unwrap();
        role.transform().borrow_mut().look_at(&Vec3::new(at.x, from.y, at.z));
        route.input.borrow().tap(Key::GamePadEast);
        route.tick(DT);
        route.input.borrow().end_frame();
    }
    for tick in 0..900 {
        if tick % 6 == 3 && route.director.sce_vm().is_busy() {
            route.input.borrow().tap(Key::GamePadEast);
        }
        route.tick(DT);
        route.input.borrow().end_frame();
        if tick > 60 && !route.director.sce_vm().is_busy() && !scene.mechanism_input_locked() {
            let layer = route.director.sce_vm().global_state().persistent_state().nav_layer();
            let p = route.director.controlled_role_position().unwrap();
            assert!(scene.get_distance_to_border_by_scene_coord(layer, &p) > 0., "{id} at {p:?}");
            return;
        }
    }
    panic!("mechanism still busy: {id}");
}

fn enter(route: &Route, layer: usize, event: u32, room: &str) {
    walk_to(route, layer, Event(event));
    route.settle();
    let comp = route.manager.scn_scene().unwrap();
    let scene = comp.inner::<ScnScene>();
    assert_eq!(scene.sub_name(), room, "{event}");
    assert!(route.director.sce_vm().global_state().adv_input_enabled());
}

fn jump(route: &Route, from: (i32, i32), to: (i32, i32)) {
    walk_to(route, 0, Cell(from.0, from.1));
    let comp = route.manager.scn_scene().unwrap();
    let scene = comp.inner::<ScnScene>();
    let target = field_cell(scene, to.0, to.1);
    let start = route.director.controlled_role_position().unwrap();
    let role = route.manager.get_resolved_role(route.director.sce_vm().state(), -1).unwrap();
    role.transform().borrow_mut().look_at(&Vec3::new(target.x, start.y, target.z));
    route.input.borrow().tap(Key::GamePadNorth);
    route.tick(DT);
    route.input.borrow().end_frame();
    assert!(route.director.props.borrow().field_jump.is_some(), "jump {from:?} -> {to:?}");
    for _ in 0..100 {
        route.tick(DT);
        if route.director.props.borrow().field_jump.is_none() { break; }
    }
    let landed = route.director.controlled_role_position().unwrap();
    assert!(Vec3::sub(&landed, &target).norm() < 24., "{from:?} -> {to:?}, {landed:?}");
}

fn active(route: &Route, id: i32) -> bool {
    route.manager.scn_scene().unwrap().inner::<ScnScene>()
        .get_root_object(id).unwrap().visible()
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_tower_key_only_opens_the_matching_lock() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let (route, calls) = walk_into(assets, ui, &slot, "M17", "5", (26, 201), 195, 90400);
        route.settle();
        route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
        walk_to(&route, 0, Cell(155, 159));
        interact(&route, 3, false);
        assert!(active(&route, 3));
        assert!(calls.0.borrow().contains(&500));
        walk_to(&route, 0, Cell(168, 162));
        interact(&route, 22, true);
        assert!(!active(&route, 22));
        let check = || {
            let vm = route.director.sce_vm();
            let state = vm.global_state().persistent_state();
            assert_eq!(state.get_global(-32721), Some(1));
            assert_eq!(state.inventory().quantity(6319), 1);
            assert_eq!(calls.0.borrow().iter().filter(|&&p| p == 502).count(), 1);
        };
        check();
        walk_to(&route, 0, Cell(155, 159));
        interact(&route, 3, false);
        // 500 reads a separate story variable. The key sets -32721
        // for the other lock (501), and cannot open both doors.
        assert!(active(&route, 3));
        check();
        enter(&route, 0, 194, "5");
        enter(&route, 0, 195, "3");
        assert!(active(&route, 3) && !active(&route, 22));
        check();
        enter(&route, 0, 194, "5");
        walk_to(&route, 0, Cell(26, 32));
        route.save();
        drop(route);
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        assert_eq!(route.director.sce_vm().global_state().persistent_state().inventory().quantity(6319), 1);
        // Isolate the other entrance by placing a copy of the reloaded
        // party on the west side, keeping the actual key, flags and loot.
        let core = assets.load_scn_deferred("M17", "3");
        let comp = core.get_component(crate::openpal3::comdef::IScnSceneComponent::uuid()).unwrap()
            .query_interface::<crate::openpal3::comdef::IScnSceneComponent>().unwrap();
        {
            let mut vm = route.director.sce_vm_mut();
            let mut state = vm.global_state_mut().persistent_state_mut();
            state.set_scene_name("M17".into(), "3".into());
            state.set_position(field_cell(comp.inner::<ScnScene>(), 27, 13));
            state.try_save(1).unwrap();
        }
        drop(route);
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        assert!(!active(&route, 22));
        assert!(active(&route, 4));
        interact(&route, 4, false);
        for _ in 0..180 { route.tick(DT); }
        assert!(!route.director.sce_vm().is_busy());
        assert_eq!(calls.0.borrow().iter().filter(|&&id| id == 501).count(), 1);
        assert!(!active(&route, 4));
    });
}

fn operate(route: &Route, id: u16, x: i32, z: i32) {
    walk_to(route, 0, Cell(x, z));
    interact(route, id, false);
}

fn cross_bridges_and_collect_key(route: &Route, calls: &Entrances) {
    route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
    walk_to(route, 0, Cell(54, 8));
    interact(route, 2, false);
    for _ in 0..120 { route.tick(DT); }
    let comp = route.manager.scn_scene().unwrap();
    assert_eq!(comp.inner::<ScnScene>().switch_state(2), 1);
    walk_to(route, 0, Cell(71, 65));
    interact(route, 4, true);
    walk_to(route, 0, Cell(39, 62));
    interact(route, 1, true);
    assert_eq!(comp.inner::<ScnScene>().switch_state(1), 1);
    assert!(calls.0.borrow().contains(&504));
    walk_to(route, 0, Cell(56, 65));
    interact(route, 4, false);
    enter(route, 0, 173, "3");
    assert!(active(route, 23) && active(route, 24));
    walk_to(route, 0, Strip(24, 49));
    enter(route, 1, 176, "4");
    // The two locks downstairs have distinct prerequisites.
    walk_to(route, 0, Cell(214, 80));
    {
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let npc = scene.get_role_entity(11).unwrap();
        let rc = RoleController::get_role_controller(npc.clone()).unwrap();
        assert!(rc.inner::<RoleController>().is_active());
        assert_eq!(rc.inner::<RoleController>().proc_id(), 1201);
        let p = npc.transform().borrow().position();
        let tap = project(route, p);
        click(route, tap);
    }
    for _ in 0..240 {
        if calls.0.borrow().contains(&1201) { break; }
        route.tick(DT);
    }
    assert!(calls.0.borrow().contains(&1201));
    route.play_story_battles(90500, &[]);
    assert_eq!(route.director.sce_vm().global_state().persistent_state().get_global(-32724), Some(1));
    walk_to(route, 0, Cell(122, 40));
    interact(route, 1, false);
    walk_to(route, 0, Cell(205, 21));
    interact(route, 2, false);
    enter(route, 0, 178, "5");
    for (from, to) in [
        ((102, 221), (102, 227)), ((7, 98), (13, 98)), ((112, 16), (112, 23)),
        ((187, 23), (187, 30)), ((35, 41), (28, 41)),
    ] {
        jump(route, from, to);
    }
    enter(route, 0, 195, "3");
    // 1201 gives one key even before the ground pickup for the other lock.
    let keys = || route.director.sce_vm().global_state().persistent_state().inventory().quantity(6319);
    assert_eq!(keys(), 1);
    assert!(active(route, 3));
    operate(route, 3, 155, 159);
    assert!(!active(route, 3));
    walk_to(route, 0, Cell(168, 162));
    assert_eq!(calls.0.borrow().iter().filter(|&&id| id == 500).count(), 1);
    interact(route, 22, false);
    assert_eq!(calls.0.borrow().iter().filter(|&&id| id == 502).count(), 1);
    assert_eq!(keys(), 2);
    enter(route, 0, 194, "5");
    jump(route, (28, 41), (35, 41));
    jump(route, (38, 116), (44, 116));
    enter(route, 0, 180, "6");
}

fn cross_switch_islands(route: &Route) {
    operate(route, 6, 138, 98);
    operate(route, 3, 215, 222);
    operate(route, 10, 167, 214);
    operate(route, 8, 124, 160);
    operate(route, 5, 109, 217);
    operate(route, 8, 85, 179);
    operate(route, 7, 155, 134);
    enter(route, 0, 182, "7");
    for (id, x, z) in [
        (16, 255, 125), (15, 169, 101), (11, 92, 116), (19, 113, 143),
        (14, 198, 193), (21, 175, 217), (13, 187, 300), (21, 186, 277),
        (19, 180, 197), (15, 103, 127), (16, 184, 113),
        (17, 271, 125), (24, 325, 116), (12, 308, 215), (26, 285, 210),
        (10, 268, 294), (27, 285, 325), (9, 326, 266),
    ] {
        operate(route, id, x, z);
    }
    for _ in 0..240 { route.tick(DT); }
    enter(route, 1, 184, "8");
    enter(route, 0, 186, "9");
    for (id, x, z) in [(3, 10, 8), (6, 151, 8), (5, 98, 49), (4, 46, 53)] {
        operate(route, id, x, z);
    }
    enter(route, 0, 188, "10");
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_tower_legacy_switch_positions_allow_a_first_step_after_reload() {
    with_scene_assets(|assets, ui| {
        // Observed on the old automatic approach. Both end in blocked cells.
        for (room, id, at, stuck) in [
            ("6", 5, (109, 217), Vec3::new(-385.00146, 7.226273, 842.97205)),
            ("9", 3, (10, 8), Vec3::new(-738.2581, 80.08836, -1114.3391)),
        ] {
            let slot = TestSlot::new();
            let route = pointer_tests::from_cell(
                &slot, assets, ui, "M17", room, at, Entrances::default(),
            );
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert_eq!(scene.get_distance_to_border_by_scene_coord(0, &stuck), 0.);
            assert!(scene.restore_switch_stand(0, stuck).is_none());
            interact(&route, id, true);
            let safe = route.director.controlled_role_position().unwrap();
            assert_eq!(scene.nav().cell_at(0, &safe), Some(at));
            assert!(scene.restore_switch_stand(0, safe).is_none());
            assert_eq!(scene.switch_state(id), 1);
            {
                let mut vm = route.director.sce_vm_mut();
                let mut state = vm.global_state_mut().persistent_state_mut();
                scene.snapshot_mechanisms(&mut state);
                state.set_position(stuck);
                state.try_save(1).unwrap();
            }
            drop(route);
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), Entrances::default(),
            );
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let p = route.director.controlled_role_position().unwrap();
            assert!((1. ..=24.).contains(&Vec3::sub(&p, &stuck).norm()), "{room} {p:?}");
            assert_eq!(scene.switch_state(id), 1);
            assert_eq!(route.director.sce_vm().global_state().persistent_state().position().x, p.x);
            route.step_toward(-1., 0., 12.);
            assert!(route.director.controlled_role_position().unwrap().x < p.x - 10.);
        }
    });
}

// One checkpoint outside the hall. No warping, event injection or forced
// battle result between the conversation, the tower and the return to town.
#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_tower_start_at_shushan_through_ten_rooms_and_return() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        prepare_story_party(&mut seed, assets, 50);
        seed.set_scene_name("Q08".into(), "q08p".into());
        seed.set_nav_layer(1);
        seed.set_global(i16::MIN, 90300);
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        manager.push_scene(assets.load_scn("Q08", "q08p"));
        let (at, dx, dz) = entrance_tests::approach_on_layer(
            manager.scn_scene().unwrap().inner::<ScnScene>(), 1, 123, (160, 124),
        );
        manager.pop_scene();
        seed.set_position(at);
        seed.try_save(1).unwrap();
        let calls = Entrances::default();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        route.step_toward(dx as f32, dz as f32, 12.);
        route.settle();
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert_eq!(*calls.0.borrow(), [1501, 123, 1503]);
        assert!(scene.sub_name().eq_ignore_ascii_case("hn01"));
        let role = scene.get_role_entity(3).unwrap();
        let rc = RoleController::get_role_controller(role.clone()).unwrap();
        assert_eq!(rc.inner::<RoleController>().proc_id(), 1006);
        route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
        let p = role.transform().borrow().position();
        let tap = project(&route, p);
        click(&route, tap);
        for _ in 0..400 {
            if calls.0.borrow().contains(&1006) { break; }
            route.tick(DT);
        }
        assert!(calls.0.borrow().contains(&1006));
        route.play_story_battles(90500, &[]);
        assert!(calls.0.borrow().contains(&1002));
        enter(&route, 0, 171, "2");
        cross_bridges_and_collect_key(&route, &calls);
        cross_switch_islands(&route);
        walk_to(&route, 0, Event(1001));
        route.play_story_battles(90501, &[[0, 0, 0, 0, 0, 720]]);
        walk_to(&route, 0, Event(196));
        route.play_story_battles(90600, &[]);
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert!(scene.name().eq_ignore_ascii_case("Q08"));
        assert_eq!(calls.0.borrow().iter().filter(|&&pid| pid == 196).count(), 1);
        assert!(scene.sub_name().eq_ignore_ascii_case("q08p"));
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_lava_ghost_town_to_fire_king_and_back() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let (route, calls) = walk_into(
            assets, ui, &slot, "Q14", "Q14", (13, 66), 2047, 120700,
        );
        route.play_story_battles(120700, &[]);
        assert!(calls.0.borrow().contains(&1501));
        {
            let mut vm = route.director.sce_vm_mut();
            let mut state = vm.global_state_mut().persistent_state_mut();
            prepare_story_party(&mut state, assets, 52);
        }
        walk_to(&route, 0, Event(1001));
        route.play_story_battles(120900, &[]);
        operate(&route, 3, 225, 81);
        for (from, to) in [
            ((173, 163), (162, 163)), ((85, 180), (85, 172)),
            ((119, 267), (133, 267)), ((178, 248), (187, 248)),
        ] {
            jump(&route, from, to);
        }
        enter(&route, 0, 101, "2");
        for event in [123,125] {
            enter(&route, 0, event, "2");
            assert_eq!(calls.0.borrow().iter().filter(|&&pid| pid == event).count(), 1);
        }
        enter(&route, 0, 107, "3");
        enter(&route, 0, 111, "4");
        operate(&route, 7, 112, 40);
        enter(&route, 0, 119, "5");
        walk_to(&route, 0, Cell(45, 14));
        {
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let npc = scene.get_role_entity(11).unwrap();
            let rc = RoleController::get_role_controller(npc.clone()).unwrap();
            assert!(rc.inner::<RoleController>().is_active());
            assert_eq!(rc.inner::<RoleController>().proc_id(), 1002);
            let tap = project(&route, npc.transform().borrow().position());
            click(&route, tap);
        }
        for _ in 0..200 {
            if calls.0.borrow().contains(&1002) { break; }
            route.tick(DT);
        }
        assert!(calls.0.borrow().contains(&1002));
        route.play_story_battles(121100, &[[0,0,0,0,0,725]]);
        walk_to(&route, 0, Event(2048));
        route.play_story_battles(121100, &[]);
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert!(scene.name().eq_ignore_ascii_case("Q14"));
        assert_eq!(calls.0.borrow().iter().filter(|&&pid| pid == 2048).count(), 1);
    });
}
