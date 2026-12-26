//! Current-area view. The scene supplies the active NAV layer; these cells
//! are a snapshot for display only, never a second pathfinding authority.
use super::*;
use crate::openpal3::ui_art::{Art, Canvas, Tile};
use imgui::{MouseButton, Ui};
use radiance_scripting::{comdef::services::ISprite, services::sprite::SpriteUploader};

#[derive(Default)]
pub(super) struct Map {
    held: Option<Hit>,
    open: bool,
    area: Option<(String, String, usize)>,
    surface: Option<ComRc<ISprite>>,
}

#[derive(PartialEq, Clone, Copy)]
enum Hit {
    Compass,
    Close,
    Outside,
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
            self.map = Map::default();
            return false;
        }
        let Some(art) = state.asset_mgr().ui_art() else {
            return false;
        };
        let Some(scn) = self.scene_manager.scn_scene() else {
            self.map = Map::default();
            return false;
        };
        let scene = scn.inner::<ScnScene>();
        if scene.scene_type() != 2
            || scene.mechanism_input_locked()
            || scene.treasure_mouse_active()
        {
            self.map = Map::default();
            return false;
        }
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
        self.map.frame(
            self.ui.ui(),
            state.asset_mgr(),
            &art,
            scene,
            layer,
            transform.position(),
            yaw,
        )
    }
}

impl Map {
    fn frame(
        &mut self,
        ui: &Ui,
        assets: &AssetManager,
        art: &Art,
        scene: &ScnScene,
        layer: usize,
        position: Vec3,
        yaw: f32,
    ) -> bool {
        if scene.scene_type() != 2 || layer >= scene.nav().layer_count() || !yaw.is_finite() {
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
        } else if self.open && c.hit(ui, 655., 54., 64., 64.) {
            Some(Hit::Close)
        } else if self.open && !c.hit(ui, 80., 50., 640., 500.) {
            Some(Hit::Outside)
        } else {
            None
        };
        let was_open = self.open;
        if ui.is_mouse_clicked(MouseButton::Left) && (self.open || !ui.io().want_capture_mouse) {
            self.held = hit;
        }
        let captured = self.held.is_some();
        if ui.is_mouse_released(MouseButton::Left) {
            if let Some(start) = self.held.take()
                && hit == Some(start)
            {
                self.open = !self.open && start == Hit::Compass;
            }
        } else if !ui.is_mouse_down(MouseButton::Left) {
            self.held = None;
        }
        if self.open
            && (ui.is_key_pressed_no_repeat(imgui::Key::Escape)
                || ui.is_mouse_clicked(MouseButton::Right))
        {
            self.open = false;
            self.held = None;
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
        pointer(ui, probe, corner.pos(46., 544.), c.scale, yaw);
        if self.open {
            if self.surface.is_none() {
                self.surface = raster(scene, layer, art);
            }
            let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
                .map(|font| ui.push_font(font));
            let draw = ui.get_background_draw_list();
            draw.add_rect([0., 0.], ui.io().display_size, [0., 0., 0., 0.48])
                .filled(true)
                .build();
            draw.add_rect(c.pos(86., 56.), c.pos(714., 544.), [0.04, 0.09, 0.15, 0.96])
                .filled(true)
                .build();
            // Same corner, edge and center order as the shipped flex dialog.
            for (i, (x, y, w, h)) in [
                (80., 50., 32., 32.),
                (80., 518., 32., 32.),
                (688., 518., 32., 32.),
                (688., 50., 32., 32.),
                (80., 82., 32., 436.),
                (112., 518., 576., 32.),
                (688., 82., 32., 436.),
                (112., 50., 576., 32.),
                (112., 82., 576., 436.),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(t) = art.loose(assets, &format!("flex/map{i}")) {
                    t.paint(&draw, c.pos(x, y), [w * c.scale, h * c.scale]);
                }
            }
            let names = assets.scene_names();
            let title = names
                .lookup(scene.name(), scene.sub_name())
                .unwrap_or(scene.name());
            draw.add_text(
                c.pos(117., 78.),
                [1., 0.91, 0.66, 1.],
                format!("{title}  ·  第 {} 层", layer + 1),
            );
            if let Some(exit) = art.atlas(if hit == Some(Hit::Close) {
                "ui/menu/sub_exit1.tga"
            } else {
                "ui/menu/sub_exit0.tga"
            }) {
                exit.paint(&draw, c.pos(659., 54.), [56. * c.scale, 64. * c.scale]);
            } else {
                draw.add_text(c.pos(662., 72.), [1., 1., 1., 1.], "关闭");
            }
            if let Some(map) = self.surface.as_ref().and_then(|s| art.tile(s)) {
                let [w, h] = map.size;
                let k = (552. / w).min(388. / h);
                let (x, y) = (400. - w * k * 0.5, 313. - h * k * 0.5);
                map.paint(&draw, c.pos(x, y), [w * k * c.scale, h * k * c.scale]);
                if let Some((ix, iz)) = scene.nav().cell_at(layer, &position)
                    && ix >= 0
                    && iz >= 0
                    && (ix as f32) < w
                    && (iz as f32) < h
                {
                    let p = c.pos(x + (ix as f32 + 0.5) * k, y + (iz as f32 + 0.5) * k);
                    draw.add_circle(p, 12. * c.scale, [1., 0.88, 0.47, 1.])
                        .filled(true)
                        .build();
                    drop(draw);
                    pointer(ui, needle, p, c.scale, yaw);
                }
            } else {
                draw.add_text(c.pos(302., 289.), [1., 1., 1., 1.], "当前区域暂无地图");
            }
        } else {
            self.surface = None;
        }
        captured || self.open || was_open
    }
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
                let position =
                    scene.nav_coord_to_scene_coord(layer, w as f32 * 0.5, h as f32 * 0.5);
                let mut tick = |map: &mut Map, x: f32, y: f32, held| {
                    let io = ctx.io_mut();
                    io.mouse_pos = [x, y];
                    io.mouse_down[0] = held;
                    let captured =
                        map.frame(ctx.frame(), &assets, &art, scene, layer, position, 0.);
                    let frame = ctx.render();
                    assert_eq!(frame.total_vtx_count > 0, scene.scene_type() == 2);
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
                }
                assert!(tick(&mut map, 42., 493., false));
                assert!(map.open);
                let tile = art.tile(map.surface.as_ref().unwrap()).unwrap();
                assert_eq!(tile.size, [w as f32, h as f32]);
                println!("layer={layer} {w}x{h}");
                assert_eq!(map.area.as_ref().unwrap().2, layer);
                if name == "m01" && block == "1" {
                    assert!(tick(&mut map, 734., 76., true));
                    assert!(tick(&mut map, 734., 76., false));
                    assert!(!map.open);
                    assert!(!tick(&mut map, 734., 76., false));
                }
            }
        }
    }
}
