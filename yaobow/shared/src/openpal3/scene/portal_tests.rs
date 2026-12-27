use super::*;
use crate::openpal3::{comdef::IScnSceneComponent, ui_art::fixture};
use radiance::{
    math::Mat44,
    rendering::{BlendMode, CullMode, DepthMode},
    scene::CoreEntity,
};

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_penglai_portals_follow_their_own_gate_and_floor() {
    let assets = fixture::shipped();
    for (room, proc_id, ids) in [("2", 114, &[8u16][..]), ("3", 118, &[6, 7, 8][..])] {
        let world = assets.load_scn_deferred("M06", room);
        let comp = world
            .get_component(IScnSceneComponent::uuid())
            .unwrap()
            .query_interface::<IScnSceneComponent>()
            .unwrap();
        let scene = comp.inner::<ScnScene>();
        scene.load_objects_for_test();
        let player = CoreEntity::create("ROLE_0".into(), true);
        let update = |layer| {
            scene.set_mechanism_player(Some((player.clone(), layer)));
            scene.on_updating(1. / 30.);
        };
        update(0);
        let count = || {
            world
                .visible_entities()
                .iter()
                .filter(|e| e.name().starts_with("PAL3_PORTAL_"))
                .count()
        };
        assert_eq!(count(), ids.len());
        for &id in ids {
            let node = scene.scn_file.nodes.iter().find(|n| n.index == id).unwrap();
            let root = world
                .find_named(&format!("PAL3_PORTAL_{id}"), false)
                .unwrap();
            let center = root.world_transform().position();
            let floor = scene.nav.point_at(0, &center).unwrap();
            assert!(root.visible() && root.children().is_empty());
            assert!(Vec3::sub(&center, &node.position).norm() < 0.001);
            assert!((1.0..=3.1).contains(&(center.y - floor.height)));
            assert_eq!(scene.test_nav_trigger(0, &center), Some(proc_id));
            assert!(!scene.allows_saving(0, center));
            let comp = root.get_component(IStaticMeshComponent::uuid()).unwrap();
            let mesh = comp.inner::<StaticMeshComponent>();
            assert_eq!(mesh.geometry_count(), 3);
            for g in mesh.get_geometries().iter() {
                assert!(matches!(g.material.depth(), DepthMode::TestOnly));
                assert_eq!(g.material.blend(), BlendMode::Additive);
                assert_eq!(g.material.cull(), CullMode::None);
            }
            let start = *root.world_transform().matrix();
            scene.on_updating(f32::NAN);
            scene.on_updating(0.1);
            assert!((root.world_transform().matrix()[0][2] - start[0][2]).abs() > 0.01);
            assert!(Vec3::sub(&center, &root.world_transform().position()).norm() < 0.001);

            // Only one exit disappears even when several share the same SCE procedure.
            scene.set_mechanism_active(id, false);
            update(0);
            assert!(!root.visible());
            assert_eq!(count(), ids.len() - 1);
            assert_eq!(scene.test_nav_trigger(0, &center), None);
            let mut saved = PersistentState::new("gate".into());
            scene.snapshot_mechanisms(&mut saved);
            scene.set_mechanism_active(id, true);
            update(0);
            assert!(root.visible());
            scene.restore_mechanisms(&saved);
            update(0);
            assert!(!root.visible());
            scene.set_mechanism_active(id, true);
            update(1);
            assert_eq!(count(), 0);
            scene.snapshot_mechanisms(&mut saved);
            assert_eq!(
                saved.object_visibility("M06", room).unwrap().get(&id),
                Some(&true)
            );
            update(0);
            assert_eq!(count(), ids.len());
            assert_eq!(scene.test_nav_trigger(0, &center), Some(proc_id));
            let heading = scene.portal_entry_rotation(0, &center);
            check_projection(&world, &root, room, id, heading);
        }
    }
}

fn check_projection(
    world: &ComRc<IScene>,
    root: &ComRc<IEntity>,
    room: &str,
    id: u16,
    heading: Option<f32>,
) {
    use image::{Rgba, RgbaImage};
    use std::f32::consts::FRAC_PI_2;

    let center = root.world_transform().position();
    let (w, h) = (960, 544);
    let out = std::env::var_os("PAL3_PORTAL_PREVIEW");
    let mut counts = Vec::new();
    let mut most_visible = 0;
    let distance = 464. * std::f32::consts::SQRT_2;
    let start = heading.unwrap_or(0.) + std::f32::consts::FRAC_PI_4;
    for (frame, angle) in [0., FRAC_PI_2, 2. * FRAC_PI_2, 3. * FRAC_PI_2]
        .into_iter()
        .enumerate()
    {
        let angle = start + angle;
        let target = Vec3::add(
            &center,
            &Vec3::new(if room == "2" { 96. } else { -132. }, -2., 0.),
        );
        let mut camera = world.camera_mut();
        camera.set_aspect(w as f32 / h as f32);
        camera
            .transform_mut()
            .set_position(&Vec3::add(
                &target,
                &Vec3::new(distance * angle.sin(), 464., distance * angle.cos()),
            ))
            .look_at(&target);
        let vp = Mat44::multiplied(
            camera.projection_matrix(),
            &Mat44::inversed(camera.transform().matrix()),
        );
        let draw = |entity: &ComRc<IEntity>, img: &mut RgbaImage, depth: &mut [f32]| {
            let Some(comp) = entity.get_component(IStaticMeshComponent::uuid()) else {
                return;
            };
            let matrix = Mat44::multiplied(&vp, entity.world_transform().matrix());
            for g in comp.inner::<StaticMeshComponent>().get_geometries().iter() {
                fixture::raster_vita(g, &matrix, img, depth, camera.near_clip());
            }
        };
        let mut image = RgbaImage::from_pixel(w, h, Rgba([18, 22, 20, 255]));
        let mut depth = vec![0.; (w * h) as usize];
        for e in world.visible_entities() {
            if !e.name().starts_with("PAL3_") {
                draw(&e, &mut image, &mut depth);
            }
        }
        let bare = image.clone();
        let before = depth.clone();
        draw(root, &mut image, &mut depth);
        assert_eq!(depth, before);
        let changed = image
            .pixels()
            .zip(bare.pixels())
            .filter(|(a, b)| a != b)
            .count();
        counts.push(changed);
        if changed > most_visible {
            most_visible = changed;
            if let Some(path) = &out {
                image
                    .save(std::path::Path::new(path).join(format!("M06-{room}-gate-{id}.png")))
                    .unwrap();
            }
        }
        if frame == 0 {
            assert!(
                changed > 1500,
                "M06/{room} pad {id} obscured on entry: {changed}"
            );
            // A nearer opaque surface must completely hide the light.
            depth.fill(1.);
            let mut hidden = bare.clone();
            draw(root, &mut hidden, &mut depth);
            assert!(hidden == bare);
        }
    }
    eprintln!("M06/{room} pad {id} visible pixels {counts:?}");
    assert!(counts.iter().filter(|&&n| n > 700).count() >= 2);
}
