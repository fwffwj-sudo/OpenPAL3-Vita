//! Immediate-mode rendering of active type-42 SCN points. No scene entities survive a layer change.
use super::{asset_manager::AssetManager, scene::ScnScene};
use crate::scripting::sce::project_world_point;
use imgui::Ui;
use radiance::math::{Mat44, Vec3};

fn plane(matrix: &Mat44, center: Vec3, size: [f32; 2]) -> Option<[[f32; 2]; 4]> {
    let project = |x, z| {
        project_world_point(
            matrix,
            Vec3::new(center.x + x, center.y + 0.5, center.z + z),
            size,
        )
    };
    let r = 32.;
    let points = [
        project(-r, -r)?,
        project(r, -r)?,
        project(r, r)?,
        project(-r, r)?,
    ];
    for axis in 0..2 {
        if points.iter().all(|p| p[axis] < 0.) || points.iter().all(|p| p[axis] > size[axis]) {
            return None;
        }
    }
    Some(points)
}

pub(crate) fn draw(
    ui: &Ui,
    assets: &AssetManager,
    scene: &ScnScene,
    layer: usize,
    mut point: Vec3,
    matrix: &Mat44,
) -> bool {
    if let Some((x, z)) = scene.nav().cell_at(layer, &point)
        && let Some(cell) = scene.nav().get(layer, x, z)
        && (cell.height - point.y).abs() <= 45.
    {
        point.y = cell.height;
    }
    paint(ui, assets, point, matrix)
}

fn paint(ui: &Ui, assets: &AssetManager, point: Vec3, matrix: &Mat44) -> bool {
    let size = ui.io().display_size;
    let Some([a, b, c, d]) = plane(matrix, point, size) else {
        return false;
    };
    let Some([x, y]) = project_world_point(matrix, point, size) else {
        return false;
    };
    let Some(art) = assets.ui_art() else {
        return false;
    };
    let ring = art.loose(assets, "effect/save");
    let glow = art.loose(assets, "effect/flare5");
    let draw = ui.get_background_draw_list();
    let width = (b[0] - a[0]).hypot(d[0] - a[0]);
    if let Some(tile) = ring {
        draw.add_image_quad(tile.id, a, b, c, d).build();
    }
    if let Some(light) = glow {
        let pulse = (ui.time() as f32 * 3.).sin() * 0.08;
        let r = width * (0.23 + pulse * 0.5);
        draw.add_image(light.id, [x - r, y - r], [x + r, y + r])
            .col([0.82, 1., 1., 0.94])
            .build();
        for (i, dx) in [-0.32, -0.18, 0.20, 0.35].into_iter().enumerate() {
            let h = width * (0.31 + 0.08 * (i as f32 + ui.time() as f32 * 2.).sin());
            let u = x + dx * width;
            let w = width * 0.046;
            draw.add_image(light.id, [u - w, y - 1.5 * h], [u + w, y + h * 0.35])
                .col([1., 0.86, 0.21, 0.38 + pulse])
                .build();
        }
    }
    // Invert the local screen basis for a circular footprint. The hit region
    // foreshortens with the ground instead of following a floating caption.
    let [mx, my] = ui.io().mouse_pos;
    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [d[0] - a[0], d[1] - a[1]]);
    let det = u[0] * v[1] - u[1] * v[0];
    if det.abs() < 0.01 {
        return false;
    }
    let s = ((mx - x) * v[1] - (my - y) * v[0]) / det;
    let t = ((my - y) * u[0] - (mx - x) * u[1]) / det;
    (ring.is_some() || glow.is_some()) && s * s + t * t <= 0.25
}

#[test]
#[ignore = "local PAL3_ASSET_PATH"]
fn shipped_save_ring_projects_on_the_ground_and_clears_offscreen() {
    use super::ui_art::fixture;
    let assets = fixture::shipped();
    use super::comdef::IScnSceneComponent;
    let scene = assets.load_scn_deferred("M23", "3");
    let comp = scene
        .get_component(IScnSceneComponent::uuid())
        .unwrap()
        .query_interface::<IScnSceneComponent>()
        .unwrap();
    let scene = comp.inner::<ScnScene>();
    let (layer, point) = (0..scene.nav().layer_count())
        .find_map(|layer| scene.save_points(layer).next().map(|p| (layer, p)))
        .unwrap();
    assert!(scene.allows_saving(layer, point));
    assert!(
        scene
            .save_points(scene.nav().layer_count())
            .next()
            .is_none()
    );
    let art = assets.ui_art().unwrap();
    assert_eq!(
        art.loose(&assets, "effect/save").unwrap().size,
        [256., 256.]
    );
    let mut ctx = imgui::Context::create();
    ctx.set_ini_filename(None);
    let font = ctx.fonts().build_rgba32_texture();
    let font = image::RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
    ctx.io_mut().display_size = [960., 544.];
    let mut m = Mat44::new_zero();
    m[0][0] = 2.;
    m[1][1] = 3.;
    m[1][2] = -1.9;
    m[3][2] = 0.45;
    m[3][3] = 480.;
    let center = Vec3::new(0., 0., 0.);
    let [a, b, _, _] = plane(&m, center, [960., 544.]).unwrap();
    let [e, f, _, _] = plane(&m, Vec3::new(0., 0., 130.), [960., 544.]).unwrap();
    assert!(b[0] - a[0] > f[0] - e[0]);
    ctx.io_mut().mouse_pos = [480., 272.];
    assert!(paint(ctx.frame(), &assets, center, &m));
    let frame = ctx.render();
    assert_eq!(frame.total_vtx_count, 24);
    fixture::capture("save-ring", frame, &font);
    ctx.io_mut().mouse_pos = [480., 324.];
    assert!(!paint(ctx.frame(), &assets, center, &m));
    ctx.render();
    assert!(!paint(ctx.frame(), &assets, Vec3::new(2000., 0., 0.), &m));
    assert_eq!(ctx.render().total_vtx_count, 0);
    let ground = scene.get_height(layer, scene.scene_coord_to_nav_coord(layer, &point));
    let mut world = m;
    world[0][3] = -2. * point.x;
    world[1][3] = -3. * ground + 1.9 * point.z;
    world[3][3] -= 0.45 * point.z;
    ctx.io_mut().mouse_pos = [480., 272.];
    assert!(draw(ctx.frame(), &assets, scene, layer, point, &world));
    assert_eq!(ctx.render().total_vtx_count, 24);
    m[3][3] = -480.;
    assert!(plane(&m, center, [960., 544.]).is_none());
}
