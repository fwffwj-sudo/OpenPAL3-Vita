//! Static SCE transfer sites paired with the first local player placement.
//! Branches and separate entry procedures are exercised in the director tests.
use super::*;
use crate::openpal3::{
    comdef::IScnSceneComponent, scene::ScnScene, states::persistent_state::PersistentState,
};
use radiance::math::Vec3;
use std::{collections::BTreeMap, path::Path};

struct Arrival {
    source: String,
    layer: usize,
    x: i32,
    z: i32,
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_progress_story_arrivals() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let mut cases = BTreeMap::<_, Vec<Arrival>>::new();
    let (mut packs, mut loads) = (0, 0);
    let (mut forms, mut world_exits) = (0, 0);
    let mut unlocks = BTreeMap::<i32, u64>::new();
    for item in std::fs::read_dir(Path::new(&path).join("scene")).unwrap() {
        let path = item.unwrap().path();
        if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("cpk")) {
            continue;
        }
        let name = path.file_stem().unwrap().to_str().unwrap();
        let script = Rc::new(assets.load_sce(name));
        packs += 1;
        for (&pid, proc) in &script.procs {
            let mut ctx = SceProcContext::new_from_id(script.clone(), pid);
            let mut target = None;
            let mut layer = 0;
            while !ctx.proc_completed() {
                let pc = ctx.program_counter;
                let opcode = u16::from_le_bytes(proc.inst[pc..pc + 2].try_into().unwrap());
                match opcode {
                    42 => {
                        forms += 1;
                        let _ = ctx.get_next_cmd();
                    }
                    102 => {
                        ctx.program_counter += 4;
                        match data_read::i32(&mut ctx) {
                            13 => world_exits += 1,
                            0 => {}
                            mode => panic!("{name}/{pid}+{pc}: unknown SwitchRS {mode}"),
                        }
                    }
                    125 => {
                        ctx.program_counter += 4;
                        let option = data_read::i32(&mut ctx);
                        let id = data_read::i32(&mut ctx);
                        assert!((0..38).contains(&id) && (0..=2).contains(&option));
                        if option == 2 {
                            let stage = match (name.to_ascii_lowercase().as_str(), pid) {
                                ("q11", 1001) => 111000,
                                ("q08", 1023) => 120100,
                                ("q08", 123) => 130200,
                                ("m22", 1001) => 130400,
                                ("q08", 1045) => 131100,
                                ("q16", 1001) => 140200,
                                ("q16", 1003) => 140600,
                                ("q08", 1029) => 150900,
                                _ => panic!("unmapped unlock at {name}/{pid}+{pc}"),
                            };
                            *unlocks.entry(stage).or_default() |= 1u64 << id;
                        }
                    }
                    63 => {
                        ctx.program_counter += 4;
                        let block = data_read::string(&mut ctx).to_ascii_lowercase();
                        let map = data_read::string(&mut ctx).to_ascii_lowercase();
                        assert!(assets.scene_exists(&map, &block), "{name}/{pid}+{pc}");
                        target = Some(((map, block), format!("{name}/{pid}+{pc}")));
                        layer = 0;
                        loads += 1;
                    }
                    203 => {
                        ctx.program_counter += 4;
                        let index = data_read::i32(&mut ctx);
                        if data_read::i32(&mut ctx) == -1 {
                            layer = index as usize;
                        }
                    }
                    21 => {
                        ctx.program_counter += 4;
                        let z = data_read::i32(&mut ctx);
                        let x = data_read::i32(&mut ctx);
                        if data_read::i32(&mut ctx) == -1
                            && let Some((key, source)) = target.take()
                        {
                            cases.entry(key).or_default().push(Arrival { source, layer, x, z });
                        }
                    }
                    _ => {
                        let _ = ctx.get_next_cmd();
                        assert!(ctx.program_counter > pc);
                    }
                }
            }
        }
    }
    assert_eq!((packs, loads, cases.len()), (41, 1352, 464));
    assert_eq!((forms, world_exits, unlocks.len()), (107, 11, 8));
    let mut legacy = PersistentState::new("old-slot".into());
    let mut active = 0;
    for (stage, ids) in unlocks {
        legacy.set_global(i16::MIN, stage - 1);
        assert_eq!(legacy.world_destinations(), active, "before {stage}");
        active |= ids;
        legacy.set_global(i16::MIN, stage);
        assert_eq!(legacy.world_destinations(), active, "at {stage}");
    }
    assert_eq!(active.count_ones(), 29);

    let mut checked = 0;
    let mut overlap = 0;
    let mut events = 0;
    let mut corrected = 0;
    let mut failed = Vec::new();
    for ((map, block), arrivals) in cases {
        let core = assets.load_scn_deferred(&map, &block);
        let comp = core.get_component(IScnSceneComponent::uuid()).unwrap()
            .query_interface::<IScnSceneComponent>().unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        scene.restore_mechanisms(&PersistentState::new("arrival".into()));
        for a in arrivals {
            // Unreferenced Q01/188 points far outside the bedroom. Q02/1006
            // hides the player on the raft and calls Q02/1002, which loads
            // the inn before returning control. Neither is a free arrival.
            if matches!(a.source.as_str(), "Q01/188+8" | "Q02/1006+0") {
                continue;
            }
            let layer = scene.player_script_layer(a.layer, a.x, a.z);
            corrected += usize::from(layer != a.layer);
            let p = scene.player_script_position(layer, a.x as f32, a.z as f32);
            let cell = scene.nav().cell_at(layer, &p).unwrap();
            let walkable = scene.nav().get(layer, cell.0, cell.1)
                .is_some_and(|q| q.distance_to_border > 0 && (q.height - p.y).abs() <= 45.);
            let can_leave = [(12., 0.), (-12., 0.), (0., 12.), (0., -12.)]
                .into_iter().any(|(dx, dz)| {
                    let to = Vec3::new(p.x + dx, p.y, p.z + dz);
                    let next = scene.walk_player(layer, p, to);
                    scene.nav().cell_at(layer, &next) != Some(cell)
                });
            if !walkable || !can_leave {
                failed.push(format!("{} -> {map}/{block}/{layer} {cell:?}", a.source));
            }
            if let Some(pid) = scene.test_nav_trigger(layer, &p) {
                if (1000..2000).contains(&pid) {
                    assert_eq!(scene.walk_trigger(layer, &p, &p), Some(pid));
                    assert_eq!(scene.walk_trigger(layer, &p, &p), None);
                    events += 1;
                } else {
                    assert_eq!(scene.walk_trigger(layer, &p, &p), None);
                    overlap += 1;
                }
            }
            checked += 1;
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!((checked, corrected, overlap, events), (1331, 2, 37, 4));
}
