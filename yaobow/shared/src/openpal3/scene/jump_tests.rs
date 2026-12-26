use super::*;
use crate::openpal3::comdef::IScnSceneComponent;
use mini_fs::StoreExt;
use std::path::Path;

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_all_jumps() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let path = std::env::var("PAL3_ASSET_PATH").unwrap();
    let (mut packs, mut scenes, mut maps) = (0, 0, 0);
    let (mut areas, mut crossings, mut jiulong, mut gaps) = (0, 0, 0, 0);
    let mut flat = vec![];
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

            let regions = &scene.nav.jump_areas;
            let nodes = scene.scn_file.nodes.iter().filter(|node| {
                node.node_type == ScnNodeTypes::FIELD_JUMP_AREA && node.active != 0
            });
            assert_eq!(nodes.clone().count(), regions.len(), "{name}/{block}");
            if !regions.is_empty() {
                scene.load_objects_for_test();
                scene.restore_mechanisms(&PersistentState::new("jump-audit".into()));
                maps += 1;
            }

            // Also inspect the parts of a ravine beyond the prompt rectangles.
            for (layer, map) in scene.nav.nav_file.maps.iter().enumerate() {
                for (z, row) in map.map.iter().enumerate() {
                    for (x, raw) in row.iter().enumerate() {
                        let flags = raw.distance_to_border;
                        if flags as u8 >= 2 || (flags >> 8) as u8 != 1 {
                            continue;
                        }
                        gaps += 1;
                        assert!(scene.nav.is_jump_gap(layer, flags), "{name}/{block}/{layer}");
                        let p = scene.nav.get(layer, x as i32, z as i32).unwrap();
                        assert_eq!(p.distance_to_border, 0, "{name}/{block}/{layer} {x},{z}");
                    }
                }
            }
            for (node, &(layer, min, max)) in nodes.zip(regions) {
                areas += 1;
                let label = format!("{name}/{block}/{}", node.index);
                if crossings_in(scene, layer, min, max).next().is_none() {
                    for z in min.1..=max.1 {
                        for x in min.0..=max.0 {
                            assert!(scene.nav.get(layer, x, z).unwrap().distance_to_border > 0, "{label}");
                        }
                    }
                    flat.push(label);
                    continue;
                }
                crossings += 1;
                if name.eq_ignore_ascii_case("M02") {
                    jiulong += 1;
                }
            }
            core.unload();
        }
    }
    flat.sort();
    eprintln!("jump scan: {packs} packs, {scenes} scenes, {maps} maps, {areas} areas, {crossings} two-way crossings, {jiulong} in M02, {gaps} blocked cells, flat {flat:?}");
    assert_eq!(flat, ["M06/2/51", "M06/2/52", "M06/2/53"]);
    assert_eq!((packs, scenes, maps, areas, crossings, jiulong, gaps), (41, 533, 11, 104, 101, 20, 10388));
}

fn crossings_in(
    scene: &ScnScene, layer: usize, min: (i32, i32), max: (i32, i32),
) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
    let origin = scene.nav_min_coord(layer);
    let cells = (min.1..=max.1).flat_map(move |z| (min.0..=max.0).map(move |x| (x, z)));
    cells.filter_map(move |(x, z)| {
        let p = scene.nav.get(layer, x, z)?;
        (p.distance_to_border != 0).then(|| Vec3::new(
            origin.x + (x as f32 + 0.5) * 12.,
            p.height,
            origin.z + (z as f32 + 0.5) * 12.,
        ))
    }).flat_map(move |start| {
        (0..8).filter_map(move |i| {
            let (a, b) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            let end = scene.field_jump_landing(layer, start, Vec3::new(a, 0., b))?;
            (can_cross(scene, layer, start, end) && can_cross(scene, layer, end, start))
                .then_some((start, end))
        })
    })
}

impl ScnScene {
    // Use the same shipped rectangles as the NAV audit. Avoid leaving a
    // scene in the middle of a batch. M15's exit gets its own story test.
    pub(crate) fn input_jump_samples(&self, layer: usize) -> Vec<(u16, Vec<(Vec3, Vec3)>)> {
        self.scn_file.nodes.iter()
            .filter(|node| node.node_type == ScnNodeTypes::FIELD_JUMP_AREA && node.active != 0)
            .zip(&self.nav.jump_areas)
            .filter(|(_, (l, ..))| *l == layer)
            .map(|(node, &(_, min, max))| {
                let good = |p| self.test_nav_trigger(layer, &p).is_none()
                    && !self.test_nav_layer_trigger(layer, &p);
                let pairs = crossings_in(self, layer, min, max)
                    .filter(|&(a, b)| good(a) && good(b))
                    .filter(|&(a, b)| [(a,b), (b,a)].iter().all(|&(from, to)| {
                        self.click_jump(layer, from, to).is_some_and(|p| {
                            good(p) && Vec3::sub(&p, &to).norm() <= 24.
                        })
                    }))
                    .take(96).collect();
                (node.index, pairs)
            }).collect()
    }
}

fn can_cross(scene: &ScnScene, layer: usize, start: Vec3, dest: Vec3) -> bool {
    let Some(landing) = scene.click_jump(layer, start, dest) else { return false };
    // Starting on the bank must yield a jump, not a walking waypoint across water.
    let target = ClickTarget::Ground(dest);
    assert!(scene.click_route(layer, start, target, dest).unwrap().is_empty());
    assert!(scene.nav.walkable_segment_height(layer, &start, &landing).is_none());
    assert!(scene.get_distance_to_border_by_scene_coord(layer, &landing) > 0.);
    let delta = Vec3::sub(&landing, &start);
    assert!(delta.x.hypot(delta.z) <= 168.01);
    let mut walk = start;
    for _ in 0..32 {
        let next = scene.walk_player(layer, walk, landing);
        if (walk.x, walk.z) == (next.x, next.z) {
            return true;
        }
        if Vec3::sub(&next, &landing).norm() < 0.1 {
            return false;
        }
        walk = next;
    }
    false
}
