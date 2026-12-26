// Host fixture for pal3_terrain_checks.py. Markers are filled from the current
// checkout. Geometry, object registration and input are supplied by the tests.
#![allow(dead_code, private_interfaces)]
extern crate self as radiance;

mod math {
    // @vector
    pub struct Mat44([[f32; 4]; 4]);
    impl Mat44 {
        pub fn floats(&self) -> &[[f32; 4]; 4] {
            &self.0
        }
        pub fn gate() -> Self {
            Self([
                [1., 0., 0., 52.],
                [0., 1., 0., 74.],
                [0., 0., 1., 18.],
                [0., 0., 0., 1.],
            ])
        }
    }
}

mod openpal3 {
    pub mod loaders {
        pub mod nav_loader {
            // @point
        }
    }
    mod field_jump {
        // @landing
    }
    mod collision {
        // @collision
    }

    pub mod scene {
        use super::collision::OrientedBox;
        use super::loaders::nav_loader::{NavLayerTrigger, NavMapPoint};
        use crate::math::{Mat44, Vec3};
        use std::cell::RefCell;
        use std::collections::{BTreeMap, HashSet};

        struct NavFile {
            maps: Vec<Map>,
        }
        struct Map {
            layer_triggers: Option<Vec<NavLayerTrigger>>,
            min_coord: Vec3,
            max_coord: Vec3,
            width: u32,
            height: u32,
            map: Vec<Vec<NavMapPoint>>,
        }
        // @nav
        mod flowers {
            use super::*;
            // @flowers
        }
        impl Nav {
            // @sampling
        }

        struct Gate {
            kind: u16,
            id: u16,
            layer: u16,
            active: bool,
        }
        struct Entity(Mat44);
        impl Entity {
            fn visible(&self) -> bool {
                true
            }
            fn transform(&self) -> &Self {
                self
            }
            fn borrow(&self) -> &Self {
                self
            }
            fn matrix(&self) -> &Mat44 {
                &self.0
            }
        }

        struct ScnScene {
            nav: Nav,
            mechanisms: RefCell<Vec<Gate>>,
            nav_triggers: RefCell<Vec<SceNavTrigger>>,
        }
        impl ScnScene {
            fn get_root_object(&self, id: i32) -> Option<Entity> {
                (id == 7).then(|| Entity(Mat44::gate()))
            }
            fn mechanism_bounds(_: &Entity) -> Option<(Vec3, Vec3)> {
                Some((Vec3::new(-1., -24., -2.), Vec3::new(1., 24., 2.)))
            }
            // @walking
        }

        fn flat() -> ScnScene {
            let layers = (0..2).map(|_| Map {
                layer_triggers: None,
                min_coord: Vec3::new_zeros(),
                max_coord: Vec3::new(288., 0., 48.),
                width: 23,
                height: 3,
                map: vec![vec![NavMapPoint { height: 50., distance_to_border: 2 }; 23]; 3],
            }).collect();
            ScnScene {
                nav: Nav::new(NavFile { maps: layers }, true),
                mechanisms: RefCell::default(),
                nav_triggers: RefCell::default(),
            }
        }

        fn sample(layer: usize, kind: u16, on: bool, flag: bool, clearance: u32, delta: i32) {
            let mut scene = flat();
            let target = &mut scene.nav.nav_file.maps[layer].map[1][1];
            target.distance_to_border = clearance;
            if kind == 0 {
                target.height += delta as f32;
            } else {
                scene.nav.floors.borrow_mut().insert(7, MechanismFloor {
                    kind, layer, enabled: on, passable: flag,
                    position: Vec3::new(0., 50. + delta as f32, 0.),
                    rotation: 0.,
                    min: Vec3::new(12., 0., 0.),
                    max: Vec3::new(60., 0., 60.),
                });
            }
            let from = Vec3::new(6., 50., 18.);
            let to = Vec3::new(18., 50., 18.);
            assert_eq!(scene.nav.floor_at(layer, &from), None);
            assert_eq!(scene.nav.floor_at(layer, &to), on.then_some(7));
            assert_eq!(scene.nav.floor_at(1 - layer, &to), None);
            let cell = scene.nav.point_at(layer, &to).unwrap();
            let walk = cell.distance_to_border > 0;
            let segment = scene.nav.walkable_segment_height(layer, &from, &to);
            assert_eq!(segment, walk.then_some(cell.height));
            let pos = scene.walk_player(layer, from, to);
            assert_eq!(pos.z, 18.);
            println!(
                "{layer},{kind},{},{},{clearance},{delta},{},{},{},{}",
                on as u8, flag as u8, walk as u8, cell.height, pos.x, pos.y
            );
        }

        pub fn run() {
            for layer in 0..2 {
                for delta in [0, 45, 46, -45, -46, 20, -20] {
                    sample(layer, 0, false, false, 2, delta);
                    for kind in [22, 34] {
                        for enabled in [false, true] {
                            for pass in [false, true] {
                                for clearance in 0..=3 {
                                    sample(layer, kind, enabled, pass, clearance, delta);
                                }
                            }
                        }
                    }
                }
            }
        }

        // First observed crossings of the M01/1 row boundary. Each observation
        // supplies input XZ, candidate XZ and measured post-step ground XYZ.
        fn measured_boundaries() {
            let samples = [
                ("step+0", 0, 120., [677.692078, 1220.208374], [677.666809, 1219.895874],
                    [677.666809, 120.0, 1219.895874]),
                ("step+45", 0, 165., [677.682556, 1220.088013], [677.658936, 1219.795288],
                    [677.658936, 165.0, 1219.795288]),
                ("step+46", 0, 166., [677.697327, 1220.271729], [677.662048, 1219.834595],
                    [677.697327, 120.0, 1220.271729]),
                ("step-45", 0, 75., [677.695923, 1220.253296], [677.662292, 1219.836914],
                    [677.662292, 75.0, 1219.836914]),
                ("step-46", 0, 74., [677.700562, 1220.310791], [677.666809, 1219.893066],
                    [677.700562, 120.0, 1220.310791]),
                ("floor22-1-1-100-0", 22, 100., [677.700989, 1220.316528], [677.673889, 1219.980713],
                    [677.673889, 100.0, 1219.980713]),
                ("floor34-1-1-100-0", 34, 100., [677.692932, 1220.217651], [677.67041, 1219.938843],
                    [677.67041, 100.0, 1219.938843]),
                ("floor22-1-1-165--24", 22, 165., [677.693726, 1220.226562], [677.667908, 1219.906738],
                    [677.667908, 165.0, 1219.906738]),
                ("floor22-1-1-166--24", 22, 166., [677.694763, 1220.239502], [677.668457, 1219.913452],
                    [677.694763, 120.0, 1220.239502]),
                ("floor22-1-1-75--24", 22, 75., [677.694824, 1220.240601], [677.668762, 1219.917847],
                    [677.668762, 75.0, 1219.917847]),
                ("floor22-1-1-74--24", 22, 74., [677.69519, 1220.246338], [677.668945, 1219.921265],
                    [677.69519, 120.0, 1220.246338]),
                ("floor34-1-1-165--24", 34, 165., [677.696106, 1220.256958], [677.668335, 1219.913086],
                    [677.668335, 165.0, 1219.913086]),
                ("floor34-1-1-166--24", 34, 166., [677.694946, 1220.243286], [677.668823, 1219.9198],
                    [677.694946, 120.0, 1220.243286]),
                ("floor34-1-1-75--24", 34, 75., [677.692566, 1220.212524], [677.665588, 1219.878662],
                    [677.665588, 75.0, 1219.878662]),
                ("floor34-1-1-74--24", 34, 74., [677.690308, 1220.184326], [677.665955, 1219.883057],
                    [677.690308, 120.0, 1220.184326]),
            ];
            let mut scene = flat();
            let map = Map {
                layer_triggers: None,
                min_coord: Vec3::new(-1838.7451, 103.23551, -1755.972),
                max_coord: Vec3::new(1305.0052, 488.37512, 1770.2952),
                width: 261,
                height: 293,
                map: vec![vec![NavMapPoint { height: 120., distance_to_border: 0x204 }; 261]; 293],
            };
            scene.nav = Nav::new(NavFile { maps: vec![map] }, true);
            assert_eq!(scene.nav.cell_size(0), Some((12., 12.)));
            let boundary = scene.nav_min_coord(0).z + 248. * 12.;
            let row_at = |z| scene.nav.cell_at(0, &Vec3::new(678., 120., z)).unwrap().1;
            assert_eq!(row_at(boundary.next_down()), 247);
            assert_eq!(row_at(boundary), 248);
            assert_eq!(row_at(boundary.next_up()), 248);
            assert_eq!(row_at(-1756.), 0);
            assert_eq!(row_at(-1767.972), -1);
            assert!(scene.nav.cell_at(0, &Vec3::new(f32::NAN, 0., 0.)).is_none());
            for (name, kind, level, [x, z], [tx, tz], expected) in samples {
                let from = Vec3::new(x, 120., z);
                let to = Vec3::new(tx, 120., tz);
                let target = &mut scene.nav.nav_file.maps[0].map[247][209];
                target.height = if kind == 0 { level } else { 120. };
                target.distance_to_border = if kind == 0 { 0x204 } else { 0x201 };
                scene.nav.floors.borrow_mut().clear();
                if kind != 0 {
                    // The low floor covers both rows. Moving the footprint by
                    // -24 along Z leaves only the destination covered.
                    let center = if level == 100. { 1214.028 } else { 1190.028 };
                    scene.nav.floors.borrow_mut().insert(10, MechanismFloor {
                        kind, layer: 0, enabled: true, passable: true,
                        position: Vec3::new(675.2549, level, center),
                        rotation: 0.,
                        min: Vec3::new(-30., 0., -48.),
                        max: Vec3::new(30., 0., 36.),
                    });
                }
                assert_eq!(scene.nav.cell_at(0, &from), Some((209, 248)), "{name}");
                assert_eq!(scene.nav.cell_at(0, &to), Some((209, 247)), "{name}");
                assert_eq!(scene.nav.floor_at(0, &from), (level == 100.).then_some(10), "{name}");
                assert_eq!(scene.nav.floor_at(0, &to), (kind != 0).then_some(10), "{name}");
                assert_eq!(scene.nav.point_at(0, &from).unwrap().height, 120., "{name}");
                assert_eq!(scene.nav.point_at(0, &to).unwrap().height, level, "{name}");
                let pos = scene.walk_player(0, from, to);
                assert_eq!([pos.x, pos.y, pos.z], expected, "{name}");
                println!("site,{name},{x},{z},{tx},{tz},{},{},{}", pos.x, pos.y, pos.z);
            }
        }

        fn step_and_grid_controls() {
            let mut scene = flat();
            for ground in [50., -20., -45., 0., 120.] {
                let start = Vec3::new(6., ground, 18.);
                let end = Vec3::new(18., ground, 18.);
                for delta in [44.99_f32, 45., 45.01, -44.99, -45., -45.01] {
                    let row = &mut scene.nav.nav_file.maps[0].map[1];
                    row[0].height = ground;
                    row[1].height = ground + delta;
                    let p = scene.walk_player(0, start, end);
                    let expected = if delta.abs() <= 45. { (18., ground + delta) } else { (6., ground) };
                    assert_eq!((p.x, p.y), expected, "ground={ground}, delta={delta}");
                }
            }

            let mut scene = flat();
            let start = Vec3::new(42., 50., 18.);
            let end = Vec3::new(77., 50., 18.);
            for (middle, last, x) in [(50., 50., 60.), (96., 50., 60.), (75., 100., 42.)] {
                let row = &mut scene.nav.nav_file.maps[0].map[1];
                row[4].height = middle;
                row[5].height = last;
                let p = scene.walk_player(0, start, end);
                assert_eq!((p.x, p.y, p.z), (x, 50., 18.));
            }
            // Preserve non-PAL3 spacing, negative-coordinate floor, full travel
            // and the previous partial stop on a blocked terrain cell.
            let mut file = scene.nav.nav_file;
            file.maps[0].max_coord = Vec3::new(240., 0., 40.);
            scene.nav = Nav::new(file, false);
            assert_eq!(scene.nav.cell_size(0), Some((10., 10.)));
            assert_eq!(scene.nav.cell_at(0, &Vec3::new(-1., 0., 0.)), Some((-1, 0)));
            assert_eq!(scene.walk_player(0, start, end).x, 77.);
            let mid = Vec3::new(52., 50., 18.);
            assert_eq!(scene.walk_player(0, start, mid).y, 100.);
            scene.nav.nav_file.maps[0].map[1][5].distance_to_border = 0;
            assert_eq!(scene.walk_player(0, start, mid).x, 49.5);
        }

        fn layer_controls() {
            let mut s = flat();
            let start = Vec3::new(35.5, 50., 18.);
            let east = Vec3::new(1., 0., 0.);
            let trigger = |x| Some(vec![NavLayerTrigger {
                nav_coord_min: (x, 1),
                nav_coord_max: (x, 1),
            }]);
            s.nav.nav_file.maps[0].layer_triggers = trigger(3);
            s.nav.nav_file.maps[1].layer_triggers = trigger(9);
            for row in &mut s.nav.nav_file.maps[1].map {
                for p in &mut row[..9] {
                    p.distance_to_border = 0;
                }
            }
            // A long frame can straddle a whole 12-unit strip.
            let at = s.walk_player(0, start, Vec3::new(53.5, 50., 18.));
            assert!(s.test_nav_layer_trigger(0, &at), "skipped switch at X={}", at.x);
            let landing = s.layer_landing(0, at, east).unwrap();
            assert_eq!(s.nav.cell_at(1, &landing), Some((9, 1)));
            assert!(s.layer_landing(0, start, east).is_none());
            assert!(s.layer_landing(0, at, Vec3::new_zeros()).is_none());
            assert!(s.layer_landing(0, at, Vec3::new(-1., 0., 0.)).is_none());
            s.mechanisms.borrow_mut().push(Gate { id: 7, kind: 31, layer: 0, active: true });
            assert!(s.layer_landing(0, at, east).is_none());
            s.mechanisms.borrow_mut()[0].layer = 1;
            assert!(s.layer_landing(0, at, east).is_none());
            s.mechanisms.borrow_mut()[0].active = false;
            s.nav.nav_file.maps[1].map[1][9].height = 96.;
            assert!(s.layer_landing(0, at, east).is_none());
            s.nav.nav_file.maps[1].map[1][9].height = 95.;
            assert_eq!(s.layer_landing(0, at, east).unwrap().y, 95.);
            s.nav.nav_file.maps[1].layer_triggers = None;
            assert!(s.layer_landing(0, at, east).is_none());
            assert!(s.restore_field_height(0, Vec3::new(42., 5., 18.)).is_none());
            assert_eq!(s.restore_field_height(0, Vec3::new(42., 4., 18.)).unwrap().y, 50.);
            assert!(s.restore_field_height(1, Vec3::new(42., 4., 18.)).is_none());
            eprintln!("layer strip, heading, doors on both layers, height and restore checks passed");
        }

        pub fn controls() {
            layer_controls();
            measured_boundaries();
            step_and_grid_controls();
            let mut s = flat();
            let a = Vec3::new(42., 50., 18.);
            let b = Vec3::new(54., 50., 18.);
            s.mechanisms.borrow_mut().push(Gate { id: 7, kind: 31, layer: 0, active: true });
            let gate_stop = s.walk_player(0, a, b);
            assert_eq!(gate_stop.x, 45.);
            assert_eq!(s.walk_player(0, a, Vec3::new(77., 50., 18.)).x, 45.);
            eprintln!("Active gate stop X={}", gate_stop.x);
            assert_eq!(s.walk_player(1, a, b).x, 54.);
            let edge = s.walk_player(0, Vec3::new(42., 50., 24.), Vec3::new(54., 50., 24.));
            assert_eq!(edge.x, 54.);
            s.mechanisms.borrow_mut()[0].active = false;
            assert_eq!(s.walk_player(0, a, b).x, 54.);

            let mut narrow = flat();
            for row in [0, 2] {
                for p in &mut narrow.nav.nav_file.maps[0].map[row] {
                    p.distance_to_border = 0;
                }
            }
            assert_eq!(narrow.walk_player(0, a, b).x, 54.);
            let mut wall = flat();
            for row in &mut wall.nav.nav_file.maps[0].map {
                row[4].distance_to_border = 0;
            }
            let stop = wall.walk_player(0, a, Vec3::new(51., 50., 27.));
            assert_eq!((stop.x, stop.y, stop.z), (42., 50., 18.));
            assert_eq!(wall.walk_player(0, a, b).x, 42.);
            // This guard is deliberately stricter than the PC endpoint-only probe.
            assert_eq!(wall.walk_player(0, a, Vec3::new(77., 50., 18.)).x, 42.);
            eprintln!(
                "Wall diagonal XZ=({}, {}) (PC state 2 substate 0: 42, 18)",
                stop.x, stop.z
            );

            let start = Vec3::new(6., 50., 18.);
            let end = Vec3::new(72., 50., 18.);
            let east = Vec3::new(1., 0., 0.);
            s.nav.jump_areas.push((0, (0, 1), (21, 1)));
            for x in 2..=4 {
                s.nav.nav_file.maps[0].map[1][x].distance_to_border = 0x101;
            }
            assert_eq!(s.walk_player(0, start, end).x, start.x);
            let landing = s.field_jump_landing(0, start, east).unwrap();
            assert_eq!(landing.x, 72.);
            let west = Vec3::new(-1., 0., 0.);
            assert_eq!(s.field_jump_landing(0, landing, west).unwrap().x, 6.);
            s.nav_triggers.borrow_mut().push(SceNavTrigger {
                id: 1, active: true, nav_coord_min: (1, 1), nav_coord_max: (1, 1),
                node_type: 0, layer: 0, sce_proc_id: 200,
            });
            let stopped = s.walk_player(0, start, end);
            assert_eq!(stopped.x, 12.);
            assert_eq!(s.test_nav_trigger(0, &stopped), Some(200));
            let from_trigger = s.field_jump_landing(0, stopped, east);
            eprintln!("Jump offered from trigger cell to X={:?}", from_trigger.map(|v| v.x));
            let over_trigger = s.field_jump_landing(0, start, east);
            s.nav.nav_file.maps[0].map[1][6].distance_to_border = 0;
            let short = s.field_jump_landing(0, start, east);
            s.nav.nav_file.maps[0].map[1][6].distance_to_border = 2;
            for x in 2..=4 {
                s.nav.nav_file.maps[0].map[1][x].distance_to_border = 1;
            }
            let wall = s.field_jump_landing(0, start, east);
            assert!(wall.is_none(), "group 0 wall must stop a jump");
            eprintln!(
                "Directional jump X | trigger={:?}, short bank={:?}, group 0={:?}",
                over_trigger.map(|v| v.x), short.map(|v| v.x), wall.map(|v| v.x)
            );
        }
    }
}
fn main() {
    openpal3::scene::controls();
    openpal3::scene::run();
}
