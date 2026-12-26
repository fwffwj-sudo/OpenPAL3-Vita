//! PAL3 type 42 (+2). Draw the effect with the scene's camera and depth buffer.
//! Only the save action belongs to the menu. No screen-space marker survives it.
use super::{asset_manager::AssetManager, loaders::pol, scene::ScnScene};
use common::store_ext::StoreExt2;
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt, IStaticMeshComponent},
    components::mesh::{Geometry, StaticMeshComponent, TexCoord},
    math::{Transform, Vec3},
    rendering::{BlendMode, CullMode, SimpleMaterialDef},
    scene::CoreEntity,
};
use std::f32::consts::TAU;

const RADIUS: f32 = 32.;
const BIAS: f32 = 1.;

pub(crate) struct SaveMarker {
    pub layer: usize,
    pub root: ComRc<IEntity>,
    point: Vec3,
    stone: Option<ComRc<IEntity>>,
    phase: f32,
}

pub(crate) fn on_disc(center: Vec3, hit: Vec3) -> bool {
    let d = Vec3::sub(&hit, &center);
    d.x * d.x + d.z * d.z <= RADIUS * RADIUS && d.y.abs() <= 45.
}

impl SaveMarker {
    pub(crate) fn matches(&self, layer: usize, point: Vec3) -> bool {
        self.layer == layer && Vec3::sub(&self.point, &point).norm() < 0.1
    }

    pub(crate) fn create(
        assets: &AssetManager,
        scene: &ScnScene,
        layer: usize,
        point: Vec3,
        index: u16,
    ) -> Option<Self> {
        let root = CoreEntity::create(format!("PAL3_SAVE_{index}"), false);
        let mut center = point;
        if let Some((x, z)) = scene.nav().cell_at(layer, &point)
            && let Some(cell) = scene.nav().get(layer, x, z)
            && (cell.height - point.y).abs() <= 45.
        {
            center.y = cell.height;
        }
        root.transform().borrow_mut().set_position(&center);
        let read = |name: &str| {
            let bytes = assets
                .vfs()
                .read_to_end(format!("/basedata/basedata/effect/{name}.dds"))
                .ok()?;
            Some(
                image::load_from_memory_with_format(&bytes, image::ImageFormat::Dds)
                    .ok()?
                    .into_rgba8(),
            )
        };
        let mut meshes = Vec::new();
        if let Some(mut ring) = read("save") {
            // The original image stores emitted colour on black. Keep the
            // dark texels dark; the additive pass will preserve terrain there.
            for pixel in ring.pixels_mut() {
                pixel[0] = (u16::from(pixel[0]) * 3 / 2).min(255) as u8;
                pixel[1] = (u16::from(pixel[1]) * 5 / 4).min(255) as u8;
            }
            meshes.push(light_mesh(
                "pal3-save-ring",
                ring,
                &[[
                    [-RADIUS, BIAS, -RADIUS],
                    [RADIUS, BIAS, -RADIUS],
                    [RADIUS, BIAS, RADIUS],
                    [-RADIUS, BIAS, RADIUS],
                ]],
            ));
            if let Some(mut flare) = read("flare5") {
                // Use a single batch of crossed, upright light shafts. These
                // are world vertices, not camera-sized or projected sprites.
                let mut beams = Vec::with_capacity(8);
                for (x, z, h) in [
                    (-19., 5., 29.),
                    (14., -14., 24.),
                    (6., 19., 17.),
                    (-7., -18., 20.),
                ] {
                    for (dx, dz) in [(3., 0.), (0., 3.)] {
                        beams.push([
                            [x - dx, h, z - dz],
                            [x + dx, h, z + dz],
                            [x + dx, BIAS, z + dz],
                            [x - dx, BIAS, z - dz],
                        ]);
                    }
                }
                for p in flare.pixels_mut() {
                    let i = p[0];
                    p.0 = [i / 3, i / 4, i / 24, 255];
                }
                meshes.push(light_mesh("pal3-save-lights", flare, &beams));
            }
        }
        // stone.pol names WQ18.tga, shipped alongside it as WQ18.dds.
        let stone = pol::create_menu_preview(
            &assets.component_factory(),
            assets.vfs(),
            "/basedata/basedata/effect/stone.pol",
            None,
        )
        .map_err(|e| {
            log::warn!("PAL3 save stone unavailable: {e:#}");
        })
        .ok();
        if let Some(stone) = &stone {
            root.attach(stone.clone());
        }
        if !meshes.is_empty() {
            let mesh = StaticMeshComponent::new(root.clone(), meshes, assets.component_factory());
            root.add_component(IStaticMeshComponent::uuid(), ComRc::from_object(mesh));
        } else if stone.is_none() {
            return None;
        }
        Some(Self {
            layer,
            root,
            point,
            stone,
            phase: 0.,
        })
    }

    pub(crate) fn update(&mut self, layer: Option<usize>, dt: f32) {
        let active = layer == Some(self.layer);
        self.root.set_visible(active);
        if !active {
            return;
        }
        // Absolute transforms avoid integrating camera movement into the pose.
        // Discard any large wall-clock jump after suspend.
        if dt.is_finite() {
            self.phase = (self.phase + dt.clamp(0., 0.15) * TAU / 8.).rem_euclid(TAU);
        }
        self.root
            .transform()
            .borrow_mut()
            .clear_rotation()
            .rotate_axis_angle_local(&Vec3::UP, self.phase);
        if let Some(stone) = &self.stone {
            stone
                .transform()
                .borrow_mut()
                .clear_rotation()
                .set_position(&Vec3::new(0., 24. + 2.5 * (3. * self.phase).sin(), 0.))
                .rotate_axis_angle_local(&Vec3::UP, self.phase);
        }
        // Scene components run after the normal entity transform pass.
        self.root.update_world_transform(&Transform::new());
    }
}

fn light_mesh(name: &str, image: image::RgbaImage, quads: &[[[f32; 3]; 4]]) -> Geometry {
    let mut vertices = Vec::new();
    let mut uv = Vec::new();
    let mut indices = Vec::new();
    for quad in quads {
        let base = vertices.len() as u32;
        vertices.extend(quad.iter().map(|&[x, y, z]| Vec3::new(x, y, z)));
        uv.extend([[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(|[u, v]| TexCoord::new(u, v)));
        indices.extend([0, 2, 1, 0, 3, 2].map(|i| base + i));
    }
    let material = SimpleMaterialDef::create_with_image(name, Some(image))
        .with_blend(BlendMode::Additive)
        .with_cull(CullMode::None);
    Geometry::new(&vertices, None, &[uv], indices, material)
}

#[test]
fn save_ring_hits_stay_within_the_ground_disc() {
    let center = Vec3::new(70., 20., 60.);
    assert!(on_disc(center, Vec3::new(102., 20., 60.)));
    assert!(!on_disc(center, Vec3::new(102., 20., 72.)));
    assert!(!on_disc(center, Vec3::new(70., 100., 60.)));
}

#[test]
#[ignore = "local PAL3_ASSET_PATH"]
fn shipped_save_ring_animates_in_world_space_and_respects_terrain_and_layer() {
    use super::comdef::IScnSceneComponent;
    use radiance::comdef::{IComponentImpl, ISceneExt};
    use radiance::rendering::DepthMode;

    let assets = super::ui_art::fixture::shipped();
    for (map, room) in [("M01", "1"), ("M02", "1"), ("M23", "3")] {
        let world = assets.load_scn_deferred(map, room);
        let comp = world
            .get_component(IScnSceneComponent::uuid())
            .unwrap()
            .query_interface::<IScnSceneComponent>()
            .unwrap();
        let scene = comp.inner::<ScnScene>();
        let (layer, point) = (0..scene.nav().layer_count())
            .find_map(|i| scene.save_points(i).next().map(|p| (i, p)))
            .unwrap_or_else(|| panic!("No marker on {map}/{room}"));
        assert!(scene.allows_saving(layer, point));
        assert!(
            scene
                .save_points(scene.nav().layer_count())
                .next()
                .is_none()
        );
        scene.load_objects_for_test();
        let player = CoreEntity::create("probe".into(), true);
        scene.set_mechanism_player(Some((player.clone(), layer)));
        scene.on_updating(0.);
        let mut roots = world
            .visible_entities()
            .into_iter()
            .filter(|e| e.name().starts_with("PAL3_SAVE_"));
        let root = roots
            .find(|e| on_disc(point, e.world_transform().position()))
            .unwrap();
        let stone = root
            .children()
            .into_iter()
            .find(|child| child.name().ends_with("stone.pol"))
            .unwrap();
        let matrix = |e: &ComRc<IEntity>| *e.world_transform().matrix();
        let mesh = |e: &ComRc<IEntity>| {
            e.get_component(IStaticMeshComponent::uuid())
                .unwrap()
                .query_interface::<IStaticMeshComponent>()
                .unwrap()
        };
        let base = matrix(&root);
        let up = matrix(&stone);
        let ring_mesh = mesh(&root);
        let geom = ring_mesh.inner::<StaticMeshComponent>().get_geometries();
        assert_eq!(geom.len(), 2);
        for g in geom.iter() {
            assert!(matches!(g.material.depth(), DepthMode::TestOnly));
            assert_eq!(g.material.blend(), BlendMode::Additive);
            assert!(g.indices.len() >= 6);
        }
        let rock = mesh(&stone);
        let rock = rock.inner::<StaticMeshComponent>();
        assert_eq!(rock.geometry_count(), 1);
        let (low, high) = rock.model_bounds().unwrap();
        assert!(high.y - low.y > 20.);
        eprintln!(
            "save {map}/{room} layer={layer} authored={point:?} anchor={:?} stone bounds={low:?} .. {high:?}",
            root.world_transform().position()
        );
        if map == "M02" {
            use super::ui_art::fixture::raster;
            use image::{Rgba, RgbaImage};
            use radiance::math::Mat44;

            let center = root.world_transform().position();
            let (w, h) = (960, 544);
            let mut counts = Vec::new();
            for (frame, angle) in [0., TAU / 4., TAU / 2., TAU * 3. / 4.]
                .into_iter()
                .enumerate()
            {
                {
                    let mut cam = world.camera_mut();
                    cam.set_aspect(w as f32 / h as f32);
                    cam.set_fov43(0.68);
                    cam.transform_mut()
                        .set_position(&Vec3::add(
                            &center,
                            &Vec3::new(320. * angle.sin(), 200., 320. * angle.cos()),
                        ))
                        .look_at(&center);
                }
                let cam = world.camera();
                let vp = Mat44::multiplied(
                    cam.projection_matrix(),
                    &Mat44::inversed(cam.transform().matrix()),
                );
                let mut image = RgbaImage::from_pixel(w, h, Rgba([50, 65, 30, 255]));
                let mut depth = vec![0.; (w * h) as usize];
                let draw = |e: &ComRc<IEntity>, dst: &mut RgbaImage, depth: &mut [f32]| {
                    let Some(component) = e.get_component(IStaticMeshComponent::uuid()) else {
                        return;
                    };
                    let m = Mat44::multiplied(&vp, e.world_transform().matrix());
                    for g in component
                        .inner::<StaticMeshComponent>()
                        .get_geometries()
                        .iter()
                    {
                        raster(g, &m, dst, depth, cam.near_clip());
                    }
                };
                for e in world.visible_entities() {
                    if !e.name().starts_with("PAL3_SAVE_") && !e.name().ends_with("stone.pol") {
                        draw(&e, &mut image, &mut depth);
                    }
                }
                let bare = image.clone();
                draw(&stone, &mut image, &mut depth);
                draw(&root, &mut image, &mut depth);
                let visible = image
                    .pixels()
                    .zip(bare.pixels())
                    .filter(|(a, b)| a != b)
                    .count();
                counts.push(visible);
                if let Ok(out) = std::env::var("PAL3_SAVE_PREVIEW") {
                    image
                        .save(std::path::Path::new(&out).join(format!("save-{frame}.png")))
                        .unwrap();
                }
            }
            // On the western view, M02/1 foliage and the ridge cover
            // part of the disc and stone. Do not hard-code a pixel hash.
            assert!(
                counts[0] > 5000 && counts[3] > 0 && counts[3] * 4 < counts[0] * 3,
                "{counts:?}"
            );
        }
        scene.on_updating(0.1);
        assert!((matrix(&root)[0][2] - base[0][2]).abs() > 0.01);
        assert!((matrix(&stone)[1][3] - up[1][3]).abs() > 0.1);
        for tick in 0..120 {
            world
                .camera_mut()
                .transform_mut()
                .rotate_axis_angle_local(&Vec3::UP, TAU / 120.);
            scene.on_updating(if tick == 0 { f32::NAN } else { 1. / 30. });
            for axis in 0..3 {
                assert_eq!(matrix(&root)[axis][3], base[axis][3]);
            }
            assert!((matrix(&stone)[1][3] - up[1][3]).abs() <= 2.51);
        }
        scene.set_mechanism_player(Some((player, layer + 1)));
        scene.on_updating(1.);
        assert!(!root.visible());
        assert!(
            !world
                .visible_entities()
                .iter()
                .any(|e| e.name() == stone.name())
        );
        scene.set_mechanism_player(None);
        scene.on_updating(0.);
        assert!(!root.visible());
    }
}
