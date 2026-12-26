use super::*;
use crate::openpal3::comdef::IScnSceneComponent;
use mini_fs::StoreExt;
use std::path::Path;

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_all_ladders() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let (mut packs, mut scenes, mut maps) = (0, 0, 0);
    let (mut pairs, mut scripts, mut legacy) = (0, 0, 0);
    let mut distant = vec![];
    for item in std::fs::read_dir(Path::new(&path).join("scene")).unwrap() {
        let item = item.unwrap().path();
        if !item.extension().is_some_and(|e| e.eq_ignore_ascii_case("cpk")) { continue; }
        let name = item.file_stem().unwrap().to_str().unwrap();
        packs += 1;
        let entries = assets.vfs().entries(format!("/scene/{name}")).unwrap();
        for file in entries {
            let file = file.unwrap();
            let path = Path::new(&file.name);
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("scn")) { continue; }
            let block = path.file_stem().unwrap().to_str().unwrap();
            scenes += 1;
            let core = assets.load_scn_deferred(name, block);
            let component = core.get_component(IScnSceneComponent::uuid()).unwrap()
                .query_interface::<IScnSceneComponent>().unwrap();
            let scene = component.inner::<ScnScene>();
            let nodes = scene.scn_file.nodes.iter().filter(|n| {
                matches!(n.node_type, ScnNodeTypes::LADDER | ScnNodeTypes::LADDER2)
            }).count();
            if nodes == 0 {
                continue;
            }
            maps += 1;
            // A bare NAV scan would reject the M11/2 endpoint on moving stone 47.
            scene.load_objects_for_test();
            scene.restore_mechanisms(&PersistentState::new("ladder-audit".into()));
            assert_eq!(scene.ladder_triggers.borrow().len(), nodes);
            // An inactive ladder can have a loaded model. Saving its
            // default visibility used to turn it on after re-entry.
            let flags = || scene.ladder_triggers.borrow().iter()
                .map(|l| (l.id, l.active)).collect::<Vec<_>>();
            let before = flags();
            let mut save = PersistentState::new("ladder-round-trip".into());
            scene.snapshot_mechanisms(&mut save);
            scene.restore_mechanisms(&save);
            assert_eq!(flags(), before, "restored {name}/{block}");
            for &(id, active) in &before {
                scene.set_mechanism_active(id, !active);
                scene.snapshot_mechanisms(&mut save);
                scene.set_mechanism_active(id, active);
                scene.restore_mechanisms(&save);
                assert!(flags().contains(&(id, !active)), "{name}/{block}/{id}");
                scene.set_mechanism_active(id, active);
            }
            for i in 0..nodes {
                let (id, active, pos, layer, proc_id, cells) = {
                    let triggers = scene.ladder_triggers.borrow();
                    let t = &triggers[i];
                    (t.id, t.active, t.position, t.layer, t.sce_proc_id, scene.ladder_cells(t))
                };
                let label = format!("{}/{}/{}", name.to_ascii_uppercase(), block.to_ascii_uppercase(), id);
                let selected = ClickTarget::Ladder(id);
                if !active {
                    assert!(scene.click_position(layer, selected).is_none(), "{label}");
                }
                if proc_id != 0 {
                    scripts += 1;
                    let triggers = || matches!(scene.test_ladder(layer, &pos),
                        Some(LadderTestResult::SceProc(p)) if p == proc_id);
                    assert_eq!(triggers(), active, "{label}");
                    assert_eq!(scene.click_position(layer, selected).is_some(), active, "{label}");
                    let wrong_floor = match label.as_str() {
                        "M08/1A/6" => Some((0, (13, 35))),
                        "M08/1B/3" => Some((1, (100, 32))),
                        _ => None,
                    };
                    if let Some((l, cell)) = wrong_floor {
                        let point = scene.walk_cell_center(l, cell).unwrap();
                        assert!(!matches!(scene.test_ladder(l, &point),
                            Some(LadderTestResult::SceProc(p)) if p == proc_id), "{label}");
                    }
                    scene.set_mechanism_active(id, !active);
                    assert_eq!(triggers(), !active, "{label}");
                    scene.set_mechanism_active(id, active);
                    continue;
                }
                let Some([a, b]) = cells else {
                    distant.push(label);
                    continue;
                };
                if !active {
                    if label == "Q01/YA/43" {
                        assert_eq!(a, b);
                        assert!(scene.walk_cell_center(a.0, a.1).is_none());
                        continue;
                    }
                    assert_eq!(label, "M06/1/3");
                    let p = scene.walk_cell_center(a.0, a.1).unwrap();
                    assert!(scene.test_ladder(a.0, &p).is_none());
                    scene.set_mechanism_active(id, true);
                }
                for ((source, from), (target, to)) in [(a, b), (b, a)] {
                    let start = scene.walk_cell_center(source, from).expect(&label);
                    let Some(LadderTestResult::Traverse { id: hit, layer, landing, .. }) =
                        scene.test_ladder(source, &start)
                    else { panic!("unusable {label} from {source}/{from:?}") };
                    assert_eq!((hit, layer), (id, target), "{label}");
                    let anchor = scene.click_position(source, selected).expect(&label);
                    assert!(scene.click_route(source, start, selected, anchor).expect(&label).is_empty());
                    assert!(matches!(scene.ladder_at(source, &start, Some(id)),
                        Some(LadderTestResult::Traverse { id: chosen, layer: l, .. })
                            if chosen == id && l == target), "{label}");
                    assert_eq!(scene.nav.cell_at(layer, &landing), Some(to), "{label}");
                    assert!(scene.get_distance_to_border_by_scene_coord(layer, &landing) > 0.);
                    assert!([(0., 12.), (0., -12.), (-12., 0.), (12., 0.)].into_iter().any(|(dx, dz)| {
                        let next = Vec3::new(landing.x + dx, landing.y, landing.z + dz);
                        let walked = scene.walk_player(layer, landing, next);
                        scene.nav.cell_at(layer, &walked) != Some(to)
                            && scene.get_distance_to_border_by_scene_coord(layer, &walked) > 0.
                    }), "no exit at {label} {to:?}");
                    let old = scene.nav_coord_to_scene_coord(layer, to.0 as f32, to.1 as f32);
                    let recovered = scene.restore_ladder_landing(layer, old);
                    if scene.get_distance_to_border_by_scene_coord(layer, &old) == 0. {
                        legacy += 1;
                        assert_eq!(scene.nav.cell_at(layer, &recovered.expect(&label)), Some(to));
                    } else {
                        assert!(recovered.is_none());
                    }
                }
                if label == "M11/2/3" {
                    let start = scene.walk_cell_center(a.0, a.1).unwrap();
                    let stone = scene.nav.floors.borrow_mut().remove(&47).unwrap();
                    assert!(scene.test_ladder(a.0, &start).is_none());
                    assert!(scene.click_position(a.0, selected).is_none());
                    scene.nav.floors.borrow_mut().insert(47, stone);
                }
                scene.set_mechanism_active(id, active);
                pairs += 1;
            }
            core.unload();
        }
    }
    distant.sort();
    assert_eq!(distant, ["M08/1A/7", "M08/1B/4", "M08/1B/5"]);
    assert_eq!((packs, scenes, maps), (41, 533, 18));
    assert_eq!((pairs, scripts, legacy), (44, 8, 14));
    eprintln!("checked {packs} packs, {scenes} scenes, {pairs} paired ladders, {scripts} scripts, {legacy} recoveries");
}
