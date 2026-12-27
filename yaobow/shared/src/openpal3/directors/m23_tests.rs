use super::*;

#[derive(Clone, Default)]
struct Trace {
    started: Rc<RefCell<Vec<u32>>>,
    finished: Rc<RefCell<Vec<u32>>>,
    plays: Arc<AtomicUsize>,
    initial_counter: usize,
}

impl Trace {
    fn check_500(&self, state: &GlobalState, before_script: bool) {
        let calls = self
            .finished
            .borrow()
            .iter()
            .filter(|&&id| id == 500)
            .count();
        let count = self.initial_counter + calls;
        let save = state.persistent_state();
        assert_eq!(
            save.get_global(-32720).unwrap_or_default(),
            count.min(3) as i32
        );
        assert_eq!(self.plays.load(Ordering::Relaxed), count.saturating_sub(3));
        if before_script {
            assert_eq!(save.object_visibility("M23", "3").unwrap()[&5], count > 3);
        }
    }
}

impl SceProcHooks for Trace {
    fn proc_begin(&self, name: &str, id: u32, state: &mut GlobalState) {
        assert!(name.eq_ignore_ascii_case("M23"));
        if id == 500 {
            self.check_500(state, true);
        }
        self.started.borrow_mut().push(id);
    }
    fn proc_end(&self, _: &str, id: u32, state: &mut GlobalState) {
        self.finished.borrow_mut().push(id);
        if id == 500 {
            self.check_500(state, false);
        }
    }
}

impl Route {
    fn load(path: &str, assets: &Rc<AssetManager>, ui: &Rc<UiManager>, trace: &Trace) -> Self {
        Self::load_with_audio(
            path,
            assets,
            ui,
            "wg005",
            trace.plays.clone(),
            trace.clone(),
        )
    }
    pub(super) fn step_toward(&self, dx: f32, dz: f32, distance: f32) {
        assert!(distance > 0.);
        // Invert get_moving_direction's camera projection.
        let m = self
            .manager
            .scene()
            .unwrap()
            .camera()
            .transform()
            .matrix()
            .clone();
        let sx = m[2][2] * dx - m[0][2] * dz;
        let sy = m[2][0] * dx - m[0][0] * dz;
        let scale = sx.abs().max(sy.abs());
        self.input.borrow().set_axis(Axis::LeftStickX, sx / scale);
        self.input.borrow().set_axis(Axis::LeftStickY, sy / scale);
        self.tick(distance / 175.);
        self.input.borrow().clear_axis(Axis::LeftStickX);
        self.input.borrow().clear_axis(Axis::LeftStickY);
    }

    // Plan on walkable NAV cells only. Drive the left stick through the
    // director for every step, including departures from consumed plates.
    pub(super) fn walk(&self, goal: (i32, i32)) {
        self.walk_at(goal, 30);
    }

    /// Returns the number of updates spent on the first plate, or zero
    /// when the route never handed control to a plate.
    pub(super) fn walk_at(&self, goal: (i32, i32), hz: usize) -> usize {
        self.walk_segment(goal, hz, 0)
    }

    fn walk_segment(&self, goal: (i32, i32), plate_hz: usize, recentered: usize) -> usize {
        assert!(recentered <= 5, "plate recapture loop at {goal:?}");
        use std::collections::{HashMap, VecDeque};
        assert!(!self.director.sce_vm().global_state().pass_through_wall());
        let component = self.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let pos = self.director.controlled_role_position().unwrap();
        let layer = self
            .director
            .sce_vm()
            .global_state()
            .persistent_state()
            .nav_layer();
        let (x, z) = scene.scene_coord_to_nav_coord(layer, &pos);
        let start = (x.floor() as i32, z.floor() as i32);
        // Once 5 opens, the shortest path between either southern plate and
        // the save point cuts across its 72 trigger cells (native 0x421d10).
        let avoid_exit = scene.name().eq_ignore_ascii_case("M23")
            && scene.sub_name() == "3"
            && goal != (177, 123)
            && scene.get_root_object(5).unwrap().visible();
        let mut via = HashMap::from([(start, start)]);
        let mut queue = VecDeque::from([start]);
        while let Some((x, z)) = queue.pop_front() {
            if (x, z) == goal {
                break;
            }
            for cell in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                if avoid_exit && matches!(cell, (173..=180, 118..=126)) {
                    continue;
                }
                if !via.contains_key(&cell)
                    && scene
                        .nav()
                        .get(layer, cell.0, cell.1)
                        .is_some_and(|p| p.distance_to_border > 0)
                {
                    via.insert(cell, (x, z));
                    queue.push_back(cell);
                }
            }
        }
        let mut path = vec![goal];
        while *path.last().unwrap() != start {
            path.push(
                *via.get(path.last().unwrap())
                    .expect("unreachable NAV target"),
            );
        }
        eprintln!("walking {start:?} -> {goal:?}, {} cells", path.len());
        for &(x, z) in path.iter().rev() {
            let target = scene.nav_coord_to_scene_coord(layer, x as f32 + 0.5, z as f32 + 0.5);
            let pos = self.director.controlled_role_position().unwrap();
            let (dx, dz) = (target.x - pos.x, target.z - pos.z);
            let distance = dx.hypot(dz);
            if distance < 0.01 {
                continue;
            }
            self.step_toward(dx, dz, distance);
            let actual = self.director.controlled_role_position().unwrap();
            if scene.mechanism_input_locked() {
                assert!(!self.director.sce_vm().is_busy());
                let previous = self
                    .director
                    .sce_vm()
                    .global_state()
                    .persistent_state()
                    .get_global(-32720);
                let hz = plate_hz;
                // M15 waits for the linked switch clip (six seconds at rate 2).
                let timeout = if scene.name().eq_ignore_ascii_case("M15") {
                    7
                } else {
                    4
                };
                let mut frames = 0;
                // A held direction during the approach must not move the
                // leader again on the frame which releases the plate.
                self.input.borrow().set_axis(Axis::LeftStickX, -1.);
                while scene.mechanism_input_locked() {
                    assert!(!self.director.can_save_here());
                    assert!(frames < timeout * hz, "plate did not release control");
                    self.tick(1. / hz as f32);
                    frames += 1;
                    let vm = self.director.sce_vm();
                    assert_eq!(
                        vm.global_state().persistent_state().get_global(-32720),
                        previous
                    );
                    if scene.mechanism_input_locked() {
                        assert!(!vm.is_busy());
                    }
                }
                self.input.borrow().clear_axis(Axis::LeftStickX);
                eprintln!("plate contact {actual:?} after {pos:?} at {hz} Hz, {frames} updates");
                if scene.name().eq_ignore_ascii_case("M23") && scene.sub_name() == "3" {
                    // 411f60 -> 420b40 -> 42f460 on the exact world-space
                    // entry coordinates from this route. The native 12-unit
                    // grid centers differ from these interpolated NAV centers.
                    let (id, ticks) = match (x, z) {
                        (336, 218) => (1, [77, 152]),
                        (336, 27) => (2, [73, 144]),
                        (22, 225) => (3, [74, 145]),
                        (22, 20) => (4, [73, 143]),
                        (177, 118) => (5, [80, 157]),
                        (177, 126) => (5, [74, 146]),
                        _ => panic!("unexpected plate entry at {x},{z}"),
                    };
                    assert_eq!(
                        frames,
                        ticks[usize::from(hz == 60)],
                        "plate {id} at {hz} Hz"
                    );
                    let center = scene
                        .get_root_object(id)
                        .unwrap()
                        .transform()
                        .borrow()
                        .position();
                    let pos = self.director.controlled_role_position().unwrap();
                    assert_eq!((pos.x, pos.z), (center.x, center.z));
                }
                assert!(frames >= 2 * hz);
                assert!(self.director.sce_vm().is_busy());
                self.tick(1. / hz as f32);
                self.settle();
                if self
                    .manager
                    .scn_scene()
                    .unwrap()
                    .inner::<ScnScene>()
                    .sub_name()
                    == scene.sub_name()
                {
                    // Approaching the center may move the leader off the input path.
                    self.walk_segment(goal, plate_hz, recentered + 1);
                }
                return frames;
            }
            // walk_player stops at the first substep inside a NAV exit.
            if self.director.sce_vm().is_busy() {
                self.settle();
                if self
                    .manager
                    .scn_scene()
                    .unwrap()
                    .inner::<ScnScene>()
                    .sub_name()
                    != scene.sub_name()
                {
                    return 0;
                }
            }
            assert!(
                (actual.x - target.x).hypot(actual.z - target.z) < 0.05,
                "missed ({x},{z}) from {pos:?}: {actual:?} vs {target:?}"
            );
        }
        self.settle();
        0
    }

    fn check_progress(&self, trace: &Trace, used: &[u16], block: &str) {
        let vm = self.director.sce_vm();
        let save = vm.global_state().persistent_state();
        let count = save.get_global(-32720).unwrap_or_default();
        let plays = trace.plays.load(Ordering::Relaxed);
        eprintln!(
            "used {used:?}, counter {count}, wg005 {plays}, trace {:?}",
            trace.finished.borrow()
        );
        assert_eq!(save.sub_scene_name().as_deref(), Some(block));
        assert_eq!(plays, usize::from(used.len() == 4));
        assert_eq!(count, used.len().min(3) as i32);
        let states = save.mechanism_states("M23", "3").unwrap();
        for id in 1..=4 {
            assert_eq!(states[&id].remaining, u8::from(!used.contains(&id)));
        }
        assert_eq!(states[&5].remaining, 255);
        assert_eq!(
            save.object_visibility("M23", "3").unwrap()[&5],
            used.len() == 4
        );
        let mut expected = vec![103];
        expected.extend(std::iter::repeat_n(500, used.len()));
        if block == "4" {
            expected.push(105);
        }
        assert_eq!(trace.started.borrow().as_slice(), expected);
        assert_eq!(trace.finished.borrow().as_slice(), expected);
    }

    fn check_arrival(&self, block: &str, x: f32, z: f32) {
        let component = self.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        assert!(scene.name().eq_ignore_ascii_case("M23"));
        assert_eq!(scene.sub_name(), block);
        let pos = self.director.controlled_role_position().unwrap();
        let vm = self.director.sce_vm();
        let state = vm.global_state().persistent_state();
        assert!(state.scene_name().unwrap().eq_ignore_ascii_case("M23"));
        assert_eq!(state.sub_scene_name().as_deref(), Some(block));
        assert_eq!(state.nav_layer(), 0);
        let saved = state.position();
        assert_eq!([saved.x, saved.y, saved.z], [pos.x, pos.y, pos.z]);
        let (nx, nz) = scene.scene_coord_to_nav_coord(0, &pos);
        eprintln!("M23/{block} at {nx}, {nz}");
        assert!((nx - x).abs() < 0.01 && (nz - z).abs() < 0.01);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_m23_continuous_plate_route() {
    use crate::openpal3::states::persistent_state::PAL3_APP_NAME;

    with_scene_assets(|assets, ui| {
        // A single-case override lets the complete 2 x 24 matrix run with
        // an independent process, audio spy and temporary slot per route.
        let cases = if let Ok(case) = std::env::var("PAL3_M23_CASE") {
            let (hz, order) = case.split_once('/').expect("e.g. 60/3142");
            let hz = hz.parse().unwrap();
            assert!(matches!(hz, 30 | 60));
            let order: [u16; 4] = order
                .chars()
                .map(|c| c.to_digit(10).unwrap() as u16)
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            let mut sorted = order;
            sorted.sort_unstable();
            assert_eq!(sorted, [1, 2, 3, 4]);
            vec![(order, hz)]
        } else {
            vec![([4, 2, 1, 3], 30), ([3, 1, 4, 2], 60)]
        };
        for (order, hz) in cases {
            let reload = order == [3, 1, 4, 2];
            let slot = TestSlot::new();
            let mut seed = PersistentState::new(PAL3_APP_NAME.into());
            let data = assets.stats_data();
            seed.stats_mut().fill_all_resources(&data);
            seed.add_money(281);
            assert!(seed.grant_world_item(6306, &data));
            assert!(seed.grant_world_item(6202, &data));
            let price = data.item(6202).unwrap().price;
            assert!(seed.trade_shop_item(6202, price, 1, true));
            assert_eq!((seed.money(), seed.inventory().quantity(6202)), (1, 2));
            assert!(!seed.trade_shop_item(6202, price, 1, true));
            // Distinguish a restored counter from a refill or an ID mix-up.
            for (id, used) in [(6119, 1), (6121, 2), (6124, 3)] {
                assert!(seed.grant_world_item(id, &data));
                for _ in 0..used {
                    assert!(seed.spend_attack_item(id as u32));
                }
            }
            assert!(!seed.spend_attack_item(6124));
            seed.add_favor(1, 5);
            seed.add_favor(5, 7);
            seed.set_sword_enabled(true);
            // Contradict the legacy unlock fallback. The explicit flag wins.
            seed.set_global(-32716, 1);
            seed.set_handbook_enabled(false);
            seed.record_encounter([Some(7), None, None, None, None, None]);
            seed.record_scene_encounters("M01", "1", [(11, false), (13, true)]);
            assert!(seed.party_mut().set_formation_flags(0, [false; 6]));
            for (role, joined) in [(1, true), (1, false), (2, true), (1, true)] {
                assert!(seed.party_mut().set_in_team(role, joined));
            }
            // Use PAL3's actual starting stats, but open the route in a temporary slot.
            seed.set_scene_name("M23".into(), "2".into());
            seed.save_to_path(&slot.0.join("seed.json")).unwrap();
            let seed = PersistentState::load_from_path(slot.app(), &slot.0.join("seed.json")).unwrap();
            assert_eq!((seed.favor(1), seed.favor(5)), (25, 27));
            run_route_at(assets, ui, order, reload, seed, hz);
        }
    });
}

fn check_carried_state(route: &Route, expected: &PersistentState) {
    let vm = route.director.sce_vm();
    let state = vm.global_state().persistent_state();
    // Includes resources, equipment, spells, ordered bag, money, favor and members.
    assert_eq!(state.battle_fields(), expected.battle_fields());
    assert_eq!(state.role_controlled(), expected.role_controlled());
    for role in 0..5 {
        assert_eq!(
            state.party().formation_flags(role),
            expected.party().formation_flags(role)
        );
        assert_eq!(
            state.party().formation_slot(role),
            expected.party().formation_slot(role)
        );
    }
    assert_eq!(state.favor(5), expected.favor(5));
    assert_eq!(state.huaying_mode(), expected.huaying_mode());
    assert_eq!(state.huaying_joined(), expected.huaying_joined());
    // Of the 53 globals in the PC samples, only the plate counter changes.
    for id in i16::MIN..=-32716 {
        if id != -32720 {
            assert_eq!(state.get_global(id), expected.get_global(id), "global {id}");
        }
    }
    assert_eq!(state.sword_enabled(), expected.sword_enabled());
    assert_eq!(state.handbook_enabled(), expected.handbook_enabled());
    assert!(state.encountered_enemies().eq(expected.encountered_enemies()));
    assert_eq!(
        state.scene_encounters("M01", "1"),
        expected.scene_encounters("M01", "1")
    );
}

pub(super) fn run_route(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    order: [u16; 4],
    reload: bool,
    seed: PersistentState,
) {
    run_route_at(assets, ui, order, reload, seed, 60);
}

fn run_route_at(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    order: [u16; 4],
    reload: bool,
    mut seed: PersistentState,
    hz: usize,
) {
    let walk = |route: &Route, goal| {
        route.walk_at(goal, hz);
    };
    seed.set_scene_name("M23".into(), "2".into());
    // Layer 0, just outside object 2 on the second floor.
    seed.set_position(Vec3::new(981.1263, 81.066, 675.1522));
    seed.try_save(1).unwrap();
    let trace = Trace::default();
    let app_name = seed.app_name();
    let load = || {
        let route = Route::load(app_name, assets, ui, &trace);
        check_carried_state(&route, &seed);
        route
    };
    let mut route = load();
    route.check_arrival("2", 234.5, 207.5);
    walk(&route, (234, 211));
    route.check_arrival("3", 177., 123.);
    check_carried_state(&route, &seed);
    route.check_progress(&trace, &[], "3");
    // The central paths and the four plate alcoves are sealed by
    // Jing Tian's type 12 objects. Clear them with the normal field key.
    let press = |key| {
        route.input.borrow().tap(key);
        route.tick(1. / hz as f32);
        route.input.borrow().end_frame();
    };
    for (id, cell) in [
        (17, (152, 122)), (16, (177, 98)), (18, (202, 122)), (19, (177, 147)),
        (24, (50, 20)), (22, (336, 54)), (20, (336, 193)), (23, (49, 225)),
    ] {
        walk(&route, cell);
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let object = scene.get_root_object(id).unwrap();
        assert!(object.visible());
        let leader = || route.director.sce_vm().global_state().role_controlled();
        if id == 17 {
            let position = route.director.controlled_role_position().unwrap();
            let face = heading(&route);
            press(Key::GamePadR);
            assert_eq!(leader(), 1);
            assert!(Vec3::sub(&position, &route.director.controlled_role_position().unwrap()).norm() < 0.01);
            check_heading(&route, face);
            press(Key::GamePadEast);
            assert!(!scene.mechanism_input_locked() && object.visible());
            press(Key::R);
            assert_eq!(leader(), 2);
            press(Key::GamePadR);
            assert_eq!(leader(), 0);
        }
        press(Key::GamePadEast);
        assert!(scene.mechanism_input_locked(), "obstacle {id} from {cell:?}");
        press(Key::GamePadR);
        assert_eq!(leader(), 0);
        for _ in 0..10 * hz {
            if !scene.mechanism_input_locked() { break; }
            route.tick(1. / hz as f32);
        }
        assert!(!object.visible() && !scene.mechanism_input_locked(), "obstacle {id}");
        // The skill stops at the near edge, often off both grid axes.
        // Center one axis at a time so the stick's diagonal quantization
        // does not perturb the exact plate contact tick.
        let pos = route.director.controlled_role_position().unwrap();
        let (x, z) = scene.scene_coord_to_nav_coord(0, &pos);
        let target = scene.nav_coord_to_scene_coord(0, x.floor() + 0.5, z.floor() + 0.5);
        let (dx, dz) = (target.x - pos.x, target.z - pos.z);
        if dx.abs() > 0.01 { route.step_toward(dx, 0., dx.abs()); }
        if dz.abs() > 0.01 { route.step_toward(0., dz, dz.abs()); }
    }
    // Resume the recorded PC approach to the first plate from the hub.
    walk(&route, (177, 123));
    let plates = [(336, 222), (336, 24), (19, 226), (19, 19)];
    for (index, &id) in order.iter().enumerate() {
        let cell = plates[id as usize - 1];
        walk(&route, cell);
        let used = &order[..=index];
        route.check_progress(&trace, used, "3");
        if reload && matches!(used.len(), 2 | 4) {
            assert!(!route.director.can_save_here());
            // Step seven cells toward the center before retriggering.
            walk(&route, (if cell.0 == 19 { 26 } else { 329 }, cell.1));
            walk(&route, cell);
            route.check_progress(&trace, used, "3");
            // The only authored save point is type 42, object 14.
            walk(&route, (289, 56));
            route.check_progress(&trace, used, "3");
            let facing = heading(&route);
            route.save();
            drop(route);
            route = load();
            check_heading(&route, facing);
            assert!(route.director.can_save_here());
            route.check_arrival("3", 289.5, 56.5);
            route.check_progress(&trace, used, "3");
            walk(&route, cell);
            route.check_progress(&trace, used, "3");
        }
        if used.len() == 2 {
            walk(&route, (177, 123));
            route.check_progress(&trace, used, "3");
        }
    }
    walk(&route, (177, 123));
    route.check_arrival("4", 88., 287.);
    check_carried_state(&route, &seed);
    route.check_progress(&trace, &order, "4");
    if reload {
        walk(&route, (88, 190));
        let facing = heading(&route);
        route.save();
        drop(route);
        route = load();
        check_heading(&route, facing);
        route.check_arrival("4", 88.5, 190.5);
        route.check_progress(&trace, &order, "4");
    }
    drop(route);
    if reload {
        // Controlled revisit, not a claim that floor 4 leads back to 2.
        // Keep the completed floor's snapshots and global as saved. Only
        // reposition the fixture at the 103 entrance on the previous floor.
        let mut revisit = PersistentState::try_load(app_name, 1).unwrap();
        revisit.set_scene_name("M23".into(), "2".into());
        revisit.set_position(seed.position());
        revisit.try_save(1).unwrap();
        let trace = Trace {
            initial_counter: 3,
            ..Trace::default()
        };
        let route = Route::load(app_name, assets, ui, &trace);
        walk(&route, (234, 211));
        eprintln!("revisit through 103: {:?}", trace.finished.borrow());
        route.check_arrival("3", 177., 123.);
        check_carried_state(&route, &seed);
        assert_eq!(*trace.finished.borrow(), [103]);
        assert_eq!(trace.plays.load(Ordering::Relaxed), 0);
        {
            let vm = route.director.sce_vm();
            let save = vm.global_state().persistent_state();
            assert_eq!(save.get_global(-32720), Some(3));
            for id in 1..=4 {
                assert_eq!(save.mechanism_states("M23", "3").unwrap()[&id].remaining, 1);
            }
            assert!(!save.object_visibility("M23", "3").unwrap()[&5]);
        }
        // 158 filters the five objects only. With global -32720 still 3,
        // each newly used corner now takes the activation/sound branch.
        // Standing still on the entry point itself must never call 105.
        for _ in 0..hz {
            route.tick(1. / hz as f32);
        }
        assert_eq!(*trace.finished.borrow(), [103]);
        for (i, &id) in order[..2].iter().enumerate() {
            walk(&route, plates[id as usize - 1]);
            let vm = route.director.sce_vm();
            let save = vm.global_state().persistent_state();
            assert_eq!(save.get_global(-32720), Some(3));
            assert_eq!(save.mechanism_states("M23", "3").unwrap()[&id].remaining, 0);
            assert!(save.object_visibility("M23", "3").unwrap()[&5]);
            assert_eq!(trace.plays.load(Ordering::Relaxed), i + 1);
            assert_eq!(*trace.finished.borrow(), [103, 500, 500][..i + 2]);
        }
    }
}
