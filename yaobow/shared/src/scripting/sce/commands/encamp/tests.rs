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
    let mut game = Camp::new(CoreScene::create(), party_mask(&saved), 42);
    for phase in [Phase::Rules, Phase::Prompt, Phase::Spin, Phase::Result, Phase::Status] {
        game.enter(phase);
        game.age = 2.1;
        game.wheel.angle = 67.;
        game.wheel.heads = Some(if phase == Phase::Result { [1; 4] } else { [1, 3, 4, 0] });
        game.draw(ctx.frame(), &assets, &saved);
        let frame = ctx.render();
        fixture::capture(&format!("encamp-{phase:?}"), frame, &font);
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
