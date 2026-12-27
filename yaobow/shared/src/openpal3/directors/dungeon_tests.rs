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
fn shipped_tower_west_lock_refuses_from_the_far_side_without_crossing() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.stats_mut().fill_all_resources(&assets.stats_data());
        seed.set_scene_name("M17".into(), "3".into());
        seed.set_global(i16::MIN, 90400);
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        manager.push_scene(assets.load_scn("M17", "3"));
        seed.set_position(field_cell(manager.scn_scene().unwrap().inner::<ScnScene>(), 19, 13));
        manager.pop_scene();
        seed.try_save(1).unwrap();
        let calls = Entrances::default();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        let comp = route.manager.scn_scene().unwrap();
        let scn = comp.inner::<ScnScene>();
        let from = route.director.controlled_role_position().unwrap();
        let far = field_cell(scn, 27, 13);
        assert!(scn.crosses_scripted_lock(0, 501, from, far));
        assert!(!scn.crosses_scripted_lock(0, 500, from, far));
        interact(&route, 4, false);
        assert_eq!(calls.0.borrow().iter().filter(|&&id| id == 501).count(), 1);
        assert!(active(&route, 4));
        let p = route.director.controlled_role_position().unwrap();
        assert!(scn.nav().cell_at(0, &p).unwrap().0 < 22, "crossed a locked gate");
        walk_to(&route, 0, Cell(15, 13));
    });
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
        let comp = route.manager.scn_scene().unwrap();
        let scn = comp.inner::<ScnScene>();
        let p = route.director.controlled_role_position().unwrap();
        assert!(scn.nav().cell_at(0, &p).unwrap().0 > 151, "crossed a locked gate");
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
        let comp = route.manager.scn_scene().unwrap();
        let scn = comp.inner::<ScnScene>();
        assert!(!scn.crosses_scripted_lock(0, 501, field_cell(scn, 27, 13), field_cell(scn, 19, 13)));
        walk_to(&route, 0, Cell(19, 13));
    });
}

fn operate(route: &Route, id: u16, x: i32, z: i32) {
    walk_to(route, 0, Cell(x, z));
    interact(route, id, false);
}

fn lead(route: &Route, wanted: i32) {
    for _ in 0..5 {
        if route.director.sce_vm().global_state().role_controlled() == wanted {
            return;
        }
        route.input.borrow().tap(Key::GamePadR);
        route.tick(DT);
        route.input.borrow().end_frame();
        route.tick(DT);
    }
    panic!("cannot select party member {wanted}");
}

fn clear_barrier(route: &Route, id: u16, x: i32, z: i32) {
    assert!(active(route, id.into()));
    operate(route, id, x, z);
    assert!(!active(route, id.into()), "barrier {id} remained");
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
    lead(route, 3);
    clear_barrier(route, 16, 41, 100);
    clear_barrier(route, 17, 24, 140);
    lead(route, 0);
    walk_to(route, 0, Strip(24, 49));
    enter(route, 1, 176, "4");
    clear_barrier(route, 13, 127, 210);
    clear_barrier(route, 10, 197, 57);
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
    clear_barrier(route, 12, 74, 113);
    clear_barrier(route, 11, 46, 71);
    walk_to(route, 0, Cell(122, 40));
    interact(route, 1, false);
    clear_barrier(route, 8, 142, 24);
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
    lead(route, 1);
    clear_barrier(route, 11, 175, 66);
    lead(route, 0);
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
        lead(&route, 2);
        clear_barrier(&route, 23, 123, 48);
        lead(&route, 3);
        clear_barrier(&route, 6, 223, 41);
        lead(&route, 0);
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
        lead(&route, 3);
        clear_barrier(&route, 12, 182, 77);
        enter(&route, 0, 107, "3");
        enter(&route, 0, 111, "4");
        clear_barrier(&route, 6, 148, 19);
        lead(&route, 0);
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

fn climb(route: &Route, from: (i32, i32), to: (i32, i32)) {
    walk_to(route, 0, Cell(from.0, from.1));
    route.input.borrow().tap(Key::GamePadEast);
    route.tick(DT);
    route.input.borrow().end_frame();
    assert!(route.director.props.borrow().ladder.is_some(), "{from:?}");
    for _ in 0..720 {
        if route.director.props.borrow().ladder.is_none() { break; }
        route.tick(DT);
    }
    let comp = route.manager.scn_scene().unwrap();
    let p = route.director.controlled_role_position().unwrap();
    assert_eq!(comp.inner::<ScnScene>().nav().cell_at(0, &p), Some(to));
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_creek_from_yuzhou_through_jiulong_to_binhua() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let (route, calls) = walk_into(
            assets, ui, &slot, "Q01", "x", (194, 190), 2003, 11200,
        );
        route.play_story_battles(11200, &[]);
        {
            let mut vm = route.director.sce_vm_mut();
            let mut state = vm.global_state_mut().persistent_state_mut();
            prepare_story_party(&mut state, assets, 12);
            for slot in [2, 3] { state.party_mut().set_in_team(slot, false); }
        }
        climb(&route, (236, 50), (230, 50));
        for (a,b) in [((40,77), (48,76)), ((95,140),(102,144))] {
            climb(&route, a, b);
            climb(&route, b, a);
        }
        // Changqing is not in the party yet. Go around the timber
        // barriers by crossing the stream on both sides of the bend.
        jump(&route, (26, 232), (26, 241));
        jump(&route, (115, 262), (115, 252));
        jump(&route, (178, 202), (191, 202));
        enter(&route, 0, 103, "4");
        enter(&route, 0, 106, "3");
        enter(&route, 0, 102, "1");
        jump(&route, (257, 260), (270, 260));
        jump(&route, (366, 194), (366, 181));
        jump(&route, (415, 119), (415, 133));
        walk_to(&route, 0, Event(1001));
        route.play_story_battles(20200, &[
            [0,0,0,701,701,0], [701,701,701,0,0,0], [701,702,702,701,0,0],
        ]);
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert!(scene.name().eq_ignore_ascii_case("Q02"));
        assert!(scene.sub_name().eq_ignore_ascii_case("n07"));
        // The warehouse rear door only reaches a balcony. Go back
        // inside, use the stairs and leave by the upstairs door instead.
        enter(&route, 0, 322, "q02");
        enter(&route, 1, 321, "n07");
        walk_to(&route, 0, Strip(85, 4));
        {
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let saved = || route.director.controlled_role_position().unwrap();
            assert!(scene.test_nav_layer_trigger(1, &saved()));
            route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
            let to = layer_cell(scene, 1, 10, 3);
            let tap = project(&route, to);
            let size = route.ui.imgui_context().context_mut().io().display_size;
            let pick = scene.pick_field(1, 0, tap.map(f32::floor), size);
            assert!(matches!(pick, Some(ClickTarget::Ground(p))
                if scene.nav().cell_at(1, &p) == Some((10,3))), "{pick:?} to {to:?}");
            click(&route, tap);
            for _ in 0..50 { route.tick(DT); }
            assert_eq!(scene.nav().cell_at(1, &saved()), Some((10,3)), "stopped in strip {:?}", saved());
        }
        walk_to(&route, 1, Strip(13, 3));
        walk_to(&route, 0, Cell(87, 4));
        walk_to(&route, 0, Strip(85, 4));
        walk_to(&route, 1, Cell(10, 3));
        enter(&route, 1, 339, "n08");
        enter(&route, 0, 314, "q02");
        walk_to(&route, 1, Cell(37, 130));
        walk_to(&route, 1, Strip(37, 131));
        route.save();
        drop(route);
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        walk_to(&route, 0, Cell(140, 148));
        // Side entry faces away from the upper path. Turn up the
        // stairs on the next cell to reach the paired strip.
        walk_to(&route, 0, Cell(139, 147));
        route.step_toward(-1., 0., 12.);
        assert_eq!(route.director.sce_vm().global_state().persistent_state().nav_layer(), 0);
        route.step_toward(0., -1., 12.);
        walk_to(&route, 1, Cell(37, 130));
        walk_to(&route, 1, Strip(37, 131));
        // The 1004 trigger encloses the approach to 1003. Its script
        // returns without fighting until we have actually found Xuejian.
        walk_to(&route, 0, Event(1004));
        route.play_story_battles(20200, &[]);
        assert!(!calls.0.borrow().contains(&1003));
        walk_to(&route, 0, Event(1003));
        route.play_story_battles(20201, &[]);
        // The dialogue moves the player behind 1003. On the return
        // pass it is now inert, just like 1004 was on approach.
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let at = route.director.controlled_role_position().unwrap();
        assert_eq!(scene.nav().cell_at(0, &at), Some((41, 207)));
        let xue = scene.get_role_entity(1).unwrap();
        assert!(!xue.visible(), "Q02/1003 must close the party after recruiting Xuejian");
        assert!(scene.get_distance_to_border_by_scene_coord(0, &at) > 0.);
        walk_to(&route, 0, Event(1003));
        route.play_story_battles(20201, &[]);
        walk_to(&route, 0, Event(1004));
        route.play_story_battles(20300, &[[0,0,0,701,701,0], [0,0,0,704,704,0]]);
        assert!(!xue.visible(), "Q02/1004 must close the party again");
        assert!(route.director.sce_vm().global_state().persistent_state().party().contains(1));
        walk_to(&route, 0, Event(2007));
        route.play_story_battles(20300, &[]);
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert!(scene.name().eq_ignore_ascii_case("M03"));
        let gates: Vec<_> = calls.0.borrow().iter().copied()
            .filter(|id| matches!(id, 1003 | 1004)).collect();
        assert_eq!(gates, [1004, 1003, 1003, 1004]);
        for id in [2003, 103, 106, 102, 1005, 1006, 322, 321, 339, 314, 2007] {
            assert_eq!(calls.0.borrow().iter().filter(|&&pid| pid == id).count(), 1, "{id}");
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_binhua_pre_fix_save_after_finding_xuejian_can_leave() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("Q02".into(), "q02".into());
        seed.set_global(i16::MIN, 20201);
        let old = Vec3::new(-785.588, 2.9475374, 1254.1614);
        seed.set_position(old);
        seed.try_save(1).unwrap();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), Entrances::default(),
        );
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert_eq!(scene.get_distance_to_border_by_scene_coord(0, &old), 0.);
        let p = route.director.controlled_role_position().unwrap();
        assert_eq!(scene.nav().cell_at(0, &p), Some((41, 207)));
        assert_eq!(Vec3::sub(&p, &route.director.sce_vm().global_state().persistent_state().position()).norm(), 0.);
        assert!(scene.restore_script_landing(0, Vec3::new(old.x - 1., old.y, old.z)).is_none());
        assert!(scene.restore_script_landing(0, p).is_none());
        route.step_toward(1., 0., 12.);
        assert_eq!(scene.nav().cell_at(0, &route.director.controlled_role_position().unwrap()), Some((42, 207)));
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_shushan_terrace_walk_and_legacy_save_stay_on_the_upper_path() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("Q08".into(), "q08p".into());
        seed.set_global(i16::MIN, 100102);
        seed.set_nav_layer(1);
        let old = Vec3::new(-1010.8282, 70.538506, -1536.9591);
        seed.set_position(old);
        seed.try_save(1).unwrap();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), Entrances::default(),
        );
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert_eq!(scene.nav().cell_at(1, &old), Some((73, 152)));
        assert_eq!(scene.get_distance_to_border_by_scene_coord(1, &old), 0.);
        let pos = route.director.controlled_role_position().unwrap();
        assert_eq!(scene.nav().cell_at(1, &pos), Some((75, 153)));
        assert_eq!(Vec3::sub(&pos, &scene.player_walk_target(1, 74., 153.)).norm(), 0.);
        assert_eq!(Vec3::sub(&old, &scene.player_script_position(1, 74., 153.)).norm(), 0.);
        assert!(scene.restore_script_landing(1, Vec3::new(old.x, old.y - 1., old.z)).is_none());
        assert!(scene.restore_script_landing(1, pos).is_none());
        route.step_toward(1., 0., 12.);
        assert_eq!(scene.nav().cell_at(1, &route.director.controlled_role_position().unwrap()), Some((76, 153)));
        assert_eq!(route.director.sce_vm().global_state().persistent_state().get_global(i16::MIN), Some(100102));
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_deyang_vendor_script_and_legacy_save_return_to_the_street() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut seed = PersistentState::new(slot.app().into());
        seed.set_scene_name("Q06".into(), "q06".into());
        seed.set_global(i16::MIN, 40102);
        // End of Q06/1002+50 on the previous build. Both choices use
        // this approach to the vendor before the question appears.
        let old = Vec3::new(82.00049, 88.61598, -1399.1721);
        seed.set_position(old);
        seed.try_save(1).unwrap();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), Entrances::default(),
        );
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        assert_eq!(scene.nav().cell_at(0, &old), Some((224, 38)));
        assert_eq!(scene.get_distance_to_border_by_scene_coord(0, &old), 0.);
        let p = route.director.controlled_role_position().unwrap();
        assert_eq!(scene.nav().cell_at(0, &p), Some((223, 38)));
        assert_eq!(Vec3::sub(&scene.player_walk_target(0, 225., 39.), &p).norm(), 0.);
        assert!(scene.restore_script_landing(0, Vec3::new(old.x, old.y + 1., old.z)).is_none());
        assert!(scene.restore_script_landing(0, p).is_none());
        route.step_toward(-1., 0., 12.);
        let now = route.director.controlled_role_position().unwrap();
        assert_eq!(scene.nav().cell_at(0, &now), Some((222, 38)));
        assert_eq!(route.director.sce_vm().global_state().persistent_state().get_global(i16::MIN),
            Some(40102));
    });
}
