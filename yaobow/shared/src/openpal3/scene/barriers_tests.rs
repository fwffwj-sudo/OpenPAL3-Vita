use super::*;
use crate::openpal3::comdef::IScnSceneComponent;
use radiance::scene::CoreEntity;

const ROOMS: &str = "M01/2 M02/1 M02/2 M03/1 M06/2 M06/3 M08/2 M08/3 M08/4 M09/1 M09/2
    M10/1 M11/1 M16/1 M16/2 M16/3 M16/4 M16/5 M17/3 M17/4 M17/8 M18/1 M18/2
    M20/1 M20/2 M20/3 M20/4 M21/2 M21/4 M21/5 M21/7 M21/9 M23/3 M24/5 M24/6";

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_leader_barrier_footprints_and_reloads() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let mut totals = [0; 5];
    let mut cleared = [0; 5];
    let mut blocked = vec![];
    for room in ROOMS.split_whitespace() {
        let (map, block) = room.split_once('/').unwrap();
        let root = assets.load_scn_deferred(map, block);
        let comp = root
            .get_component(IScnSceneComponent::uuid())
            .unwrap()
            .query_interface::<IScnSceneComponent>()
            .unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        let mut before = PersistentState::new("before".into());
        scene.snapshot_mechanisms(&mut before);
        let mut todo = vec![];
        for n in scene.scn_file.nodes.iter().filter(|n| n.node_type == 12) {
            let role = n.ladder_nav_coord1.0 as usize;
            let id = n.index;
            let layer = n.nav_layer as usize;
            totals[role] += 1;
            let entity = scene
                .get_root_object(id.into())
                .unwrap_or_else(|| panic!("no obstacle {room}/{id}"));
            assert!(
                entity.visible() && matches!(n.remaining_triggers, 1 | u8::MAX),
                "{room}/{id}"
            );
            assert!(
                scene
                    .nav
                    .box_cells
                    .borrow()
                    .iter()
                    .any(|(&(l, x, z), ids)| l == layer
                        && ids.contains(&id)
                        && scene.nav.box_at(l, x, z)),
                "{room}/{id}"
            );
            if role == 1 {
                let (a, b) = ScnScene::object_bounds(&entity).unwrap();
                assert_eq!((a.x, a.y, a.z), (-30., 16., -24.));
                assert_eq!((b.x, b.y, b.z), (30., 64., 24.));
            }
            todo.push((id, role, layer, n.position));
        }
        let mut cleared_ids = vec![];
        let actors = std::array::from_fn::<_, 5, _>(|id| {
            let actor = CoreEntity::create(format!("ROLE_{id}"), true);
            root.add_entity(actor.clone());
            actor
        });
        while !todo.is_empty() {
            let old = todo.len();
            todo.retain(|&(id, role, layer, center)| {
                let target = ClickTarget::Object(id);
                let (x, z) = scene.nav.cell_at(layer, &center).unwrap();
                let from = (-14..=14)
                    .flat_map(|i| (-14..=14).map(move |j| (x + i, z + j)))
                    .filter_map(|p| scene.walk_cell_center(layer, p))
                    .find(|&p| scene.click_reachable(layer, p, target, center));
                let Some(from) = from else { return true };
                let entity = scene.get_root_object(id.into()).unwrap();
                let set_role = |role: usize| {
                    let a = &actors[role];
                    a.transform().borrow_mut().set_position(&from);
                    scene.set_mechanism_player(Some((a.clone(), layer)));
                };
                set_role((role + 1) % 5);
                scene.activate_click(layer, from, target);
                assert!(!scene.mechanism_input_locked() && entity.visible());
                assert!(
                    scene
                        .take_mechanism_notices()
                        .join("")
                        .contains(LEADERS[role])
                );
                let anchor = scene.click_position(layer, target).unwrap();
                assert!(Vec3::sub(&anchor, &center).norm() < 0.01);
                set_role(role);
                scene.activate_click(layer, from, target);
                assert!(scene.mechanism_input_locked());
                assert!(!scene.allows_saving(layer, from));
                assert!(entity.visible() && !scene.nav.hidden_boxes.borrow().contains(&id));
                let hz = if id % 2 == 0 { 30 } else { 60 };
                for _ in 0..10 * hz {
                    scene.update_mechanisms(1. / hz as f32);
                    if !scene.mechanism_input_locked() {
                        break;
                    }
                }
                assert!(
                    !scene.mechanism_input_locked() && !entity.visible(),
                    "{room}/{id}"
                );
                assert!(scene.nav.hidden_boxes.borrow().contains(&id));
                assert!(scene.click_position(layer, target).is_none());
                cleared[role] += 1;
                cleared_ids.push(id);
                false
            });
            if old == todo.len() {
                break;
            }
        }
        for &(id, _, layer, position) in &todo {
            // 421a90 calls 421150 for both endpoints. Ignoring the chosen
            // piece of timber does not make a clearance-1 bank walkable.
            let (x, z) = scene.nav.cell_at(layer, &position).unwrap();
            let raw = scene.nav.nav_file.maps[layer].map[z as usize][x as usize];
            assert_eq!(raw.distance_to_border as u8, 1, "{room}/{id}");
            assert_eq!(
                scene
                    .nav
                    .get_except(layer, x, z, Some(id))
                    .unwrap()
                    .distance_to_border,
                0
            );
            // The outer timber is on the bank. Once the adjacent
            // pieces have been cut, both paths to the loot must work
            // without opening that bank or walking through the timber.
            let (start, item) = match (room, id) {
                ("M02/1", 25) => ((72, 173), 38),
                ("M03/1", 31) => ((246, 371), 81),
                _ => panic!("{room}/{id}"),
            };
            let mut at = scene.walk_cell_center(layer, start).unwrap();
            let target = ClickTarget::Object(item);
            let anchor = scene.click_position(layer, target).unwrap();
            let path = scene
                .click_route(layer, at, target, anchor)
                .unwrap_or_else(|| panic!("{room}/{id} blocks {item}"));
            assert!(!path.is_empty());
            for point in path {
                let d = Vec3::sub(&point, &at);
                let steps = (d.x.hypot(d.z) / 18.).ceil() as usize;
                for _ in 0..steps {
                    at = scene.walk_player(layer, at, point);
                }
                assert!(
                    Vec3::sub(&at, &point).norm() < 0.1,
                    "{room}/{id} at {at:?} to {point:?}"
                );
            }
            assert!(scene.click_reachable(layer, at, target, anchor));
            assert!(scene.get_root_object(id.into()).unwrap().visible());
            blocked.push(format!("{room}/{id}"));
        }
        let mut after = PersistentState::new("after".into());
        scene.snapshot_mechanisms(&mut after);
        for (saved, active) in [(&before, true), (&after, false)] {
            scene.restore_mechanisms(saved);
            for &id in &cleared_ids {
                let entity = scene.get_root_object(id.into()).unwrap();
                assert_eq!(entity.visible(), active, "{room}/{id}");
                assert_eq!(!scene.nav.hidden_boxes.borrow().contains(&id), active);
                assert_eq!(
                    saved.mechanism_states(map, block).unwrap()[&id].remaining,
                    if before.mechanism_states(map, block).unwrap()[&id].remaining == u8::MAX {
                        u8::MAX
                    } else {
                        u8::from(active)
                    }
                );
            }
        }
        root.unload();
    }
    eprintln!("leader barriers {cleared:?} of {totals:?}, no approach {blocked:?}");
    assert_eq!(totals, [18, 30, 24, 33, 61]);
    assert_eq!(cleared, [18, 30, 24, 33, 59]);
    assert_eq!(blocked, ["M02/1/25", "M03/1/31"]);
}
