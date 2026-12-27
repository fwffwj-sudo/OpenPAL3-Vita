//! Current-area view. The scene supplies the active NAV layer; these cells
//! are a snapshot for display only, never a second pathfinding authority.
use super::*;
use crate::openpal3::ui_art::{Art, Canvas, Tile};
use imgui::{MouseButton, Ui};
use radiance_scripting::{comdef::services::ISprite, services::sprite::SpriteUploader};

#[derive(Default)]
pub(super) struct Map {
    held: Option<Hit>,
    releasing: bool,
    pub(super) open: bool,
    area: Option<(String, String, usize)>,
    surface: Option<ComRc<ISprite>>,
}

#[derive(PartialEq, Clone, Copy)]
enum Hit {
    Flight,
    Compass,
    Panel,
}

impl AdventureDirectorProps {
    pub(super) fn map_input(&mut self) -> bool {
        let state = self.sce_vm.state();
        if self.sce_vm.is_busy()
            || self.sce_vm.is_loading()
            || state.status_renderer().is_menu_open()
            || state.curtain().abs() > f32::EPSILON
            || state.fast_forward()
        {
            self.map.suspend();
            return false;
        }
        let Some(scn) = self.scene_manager.scn_scene() else {
            self.map = Map::default();
            return false;
        };
        let scene = scn.inner::<ScnScene>();
        if scene.mechanism_input_locked() || scene.treasure_mouse_active() {
            self.map.suspend();
            return false;
        }
        if scene.scene_type() == 0 && state.asset_mgr().game() == crate::GameType::PAL3
            && crate::scripting::sce::commands::city_flight(
                scene.name(), scene.sub_name(),
                state.global_state().persistent_state().world_destinations(),
            )
        {
            let ui = self.ui.ui();
            let size = ui.io().display_size[1] * 0.1;
            let [x, y] = [size * 0.2, ui.io().display_size[1] - size * 1.2];
            let [mx, my] = ui.io().mouse_pos;
            let over = mx >= x && mx < x + size && my >= y && my < y + size;
            if let Some(art) = state.asset_mgr().ui_art()
                && let Some(icon) = art.loose(state.asset_mgr(), "BigMap/Spirit")
            {
                icon.paint(&ui.get_foreground_draw_list(), [x, y], [size, size]);
            } else {
                ui.get_foreground_draw_list().add_text([x, y], [1., 0.95, 0.6, 1.], "御剑");
            }
            if ui.is_mouse_clicked(MouseButton::Left) && over {
                self.map.held = Some(Hit::Flight);
            }
            let held = self.map.held == Some(Hit::Flight);
            let released = held && ui.is_mouse_released(MouseButton::Left);
            if self.input_engine.borrow().get_key_state(Key::GamePadR).pressed()
                || (released && over)
            {
                self.map = Map::default();
                self.sce_vm.open_world_map();
                return true;
            }
            if held && !ui.is_mouse_down(MouseButton::Left) {
                self.map.held = None;
            }
            return held;
        }
        if scene.scene_type() != 2 {
            self.map = Map::default();
            return false;
        }
        let Some(art) = state.asset_mgr().ui_art() else {
            return false;
        };
        let Some(role) = self.scene_manager.get_resolved_role(state, -1) else {
            self.map = Map::default();
            return false;
        };
        let Some(ctrl) = RoleController::get_role_controller(role.clone()) else {
            self.map = Map::default();
            return false;
        };
        let layer = ctrl.inner::<RoleController>().nav_layer();
        let transform = role.transform();
        let transform = transform.borrow();
        let m = transform.matrix();
        let yaw = (-m[0][2]).atan2(m[2][2]);
        let north = self.scene_manager.scene().map_or(0., |world| {
            let camera = world.camera();
            let m = camera.transform().matrix();
            north_bearing(m[0][0], m[2][0])
        });
        let input = self.input_engine.borrow();
        let controls = [Key::GamePadL, Key::GamePadSouth]
            .map(|key| input.get_key_state(key).pressed());
        self.map.frame(
            self.ui.ui(),
            state.asset_mgr(),
            &art,
            scene,
            layer,
            transform.position(),
            [yaw, north],
            controls,
        )
    }
}

impl Map {
    pub(super) fn suspend(&mut self) {
        self.held = None;
        self.releasing = false;
    }

    fn frame(
        &mut self,
        ui: &Ui,
        assets: &AssetManager,
        art: &Art,
        scene: &ScnScene,
        layer: usize,
        position: Vec3,
        [yaw, north]: [f32; 2],
        [toggle, back]: [bool; 2],
    ) -> bool {
        if scene.scene_type() != 2
            || layer >= scene.nav().layer_count()
            || !yaw.is_finite()
            || !north.is_finite()
        {
            *self = Self::default();
            return false;
        }
        let Some(compass) = art.loose(assets, "scene/map/compass") else {
            *self = Self::default();
            return false;
        };
        let Some(needle) = art.loose(assets, "scene/map/probe0") else {
            *self = Self::default();
            return false;
        };
        if !self.area.as_ref().is_some_and(|(name, block, z)| {
            name == scene.name() && block == scene.sub_name() && *z == layer
        }) {
            self.held = None;
            self.surface = None;
            self.area = Some((scene.name().to_owned(), scene.sub_name().to_owned(), layer));
        }
        let c = Canvas::new(ui);
        let corner = Canvas {
            origin: [0., ui.io().display_size[1] - 600. * c.scale],
            ..c
        };
        let over = corner.hit(ui, 10., 508., 72., 86.);
        let hit = if over {
            Some(Hit::Compass)
        } else if self.open && corner.hit(ui, 12., 366., 176., 136.) {
            Some(Hit::Panel)
        } else {
            None
        };
        if ui.is_mouse_clicked(MouseButton::Left) && !ui.io().want_capture_mouse {
            self.held = hit;
        }
        let captured = self.held.is_some() || self.releasing;
        let closing = self.open && back;
        if toggle || closing || self.releasing {
            self.held = None;
            if !self.releasing {
                self.open = !back && !self.open;
            }
            self.releasing = captured && ui.is_mouse_down(MouseButton::Left);
        } else if ui.is_mouse_released(MouseButton::Left) {
            if self.held.take() == Some(Hit::Compass) && over {
                self.open = !self.open;
            }
        } else if !ui.is_mouse_down(MouseButton::Left) {
            self.held = None;
        }
        if self.open && ui.is_key_pressed_no_repeat(imgui::Key::Escape) {
            self.open = false;
        }
        if let Some(base) = art.loose(assets, "scene/map/base") {
            corner.paint(ui, base, 12., 570.);
        }
        corner.paint(ui, compass, 17., 513.);
        let frame = if self.held == Some(Hit::Compass) {
            2
        } else if over {
            1
        } else {
            0
        };
        let probe = art
            .loose(assets, &format!("scene/map/probe{frame}"))
            .unwrap_or(needle);
        pointer(ui, probe, corner.pos(46., 544.), c.scale, north);
        if self.open {
            if self.surface.is_none() {
                self.surface = raster(scene, layer, art);
            }
            let center = corner.pos(100., 434.);
            let draw = ui.get_background_draw_list();
            let min = corner.pos(12., 366.);
            let max = corner.pos(188., 502.);
            draw.add_rect(min, max, [0.025, 0.065, 0.10, 0.78])
                .filled(true).rounding(6. * c.scale).build();
            draw.add_rect(min, max, [0.86, 0.75, 0.48, 0.88])
                .rounding(6. * c.scale).build();
            if let Some(map) = self.surface.as_ref().and_then(|s| art.tile(s)) {
                // One north-up NAV sprite per layer. Pan its UV window instead
                // of rebuilding the raster as the player moves.
                let [w,h] = map.size;
                let (ix,iz) = scene.scene_coord_to_nav_coord(layer, &position);
                let (ix,iz) = (ix.clamp(0., w), iz.clamp(0., h));
                let k = (164. / w).min(124. / h).clamp(1.8, 4.);
                let (x,z) = ((ix - 82. / k).max(0.), (iz - 62. / k).max(0.));
                let (u,v) = ((ix + 82. / k).min(w), (iz + 62. / k).min(h));
                let scale = k * c.scale;
                map.crop(x, z, u - x, v - z).paint(
                    &draw,
                    [center[0] + (x-ix)*scale, center[1] + (z-iz)*scale],
                    [(u-x)*scale, (v-z)*scale],
                );
                draw.add_circle(center, 10. * c.scale, [0.09, 0.15, 0.19, 0.93]).filled(true).build();
                draw.add_text(corner.pos(18., 370.), [1., 0.92, 0.64, 1.], format!("L{}",layer+1));
                drop(draw);
                pointer(ui, needle, center, c.scale * 0.73, yaw);
            } else {
                draw.add_text(corner.pos(46., 421.), [1., 1., 1., 1.], "暂无地图");
            }
        } else {
            self.surface = None;
        }
        // Do not take ownership of movement or field events while the overlay is up.
        captured || closing
    }
}

// North is decreasing NAV z. The horizontal camera right vector describes
// the screen bearing independently of both player heading and camera pitch.
fn north_bearing(right_x: f32, right_z: f32) -> f32 {
    (-right_z).atan2(right_x)
}

fn pointer(ui: &Ui, needle: Tile, [x, y]: [f32; 2], scale: f32, yaw: f32) {
    let (sin, cos) = yaw.sin_cos();
    let p = |dx: f32, dy: f32| {
        [
            x + (dx * cos - dy * sin) * scale,
            y + (dx * sin + dy * cos) * scale,
        ]
    };
    ui.get_background_draw_list()
        .add_image_quad(
            needle.id,
            p(-9.5, -13.),
            p(9.5, -13.),
            p(9.5, 13.),
            p(-9.5, 13.),
        )
        .build();
}

fn raster(scene: &ScnScene, layer: usize, art: &Art) -> Option<ComRc<ISprite>> {
    let nav = scene.nav();
    let (w, h) = nav.get_map_size(layer);
    let count = w.checked_mul(h)?;
    if count == 0 || count > 1024 * 1024 {
        return None;
    }
    let mut rgba = vec![0u8; count * 4];
    for z in 0..h {
        for x in 0..w {
            if nav.get(layer, x as i32, z as i32)?.distance_to_border >= 2 {
                let offset = (z * w + x) * 4;
                rgba[offset..offset + 4].copy_from_slice(&[212, 224, 200, 238]);
            }
        }
    }
    SpriteUploader::new(&*art.cache.try_borrow().ok()?).upload(rgba, w as u32, h as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::comdef::IScnSceneComponent;
    #[test]
    fn needle_tracks_camera_north_through_a_full_orbit() {
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::FRAC_PI_4;
            let mut camera = radiance::math::Transform::new();
            camera
                .set_position(&Vec3::new(a.sin(), 1., a.cos()))
                .look_at(&Vec3::new(0., 0., 0.));
            let m = camera.matrix();
            let bearing = north_bearing(m[0][0], m[2][0]);
            assert!((bearing - a).cos() > 0.9999);
        }
    }
    #[test]
    #[ignore = "local PAL3_ASSET_PATH"]
    fn shipped_maze_compass_raster_matches_each_m_pack_nav_layer() {
        use mini_fs::StoreExt;
        use std::path::Path;
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let art = assets.ui_art().unwrap();
        let mut total = (0, 0, 0);
        for id in 1..=26 {
            let name = format!("M{id:02}");
            let Ok(entries) = assets.vfs().entries(format!("/scene/{name}")) else {
                continue;
            };
            let mut counts = (0, 0);
            for entry in entries {
                let entry = entry.unwrap();
                let path = Path::new(&entry.name);
                if !path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("scn"))
                {
                    continue;
                }
                let block = path.file_stem().unwrap().to_str().unwrap();
                let core = assets.load_scn_deferred(&name, block);
                let component = core
                    .get_component(IScnSceneComponent::uuid())
                    .unwrap()
                    .query_interface::<IScnSceneComponent>()
                    .unwrap();
                let scene = component.inner::<ScnScene>();
                if scene.scene_type() != 2 {
                    continue;
                }
                counts.0 += 1;
                for layer in 0..scene.nav().layer_count() {
                    let (w, h) = scene.nav().get_map_size(layer);
                    let image = raster(scene, layer, &art)
                        .unwrap_or_else(|| panic!("{name}/{block} layer {layer}: {w}x{h}"));
                    assert_eq!(art.tile(&image).unwrap().size, [w as f32, h as f32]);
                    counts.1 += 1;
                }
            }
            if counts.0 > 0 {
                println!("{name}: {} areas, {} layers", counts.0, counts.1);
                total.0 += 1;
                total.1 += counts.0;
                total.2 += counts.1;
            }
        }
        println!("packs, areas, layers = {total:?}");
        assert_eq!(total, (22, 101, 124));
    }

    #[test]
    #[ignore = "local PAL3_ASSET_PATH"]
    fn shipped_bishan_compass_consumes_drag_open_and_close_and_refreshes_area() {
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let art = assets.ui_art().unwrap();
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.io_mut().display_size = [960., 544.];
        ctx.fonts().build_rgba32_texture();
        let mut map = Map::default();
        for (name, block) in [
            ("m01", "1"),
            ("m01", "2"),
            ("m01", "3"),
            ("m02", "1"),
            ("q01", "x"),
        ] {
            let core = assets.load_scn_deferred(name, block);
            let component = core
                .get_component(IScnSceneComponent::uuid())
                .unwrap()
                .query_interface::<IScnSceneComponent>()
                .unwrap();
            let scene = component.inner::<ScnScene>();
            println!(
                "{name}/{block} type={} layers={}",
                scene.scene_type(),
                scene.nav().layer_count()
            );
            for layer in 0..scene.nav().layer_count() {
                let (w, h) = scene.nav().get_map_size(layer);
                let bishan = name == "m01" && block == "1";
                let position = if bishan {
                    let mut pos = scene.nav_min_coord(layer);
                    pos.x += 65.5 * 12.;
                    pos.z += 73.5 * 12.;
                    pos
                } else {
                    scene.nav_coord_to_scene_coord(layer, w as f32 * 0.5, h as f32 * 0.5)
                };
                let mut tick =
                    |map: &mut Map, x: f32, y: f32, held| {
                        let io = ctx.io_mut();
                        io.mouse_pos = [x, y];
                        io.mouse_down[0] = held;
                        let yaw = if held {
                            std::f32::consts::FRAC_PI_2
                        } else {
                            0.
                        };
                        let captured =
                            map.frame(ctx.frame(), &assets, &art, scene, layer, position, [yaw, 0.], [false; 2]);
                        let frame = ctx.render();
                        assert_eq!(frame.total_vtx_count > 0, scene.scene_type() == 2);
                        if bishan && map.open {
                            let scale = 544. / 600.;
                            let (dx,dy) = if held { (13.,-9.5) } else { (-9.5,-13.) };
                            let px = (100. + dx * 0.73) * scale;
                            let py = (434. + dy * 0.73) * scale;
                            assert!(frame.draw_lists().flat_map(|list| list.vtx_buffer()).any(
                                |v| (v.pos[0] - px).abs() < 0.01
                                    && (v.pos[1] - py).abs() < 0.01
                                    && v.uv == [0., 0.]
                            ));
                        }
                        captured
                    };
                if name == "q01" {
                    assert!(!tick(&mut map, 42., 493., true));
                    assert!(!map.open);
                    continue;
                }
                assert_eq!(scene.scene_type(), 2);
                if !map.open {
                    assert!(!tick(&mut map, 300., 200., false));
                    assert!(tick(&mut map, 42., 493., true));
                    assert!(tick(&mut map, 300., 200., false));
                    assert!(!map.open);
                    assert!(tick(&mut map, 42., 493., true));
                    assert!(tick(&mut map, 42., 493., false));
                } else {
                    assert!(!tick(&mut map, 300., 200., false));
                }
                assert!(map.open);
                let tile = art.tile(map.surface.as_ref().unwrap()).unwrap();
                assert_eq!(tile.size, [w as f32, h as f32]);
                println!("layer={layer} {w}x{h}");
                assert_eq!(map.area.as_ref().unwrap().2, layer);
                if name == "m01" && block == "1" {
                    assert!(!tick(&mut map, 734., 76., true));
                    assert!(!tick(&mut map, 734., 76., false));
                    assert!(map.open);
                    assert!(tick(&mut map, 42., 493., true));
                    assert!(tick(&mut map, 42., 493., false));
                    assert!(!map.open);
                    assert!(!tick(&mut map, 734., 76., false));
                }
            }
        }
    }
}
