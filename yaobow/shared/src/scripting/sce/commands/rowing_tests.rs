use super::*;

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_rowing_camera_frames_hull_on_vita() {
    use common::store_ext::StoreExt2;
    use crate::scripting::sce::project_world_point;
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let bytes = assets.vfs().read_to_end(BOAT).unwrap();
    let model = fileformats::pol::read_pol(&mut std::io::Cursor::new(bytes)).unwrap();
    let mut camera = Camera::new();
    camera.set_aspect(960. / 544.);
    camera.set_fov43(ROW_FOV43.to_radians());
    let mut leg = Leg::new(&water(256), true).unwrap();
    let mut hull = Transform::new();
    follow_boat(&mut camera, &leg.position);
    let vp = Mat44::multiplied(
        camera.projection_matrix(),
        &Mat44::inversed(camera.transform().matrix()),
    );
    for degree in -45..=45 {
        let yaw = degree as f32;
        let (s, c) = yaw.to_radians().sin_cos();
        leg.dx = leg.dz * yaw.to_radians().tan();
        leg.place_hull(&mut hull);
        let m = hull.matrix();
        assert!((m[0][2] + s).abs() < 1e-5 && (m[2][2] + c).abs() < 1e-5);
        let mvp = Mat44::multiplied(&vp, m);
        let (mut left, mut top, mut right, mut bottom) = (960f32, 544f32, 0f32, 0f32);
        for vertex in model.meshes.iter().flat_map(|m| &m.vertices) {
            let v = &vertex.position;
            let p = Vec3::new(v.x, v.y, v.z);
            let [x, y] = project_world_point(&mvp, p, [960., 544.]).unwrap();
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
        if degree % 45 == 0 {
            eprintln!("yaw {degree} x {left:.1}..{right:.1} y {top:.1}..{bottom:.1}");
        }
        // The flagpole extends behind the gauge. Keep the whole boat
        // between the durability digits and the bottom control prompt.
        assert!(left > 380. && right < 580. && top > 272. && bottom < 450.);
        if degree == 0 {
            // Reference crop spans ~111 of 1280 pixels, including the canopy.
            assert!((81.0..=85.0).contains(&(right - left)));
            assert!((350.0..=360.0).contains(&((top + bottom) * 0.5)));
        }
    }
}

#[test]
fn rowing_loot_keeps_each_receipt_visible_for_three_seconds() {
    let mut notices = LootNotices::default();
    notices.push(vec!["a".into(), "b".into()]);
    notices.advance(1.);
    notices.push(vec!["c".into(), "d".into()]);
    notices.advance(2.);
    assert_eq!(notices.0, [("c".into(), 1.), ("d".into(), 3.)]);
    notices.advance(1.);
    assert_eq!(notices.0, [("d".into(), 2.)]);
    notices.advance(2.);
    assert!(notices.0.is_empty());
}

fn water(depth: u32) -> NavMap {
    NavMap {
        layer_triggers: None,
        max_coord: Vec3::new(768., 0., 960.),
        min_coord: Vec3::new(0., 0., 0.),
        width: 64,
        height: 80,
        map: vec![vec![NavMapPoint { height: 0., distance_to_border: depth }; 64]; 80],
    }
}

fn tick(leg: &mut Leg, map: &NavMap, score: &mut Score, input: Controls) -> Outcome {
    leg.advance(map, input, TICK, score, |_| 0)
}

#[test]
fn rowing_steering_keeps_momentum_and_requires_a_fresh_confirmation() {
    let map = water(0x402);
    let mut leg = Leg::new(&map, true).unwrap();
    let mut score = Score::new(6);
    let free = Controls::default();
    let press = Controls { confirm: true, held: true, ..free };
    for _ in 0..50 {
        assert_eq!(tick(&mut leg, &map, &mut score, press), Outcome::Playing);
    }
    assert_eq!(leg.phase, Phase::Ready);
    tick(&mut leg, &map, &mut score, free);
    tick(&mut leg, &map, &mut score, press);
    assert_eq!(leg.phase, Phase::Sailing);
    assert_eq!((leg.position.x, leg.position.z), (156., 528.));
    for (i, helm) in [-1., -1., 0., 0., 1., 1., 1., -1.].into_iter().enumerate() {
        tick(&mut leg, &map, &mut score, Controls { helm, ..press });
        match i {
            0 => assert!((leg.position.x - 156.17052).abs() < 0.00002),
            3 => assert!((leg.dx - 0.34104).abs() < 1e-6),
            _ => {}
        }
    }
    assert_eq!((leg.position.x, leg.position.z), (157.19362, 555.1201));
    assert!(leg.dx.abs() < 1e-6);
    for _ in 0..25 {
        tick(&mut leg, &map, &mut score, Controls { helm: 1., ..free });
    }
    assert_eq!(leg.dx, -FORWARD);
    assert_eq!(score.bumps, 0);
}

#[test]
fn rowing_four_corners_slide_cooldown_and_retry() {
    let mut map = water(0x402);
    for (x, z, side) in [(11, 41, -1.), (14, 41, 1.), (14, 47, 1.), (11, 47, -1.)] {
        map.map[z][x].distance_to_border = 0x401;
        assert_eq!(blocked_side(&map, 156., 530.26), Some(side));
        map.map[z][x].distance_to_border = 0x402;
    }
    let mut leg = Leg::new(&map, true).unwrap();
    leg.phase = Phase::Sailing;
    let mut score = Score::new(6);
    let free = Controls::default();
    map.map[41][11].distance_to_border = 0;
    tick(&mut leg, &map, &mut score, free);
    assert_eq!((leg.position.x, leg.position.z), (158.37, 528.));
    assert!((884..=917).contains(&score.hp));
    assert_eq!(score.bumps, 1);
    let hp = score.hp;
    map.map[41][11].distance_to_border = 2;
    for _ in 0..120 {
        score.cooldown -= 1;
        score.contact();
        assert_eq!(score.hp, hp);
    }
    score.hp = 83;
    score.chests = 4;
    map.map[41][11].distance_to_border = 0;
    tick(&mut leg, &map, &mut score, free);
    assert_eq!((score.hp, score.bumps, score.rng.draws()), (0, 2, 122));
    assert_eq!(leg.phase, Phase::Sunk);
    let again = Controls { confirm: true, ..free };
    assert_eq!(tick(&mut leg, &map, &mut score, again), Outcome::Playing);
    tick(&mut leg, &map, &mut score, free);
    assert_eq!(tick(&mut leg, &map, &mut score, again), Outcome::Retry(false));
    score.retry(false);
    assert_eq!((score.hp, score.cooldown, score.chests, score.bumps), (1000, 0, 4, 0));
    assert_eq!(score.rng.draws(), 122);
    let mut leg = Leg::new(&map, false).unwrap();
    assert_eq!((leg.position.x, leg.position.z), (80., 528.));
    map.map[44][6].distance_to_border = 0x302;
    assert_eq!(tick(&mut leg, &map, &mut score, free), Outcome::Next);
    map.map[44][6].distance_to_border = 0x502;
    assert_eq!(tick(&mut leg, &map, &mut score, free), Outcome::Land);
}

#[test]
fn rowing_stall_can_restart_with_assistance_and_bounded_fallback() {
    let map = water(0x401);
    let mut score = Score::new(6);
    for assisted in [false, true] {
        score.retry(assisted);
        let mut leg = Leg::new(&map, false).unwrap();
        let mut result = Outcome::Playing;
        for _ in 0..120 {
            result = tick(&mut leg, &map, &mut score, Controls::default());
        }
        if assisted {
            assert_eq!(result, Outcome::Invalid);
        } else {
            assert_eq!(leg.phase, Phase::Stuck);
            tick(&mut leg, &map, &mut score, Controls::default());
            let assist = Controls { assist: true, ..Default::default() };
            assert_eq!(tick(&mut leg, &map, &mut score, assist), Outcome::Retry(true));
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_rowing_matches_normalized_pc_motion_in_all_sections() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    // PC 1.04, fixed scaled tick 1.5. Include restarts at X = 80.
    for (river, section, first, ticks, x, y, z, contacts, end) in [
        ("M04", "1", true, 1916, 35.129993, -134.8063, 6850.403, 51, Outcome::Next),
        ("M04", "1", false, 1884, 34.969997, -134.2077, 6850.403, 19, Outcome::Next),
        ("M04", "2", false, 1636, -133.30006, 237.01599, 5768.949, 90, Outcome::Land),
        ("M05", "1", true, 1334, 25.649992, 245.993, 4863.7827, 55, Outcome::Next),
        ("M05", "1", false, 1302, 25.489996, 245.993, 4863.7827, 23, Outcome::Next),
        ("M05", "2", false, 1307, 224.56985, 202.12027, 4690.8857, 79, Outcome::Next),
        ("M05", "3", false, 1336, -322.8997, 245.993, 4141.6836, 270, Outcome::Land),
    ] {
        let nav = assets.load_nav(river, section);
        let map = &nav.maps[0];
        for hz in [30., 60., 120.] {
            let mut leg = Leg::new(map, first).unwrap();
            leg.phase = Phase::Sailing;
            let mut score = Score::new(6);
            let mut outcome = Outcome::Playing;
            for _ in 0..4000 {
                outcome = leg.advance(map, Controls::default(), 1. / hz, &mut score, |_| 0);
                if outcome != Outcome::Playing || leg.phase != Phase::Sailing {
                    break;
                }
            }
            assert_eq!(
                (outcome, leg.ticks, score.rng.draws()),
                (end, ticks, contacts),
                "{river}/{section} at {hz} Hz, {:?}", leg.position
            );
            assert!(
                Vec3::sub(&leg.position, &Vec3::new(x, y, z)).norm() < 0.001,
                "{river}/{section} at {hz} Hz, {:?}", leg.position
            );
        }
    }

    let nav = assets.load_nav("M04", "1");
    let map = &nav.maps[0];
    let mut leg = Leg::new(map, true).unwrap();
    leg.phase = Phase::Sailing;
    let mut score = Score::new(6);
    for i in 0..1911 {
        let helm = match i {
            10..=19 => 1.,
            220..=229 => -1.,
            _ => 0.,
        };
        let input = Controls { helm, ..Default::default() };
        let outcome = tick(&mut leg, map, &mut score, input);
        assert_eq!(outcome, if i < 1910 { Outcome::Playing } else { Outcome::Next });
        let p = match i {
            230 => Vec3::new(-202.09203, 120.76123, 1311.0934),
            900 => Vec3::new(-202.09203, 2.1155043, 3582.348),
            1210 => Vec3::new(-299.26184, -94.65244, 4494.258),
            1910 => Vec3::new(-311.11182, -134.57146, 6850.403),
            _ => continue,
        };
        assert!(Vec3::sub(&leg.position, &p).norm() < 0.001, "{i} {:?}", leg.position);
    }
    assert_eq!(score.rng.draws(), 46);
}
