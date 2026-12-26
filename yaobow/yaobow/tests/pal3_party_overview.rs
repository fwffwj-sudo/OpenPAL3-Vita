//! Render the real menu script against a transient party and the installed atlas.
use common::store_ext::StoreExt2;
use p7::interpreter::context::Data;
use radiance::input::{Axis, AxisState, InputEngine, Key, KeyState, SyntheticInputBridge};
use radiance_scripting::{
    ScriptHost,
    services::{
        sprite::SpriteService,
        texture_cache::ImguiTextureCache,
        ui_host::{ImguiFrameState, ImguiUiHost, with_imgui_frame},
    },
};
use shared::openpal3::{
    loaders::stats::StatsData,
    menu_state::Pal3MenuState,
    states::{persistent_state::PersistentState, stats::Resource},
    ui_atlas::{AtlasManifest, Pal3UiAtlas},
};
use std::{cell::RefCell, rc::Rc};
#[path = "../../shared/src/openpal3/ui_art/fixture/preview.rs"]
mod preview;

struct IdleInput;

impl InputEngine for IdleInput {
    fn get_key_state(&self, _: Key) -> KeyState {
        KeyState::default()
    }
    fn get_axis_state(&self, _: Axis) -> AxisState {
        AxisState::default()
    }
}

struct Resolver(Rc<RefCell<ImguiTextureCache>>);
impl radiance::imgui::TextureResolver for Resolver {
    fn resolve(&mut self, id: i64) -> Option<imgui::TextureId> {
        self.0.borrow_mut().resolve(id)
    }
}

#[test]
#[ignore = "requires local PAL3_ASSET_PATH"]
fn shipped_party_overview() {
    let root = std::env::var("PAL3_ASSET_PATH").unwrap();
    let vfs = Rc::new(packfs::init_virtual_fs(&root, None));
    let data = Rc::new(
        StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap(),
    );
    let mut tmp = PersistentState::new("party-preview".into());
    for id in [1, 3, 4] {
        tmp.party_mut().set_in_team(id, true);
    }
    for id in [0, 1] {
        for _ in 0..9 {
            tmp.advance_level(id, &data);
        }
    }
    for id in [0, 1] {
        tmp.stats_mut()
            .add_experience(id, data.experience_threshold(10) + 100 * id);
    }
    tmp.stats_mut().fill_all_resources(&data);
    for id in [0, 1, 3, 4] {
        let hp = tmp.stats().attributes(id, &data).unwrap().hp;
        tmp.stats_mut()
            .set_resource(id, Resource::Hp, hp * (7 - id) / 10, &data);
    }
    tmp.add_money(1234);
    tmp.advance_play_time(7543.);
    let state = Rc::new(RefCell::new(tmp));
    let service = Pal3MenuState::create(state.clone(), Some(data));
    let uploader = Rc::new(preview::Images(100.into()));
    let cache = Rc::new(RefCell::new(ImguiTextureCache::new(uploader)));
    let service_handle = service.clone();
    let menu_state = service_handle.inner::<Pal3MenuState>();
    menu_state.install_lineup_preview(
        vfs.clone(),
        radiance_scripting::services::sprite::SpriteUploader::new(&cache.borrow()),
    );
    let mut resolver = Resolver(cache.clone());
    let kind = AtlasManifest::Tli;
    let bytes = vfs.read_to_end(Pal3UiAtlas::manifest_path(kind)).unwrap();
    let atlas = Pal3UiAtlas::create(SpriteService::create(vfs, cache.clone()), &bytes, kind);
    let host = ScriptHost::new();
    host.set_script_assets(yaobow_lib::script_source::install_script_assets());
    host.load_source(
        r#"
        import radiance;
        import scripting_services;
        import shared.openpal3;
        import yaobow.openpal3.state_menu;
        pub fn make() -> &state_menu.MenuState { state_menu.make_menu() }
        pub fn frame(menu: &state_menu.MenuState, ui: &radiance.IUiHost,
            atlas: &openpal3.IPal3UiAtlas, game: &openpal3.IPal3MenuState,
            input: &scripting_services.IInputService,
            x: float, y: float, press: bool, release: bool) -> bool {
            menu.read_save_controls(input);
            menu.paint(ui, atlas, game, x, y, press, release, press)
        }
    "#,
    )
    .unwrap();
    let ui = host
        .foreign_box(
            "radiance.comdef.IUiHost",
            host.intern(ImguiUiHost::create()),
        )
        .unwrap();
    let atlas = host
        .foreign_box("shared.openpal3.comdef.IPal3UiAtlas", host.intern(atlas))
        .unwrap();
    let game = host
        .foreign_box(
            "shared.openpal3.comdef.IPal3MenuState",
            host.intern(service),
        )
        .unwrap();
    let pad = Rc::new(RefCell::new(SyntheticInputBridge::new(Rc::new(
        RefCell::new(IdleInput),
    ))));
    let input = radiance_scripting::services::input::InputService::create(pad.clone());
    let input = host
        .foreign_box(
            "radiance_scripting.comdef.services.IInputService",
            host.intern(input),
        )
        .unwrap();
    let _roots: Vec<_> = [ui.clone(), atlas.clone(), game.clone(), input.clone()]
        .into_iter()
        .map(|v| host.root(v))
        .collect();
    for [w, h] in [[1024., 768.], [960., 544.]] {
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
            shared::load_game_font(shared::GameType::PAL3, &root).unwrap()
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
        let font = image::RgbaImage::from_raw(font.width, font.height, font.data.to_vec()).unwrap();
        let fonts = ctx.fonts().fonts().to_vec();
        let menu = host.call_returning_data("make", vec![]).unwrap();
        let _menu_root = host.root(menu.clone());
        ctx.io_mut().display_size = [w, h];
        let scale = h / 600.;
        let expected_layer = std::cell::Cell::new(None);
        let mut frame = |x: f32, y: f32, press, release, name: Option<&str>| {
            let mut frame = ImguiFrameState::new(ctx.frame(), &mut resolver, &fonts, 1.);
            let result = with_imgui_frame(&mut frame, || {
                host.call_returning_data(
                    "frame",
                    vec![
                        menu.clone(),
                        ui.clone(),
                        atlas.clone(),
                        game.clone(),
                        input.clone(),
                        Data::Float(((w - 800. * scale) * 0.5 + x * scale) as f64),
                        Data::Float((y * scale) as f64),
                        Data::Int(press as i64),
                        Data::Int(release as i64),
                    ],
                )
                .unwrap()
            });
            menu_state.update_lineup_preview(true);
            let draw = ctx.render();
            pad.borrow().end_frame();
            if let Some(expected) = expected_layer.take() {
                assert!(draw.draw_lists().any(|list| list.commands().any(|command| {
                    matches!(command, imgui::DrawCmd::Elements { cmd_params, .. } if cmd_params.texture_id == expected)
                })), "confirm frame must keep the previous model layer");
            }
            assert!(draw.total_vtx_count > 0);
            if let Some(name) = name {
                preview::capture(name, draw, &font);
            }
            result
        };
        assert_eq!(frame(-1., -1., false, false, Some("party")), Data::Int(1));
        for (id, slot) in [(0, 3), (1, 5), (3, 1), (4, 2)] {
            state.borrow_mut().party_mut().place_member(id, slot);
        }
        frame(443., 571., true, false, None);
        frame(443., 571., false, true, None);
        frame(-1., -1., false, false, None);
        frame(-1., -1., false, false, Some("lineup"));
        let first_layer = service_handle.native_page_preview_texture(4);
        assert_ne!(first_layer, 0, "missing projected lineup");
        frame(747., 148., true, false, None);
        frame(747., 148., false, true, None);
        assert!(service_handle.lineup_tactic(0, 5));
        frame(-1., -1., false, false, Some("lineup-auto"));
        assert_eq!(first_layer, service_handle.native_page_preview_texture(4));
        frame(747., 148., true, false, None);
        frame(747., 148., false, true, None);
        assert!(!service_handle.lineup_tactic(0, 5));
        for key in [Key::GamePadEast, Key::GamePadDPadRight] {
            pad.borrow().tap(key);
            frame(-1., -1., false, false, None);
        }
        let old = cache.borrow_mut().resolve(i64::from(first_layer)).unwrap();
        expected_layer.set(Some(old));
        pad.borrow().tap(Key::GamePadEast);
        frame(-1., -1., false, false, Some("lineup-confirm"));
        assert_eq!(service_handle.formation_slot(0), 4);
        let moved = service_handle.native_page_preview_texture(4);
        assert_ne!(moved, 0);
        assert_ne!(moved, first_layer);
        frame(-1., -1., false, false, Some("lineup-moved"));
        frame(336., 311., true, false, None);
        expected_layer.set(Some(cache.borrow_mut().resolve(i64::from(moved)).unwrap()));
        frame(336., 311., false, true, None);
        assert_eq!(service_handle.formation_slot(0), 6);
        frame(-1., -1., false, false, Some("lineup-center"));
        assert_ne!(service_handle.native_page_preview_texture(4), 0);
        // A click on the model above its base should swap the two actors.
        frame(453., 229., true, false, None);
        frame(453., 229., false, true, None);
        assert_eq!(service_handle.formation_slot(0), 2);
        assert_eq!(service_handle.formation_slot(4), 6);
        state.borrow_mut().party_mut().set_in_team(2, true);
        frame(378., 43., true, false, None);
        frame(378., 43., false, true, None);
        frame(-1., -1., false, false, Some("lineup-fifth"));
        assert_ne!(service_handle.native_page_preview_texture(4), 0);
        frame(747., 148., true, false, None);
        frame(747., 148., false, true, None);
        assert!(service_handle.lineup_tactic(4, 5));
        assert!(!service_handle.lineup_tactic(0, 5));
        frame(747., 148., true, false, None);
        frame(747., 148., false, true, None);
        for role in [1, 2, 3, 4] {
            state.borrow_mut().party_mut().set_in_team(role, false);
        }
        frame(-1., -1., false, false, None);
        frame(-1., -1., false, false, Some("lineup-single"));
        assert_ne!(service_handle.native_page_preview_texture(4), 0);
        for role in [1, 3, 4] {
            state.borrow_mut().party_mut().set_in_team(role, true);
        }
        // Return to the overview after a touch transition, then change the
        // live party without reconstructing the menu or reading any save.
        for x in [179., 91.] {
            frame(x, 571., true, false, None);
            frame(x, 571., false, true, None);
        }
        state.borrow_mut().party_mut().set_in_team(2, true);
        frame(650., 528., true, false, None);
        frame(650., 528., false, true, None);
        frame(-1., -1., false, false, Some("party-fifth"));
        state.borrow_mut().party_mut().set_in_team(2, false);
        for role in [1, 3, 4] {
            state.borrow_mut().party_mut().set_in_team(role, false);
        }
        frame(-1., -1., false, false, Some("party-single"));
        for role in [1, 3, 4] {
            state.borrow_mut().party_mut().set_in_team(role, true);
        }
        frame(782., 570., true, false, None);
        assert_eq!(frame(782., 570., false, true, None), Data::Int(0));
        assert_eq!(service_handle.native_page_preview_texture(4), 0);
        menu_state.update_lineup_preview(false);
    }
}
