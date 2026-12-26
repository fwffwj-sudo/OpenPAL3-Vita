//! World-space lineup view. Only the camera and two translucent planes
//! change. The production arena, actors, equipment and effects stay live.
use super::*;
use radiance::{
    comdef::IStaticMeshComponent,
    components::mesh::{Geometry, StaticMeshComponent, TexCoord},
    math::Transform,
    rendering::{BlendMode, CullMode, SimpleMaterialDef},
    scene::CoreEntity,
};

pub(super) struct Lineup {
    radius: f32,
    rotation: f32,
    ring: std::cell::OnceCell<Option<ComRc<IEntity>>>,
    saved: Option<(Transform, f32)>,
}

impl Lineup {
    pub(super) fn new(config: &ArenaConfig, positions: &[Vec3; 6]) -> Self {
        // The element of the ground rotates the five actual RolePos seats.
        // Snap to a whole sector: the authored coordinates are not perfectly radial.
        let angle = |p: Vec3| (p.z - positions[5].z).atan2(p.x - positions[5].x);
        let sector = std::f32::consts::TAU / 5.;
        let turns = ((angle(positions[0]) - angle(config.positions[0])) / sector).round();
        Self {
            radius: config.radius,
            rotation: std::f32::consts::PI - config.roll + turns * sector,
            ring: Default::default(),
            saved: None,
        }
    }
}

impl BattleArena {
    pub(in crate::openpal3::combat) fn show_lineup(&mut self, assets: &AssetManager) {
        if self.lineup.saved.is_some() {
            return;
        }
        let center = self.party_positions[5];
        let Some(entity) = self.lineup.ring.get_or_init(|| {
            let entity = self.lineup.create_ring(assets, center)?;
            self.scene.add_entity(entity.clone());
            Some(entity)
        }) else {
            return;
        };
        entity.set_visible(true);
        let mut camera = self.scene.camera_mut();
        self.lineup.saved = Some((camera.transform().clone(), camera.fov43()));
        // Fit to the six foot positions, keeping the vertical framing across
        // PC and Vita. Radiance stores a 4:3 horizontal reference FOV.
        let aspect = camera.aspect().max(1.);
        camera.set_fov43(2. * (aspect * 0.39).atan() / (0.75 * aspect));
        let (sy, cy) = 17f32.to_radians().sin_cos();
        let (sp, cp) = 39f32.to_radians().sin_cos();
        let distance = self.lineup.radius * 364. / 207.;
        let eye = Vec3::add(
            &center,
            &Vec3::scalar_mul(distance, &Vec3::new(-sy * cp, sp, cy * cp)),
        );
        camera.transform_mut().set_position(&eye).look_at(&center);
    }

    pub(in crate::openpal3::combat) fn hide_lineup(&mut self) {
        if let Some((transform, fov)) = self.lineup.saved.take() {
            if let Some(Some(entity)) = self.lineup.ring.get() {
                entity.set_visible(false);
            }
            let mut camera = self.scene.camera_mut();
            *camera.transform_mut() = transform;
            camera.set_fov43(fov);
        }
    }
}

impl Lineup {
    fn create_ring(&self, assets: &AssetManager, center: Vec3) -> Option<ComRc<IEntity>> {
        let load = |name: &str, format| {
            let bytes = assets
                .vfs()
                .read_to_end(format!("/basedata/basedata/{name}"))
                .ok()?;
            image::load_from_memory_with_format(&bytes, format)
                .ok()
                .map(|img| img.into_rgba8())
        };
        // The old 512px cbscene TGA has a different element order. The
        // high resolution DDS and the original WL plane agree on all five.
        let ring = load("cbscene/fivelineup.dds", image::ImageFormat::Dds)
            .or_else(|| load("ui/GameMainUI/Lineup/wl.tga", image::ImageFormat::Tga))?;
        let mut planes = vec![self.plane("pal3-lineup-ring", ring, self.radius * 200. / 207., 0.6)];
        if let Some(mut glow) = load("cbscene/fivelineup_center.tga", image::ImageFormat::Tga) {
            // The centre texture is an intensity mask. Apply the cyan light
            // separately to leave the original gold lines unchanged.
            for pixel in glow.pixels_mut() {
                let v = pixel[0] / 2;
                pixel.0 = [v / 4, v, v, 255];
            }
            planes.push(self.plane("pal3-lineup-center", glow, self.radius * 0.49, 0.7));
        }
        let entity = CoreEntity::create("battle-lineup".into(), true);
        entity.transform().borrow_mut().set_position(&center);
        // This entity can be added after the scene's transform pass.
        entity.update_world_transform(&Transform::new());
        let mesh = StaticMeshComponent::new(entity.clone(), planes, assets.component_factory());
        entity.add_component(IStaticMeshComponent::uuid(), ComRc::from_object(mesh));
        Some(entity)
    }

    fn plane(&self, name: &str, image: image::RgbaImage, extent: f32, height: f32) -> Geometry {
        let (s, c) = self.rotation.sin_cos();
        let uv = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let vertices = uv.map(|[u, v]| {
            let x = (2. * u - 1.) * extent;
            let z = (2. * v - 1.) * extent;
            Vec3::new(c * x - s * z, height, s * x + c * z)
        });
        // fivelineup*.gbf: source alpha + one, depth test, no depth write.
        let material = SimpleMaterialDef::create_with_image(name, Some(image))
            .with_blend(BlendMode::Additive)
            .with_cull(CullMode::None);
        Geometry::new(
            &vertices,
            None,
            &[uv.map(|[u, v]| TexCoord::new(u, v)).to_vec()],
            vec![0, 2, 1, 0, 3, 2],
            material,
        )
    }
}

#[test]
#[ignore = "requires local PAL3_ASSET_PATH"]
fn shipped_lineup_medallions_follow_terrain() {
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let config = ArenaConfig::load(&assets).unwrap();
    // Medallion centres measured in the installed 1024px DDS, in slot order.
    let marks = [
        [511., 280.],
        [726., 431.],
        [380., 684.],
        [644., 683.],
        [298., 432.],
    ];
    for terrain in 0..5 {
        let positions = config.party_positions(terrain);
        let lineup = Lineup::new(&config, &positions);
        let plane = lineup.plane(
            "test-lineup",
            image::RgbaImage::new(1, 1),
            lineup.radius * 200. / 207.,
            0.6,
        );
        let p = |i| *plane.vertices.position(i).unwrap();
        for (slot, [u, v]) in marks.into_iter().enumerate() {
            let point = Vec3::add(
                &positions[5],
                &Vec3::add(
                    &p(0),
                    &Vec3::add(
                        &Vec3::scalar_mul(u / 1024., &Vec3::sub(&p(1), &p(0))),
                        &Vec3::scalar_mul(v / 1024., &Vec3::sub(&p(3), &p(0))),
                    ),
                ),
            );
            let error = (point.x - positions[slot].x).hypot(point.z - positions[slot].z);
            assert!(error < 10., "terrain {terrain} slot {slot}: {error}");
        }
    }
}
