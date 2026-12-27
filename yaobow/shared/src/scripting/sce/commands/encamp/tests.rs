use super::*;
use crate::openpal3::{combat::trial::TRIAL_UI, states::stats::Resource, ui_art::fixture};

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_encamp_atlas_and_vita_layout() {
    let _lock = TRIAL_UI.lock().unwrap_or_else(|e| e.into_inner());
    let assets = fixture::shipped();
    let art = assets.ui_art().unwrap();
    for name in ["Remark", "TurnTable", "Pointer", "BlanceBk", "head0", "head1", "head2", "head3", "head4"] {
        assert!(art.atlas(&format!("subgame/encampment/{name}.tga")).is_some(), "{name}");
    }
    let mut saved = PersistentState::new("OpenPAL3".into());
    for id in 1..5 {
        saved.party_mut().set_in_team(id, true);
    }
    let data = assets.stats_data();
    saved.stats_mut().fill_all_resources(&data);
    saved.stats_mut().set_resource(1, Resource::Hp, 14, &data);

    let mut ctx = imgui::Context::create();
    ctx.set_ini_filename(None);
    ctx.io_mut().display_size = [960., 544.];
    let face = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../radiance/radiance-assets/src/embed/fonts/LXGWNeoXiHeiScreen.ttf"
    )).unwrap();
    ctx.fonts().tex_desired_width = 2048;
    ctx.fonts().add_font(&[imgui::FontSource::TtfData {
        data: &face,
        size_pixels: 18.,
        config: Some(imgui::FontConfig {
            glyph_ranges: imgui::FontGlyphRanges::chinese_full(),
            oversample_h: 1,
            ..Default::default()
        }),
    }]);
    let pixels = ctx.fonts().build_rgba32_texture();
    let font = image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.data.to_vec()).unwrap();
    let party = 0b01011; // Jing Tian, Xue Jian and Zi Xuan in the PC reference.
    let mut game = Camp::new(campsite(&assets, 0, party), party, 42, &assets);
    assert!(game.intro.contains("四方象"));
    assert!(game.scene.find_named("CAMP_FIRE", false).is_some());
    assert_eq!(game.scene.lighting().lights.len(), 2);
    check_scenery(&game.scene);
    for id in [0, 1, 3] {
        use crate::openpal3::scene::RoleController;
        let actor = game.scene.find_named(&format!("CAMP_{id}"), false).unwrap();
        let role = RoleController::get_role_controller(actor.clone()).unwrap();
        assert_eq!(role.inner::<RoleController>().active_animation_name(), "c09");
        let transform = actor.transform();
        let t = transform.borrow();
        let p = t.position();
        let m = t.matrix().floats();
        // The actor looks down its local -Z axis, toward the fire.
        assert!((p.x + 2.6) * m[0][2] + (p.z + 237.) * m[2][2] > 0., "{id}");
    }
    let mut live = game.clone();
    let mut party_state = saved.clone();
    for id in [2, 4] {
        party_state.party_mut().set_in_team(id, false);
    }
    let dt = 1. / 30.;
    for _ in 0..2 {
        live.tick(&assets, &mut party_state, dt, true, false);
    }
    assert_eq!(live.phase, Phase::Spin);
    let mut seen = [0u8; 4];
    for frame in 0..60 {
        let before = live.wheel.angle;
        live.tick(&assets, &mut party_state, dt, frame == 24, false);
        if live.phase == Phase::Result {
            break;
        }
        if !live.wheel.braking {
            assert_ne!(live.wheel.angle, before);
        }
        for (mask, id) in seen.iter_mut().zip(live.wheel.heads.unwrap()) {
            *mask |= 1 << id;
        }
    }
    assert_eq!(seen, [party; 4]);
    assert_eq!(live.phase, Phase::Result);
    let final_heads = live.wheel.heads;
    live.tick(&assets, &mut party_state, dt, false, false);
    assert_eq!(live.wheel.heads, final_heads);

    let backdrop = std::env::var_os("PAL3_UI_PREVIEW").map(|_| background(&game.scene));
    for phase in [Phase::Rules, Phase::Prompt, Phase::Spin, Phase::Result, Phase::Status] {
        game.enter(phase);
        game.age = 2.1;
        game.wheel.angle = 187.;
        game.wheel.heads = Some(if phase == Phase::Result { [1; 4] } else { [1, 1, 0, 1] });
        game.draw(ctx.frame(), &assets, &saved);
        let frame = ctx.render();
        if let Some(ref pixels) = backdrop {
            fixture::capture_on(&format!("encamp-{phase:?}"), frame, &font, pixels.clone());
        }
        assert!(frame.draw_lists().any(|list| list.commands().any(|cmd| matches!(cmd,
            imgui::DrawCmd::Elements { cmd_params, .. } if cmd_params.texture_id.id() > 100
        ))));
        for list in frame.draw_lists() {
            for vertex in list.vtx_buffer() {
                let [x, y] = vertex.pos;
                assert!((-1.0..961.).contains(&x) && (-1.0..545.).contains(&y),
                        "{phase:?} {x} {y}");
            }
        }
    }
}

// Sample actual texture bindings and both vertex channels. A diffuse-only
// flip leaves the floor dark, while the opposite leaves a blank monument.
fn check_scenery(scene: &ComRc<IScene>) {
    use radiance::{
        comdef::IStaticMeshComponent,
        components::mesh::StaticMeshComponent,
        rendering::{BlendMode, CullMode},
    };
    let mut seen = [false; 4];
    for name in ["CAMP", "WZ07"] {
        let entity = scene.find_named(name, false).unwrap();
        let mesh = entity.get_component(IStaticMeshComponent::uuid()).unwrap();
        for g in mesh.inner::<StaticMeshComponent>().get_geometries().iter() {
            let texture = g.material.textures().last().unwrap();
            let filename = std::path::Path::new(texture.name()).file_name().unwrap();
            if filename.eq_ignore_ascii_case("floor.tga") && g.vertices.count() == 322 {
                assert!((g.vertices.tex_coord(0).unwrap().y - 0.41819).abs() < 0.0001);
                assert!((g.vertices.tex_coord2(0).unwrap().y - 0.40746).abs() < 0.0001);
                seen[0] = true;
            } else if filename.eq_ignore_ascii_case("01.tga") {
                assert_eq!(g.material.cull(), CullMode::None);
                assert_eq!(g.material.blend(), BlendMode::AlphaTest);
                seen[1] = true;
            } else if filename.eq_ignore_ascii_case("moon.tga") {
                assert_eq!(g.material.blend(), BlendMode::AlphaBlend);
                seen[2] = true;
            } else if name == "WZ07" && g.vertices.count() == 228 {
                assert!((g.vertices.tex_coord(0).unwrap().y - 0.17822).abs() < 0.0001);
                seen[3] = true;
            }
        }
    }
    assert_eq!(seen, [true; 4]);
}

fn background(scene: &ComRc<IScene>) -> image::RgbaImage {
    use crate::openpal3::scene::RoleController;
    use radiance::{
        comdef::IStaticMeshComponent,
        components::mesh::{AnimatedMeshComponent, Geometry, StaticMeshComponent},
        math::Mat44,
    };
    scene.camera_mut().set_aspect(960. / 544.);
    scene.load();
    scene.update(1. / 30.);
    let mut pixels = image::RgbaImage::from_pixel(960, 544, image::Rgba([23, 19, 42, 255]));
    let mut depth = vec![0.; 960 * 544];
    let camera = scene.camera();
    let vp = Mat44::multiplied(camera.projection_matrix(), &Mat44::inversed(camera.transform().matrix()));
    for entity in scene.visible_entities() {
        let matrix = Mat44::multiplied(&vp, entity.world_transform().matrix());
        let mut draw = |g: &Geometry| {
            fixture::raster_vita(g, &matrix, &mut pixels, &mut depth, camera.near_clip());
        };
        if let Some(mesh) = entity.get_component(IStaticMeshComponent::uuid()) {
            for g in mesh.inner::<StaticMeshComponent>().get_geometries().iter() {
                if entity.name() == "CAMP_FIRE" {
                    // The GPU applies the frame animator's UV transform while
                    // rendering. Sample cell zero in the CPU preview.
                    let mut first = g.clone();
                    for i in 0..first.vertices.count() {
                        first.vertices.set_component(
                            i, radiance::rendering::VertexComponents::TEXCOORD,
                            |uv: &mut radiance::math::Vec2| {
                                uv.x *= 0.25;
                                uv.y *= 0.25;
                            },
                        );
                    }
                    draw(&first);
                } else {
                    draw(g);
                }
            }
        }
        if let Some(actor) = RoleController::get_role_controller(entity.clone()) {
            let anim = actor.inner::<RoleController>().active_animation();
            for g in anim.inner::<AnimatedMeshComponent>().blend_morph_target(0.) {
                draw(&g);
            }
        }
    }
    drop(camera);
    scene.unload();
    pixels
}
