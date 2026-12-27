//! Real ImGui frames, temporary field saves, and the Vita pointer translator.
use super::*;
use radiance::imgui::MouseInput;
use crate::openpal3::scene::ClickTarget;
#[path = "../../../../../radiance/radiance/src/input/pad_pointer.rs"]
mod pad_pointer;
use pad_pointer::{PadPointer, Sample};

const DT: f32 = 1. / 30.;

pub(super) fn project(route: &Route, p: Vec3) -> [f32; 2] {
    let scene = route.manager.scene().unwrap();
    let camera = scene.camera();
    let vp = Mat44::multiplied(camera.projection_matrix(), &Mat44::inversed(camera.transform().matrix()));
    let size = route.ui.imgui_context().context_mut().io().display_size;
    let [x, y] = crate::scripting::sce::project_world_point(&vp, p, size).unwrap();
    assert!(x >= 0. && y >= 0. && x < size[0] && y < size[1], "{p:?} -> {x},{y} on {size:?}");
    [x,y]
}

pub(super) fn click(route: &Route, tap: [f32; 2]) {
    click_with_delta(route, tap, DT);
}

pub(super) fn click_with_delta(route: &Route, [x, y]: [f32; 2], dt: f32) {
    let context = route.ui.imgui_context();
    let [sx, sy] = context.context_mut().io().display_framebuffer_scale;
    context.mouse_input().borrow_mut().enqueue(MouseInput::Click {
        position: Some([x*sx, y*sy]), button: imgui::MouseButton::Left,
    }).unwrap();
    route.tick(dt);
    route.tick(dt);
}

fn load(slot: &TestSlot, assets: &Rc<AssetManager>, ui: &Rc<UiManager>, area: &str,
        block: &str, pos: Vec3, calls: Entrances) -> Route {
    let mut save = PersistentState::new(slot.app().into());
    save.set_scene_name(area.into(), block.into());
    save.set_position(pos);
    save.set_global(i16::MIN, 10600);
    save.stats_mut().fill_all_resources(&assets.stats_data());
    save.try_save(1).unwrap();
    let route = Route::load_with_audio(slot.app(), assets, ui, "wg005", Default::default(), calls.clone());
    calls.0.borrow_mut().clear();
    route
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_jump_jiulong_pad_and_mouse_cross_the_ravine_only_in_flight() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let world = assets.load_scn_deferred("M02", "1");
        let c = world.get_component(crate::openpal3::comdef::IScnSceneComponent::uuid())
            .unwrap().query_interface::<crate::openpal3::comdef::IScnSceneComponent>().unwrap();
        let start = field_cell(c.inner::<ScnScene>(), 108, 254);
        // A pre-fix walk could leave a save inside the group-1 strip.
        let legacy = Vec3::new(start.x, -128., start.z + 48.);
        let route = load(&slot, assets, ui, "M02", "1", legacy, Entrances::default());
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let role = route.manager.get_resolved_role(route.director.sce_vm().state(), -1).unwrap();
        let controller = RoleController::get_role_controller(role.clone()).unwrap();
        let position = || route.director.controlled_role_position().unwrap();
        let jumping = || route.director.props.borrow().field_jump.is_some();

        let restored = position();
        assert!(scene.get_distance_to_border_by_scene_coord(0, &restored) > 0.);
        assert!(Vec3::sub(&legacy, &restored).norm() < 84.);
        assert!(scene.restore_jump_bank(0, restored).is_none());
        assert_eq!(route.director.sce_vm().global_state().persistent_state().position().z, restored.z);
        // Region 63 has a much lower ravine floor than either bank.
        let mut deep = field_cell(scene, 25, 232);
        deep.z += 48.;
        deep.y = -254.6;
        let safe = scene.restore_jump_bank(0, deep).unwrap();
        assert!(safe.y > -140. && scene.get_distance_to_border_by_scene_coord(0, &safe) > 0.);
        // A one-tick walk cannot cross the first blocked cell.
        let bank = field_cell(scene, 108, 265);
        assert_eq!(scene.walk_player(0, start, bank).z, start.z);
        assert!(scene.click_jump(0, start, field_cell(scene, 108, 250)).is_none());
        // One crossing per authored M02 region, tested from both banks.
        #[rustfmt::skip]
        let crossings = [
            (63, (21, 242), (20, 231)),
            (64, (35, 247), (40, 235)),
            (65, (45, 240), (33, 245)),
            (66, (51, 246), (39, 251)),
            (67, (103, 254), (104, 265)),
            (68, (114, 252), (115, 263)),
            (69, (126, 259), (127, 248)),
            (70, (190, 185), (201, 191)),
            (71, (184, 192), (189, 204)),
            (72, (189, 204), (183, 193)),
            (73, (174, 205), (179, 217)),
            (74, (169, 211), (174, 223)),
            (75, (268, 263), (256, 262)),
            (76, (317, 210), (316, 199)),
            (77, (324, 207), (323, 196)),
            (78, (351, 189), (362, 195)),
            (79, (369, 191), (357, 186)),
            (80, (413, 121), (414, 134)),
            (81, (412, 137), (407, 125)),
            (82, (404, 129), (409, 141)),
        ];
        for (id, (x, z), (u, v)) in crossings {
            let start = field_cell(scene, x, z);
            let bank = field_cell(scene, u, v);
            for (from, to) in [(start, bank), (bank, start)] {
                assert!(route.director.teleport_controlled_role(from));
                role.transform().borrow_mut().look_at(&Vec3::new(to.x, from.y, to.z));
                route.input.borrow().tap(Key::GamePadNorth);
                route.tick(DT);
                route.input.borrow().end_frame();
                assert!(jumping(), "pad #{id} {from:?} -> {to:?}");
                let mut flying = false;
                for _ in 0..100 {
                    if !jumping() { break; }
                    if scene.get_distance_to_border_by_scene_coord(0, &position()) == 0. {
                        assert_eq!(controller.inner::<RoleController>().active_animation_name(), "c04");
                        flying = true;
                    }
                    route.tick(DT);
                }
                assert!(flying && !jumping());
                assert!(Vec3::sub(&position(), &to).norm() < 24., "#{id} {to:?} vs {:?}", position());
                let saved = route.director.sce_vm().global_state().persistent_state().position();
                assert!(Vec3::sub(&position(), &saved).norm() < 0.1);
            }
        }

        // Start a few steps back. The same tap must approach, jump once,
        // finish the walk to the actual picked point and stop.
        route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
        for (z, goal) in [(250, 269), (267, 250)] {
            let from = field_cell(scene, 108, z);
            let to = field_cell(scene, 108, goal);
            assert!(route.director.teleport_controlled_role(from));
            route.tick(DT);
            let tap = project(&route, to);
            let size = ui.imgui_context().context_mut().io().display_size;
            let picked = scene.pick_field(0, 0, tap.map(f32::floor), size);
            let Some(ClickTarget::Ground(dest)) = picked else { panic!("target {goal}: {picked:?}") };
            click(&route, tap);
            let mut flights = 0;
            let mut airborne = false;
            for _ in 0..150 {
                let now = jumping();
                if now && !airborne { flights += 1; }
                airborne = now;
                assert!(now || scene.get_distance_to_border_by_scene_coord(0, &position()) > 0.);
                route.tick(DT);
            }
            assert_eq!(flights, 1, "{from:?} -> {dest:?}, ended at {:?}", position());
            assert!(!jumping());
            assert!(Vec3::sub(&position(), &dest).norm() < 3., "{dest:?} vs {:?}",position());
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_save_ring_and_square_open_the_same_menu() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let world = assets.load_scn_deferred("M02", "1");
        let c = world.get_component(crate::openpal3::comdef::IScnSceneComponent::uuid())
            .unwrap().query_interface::<crate::openpal3::comdef::IScnSceneComponent>().unwrap();
        let point = c.inner::<ScnScene>().save_points(0).next().unwrap();
        let start = Vec3::add(&point, &Vec3::new(35., 0., 0.));
        let route = load(&slot, assets, ui, "M02", "1", start, Entrances::default());
        let hud = route.director.sce_vm().state().status_renderer();
        assert!(route.director.can_save_here());
        assert!(!hud.is_menu_open());
        let tap = project(&route, point);
        click(&route, tap);
        assert!(hud.is_menu_open(), "tap {tap:?} at {point:?}");
        hud.set_menu_open(false);
        route.tick(DT);
        assert!(!hud.is_menu_open());
        route.input.borrow().tap(Key::GamePadWest);
        route.tick(DT);
        route.input.borrow().end_frame();
        assert!(hud.is_menu_open());
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_inn_pad_walks_to_keeper_and_ignores_guest() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let route = load(&slot, assets, ui, "Q01", "xn01", Vec3::new(84., -0.4, 60.), calls.clone());
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let npc = scene.get_role_entity(12).unwrap();
        let start = route.director.controlled_role_position().unwrap();
        let target = npc.transform().borrow().position();
        let tap = project(&route, Vec3::add(&target, &Vec3::new(0., 36., 0.)));
        let context = ui.imgui_context();
        let size = context.context_mut().io().display_size;
        assert!(Vec3::sub(&start, &target).norm() > 144.);
        assert!(scene.pick_field(1, 0, tap, size).is_none());
        let picked = scene.pick_field(0, 0, tap, size);
        assert!(matches!(picked, Some(ClickTarget::Role(12, 1415))), "{picked:?} at {tap:?}");

        let mut pad = PadPointer::default();
        let mut frame = |sample| {
            assert!(pad.sample(true, sample));
            if sample.circle || sample.select {
                assert!(!pad.allows_walk());
            }
            // Win32 polls the system mouse before NewFrame. Force ImGui to
            // queue the pad position even when the stick is stationary.
            context.context_mut().io_mut().mouse_pos = [-f32::MAX; 2];
            assert!(pad.apply(context.context_mut().io_mut(), false));
            route.tick(DT);
            let ctx = context.context_mut();
            assert!(ctx.io().mouse_draw_cursor);
            assert_eq!(ctx.io().mouse_down[0], sample.circle);
            ctx.io().mouse_pos
        };
        let mut pos = frame(Sample { select: true, ..Default::default() });
        for _ in 0..90 {
            if (pos[0]-tap[0]).hypot(pos[1]-tap[1]) < 1. { break; }
            let stick = std::array::from_fn(|i| {
                let delta = tap[i]-pos[i];
                delta.signum() * (delta.abs() / (780.*DT)).sqrt().min(1.)
            });
            pos = frame(Sample { stick, ..Default::default() });
        }
        assert!((pos[0]-tap[0]).hypot(pos[1]-tap[1]) < 1., "{pos:?} {tap:?}");
        for _ in 0..4 {
            assert_eq!(frame(Sample { circle: true, ..Default::default() }), pos);
        }
        assert!(calls.0.borrow().is_empty());
        let mut last = start;
        for _ in 0..150 {
            assert_eq!(frame(Sample::default()), pos);
            let here = route.director.controlled_role_position().unwrap();
            assert!((here.x-last.x).hypot(here.z-last.z) <= 6.);
            assert!(scene.get_distance_to_border_by_scene_coord(0, &here) > 0., "{here:?}");
            last = here;
            if route.director.sce_vm().is_busy() { break; }
        }
        for _ in 0..4 { frame(Sample::default()); }
        assert_eq!(&*calls.0.borrow(), &[1415]);
        let chat = [size[0] / 2., size[1] * 0.32 + 14.];
        for _ in 0..90 {
            if (pos[0] - chat[0]).hypot(pos[1] - chat[1]) < 1. { break; }
            let stick = std::array::from_fn(|i| {
                let delta = chat[i] - pos[i];
                delta.signum() * (delta.abs() / (780. * DT)).sqrt().min(1.)
            });
            pos = frame(Sample { stick, ..Default::default() });
        }
        frame(Sample { circle: true, ..Default::default() });
        assert_eq!(&*calls.0.borrow(), &[1415]);
        for _ in 0..4 { frame(Sample::default()); }
        assert_eq!(&*calls.0.borrow(), &[1415, 1416], "{start:?} -> {last:?}, keeper {target:?}");
        assert!(route.director.sce_vm().is_busy());
        // The release that advances dialogue may not become a new ground order.
        frame(Sample { circle: true, ..Default::default() });
        frame(Sample::default());
        for _ in 0..24 { frame(Sample::default()); }
        assert!(!route.director.sce_vm().is_busy());
        assert!(route.director.sce_vm().global_state().adv_input_enabled());
        assert_eq!(&*calls.0.borrow(), &[1415, 1416]);
        assert!(Vec3::sub(&route.director.controlled_role_position().unwrap(), &last).norm() < 1.);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_bishan_loot_once() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let route = load(&slot, assets, ui, "M01", "1", Vec3::new(0.,0.,0.), Entrances::default());
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let item = scene.get_root_object(83).unwrap();
        let point = item.transform().borrow().position();
        let mut start = point;
        start.z -= 144.;
        let (x,z) = scene.nav().cell_at(0,&start).unwrap();
        start.y = scene.nav().get(0,x,z).unwrap().height;
        assert!(route.director.teleport_controlled_role(start));
        route.tick(DT);
        let tap = project(&route, point);
        let size = ui.imgui_context().context_mut().io().display_size;
        assert!(scene.pick_field(1, 0, tap, size).is_none());
        let picked = scene.pick_field(0, 0, tap, size);
        assert!(matches!(picked, Some(ClickTarget::Object(83))), "{picked:?} {tap:?}");
        click(&route, tap);
        for _ in 0..240 { route.tick(DT); }
        assert!(!item.visible(), "{start:?} -> {:?}", route.director.controlled_role_position());
        assert_eq!(route.director.sce_vm().global_state().persistent_state().inventory().quantity(8101), 1);
        let cell = |x, z| field_cell(scene, x, z);
        for (id, start) in [(17, cell(82, 220)), (14, cell(180, 156))] {
            assert!(route.director.teleport_controlled_role(start));
            route.tick(DT);
            let obj = scene.get_root_object(id).unwrap();
            let point = obj.transform().borrow().position();
            let tap = project(&route, point);
            let pick = scene.pick_field(0,0,tap,size);
            assert!(matches!(pick,Some(ClickTarget::Object(i)) if i==id as u16), "{id} {pick:?}");
            click(&route, tap);
            for _ in 0..240 { route.tick(DT); }
            let vm = route.director.sce_vm();
            let saved = vm.global_state().persistent_state();
            let here = route.director.controlled_role_position().unwrap();
            assert!(Vec3::sub(&here, &point).norm() < 100.);
            if id == 17 {
                assert!(!obj.visible());
                assert_eq!(saved.inventory().quantity(6226),1);
            } else {
                let chest = &saved.mechanism_states("M01","1").unwrap()[&14];
                let job = chest.chest.as_ref().unwrap();
                assert!(serde_json::to_value(&job.phase).unwrap() == "Opened" || job.attempts == 1);
            }
        }
        let bank = cell(215,109);
        let far = scene.field_jump_landing(0,bank,Vec3::new(0.,0.,1.)).unwrap();
        assert!(route.director.teleport_controlled_role(bank));
        route.tick(DT);
        let tap = project(&route,far);
        // ImGui rounds the click down to a logical pixel. A small angle
        // change on a cell boundary can move the first legal bank sample.
        let pick = scene.pick_field(0, 0, tap.map(f32::floor), size);
        let Some(ClickTarget::Ground(goal)) = pick else { panic!("{pick:?}") };
        let expected = scene.field_jump_landing(0, bank, Vec3::sub(&goal, &bank)).unwrap();
        assert!(Vec3::sub(&expected, &far).norm() < 12.);
        click(&route,tap);
        route.tick(DT);
        assert!(route.director.props_mut().field_jump.is_some(), "{pick:?}");
        for _ in 0..90 { route.tick(DT); }
        let here = route.director.controlled_role_position().unwrap();
        assert!(Vec3::sub(&here, &expected).norm() < 0.1, "{here:?} {expected:?}");
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_ground_detours_redirects_stops_and_respects_menu() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let start = Vec3::new(363.25488,123.65,-9.972046);
        let route = load(&slot, assets, ui, "M01", "1", start, Entrances::default());
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let cell = |x, z| field_cell(scene, x, z);
        let here = || route.director.controlled_role_position().unwrap();
        let target = cell(177,145);
        let other = cell(180,155);
        let point = |goal| {
            let tap = project(&route,goal);
            let size = ui.imgui_context().context_mut().io().display_size;
            let hit = scene.pick_field(0,0,tap,size);
            assert!(matches!(hit,Some(ClickTarget::Ground(p)) if Vec3::sub(&p,&goal).norm()<1.),
                "{tap:?} {goal:?} -> {hit:?}");
            click(&route,tap);
        };
        assert_eq!(scene.nav().get(0,180,145).unwrap().distance_to_border, 0);
        let hud = route.director.sce_vm().state().status_renderer();
        hud.set_menu_open(true);
        point(target);
        hud.set_menu_open(false);
        route.tick(DT);
        assert!(Vec3::sub(&here(),&start).norm()<1.);
        point(other);
        route.tick(DT);
        assert!(Vec3::sub(&here(),&start).norm()>1.);
        route.input.borrow().tap(Key::GamePadSouth);
        route.tick(DT);
        route.input.borrow().end_frame();
        let stopped = here();
        for _ in 0..10 { route.tick(DT); }
        assert!(Vec3::sub(&here(),&stopped).norm()<0.1);
        point(other);
        route.input.borrow().set_axis(Axis::LeftStickX,1.);
        route.tick(DT);
        route.input.borrow().clear_axis(Axis::LeftStickX);
        let stopped = here();
        for _ in 0..10 { route.tick(DT); }
        assert!(Vec3::sub(&here(),&stopped).norm()<0.1);
        point(other);
        point(target);
        let mut last = here();
        for _ in 0..90 {
            route.tick(DT);
            let pos = here();
            assert!((pos.x-last.x).hypot(pos.z-last.z) <= 6.);
            assert!(scene.get_distance_to_border_by_scene_coord(0,&pos)>0., "{pos:?}");
            last = pos;
        }
        assert!(Vec3::sub(&last,&target).norm()<2., "{last:?} -> {target:?}");
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_street_event_replaces_old_destination() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let route = load(&slot, assets, ui, "Q01", "x", Vec3::new(196., 0., -299.), calls.clone());
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let door = scene.nav_coord_to_scene_coord(0, 236.5, 45.5);
        let tap = project(&route, door);
        let size = ui.imgui_context().context_mut().io().display_size;
        let pick = scene.pick_field(0, 0, tap, size);
        assert!(matches!(pick, Some(ClickTarget::Ground(_))), "{door:?} {tap:?} {pick:?}");
        click(&route, tap);
        for _ in 0..180 {
            route.tick(DT);
            if route.director.sce_vm().is_busy() { break; }
        }
        assert!(calls.0.borrow().contains(&207), "{door:?} {:?} {:?}", route.director.controlled_role_position(), calls.0.borrow());
        route.settle();
        let component = route.manager.scn_scene().unwrap();
        assert_eq!(component.inner::<ScnScene>().sub_name(), "xn01");
        let here = route.director.controlled_role_position().unwrap();
        for _ in 0..12 { route.tick(DT); }
        assert!(Vec3::sub(&here, &route.director.controlled_role_position().unwrap()).norm() < 0.1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_near_inn_blocked_press_and_specific_keeper() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let mut save = PersistentState::new(slot.app().into());
        save.set_scene_name("Q01".into(), "xn01".into());
        save.set_position(Vec3::new(84., -0.4, -8.));
        save.set_global(i16::MIN, 121200);
        save.try_save(1).unwrap();
        let calls = Entrances::default();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        calls.0.borrow_mut().clear();
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let start = route.director.controlled_role_position().unwrap();
        let npc = scene.get_role_entity(11).unwrap();
        let anchor = npc.transform().borrow().position();
        let tap = project(&route, Vec3::add(&anchor, &Vec3::new(0., 47., 0.)));
        let context = ui.imgui_context();
        let [sx, sy] = context.context_mut().io().display_framebuffer_scale;
        let down = |pressed, x: f32| {
            context.mouse_input().borrow_mut().enqueue(MouseInput::Button {
                button: imgui::MouseButton::Left,
                down: pressed,
                position: Some([x * sx, tap[1] * sy]),
            }).unwrap();
            route.tick(DT);
        };
        let hud = route.director.sce_vm().state().status_renderer();
        hud.set_menu_open(true);
        down(true, tap[0]);
        hud.set_menu_open(false);
        down(false, tap[0]);
        down(true, tap[0]);
        down(false, tap[0] - 48.);
        route.tick(DT);
        assert!(calls.0.borrow().is_empty());
        click(&route, tap);
        route.tick(DT);
        route.tick(DT);
        assert_eq!(&*calls.0.borrow(), &[1801]);
        let [w, h] = context.context_mut().io().display_size;
        click(&route, [w / 2., h * 0.32 + 14.]);
        route.tick(DT);
        assert_eq!(&*calls.0.borrow(), &[1801, 1802]);
        assert!(Vec3::sub(&start, &route.director.controlled_role_position().unwrap()).norm() < 0.1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_stops_on_bishan_layer_transition() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let route = load(&slot, assets, ui, "M01", "3", Vec3::new(0., 0., 0.), Entrances::default());
        let component = route.manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let from = field_cell(scene, 39, 98);
        let to = field_cell(scene, 39, 95);
        assert!(scene.test_nav_layer_trigger(0, &to));
        assert!(route.director.teleport_controlled_role(from));
        route.tick(DT);
        let tap = project(&route, to);
        let size = ui.imgui_context().context_mut().io().display_size;
        let pick = scene.pick_field(0, 0, tap.map(f32::floor), size);
        assert!(matches!(pick, Some(ClickTarget::Ground(_))), "{pick:?} at {tap:?}");
        click(&route, tap);
        let layer = || route.director.sce_vm().global_state().persistent_state().nav_layer();
        for _ in 0..30 {
            route.tick(DT);
            if layer() == 1 { break; }
        }
        assert_eq!(layer(), 1);
        let landed = route.director.controlled_role_position().unwrap();
        assert!(scene.get_distance_to_border_by_scene_coord(1, &landed) > 0.);
        for _ in 0..12 { route.tick(DT); }
        assert_eq!(layer(), 1);
        assert!(Vec3::sub(&route.director.controlled_role_position().unwrap(), &landed).norm() < 0.1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_pays_once_across_inn_scripts_and_short_records() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let route = load(&slot, assets, ui, "Q01", "xn01", Vec3::new(84., -0.4, -8.), calls.clone());
        let [w, h] = ui.imgui_context().context_mut().io().display_size;
        let wallet = || route.director.sce_vm().global_state().persistent_state().money();
        // Keep the same test room and replace only the SCE program. No need
        // to force each town through its map entrance or story prerequisites.
        for (area, entry, welcome, goodbye) in [
            ("Q01", 1415, 1418, 1420), ("Q01", 1801, 1421, 1423),
            ("Q02", 1405, 1407, 1409), ("Q03", 1405, 1407, 1409),
            ("Q06", 1407, 1409, 1411), ("Q07", 1404, 1406, 1408),
            ("Q09", 1407, 1409, 1411), ("Q11", 1407, 1409, 1411),
            ("Q12", 1403, 1405, 1407), ("Q13", 1407, 1411, 1413),
            ("Q15", 1403, 1405, 1407), ("Q16", 1407, 1409, 1411),
            ("T01", 1404, 0, 0), ("T02", 1404, 0, 0),
        ] {
            calls.0.borrow_mut().clear();
            let funds = wallet();
            let (story, after) = match (area, entry) {
                ("Q01", 1415) => (11101, 11200),
                ("Q13", 1407) => (120301, 120302),
                _ => (10600, 10600),
            };
            {
                let mut vm = route.director.sce_vm_mut();
                vm.state_mut().context_mut().set_sce(Rc::new(assets.load_sce(area)), area.into());
                {
                    let mut saved = vm.state_mut().global_state_mut().persistent_state_mut();
                    saved.add_money(150 - funds);
                    saved.set_global(i16::MIN, story);
                }
                vm.call_proc(entry);
            }
            route.tick(DT);
            route.tick(DT);
            let y = h * 0.32;
            let step = 24. * (h / 540.).clamp(1., 1.6);
            click(&route, [w / 2., y + 1.5 * step]);
            route.tick(DT);
            assert_eq!(wallet(), 150, "{area}");
            assert_eq!(&*calls.0.borrow(), &[entry]);
            click(&route, [w / 2., y + 0.5 * step]);
            route.tick(DT);
            // Confirming starts the welcome and fade. Settle the bill
            // during the blackout, even with repeated pointer taps.
            assert_eq!(wallet(), 150, "{area}");
            let mut charged = false;
            for i in 0..360 {
                if wallet() == 100 { charged = true; }
                assert_eq!(wallet(), if charged { 100 } else { 150 }, "{area} frame {i}");
                if !route.director.sce_vm().is_busy() { break; }
                if i % 10 == 0 {
                    click(&route, [w / 2., y + 0.5 * step]);
                } else {
                    route.tick(DT);
                }
            }
            assert!(!route.director.sce_vm().is_busy(), "{area}");
            assert_eq!(wallet(), 100, "{area}");
            assert_eq!(route.director.sce_vm().global_state().persistent_state()
                .get_global(i16::MIN), Some(after), "{area}");
            if welcome == 0 {
                assert_eq!(&*calls.0.borrow(), &[entry], "{area}");
            } else {
                assert_eq!(&*calls.0.borrow(), &[entry, welcome, goodbye], "{area}");
            }
        }
    });
}

fn walk_after_exit(route: &Route, scene: &ScnScene) {
    let p = route.director.controlled_role_position().unwrap();
    let layer = route.director.sce_vm().global_state().persistent_state().nav_layer();
    assert!(scene.get_distance_to_border_by_scene_coord(layer, &p) > 0.);
    let (x, z) = super::entrance_tests::STEPS.into_iter().find(|&(x, z)| {
        let step = Vec3::new(p.x + 12. * x as f32, p.y, p.z + 12. * z as f32);
        let next = scene.walk_player(layer, p, step);
        (next.x - p.x).hypot(next.z - p.z) > 6.
            && scene.test_nav_trigger(layer, &next).is_none()
    }).expect("walkable exit");
    route.step_toward(x as f32, z as f32, 12.);
    let after = route.director.controlled_role_position().unwrap();
    assert!((after.x - p.x).hypot(after.z - p.z) > 6., "{p:?} -> {after:?}");
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pit_routes_jump_into_m15_and_take_the_exit_once() {
    with_scene_assets(|assets, ui| {
        for pointer in [false, true] {
            let slot = TestSlot::new();
            let calls = Entrances::default();
            let world = assets.load_scn_deferred("M15", "b1");
            let comp = world.get_component(crate::openpal3::comdef::IScnSceneComponent::uuid())
                .unwrap().query_interface::<crate::openpal3::comdef::IScnSceneComponent>().unwrap();
            let from = field_cell(comp.inner::<ScnScene>(), 45, 28);
            let route = load(&slot, assets, ui, "M15", "b1", from, calls.clone());
            route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
            route.tick(DT);
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let p = route.director.controlled_role_position().unwrap();
            let goal = field_cell(scene, 45, 34);
            let heading = Vec3::sub(&goal, &p);
            let landing = scene.field_jump_landing(0, p, heading).unwrap();
            assert_eq!(scene.test_nav_trigger(0, &landing), Some(121));
            if pointer {
                click(&route, project(&route, goal));
            } else {
                let role = route.manager.get_resolved_role(route.director.sce_vm().state(), -1).unwrap();
                role.transform().borrow_mut().look_at(&Vec3::new(goal.x, p.y, goal.z));
                route.input.borrow().tap(Key::GamePadNorth);
                route.tick(DT);
                route.input.borrow().end_frame();
            }
            let mut jumped = false;
            for _ in 0..160 {
                if route.director.props.borrow().field_jump.is_some() {
                    assert!(!calls.0.borrow().contains(&121));
                    jumped = true;
                } else if jumped {
                    break;
                }
                route.tick(DT);
            }
            assert!(jumped, "pointer {pointer}, {p:?} -> {goal:?}");
            route.settle();
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 121).count(), 1,
                "pointer {pointer}: {:?}", calls.0.borrow());
            assert!(scene.sub_name().eq_ignore_ascii_case("a1"));
            walk_after_exit(&route, scene);
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pit_routes_m06_use_the_incense_burner_instead_of_walking_through_it() {
    with_scene_assets(|assets, ui| {
        let world = assets.load_scn_deferred("M06", "2");
        let comp = world.get_component(crate::openpal3::comdef::IScnSceneComponent::uuid())
            .unwrap().query_interface::<crate::openpal3::comdef::IScnSceneComponent>().unwrap();
        // Old builds let the player save inside the footprint, with
        // every adjacent cell occupied once the real model was loaded.
        let from = field_cell(comp.inner::<ScnScene>(), 184, 169);
        for pointer in [false, true] {
            let slot = TestSlot::new();
            let calls = Entrances::default();
            let route = load(&slot, assets, ui, "M06", "2", from, calls.clone());
            route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
            route.tick(DT);
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let p = route.director.controlled_role_position().unwrap();
            // The censer's live collision box occupies the target itself.
            let cell = scene.nav().get(0, 184, 170).unwrap();
            assert_eq!(cell.distance_to_border, 0);
            let origin = scene.nav_min_coord(0);
            let goal = Vec3::new(origin.x + 184.5 * 12., cell.height, origin.z + 170.5 * 12.);
            assert!(p.y - goal.y > 70.);
            // The visible censer covers the lower cell at the unused 117
            // exit. Both input modes need to use its authored 500 action.
            assert_eq!(scene.nav().cell_at(0, &p), Some((180, 169)));
            assert!(scene.restore_occupied_stand(0, p).is_none());
            assert!(scene.restore_occupied_stand(0, goal).is_none());
            assert_eq!(scene.nav().cell_at(0, &scene.walk_player(0, p, goal)).unwrap().0, 180);
            assert!(!scene.mechanism_input_locked() && calls.0.borrow().is_empty());
            entrance_tests::walk_to(&route, 0, entrance_tests::WalkTarget::Cell(179, 171));
            if pointer {
                click(&route, project(&route, Vec3::new(goal.x, p.y, goal.z)));
            } else {
                route.input.borrow().tap(Key::GamePadEast);
                route.tick(DT);
                route.input.borrow().end_frame();
            }
            for _ in 0..150 {
                if calls.0.borrow().contains(&500) { break; }
                route.tick(DT);
            }
            route.settle();
            assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 500).count(), 1,
                "pointer {pointer}: {:?}", calls.0.borrow());
            assert!(!calls.0.borrow().contains(&117));
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert!(scene.sub_name().eq_ignore_ascii_case("3"));
            walk_after_exit(&route, scene);
        }
    });
}

pub(super) fn from_cell(slot: &TestSlot, assets: &Rc<AssetManager>, ui: &Rc<UiManager>, map: &str,
             block: &str, cell: (i32, i32), calls: Entrances) -> Route {
    let world = assets.load_scn_deferred(map, block);
    let comp = world.get_component(crate::openpal3::comdef::IScnSceneComponent::uuid())
        .unwrap().query_interface::<crate::openpal3::comdef::IScnSceneComponent>().unwrap();
    let p = field_cell(comp.inner::<ScnScene>(), cell.0, cell.1);
    let route = load(slot, assets, ui, map, block, p, calls);
    route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
    route.tick(DT);
    route
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_ladder_climbs_and_descends_without_a_second_click() {
    with_scene_assets(|assets, ui| {
        for (map, room, id, source, dest, layer) in [
            ("M02", "1", 3, (230, 50), (236, 50), 0),
            ("M15", "a", 4, (47, 46), (3, 15), 1),
        ] {
            let slot = TestSlot::new();
            let route = from_cell(&slot, assets, ui, map, room, source, Entrances::default());
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let root = scene.get_root_object(id.into()).unwrap();
            for (end, z) in [(dest, layer), (source, 0)] {
                let p = route.director.controlled_role_position().unwrap();
                let mut point = root.transform().borrow().position();
                point.y = p.y;
                let tap = project(&route, point);
                let display = ui.imgui_context().context_mut().io().display_size;
                let current = route.director.sce_vm().global_state().persistent_state().nav_layer();
                let pick = scene.pick_field(current, 0, tap.map(f32::floor), display);
                assert!(matches!(pick, Some(ClickTarget::Ladder(hit)) if hit == id),
                    "{map}/{room}: {point:?} from {p:?} -> {pick:?}");
                click(&route, tap);
                let mut climbing = false;
                for _ in 0..300 {
                    if route.director.props.borrow().ladder.is_some() {
                        climbing = true;
                    } else if climbing {
                        break;
                    }
                    route.tick(DT);
                }
                assert!(climbing && route.director.props.borrow().ladder.is_none());
                let vm = route.director.sce_vm();
                let state = vm.global_state().persistent_state();
                assert_eq!(state.nav_layer(), z);
                assert_eq!(scene.nav().cell_at(z, &state.position()), Some(end));
                let at = route.director.controlled_role_position().unwrap();
                assert_eq!(scene.nav().cell_at(z, &at), Some(end));
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_ladder_calls_script_once_and_respects_deactivation() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let route = from_cell(&slot, assets, ui, "M02", "3", (4, 29), calls.clone());
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let root = scene.get_root_object(3).unwrap();
        let tap = project(&route, root.transform().borrow().position());
        scene.set_mechanism_active(3, false);
        let display = ui.imgui_context().context_mut().io().display_size;
        assert!(!matches!(scene.pick_field(0, 0, tap, display), Some(ClickTarget::Ladder(3))));
        scene.set_mechanism_active(3, true);
        assert!(matches!(scene.pick_field(0, 0, tap, display), Some(ClickTarget::Ladder(3))));
        click(&route, tap);
        for _ in 0..90 {
            if calls.0.borrow().contains(&105) { break; }
            route.tick(DT);
        }
        route.settle();
        assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 105).count(), 1);
        let comp = route.manager.scn_scene().unwrap();
        assert_eq!(comp.inner::<ScnScene>().sub_name(), "4");
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_ladder_runs_the_m15_story_into_a_real_battle() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let route = from_cell(&slot, assets, ui, "M15", "a", (47, 46), calls.clone());
        {
            let mut vm = route.director.sce_vm_mut();
            let mut state = vm.global_state_mut().persistent_state_mut();
            state.set_global(i16::MIN, 72000);
            prepare_story_party(&mut state, assets, 50);
        }
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let ladder = scene.get_root_object(4).unwrap();
        click(&route, project(&route, ladder.transform().borrow().position()));
        route.play_story_battles(72100, &[[0, 0, 0, 0, 0, 717]]);
        assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 1004).count(), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_area_and_circle_use_the_well_and_sword_socket() {
    with_scene_assets(|assets, ui| {
        for (area, room, cell, id, pid) in [
            ("Q06", "q06", (189, 183), 21, 629),
            ("M24", "1", (52, 40), 52, 500),
        ] {
            for pointer in [false, true] {
                let slot = TestSlot::new();
                let calls = Entrances::default();
                let route = from_cell(&slot, assets, ui, area, room, cell, calls.clone());
                route.director.sce_vm_mut().global_state_mut().persistent_state_mut()
                    .set_global(i16::MIN, 150900);
                let comp = route.manager.scn_scene().unwrap();
                let scene = comp.inner::<ScnScene>();
                let point = scene.click_position(0, ClickTarget::Area(id)).unwrap();
                if pointer {
                    let tap = project(&route, point);
                    let display = ui.imgui_context().context_mut().io().display_size;
                    let pick = scene.pick_field(0, 0, tap.map(f32::floor), display);
                    assert!(matches!(pick, Some(ClickTarget::Area(t)) if t == id), "{area} {pick:?}");
                    click(&route, tap);
                } else {
                    route.input.borrow().tap(Key::GamePadEast);
                    route.tick(DT);
                    route.input.borrow().end_frame();
                }
                for _ in 0..100 {
                    if calls.0.borrow().contains(&pid) { break; }
                    route.tick(DT);
                }
                assert_eq!(calls.0.borrow().iter().filter(|&&n| n == pid).count(), 1,
                    "{area} pointer {pointer}: {:?}", calls.0.borrow());
                route.settle();
                if pid == 629 {
                    let comp = route.manager.scn_scene().unwrap();
                    let scene = comp.inner::<ScnScene>();
                    let p = route.director.controlled_role_position().unwrap();
                    let cell = scene.nav().cell_at(0, &p).unwrap();
                    assert!(cell.0.abs_diff(190) <= 1 && cell.1.abs_diff(208) <= 1, "{cell:?}");
                    assert!(!calls.0.borrow().contains(&630));
                } else {
                    assert!(scene.click_position(0, ClickTarget::Area(id)).is_none());
                    assert!(!scene.get_root_object(53).unwrap().visible());
                }
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_switch_reaches_the_unlocked_m08_ladder() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let route = from_cell(&slot, assets, ui, "M08", "3", (129, 70), calls.clone());
        // Stage only the approaches. Keep the live switches, transfers and
        // entry procedures throughout, including the change to layer 1.
        let press = |id: u16, target: ClickTarget, pid: u32| {
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let root = scene.get_root_object(id.into()).unwrap();
            assert!(root.visible(), "hidden {id} before {pid}");
            let tap = project(&route, root.transform().borrow().position());
            let display = ui.imgui_context().context_mut().io().display_size;
            let picked = scene.pick_field(0, 0, tap, display);
            assert!(matches!((target, picked),
                (ClickTarget::Object(a), Some(ClickTarget::Object(b)))
                | (ClickTarget::Ladder(a), Some(ClickTarget::Ladder(b))) if a == b
            ), "{target:?} -> {picked:?}");
            click(&route, tap);
            for _ in 0..600 {
                if calls.0.borrow().contains(&pid) { break; }
                route.tick(DT);
            }
            route.settle();
            assert_eq!(calls.0.borrow().iter().filter(|&&n| n == pid).count(), 1, "{pid}");
        };
        let door = |layer, pid, edge, dest: &str| {
            let comp = route.manager.scn_scene().unwrap();
            let (at, dx, dz) = super::entrance_tests::approach_on_layer(
                comp.inner::<ScnScene>(), layer, pid, edge,
            );
            assert!(route.director.teleport_controlled_role(at));
            route.step_toward(dx as f32, dz as f32, 12.);
            route.settle();
            assert_eq!(route.manager.scn_scene().unwrap().inner::<ScnScene>().sub_name(), dest);
        };
        let stand = |x, z| {
            let comp = route.manager.scn_scene().unwrap();
            let at = field_cell(comp.inner::<ScnScene>(), x, z);
            assert!(route.director.teleport_controlled_role(at));
            route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
            route.tick(DT);
        };
        press(13, ClickTarget::Object(13), 500);
        {
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert_eq!(scene.switch_state(13), 1);
            assert!(scene.click_position(0, ClickTarget::Object(13)).is_none());
        }
        door(0, 108, (120, 137), "1b");
        stand(14, 47);
        press(2, ClickTarget::Ladder(2), 114);
        door(1, 111, (120, 10), "2");
        assert!(calls.0.borrow().contains(&1501));
        stand(170, 23);
        press(10, ClickTarget::Ladder(10), 117);
        assert_eq!(route.manager.scn_scene().unwrap().inner::<ScnScene>().sub_name(), "4");
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_ocean_platform_clicks_reach_the_m23_story_fight() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let route = from_cell(&slot, assets, ui, "M23", "5", (111, 11), calls.clone());
        {
            let mut vm = route.director.sce_vm_mut();
            let mut state = vm.global_state_mut().persistent_state_mut();
            state.set_global(i16::MIN, 140300);
            prepare_story_party(&mut state, assets, 85);
        }
        let comp = route.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let root = scene.get_root_object(1).unwrap();
        route.walk((113, 24));
        for leg in 1..=11 {
            let start = root.transform().borrow().position();
            click(&route, project(&route, start));
            for _ in 0..240 {
                if scene.mechanism_input_locked() { break; }
                route.tick(DT);
            }
            assert!(scene.mechanism_input_locked(), "failed to board for leg {leg}");
            for step in 0..1200 {
                route.tick(DT);
                if step % 30 == 0 {
                    let at = route.director.controlled_role_position().unwrap();
                    let [x, y] = project(&route, at);
                    let [w, h] = ui.imgui_context().context_mut().io().display_size;
                    assert!((x - w / 2.).abs() < 4. && (y - h / 2.).abs() < 4.);
                }
                if !scene.mechanism_input_locked() { break; }
            }
            assert!(!scene.mechanism_input_locked(), "failed to land after leg {leg}");
            assert!(Vec3::sub(&root.transform().borrow().position(), &start).norm() > 100.);
        }
        let dest = field_cell(scene, 123, 183);
        click(&route, project(&route, dest));
        route.play_story_battles(140500, &[
            [0, 0, 0, 728, 729, 0],
            [0, 0, 0, 730, 730, 0],
            [0, 0, 0, 0, 0, 731],
        ]);
        assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 1002).count(), 1);
    });
}

fn use_item(route: &Route, id: u16, pid: u32, pointer: bool) {
    let layer = route.director.sce_vm().global_state().persistent_state().nav_layer();
    let comp = route.manager.scn_scene().unwrap();
    let scene = comp.inner::<ScnScene>();
    let target = if scene.name().eq_ignore_ascii_case("Q06") && id == 67 {
        ClickTarget::Object(id)
    } else {
        ClickTarget::Item(id, pid)
    };
    let pos = scene.click_position(layer, target)
        .unwrap_or_else(|| panic!("{} #{} hidden or not on L{layer}", scene.name(), id));
    if pointer {
        let tap = project(route, pos);
        let size = route.ui.imgui_context().context_mut().io().display_size;
        let picked = scene.pick_field(layer, 0, tap.map(f32::floor), size);
        match (target, picked) {
            (ClickTarget::Item(..), Some(ClickTarget::Item(i, p))) if i == id && p == pid => {}
            (ClickTarget::Object(_), Some(ClickTarget::Object(i))) if i == id => {}
            _ => panic!("{id} {pid}: {picked:?}"),
        }
        click(route, tap);
    } else {
        route.input.borrow().tap(Key::GamePadEast);
        route.tick(DT);
        route.input.borrow().end_frame();
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_quest_doors_kitchen_basement_and_thunder_hall() {
    with_scene_assets(|assets, ui| {
        for pointer in [false, true] {
            for (map, block, cell, obj, pid, dest, layer) in [
                ("Q01", "yn07", (3, 13), 1, 138, "yn06", 0),
                ("Q06", "q06", (166, 157), 67, 2019, "1", 1),
            ] {
                let slot = TestSlot::new();
                let calls = Entrances::default();
                let route = from_cell(&slot, assets, ui, map, block, cell, calls.clone());
                use_item(&route, obj, pid, pointer);
                for _ in 0..120 {
                    if calls.0.borrow().contains(&pid) { break; }
                    route.tick(DT);
                }
                route.settle();
                assert_eq!(calls.0.borrow().iter().filter(|&&n| n == pid).count(), 1,
                    "{map} pointer={pointer} {:?}", calls.0.borrow());
                let comp = route.manager.scn_scene().unwrap();
                let scene = comp.inner::<ScnScene>();
                assert_eq!(scene.sub_name(), dest);
                let pos = route.director.controlled_role_position().unwrap();
                assert_eq!(route.director.sce_vm().global_state().persistent_state().nav_layer(), layer);
                assert!(scene.get_distance_to_border_by_scene_coord(layer, &pos) > 0.);
            }
        }
    });
}

fn finish_dialogue(route: &Route, pid: u32, stage: i32) {
    for tick in 0..6000 {
        if tick % 4 == 1 && route.director.sce_vm().is_busy() {
            route.input.borrow().tap(Key::GamePadEast);
        }
        route.tick(DT);
        route.input.borrow().end_frame();
        if !route.director.sce_vm().is_busy()
            && route.director.sce_vm().global_state().persistent_state().get_global(i16::MIN) == Some(stage)
        {
            return;
        }
    }
    panic!("stalled at {pid}: {:?}, {:?}, {:?}", route.director.sce_vm().script_progress(),
        route.director.controlled_role_position(),
        route.director.sce_vm().global_state().persistent_state().get_global(i16::MIN));
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_quest_bamboo_to_wooden_sword() {
    with_scene_assets(|assets, ui| {
        for pointer in [false, true] {
            let slot = TestSlot::new();
            let (route, calls) = super::entrance_tests::walk_into(
                assets, ui, &slot, "Q01", "x", (142, 40), 1005, 10401,
            );
            finish_dialogue(&route, 1005, 10402);
            route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
            route.tick(DT);
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            if !pointer {
                route.walk((131, 40));
            }
            use_item(&route, 6, 1006, pointer);
            finish_dialogue(&route, 1006, 10600);
            assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 1006).count(), 1);
            assert!(scene.click_position(0, ClickTarget::Item(6, 1006)).is_none());
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_quest_vine_spirit_drop_starts_the_next_story_fight() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let calls = Entrances::default();
        let mut seed = PersistentState::new(slot.app().into());
        prepare_story_party(&mut seed, assets, 18);
        seed.set_scene_name("M10".into(), "5".into());
        seed.set_nav_layer(1);
        seed.set_global(i16::MIN, 41500);
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        manager.push_scene(assets.load_scn("M10", "5"));
        let (at, dx, dz) = super::entrance_tests::approach_on_layer(
            manager.scn_scene().unwrap().inner::<ScnScene>(), 1, 1004, (48, 51),
        );
        manager.pop_scene();
        seed.set_position(at);
        seed.try_save(1).unwrap();
        let route = Route::load_with_audio(
            slot.app(), assets, ui, "wg005", Default::default(), calls.clone(),
        );
        route.step_toward(dx as f32, dz as f32, 12.);
        route.play_story_battles(41600, &[[0, 0, 0, 0, 0, 712]]);
        route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
        route.tick(DT);
        use_item(&route, 16, 1005, true);
        route.play_story_battles(50100, &[[0, 0, 0, 0, 0, 726]]);
        assert_eq!(calls.0.borrow().iter().filter(|&&n| n == 1005).count(), 1);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_save_points_with_packed_layer_or_missing_height() {
    with_scene_assets(|assets, ui| {
        for (map, block, stand) in [("M08", "1b", (70, 31)), ("M11", "2", (195, 345))] {
            let slot = TestSlot::new();
            let route = from_cell(&slot, assets, ui, map, block, stand, Entrances::default());
            let position = route.director.controlled_role_position().unwrap();
            let hud = route.director.sce_vm().state().status_renderer();
            assert!(route.director.can_save_here(), "{map}/{block} {position:?}");
            click(&route, project(&route, position));
            assert!(hud.is_menu_open(), "{map} pointer");
            hud.set_menu_open(false);
            route.tick(DT);
            route.input.borrow().tap(Key::GamePadWest);
            route.tick(DT);
            route.input.borrow().end_frame();
            assert!(hud.is_menu_open(), "{map} square");
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_pointer_loot_above_shelves_and_on_other_grids() {
    with_scene_assets(|assets, ui| {
        for (map, room, id, layer, x, z, item) in [
            ("M08", "1a", 37, 1, 120, 56, 6209),
            ("M11", "2", 64, 0, 265, 82, 84111),
            ("M15", "c1", 8, 1, 15, 106, 6222),
            ("M22", "4", 15, 1, 230, 113, 6208),
            ("Q01", "bn07", 3, 0, 21, 10, 6005),
            ("Q05", "n14", 1, 0, 6, 5, 6206),
            ("Q08", "q08", 19, 1, 159, 100, 6217),
            ("Q08", "q08", 20, 1, 320, 285, 6223),
            ("Q08", "qn09", 1, 0, 7, 17, 6206),
            ("Q09", "fn05", 1, 0, 7, 15, 6405),
            ("Q09", "cn06", 3, 0, 3, 27, 6402),
            ("Q10", "q10", 9, 0, 116, 120, 6401),
        ] {
            let label = format!("{map}/{room} {id} on L{layer}");
            let slot = TestSlot::new();
            let mut seed = PersistentState::new(slot.app().into());
            seed.stats_mut().fill_all_resources(&assets.stats_data());
            seed.set_scene_name(map.into(), room.into());
            seed.set_nav_layer(layer);
            seed.set_global(i16::MIN, 10600);
            let core = assets.load_scn_deferred(map, room);
            let comp = core.get_component(crate::openpal3::comdef::IScnSceneComponent::uuid()).unwrap()
                .query_interface::<crate::openpal3::comdef::IScnSceneComponent>().unwrap();
            seed.set_position(layer_cell(comp.inner::<ScnScene>(), layer, x, z));
            seed.try_save(1).unwrap();
            let route = Route::load_with_audio(
                slot.app(), assets, ui, "wg005", Default::default(), Entrances::default(),
            );
            route.manager.scene().unwrap().camera_mut().set_aspect(960. / 544.);
            route.tick(DT);
            let comp = route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            let obj = scene.get_root_object(id).unwrap();
            let p = obj.transform().borrow().position();
            let tap = project(&route, p);
            let size = ui.imgui_context().context_mut().io().display_size;
            let target = ClickTarget::Object(id as u16);
            let hit = scene.pick_field(layer, 0, tap, size);
            assert!(matches!(hit, Some(ClickTarget::Object(i)) if i == id as u16), "{label} {hit:?} {tap:?}");
            assert!(scene.pick_field(1 - layer, 0, tap, size).is_none(), "{label}");
            if id == 20 {
                // A blocked strip separates these two walkable points.
                let pos = route.director.controlled_role_position().unwrap();
                assert!(!scene.click_route(layer, pos, target, p).unwrap().is_empty());
            }
            click(&route, tap);
            for _ in 0..450 {
                route.tick(DT);
                if !obj.visible() && !scene.mechanism_input_locked() { break; }
            }
            let vm = route.director.sce_vm();
            let state = vm.global_state().persistent_state();
            assert_eq!(state.nav_layer(), layer, "{label}");
            assert!(!obj.visible(), "{label} {:?}", route.director.controlled_role_position());
            assert_eq!(state.inventory().quantity(item), 1, "{label}");
            assert!(scene.click_position(layer, target).is_none(), "{label}");
        }
    });
}
