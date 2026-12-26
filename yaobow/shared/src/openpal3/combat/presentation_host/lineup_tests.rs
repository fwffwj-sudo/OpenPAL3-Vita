use super::BattlePresentationHost;
use crate::openpal3::{
    combat::{
        arena::{ArenaConfig, BattleArena},
        battle::{AttackPattern, BattleState, PhysicalActor},
        commands::BattleCommands,
        timeline::ACTOR_SLOTS,
        timeline::Opening,
        trial::TrialInput,
        ui::BattleUiCommand,
    },
    scene::{RoleController, create_mv3_entity},
    states::stats::{Attributes, Resources},
    ui_art::fixture,
};
use crate::scripting::sce::project_world_point;
use image::{Rgba, RgbaImage};
use radiance::{
    comdef::{IEntityExt, ISceneExt, IStaticMeshComponent},
    components::mesh::{AnimatedMeshComponent, Geometry, StaticMeshComponent},
    math::Mat44,
    rendering::{BlendMode, CullMode, DepthMode, ShaderProgram},
};

fn ship(aspect: f32, source: usize) -> Box<BattlePresentationHost> {
    let assets = fixture::shipped();
    let config = ArenaConfig::load(&assets).unwrap();
    let select = config.select("m04", "1", 4).unwrap();
    assert_eq!(select.name, "z05");
    let mut places = [None; ACTOR_SLOTS];
    let mut actors = std::array::from_fn(|_| None);
    let mut seats = vec![(0, 3), (1, 5), (3, 1), (5, 3), (6, 5)];
    if source == 3 {
        seats.extend([(7, 2), (8, 6)]);
    }
    for (id, seat) in seats {
        places[id] = Some(seat);
        let (hp, max_hp, qi, mp, max_mp) = match id {
            0 => (125, 125, 36, 61, 70),
            1 => (89, 120, 34, 23, 60),
            3 => (39, 130, 33, 90, 90),
            _ => (153 - id as i32 * 11, 165, 21, 75, 90),
        };
        let mut actor = PhysicalActor::new(
            9,
            Attributes {
                hp: max_hp,
                mp: max_mp,
                attack: 350,
                defense: 30,
                speed: 10,
                ..Default::default()
            },
            Resources { hp, mp, qi },
        );
        actor.normal_attack = 924;
        if id == 3 {
            actor.weapon_subtype = 3;
        }
        if id >= 5 {
            actor.role_id = Some(if id % 2 == 1 { 7318 } else { 7319 });
        }
        actors[id] = Some(actor);
    }
    let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 0);
    battle.set_formation(places, [AttackPattern::Single; ACTOR_SLOTS]);
    battle.tactics = Default::default();
    for (slot, fraction) in [(0, 9), (1, 4), (3, 7), (5, 8), (6, 7), (7, 8), (8, 7)] {
        if slot == source || places[slot].is_none() {
            continue;
        }
        battle.timeline_mut().set_progress(
            slot,
            super::super::timeline::READY_THRESHOLD * fraction / 10,
            0,
            false,
        );
    }
    let (mut arena, entry) =
        BattleArena::load_ordinary_entry(&assets, &config, select, &places, aspect).unwrap();
    let data = assets.stats_data();
    let chest = data.combat_role(7318).unwrap().model.as_str();
    let star = data.combat_role(7319).unwrap().model.as_str();
    for (id, model) in [
        (0, "101"),
        (1, "104"),
        (3, "107"),
        (5, chest),
        (6, star),
        (7, chest),
        (8, star),
    ] {
        if places[id].is_none() {
            continue;
        }
        let body = create_mv3_entity(
            assets.clone(),
            model,
            if id < 5 { "z04" } else { "z1" },
            format!("formation-{id}"),
            true,
        )
        .unwrap();
        arena.add_actor(id, body.clone()).unwrap();
        if let Some(item) = [6603, 82201, 0, 82301].get(id) {
            super::super::weapons::attach(
                &assets,
                &arena.scene,
                id,
                body,
                assets.stats_data().item(*item).unwrap(),
            )
            .unwrap();
        }
    }
    let mut host =
        Box::new(BattlePresentationHost::new(arena, BattleCommands::new(battle), entry).unwrap());
    host.arena.scene.set_active(true);
    host.arena.scene.load();
    for _ in 0..120 {
        host.advance(1. / 60.).unwrap();
        host.arena.scene.update(1. / 60.);
        if host.entry_finished() {
            break;
        }
    }
    assert!(host.entry_finished());
    host.enable_trial_casting(&assets).unwrap();
    super::super::weapons::synchronize(&host.arena.scene);
    host.arena.scene.update(0.);
    host
}

fn view(arena: &BattleArena) -> Mat44 {
    let camera = arena.scene.camera();
    Mat44::multiplied(
        camera.projection_matrix(),
        &Mat44::inversed(camera.transform().matrix()),
    )
}

pub(in crate::openpal3::combat) fn hud_context(w: f32) -> (imgui::Context, RgbaImage) {
    let mut ctx = imgui::Context::create();
    ctx.set_ini_filename(None);
    let vita = w == 960.;
    let face = if vita {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../radiance/radiance-assets/src/embed/fonts/LXGWNeoXiHeiScreen.ttf"
        ))
        .unwrap()
    } else {
        crate::load_game_font(
            crate::GameType::PAL3,
            &std::env::var("PAL3_ASSET_PATH").unwrap(),
        )
        .unwrap()
    };
    let mut config = imgui::FontConfig {
        glyph_ranges: imgui::FontGlyphRanges::chinese_full(),
        ..Default::default()
    };
    if vita {
        ctx.fonts().tex_desired_width = 2048;
        ctx.fonts()
            .flags
            .insert(imgui::FontAtlasFlags::NO_POWER_OF_TWO_HEIGHT);
        config.oversample_h = 1;
    }
    ctx.fonts().add_font(&[imgui::FontSource::TtfData {
        data: &face,
        size_pixels: if vita { 18. } else { 20. },
        config: Some(config),
    }]);
    let font = ctx.fonts().build_rgba32_texture();
    let font = RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
    (ctx, font)
}

pub(in crate::openpal3::combat) fn spell_ship(
    aspect: f32,
    source: usize,
    with_gu: bool,
) -> (
    Box<BattlePresentationHost>,
    std::rc::Rc<crate::openpal3::asset_manager::AssetManager>,
) {
    let mut host = ship(aspect, source);
    host.arena.frame_formation(true);
    let assets = host.trial_assets.as_ref().unwrap().clone();
    if with_gu {
        host.commands
            .battle_mut_for_test()
            .item_bag
            .receive(6113, 1, &assets.stats_data());
    }
    (host, assets)
}

pub(in crate::openpal3::combat) fn queued_spell(
    host: &BattlePresentationHost,
    slot: usize,
) -> Option<(u32, super::super::magic::SpellTargets)> {
    let id = host.queued[slot]?;
    let (source, spell) = host.commands.spell_action(id).unwrap();
    assert_eq!(slot, source);
    Some((spell, host.commands.spell_targets(id).unwrap()))
}

#[test]
#[ignore = "uses local PAL3_ASSET_PATH and the real z05 arena"]
fn shipped_ai_third_actor_on_ship() {
    for [w, h] in [[1280., 768.], [960., 544.]] {
        let (mut ctx, font) = hud_context(w);
        let mut host = ship(w / h, 3);
        let entry = *host.arena.scene.camera().transform().matrix().floats();
        host.arena.frame_formation(true);
        assert_eq!(
            &entry,
            host.arena.scene.camera().transform().matrix().floats()
        );
        let original = view(&host.arena);
        host.arena.frame_formation(false);
        assert_eq!(original.floats(), view(&host.arena).floats());
        for (slot, x, y) in [(0, 1034., 469.), (1, 1044., 608.), (3, 777., 629.)] {
            let world = host.arena.actor(slot).unwrap().world_transform().position();
            let [px, py] = project_world_point(&original, world, [w, h]).unwrap();
            assert!((px - w * 0.5 - (x - 640.) * h / 768.).abs() < 3.);
            assert!((py - y * h / 768.).abs() < 3.);
        }
        ctx.io_mut().display_size = [w, h];
        let s = (w / 1280.0f32).min(h / 768.);
        let names = std::array::from_fn(|i| format!("slot-{i}"));
        let click = |ctx: &mut imgui::Context,
                     host: &mut BattlePresentationHost,
                     x: f32,
                     y: f32,
                     preview: Option<&str>| {
            for down in [false, true, false] {
                ctx.io_mut().mouse_pos = [w * 0.1 + x * s, h + (y - 99.) * s];
                ctx.io_mut().mouse_down[0] = down;
                let ui = ctx.frame();
                host.draw_trial_ui(ui, &names, false, &TrialInput::default());
                let data = ctx.render();
                assert_eq!(host.ui.selected_source(), Some(3));
                assert_eq!(original.floats(), view(&host.arena).floats());
                if let Some(name) = preview {
                    fixture::capture(&format!("ai-hud-{name}"), data, &font);
                    if std::env::var_os("PAL3_UI_PREVIEW").is_some() {
                        fixture::capture_on(
                            &format!("ai-battle-{name}"),
                            data,
                            &font,
                            render(&host.arena, w as u32, h as u32, 0),
                        );
                    }
                    break;
                }
            }
        };
        click(&mut ctx, &mut host, 453., -132., None);
        click(&mut ctx, &mut host, -50., -90., Some("manual"));
        host.poll_shortcuts(ctx.frame(), true, [false; 3]);
        ctx.render();
        assert_eq!(host.ui.take_pending(), None);
        assert_eq!(host.ui.selected_source(), Some(3));
        assert_eq!(original.floats(), view(&host.arena).floats());
        click(&mut ctx, &mut host, 453., -132., None);
        // The panel stays over column zero. Disabled switches and DA reject presses.
        for (x, y) in [
            (57., -124.),
            (128., -124.),
            (57., -99.),
            (128., -99.),
            (57., -74.),
        ] {
            click(&mut ctx, &mut host, x, y, None);
        }
        click(&mut ctx, &mut host, 94., -45., None);
        let Some(BattleUiCommand::Tactics { source: 3, menu }) = host.ui.take_pending() else {
            panic!("missing manual confirmation");
        };
        assert_eq!(menu.confirm(), (Default::default(), false));
        click(&mut ctx, &mut host, 453., -132., None);
        click(&mut ctx, &mut host, 128., -74., None);
        click(&mut ctx, &mut host, 128., -124., None);
        click(&mut ctx, &mut host, 57., -99., None);
        click(&mut ctx, &mut host, 57., -74., None);
        click(&mut ctx, &mut host, -50., -90., Some("auto"));
        click(&mut ctx, &mut host, 94., -45., None);
        assert_eq!(host.commands.battle().tactics[3], Default::default());
        assert!(host.ui.apply_pending(&mut host.commands).unwrap().is_some());
        assert_eq!(
            host.commands.battle().tactics[3].to_world(),
            [1, 1, 0, 1, 1, 0]
        );
        assert_eq!(host.commands.battle().tactics[0], Default::default());
        assert_eq!(host.ui.apply_pending(&mut host.commands).unwrap(), None);
    }
}

#[test]
#[ignore = "uses local PAL3_ASSET_PATH and the real z05 arena"]
fn shipped_lineup_camera_and_hud() {
    let mut ctx = imgui::Context::create();
    ctx.set_ini_filename(None);
    let font = ctx.fonts().build_rgba32_texture();
    let font = RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
    for [w, h] in [[1280., 768.], [960., 544.]] {
        let mut host = ship(w / h, 0);
        host.arena.frame_formation(true);
        let original = view(&host.arena);
        let original_formation = host.commands.battle().party_formation();
        let enemy = host.arena.actor(5).unwrap().transform().borrow().position();
        ctx.io_mut().display_size = [w, h];
        let s = (w / 1280.0f32).min(h / 768.);
        let names = std::array::from_fn(|i| format!("slot-{i}"));
        let click = |ctx: &mut imgui::Context,
                     host: &mut BattlePresentationHost,
                     x: f32,
                     y: f32,
                     capture: Option<&str>| {
            for down in [false, true, false] {
                ctx.io_mut().mouse_pos = [w * 0.1 + x * s, h + (y - 99.) * s];
                ctx.io_mut().mouse_down[0] = down;
                let ui = ctx.frame();
                host.draw_trial_ui(ui, &names, false, &TrialInput::default());
                let data = ctx.render();
                if let Some(name) = capture {
                    if name == "lineup-battle" {
                        fixture::capture("lineup-hud", data, &font);
                    }
                    if std::env::var_os("PAL3_UI_PREVIEW").is_some() {
                        fixture::capture_on(
                            name,
                            data,
                            &font,
                            render(&host.arena, w as u32, h as u32, 2),
                        );
                    }
                    break;
                }
            }
        };
        click(&mut ctx, &mut host, 50., -62., None);
        assert!(host.ui.in_formation(), "wheel should open lineup");
        let projected = view(&host.arena);
        // The renderer consumes world (not local) transforms. A newly
        // inserted ring must be ready before the next scene update.
        let ring = host
            .arena
            .scene
            .root_entities()
            .into_iter()
            .find(|e| e.name() == "battle-lineup")
            .unwrap();
        assert!(ring.visible());
        let center = ring.world_transform().position();
        let [cx, cy] = project_world_point(&projected, center, [w, h]).unwrap();
        assert!((cx - w * 0.5).abs() < 1. && (cy - h * 0.5).abs() < 1.);
        assert_ne!(original.floats(), projected.floats());
        for (id, [x, y]) in [(0, [781., 288.]), (1, [848., 462.]), (3, [561., 554.])] {
            let p = host
                .arena
                .actor(id)
                .unwrap()
                .transform()
                .borrow()
                .position();
            let [px, py] = project_world_point(&projected, p, [w, h]).unwrap();
            println!("{w}x{h}: actor {id} at {px:.1},{py:.1}");
            assert!(
                (px - w / 2. - (x - 622.) * s).abs() < 16. * s
                    && (py - h / 2. - (y - 378.) * s).abs() < 16. * s
            );
        }
        click(&mut ctx, &mut host, -120., -120., Some("lineup-battle"));
        click(&mut ctx, &mut host, 90., 8., None);
        assert!(!ring.visible());
        assert!(!host.ui.in_formation(), "top of portrait must exit");
        assert_eq!(original.floats(), view(&host.arena).floats());
        assert_eq!(host.ui.take_pending(), None);
        click(&mut ctx, &mut host, 50., -62., None);
        click(&mut ctx, &mut host, 164., -156., None);
        click(&mut ctx, &mut host, 130., -114., None);
        assert_eq!(host.commands.battle().party_formation()[0], Some(6));
        let center = host.arena.actor(0).unwrap().transform().borrow().position();
        let [x, y] = project_world_point(&projected, center, [w, h]).unwrap();
        assert!((x - w / 2.).abs() < 1. && (y - h / 2.).abs() < 1.);
        click(&mut ctx, &mut host, 130., -114., None);
        click(&mut ctx, &mut host, 164., -156., None);
        assert_eq!(host.commands.battle().party_formation(), original_formation);
        click(&mut ctx, &mut host, 26., -237., None);
        assert_eq!(host.ui.take_pending(), None);
        assert_eq!(original.floats(), view(&host.arena).floats());
        click(&mut ctx, &mut host, 50., -62., None);
        // First confirm picks the water actor. Reverse past the exit
        // control to the centre. Movement consumes a simultaneous confirm.
        let mut pad = |host: &mut BattlePresentationHost, step: i32, confirm: bool, back: bool| {
            ctx.io_mut().mouse_pos = [-10., -10.];
            let mut input = TrialInput::default();
            input.target_step = step;
            input.confirm = confirm;
            let ui = ctx.frame();
            host.poll_shortcuts(ui, back, [false; 3]);
            host.draw_trial_ui(ui, &names, false, &input);
            ctx.render();
        };
        pad(&mut host, 0, false, false);
        pad(&mut host, 0, true, false);
        pad(&mut host, 0, false, false);
        pad(&mut host, -1, true, false);
        pad(&mut host, -1, false, false);
        assert_eq!(host.commands.battle().party_formation(), original_formation);
        pad(&mut host, 0, true, false);
        assert_eq!(host.commands.battle().party_formation()[3], Some(6));
        pad(&mut host, 0, false, false);
        pad(&mut host, 0, true, false);
        pad(&mut host, 0, false, false);
        pad(&mut host, 1, false, false);
        pad(&mut host, 1, false, false);
        pad(&mut host, 0, true, false);
        assert_eq!(host.commands.battle().party_formation(), original_formation);
        pad(&mut host, 0, false, true);
        assert!(!host.ui.in_formation() && !ring.visible());
        assert!(host.ui.take_pending().is_none());
        assert_eq!(original.floats(), view(&host.arena).floats());
        click(&mut ctx, &mut host, 50., -62., None);
        host.cancel_selection();
        assert!(!ring.visible() && !host.ui.in_formation());
        assert_eq!(original.floats(), view(&host.arena).floats());
        assert!(host.select_source(0));
        click(&mut ctx, &mut host, 50., -62., None);
        click(&mut ctx, &mut host, 164., -156., None);
        click(&mut ctx, &mut host, 184., -96., None);
        assert_eq!(
            host.commands.battle().party_formation()[..2],
            [Some(5), Some(3)]
        );
        host.arena.scene.update(0.);
        click(&mut ctx, &mut host, -120., -120., Some("lineup-swap"));
        click(&mut ctx, &mut host, 54., -218., None);
        assert!(matches!(
            host.ui.take_pending(),
            Some(BattleUiCommand::Formation { source: 0, .. })
        ));
        assert_eq!(host.ui.take_pending(), None);
        assert_eq!(original.floats(), view(&host.arena).floats());
        let after = host.arena.actor(5).unwrap().transform().borrow().position();
        assert_eq!([enemy.x, enemy.y, enemy.z], [after.x, after.y, after.z]);
        host.arena.scene.unload();
    }
}

// Replay the loaded scene's geometry with its real view-projection matrix.
// Match VitaGL lightmap culling and reject fragments before the near plane.
// Triangles crossing the eye are skipped, not geometrically clipped.
pub(in crate::openpal3::combat) fn render(
    arena: &BattleArena,
    w: u32,
    h: u32,
    expected_additive: usize,
) -> RgbaImage {
    let mut dst = RgbaImage::from_pixel(w, h, Rgba([38, 55, 57, 255]));
    let mut depth = vec![0.; (w * h) as usize];
    let mut additive = 0;
    let vp = view(arena);
    for entity in arena.scene.entities() {
        if !entity.visible() {
            continue;
        }
        let matrix = Mat44::multiplied(&vp, entity.world_transform().matrix());
        let mut draw = |geometry: &Geometry| {
            if geometry.material.blend() == BlendMode::Additive {
                assert!(matches!(geometry.material.depth(), DepthMode::TestOnly));
                additive += 1;
            }
            raster(
                geometry,
                &matrix,
                &mut dst,
                &mut depth,
                arena.scene.camera().near_clip(),
            );
        };
        if let Some(component) = entity.get_component(IStaticMeshComponent::uuid()) {
            for g in component
                .inner::<StaticMeshComponent>()
                .get_geometries()
                .iter()
            {
                draw(g);
            }
        }
        if let Some(controller) = RoleController::get_role_controller(entity.clone()) {
            let anim = controller.inner::<RoleController>().active_animation();
            for g in anim.inner::<AnimatedMeshComponent>().blend_morph_target(0.) {
                draw(&g);
            }
        }
    }
    assert_eq!(additive, expected_additive);
    dst
}

#[derive(Clone, Copy)]
struct Vertex {
    x: f32,
    y: f32,
    q: f32,
    u: f32,
    v: f32,
    lu: f32,
    lv: f32,
}

fn raster(g: &Geometry, matrix: &Mat44, dst: &mut RgbaImage, depth: &mut [f32], near: f32) {
    let cull = g.material.shader() == ShaderProgram::TexturedLightmap
        && g.material.cull() == CullMode::Back;
    let (w, h) = dst.dimensions();
    let textures = g.material.textures();
    let light = if textures.len() == 2 {
        textures[0].with_image(|image| image.cloned())
    } else {
        None
    };
    let Some(tex) = textures.last() else {
        return;
    };
    let vertices: Vec<_> = (0..g.vertices.count())
        .map(|i| {
            let p = g.vertices.position(i)?;
            let t = g.vertices.tex_coord(i)?;
            let [x, y, _, z] = matrix
                .floats()
                .map(|row| row[0] * p.x + row[1] * p.y + row[2] * p.z + row[3]);
            if z <= 1. {
                return None;
            }
            let q = 1. / z;
            Some(Vertex {
                x: (1. + x * q) * 0.5 * w as f32,
                y: (1. - y * q) * 0.5 * h as f32,
                q,
                u: t.x * q,
                v: t.y * q,
                lu: g.vertices.tex_coord2(i).map_or(0., |t| t.x * q),
                lv: g.vertices.tex_coord2(i).map_or(0., |t| t.y * q),
            })
        })
        .collect();
    tex.with_image(|img| {
        let Some(img) = img else { return };
        for tri in g.indices.chunks_exact(3) {
            let [Some(a), Some(b), Some(c)] =
                [tri[0], tri[1], tri[2]].map(|i| vertices[i as usize])
            else {
                continue;
            };
            let edge = |a: Vertex, b: Vertex, x: f32, y: f32| {
                (x - a.x) * (b.y - a.y) - (y - a.y) * (b.x - a.x)
            };
            let area = edge(a, b, c.x, c.y);
            if area.abs() < 1e-5 || (cull && area < 0.) {
                continue;
            }
            let minx = a.x.min(b.x).min(c.x).floor() as u32;
            let maxx = (a.x.max(b.x).max(c.x).ceil() as u32).min(w);
            let miny = a.y.min(b.y).min(c.y).floor() as u32;
            let maxy = (a.y.max(b.y).max(c.y).ceil() as u32).min(h);
            for y in miny..maxy {
                for x in minx..maxx {
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let l = edge(b, c, px, py) / area;
                    let m = edge(c, a, px, py) / area;
                    let n = 1. - l - m;
                    if l < 0. || m < 0. || n < 0. {
                        continue;
                    }
                    let q = l * a.q + m * b.q + n * c.q;
                    let d = &mut depth[(y * w + x) as usize];
                    if q < *d || q * near > 1. {
                        continue;
                    }
                    let sample = |v: f32, size: u32| {
                        (((v / q).rem_euclid(1.) * size as f32) as u32).min(size - 1)
                    };
                    let tx = sample(l * a.u + m * b.u + n * c.u, img.width());
                    let ty = sample(l * a.v + m * b.v + n * c.v, img.height());
                    let mut color = *img.get_pixel(tx, ty);
                    if let Some(light) = &light {
                        let lx = sample(l * a.lu + m * b.lu + n * c.lu, light.width());
                        let ly = sample(l * a.lv + m * b.lv + n * c.lv, light.height());
                        let lamp = light.get_pixel(lx, ly);
                        for i in 0..3 {
                            color[i] = (f32::from(color[i])
                                * f32::from(lamp[i])
                                * 1.5
                                * g.material.params().intensity
                                / 255.) as u8;
                        }
                    }
                    if g.material.blend() == BlendMode::Additive {
                        let pixel = dst.get_pixel_mut(x, y);
                        for i in 0..3 {
                            pixel[i] = pixel[i].saturating_add(
                                (u16::from(color[i]) * u16::from(color[3]) / 255) as u8,
                            );
                        }
                    } else if g.material.blend() == BlendMode::Multiply {
                        let pixel = dst.get_pixel_mut(x, y);
                        for i in 0..3 {
                            pixel[i] = (u16::from(pixel[i]) * u16::from(color[i]) / 255) as u8;
                        }
                    } else if color[3] > 96 {
                        dst.put_pixel(x, y, color);
                        *d = q;
                    }
                }
            }
        }
    })
}
