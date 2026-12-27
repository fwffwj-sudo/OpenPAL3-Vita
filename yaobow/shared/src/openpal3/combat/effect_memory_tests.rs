use super::*;
use common::store_ext::StoreExt2;
use fileformats::pal3::effect_link::EffectLinks;
use std::mem::size_of;

fn resources() -> (EffectCatalog, EffectLinks) {
    let fs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let read = |f: &str| {
        fs.read_to_end(&format!("/basedata/basedata/cbdata/{f}"))
            .unwrap()
    };
    (
        EffectCatalog::read(&read("flexeff.data")).unwrap(),
        EffectLinks::read(&read("efflinker.dat")).unwrap(),
    )
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_cast_memory_returns_to_idle_across_the_link_table() {
    let (catalog, links) = resources();
    let catalog = Rc::new(catalog);
    let roots: BTreeSet<_> = links
        .iter()
        .flat_map(|l| l.stages)
        .map(|stage| stage.effect_id)
        .filter(|&root| {
            catalog.effect(root).is_some_and(|e| {
                e.objects
                    .iter()
                    .all(|o| catalog.template(o.template_id).unwrap().kind != EffectKind::Bink)
            })
        })
        .collect();
    let fire: Vec<_> = links
        .get(210)
        .unwrap()
        .stages
        .iter()
        .map(|s| s.effect_id)
        .filter(|id| roots.contains(id))
        .collect();
    assert!(!fire.is_empty());
    let mut ids = EffectGroupIds::default();
    let mut world = EffectWorld::new(0.).unwrap();
    let mut frame = 0;
    let mut old = Vec::new();
    let mut peak = 0;
    let mut busiest = 0;
    let mut retained = 0;
    eprintln!(
        "slot bytes={} fire={fire:?} roots={}",
        size_of::<Option<super::super::effect_instances::EffectInstance<Instance>>>(),
        roots.len()
    );
    for pass in 0..3 {
        for &root in fire.iter().cycle().take(16 * fire.len()).chain(&roots) {
            let plan = Rc::new(EffectPlan::prepare_clocks(&catalog, root).unwrap());
            old.push(Rc::downgrade(&plan));
            let group = world.start(&mut ids, plan, [0.; 3]).unwrap();
            let start = frame;
            while world.group_active(group).unwrap() {
                let live = world.pool.instances().filter(|(_, r)| !r.finished).count();
                if live > peak {
                    peak = live;
                    busiest = root;
                }
                frame += 1;
                assert!(frame - start < 1800, "stalled root {root}");
                world.advance_to(frame as f32 / 30.).unwrap();
                world.children.clear();
            }
            assert!(world.pool.instances().all(|(_, i)| i.finished
                && i.payload.plan.is_none()
                && matches!(i.payload.playback, Playback::Retired)));
            assert_eq!(Rc::strong_count(&catalog), 1);
            assert!(!world.pressure_reported);
            if old.last().unwrap().strong_count() != 0 {
                retained += 1;
            }
            if pass == 0 && old.len() == fire.len() {
                eprintln!(
                    "first fire peak={peak} slots={} retained={retained}",
                    world.pool.instances().count()
                );
            }
        }
        eprintln!(
            "pass={pass} roots={} frames={frame} peak={peak} busiest={busiest} slots={} still_held={} delayed={retained}",
            old.len(),
            world.pool.instances().count(),
            old.iter().filter(|w| w.strong_count() != 0).count()
        );
    }
    assert_eq!((roots.len(), frame, peak, busiest), (182, 83839, 376, 437));
    drop(world);
    assert!(old.iter().all(|w| w.strong_count() == 0));
    assert_eq!(retained, 0);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_binhua_fire_recovers_after_a_failed_33rd_slot() {
    let (catalog, links) = resources();
    let catalog = Rc::new(catalog);
    let mut ids = EffectGroupIds::default();
    let mut world = EffectWorld::new(0.).unwrap();
    let mut frame = 0;
    assert!(
        links
            .get(210)
            .unwrap()
            .stages
            .iter()
            .any(|s| s.effect_id == 476)
    );
    world.pool.fail_next_page_at(32);
    for pass in 0..2 {
        let plan = Rc::new(EffectPlan::prepare_clocks(&catalog, 476).unwrap());
        let group = world.start(&mut ids, plan, [0.; 3]).unwrap();
        let mut peak = 0;
        let begin = frame;
        while world.group_active(group).unwrap() {
            peak = peak.max(world.pool.instances().filter(|(_, i)| !i.finished).count());
            frame += 1;
            assert!(frame - begin < 1800);
            world.advance_to(frame as f32 / 30.).unwrap();
        }
        assert_eq!(Rc::strong_count(&catalog), 1);
        assert_eq!(world.pressure_reported, pass == 0);
        if pass == 1 {
            assert!(peak > 32);
        }
        eprintln!("Fire pass={pass} peak={peak} frames={}", frame - begin);
        world.pressure_reported = false;
    }
}
