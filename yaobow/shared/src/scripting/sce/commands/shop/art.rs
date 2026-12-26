//! Keep ImGui hit testing, scrolling and keyboard navigation for trade widgets.
//! Each missing tile falls back independently to the existing text control.
use crate::openpal3::ui_art::{Art, Tile};
use imgui::{StyleColor, StyleVar, Ui};

#[derive(Clone, Copy)]
pub(in crate::scripting::sce::commands) struct TradeArt<'a>(pub Option<&'a Art>);

impl TradeArt<'_> {
    fn tile(self, name: &str) -> Option<Tile> {
        self.0?.atlas(&format!("{name}.tga"))
    }

    pub fn button(self, ui: &Ui, label: &str, base: &str, disabled: &str, enabled: bool) -> bool {
        let _disabled = ui.begin_disabled(!enabled);
        let Some(normal) = self.tile(&format!("{base}0")) else {
            return ui.button(label);
        };
        let pos = ui.cursor_screen_pos();
        let _colors = [
            StyleColor::Button,
            StyleColor::ButtonHovered,
            StyleColor::ButtonActive,
        ]
        .map(|c| ui.push_style_color(c, [0.; 4]));
        let clicked = ui.button_with_size(format!("##{label}"), normal.size);
        let tile = if !enabled {
            self.tile(disabled)
        } else if ui.is_item_active() {
            self.tile(&format!("{base}2"))
        } else if ui.is_item_hovered() {
            self.tile(&format!("{base}1"))
        } else {
            Some(normal)
        };
        let draw = ui.get_window_draw_list();
        if let Some(tile) = tile.or(enabled.then_some(normal)) {
            tile.paint(&draw, pos, normal.size);
        } else {
            draw.add_text(pos, [0.65, 0.65, 0.65, 1.], label);
        }
        enabled && clicked
    }

    pub fn pawn(self, ui: &Ui, label: &str, enabled: bool) -> bool {
        let base = "subgame/hockshop/control/rawbtn";
        if self.tile("subgame/hockshop/control/rawbtn0").is_none()
            || (!enabled && self.tile("subgame/hockshop/control/unrawbtn").is_none())
            || ui.calc_text_size(label)[0] > 87.
            || ui.text_line_height() > 25.
        {
            let _disabled = ui.begin_disabled(!enabled);
            return ui.button(label);
        }
        let clicked = self.button(
            ui,
            label,
            base,
            "subgame/hockshop/control/unrawbtn",
            enabled,
        );
        let [x, y] = ui.item_rect_min();
        let [w, h] = ui.calc_text_size(label);
        let color = if ui.is_item_active() {
            [1.; 4]
        } else {
            [0.02, 0.14, 0.11, 1.]
        };
        ui.get_window_draw_list().add_text(
            [x + (89. - w) * 0.5, y + (25. - h) * 0.5],
            color,
            label,
        );
        clicked
    }

    pub fn row(self, ui: &Ui, label: &str, selected: bool, sell: bool) -> bool {
        let grid = if sell { "sale_grid" } else { "buy_grid" };
        let Some(tile) = self.tile(&format!("ui/assistant/communal/{grid}")) else {
            return ui
                .selectable_config(label)
                .size([0., 30.])
                .selected(selected)
                .build();
        };
        let pos = ui.cursor_screen_pos();
        let size = [
            ui.content_region_avail()[0].max(1.),
            ui.text_line_height().max(24.) + 8.,
        ];
        let _colors = [
            StyleColor::Header,
            StyleColor::HeaderActive,
            StyleColor::HeaderHovered,
        ]
        .map(|c| ui.push_style_color(c, [0.; 4]));
        let clicked = ui
            .selectable_config(format!("##{label}"))
            .size(size)
            .selected(selected)
            .build();
        let highlight = selected || ui.is_item_hovered();
        let draw = ui.get_window_draw_list();
        tile.paint(&draw, pos, size);
        if highlight {
            if let Some(sel) = self.tile("ui/assistant/communal/listboxselpic") {
                sel.paint(&draw, pos, size);
            } else {
                draw.add_rect(
                    pos,
                    [pos[0] + size[0], pos[1] + size[1]],
                    [1., 0.85, 0.35, 1.],
                )
                .build();
            }
        }
        let color = if highlight {
            [1., 0.9, 0.52, 1.]
        } else {
            [1.; 4]
        };
        draw.add_text(
            [
                pos[0] + 7.,
                pos[1] + (size[1] - ui.text_line_height()) * 0.5,
            ],
            color,
            label.split("##").next().unwrap_or_default(),
        );
        clicked
    }

    pub fn investment(self, ui: &Ui, limit: i32, amount: &mut i32) {
        let Some(frame) = self.tile("subgame/hockshop/invest/invest_frame") else {
            ui.text(format!("可投 1 至 {limit} 文"));
            ui.slider("投资额", 0, limit, amount);
            return;
        };
        let [x, y] = ui.cursor_screen_pos();
        let w = ui.content_region_avail()[0].min(frame.size[0]);
        if w < 440. {
            ui.slider("投资额", 0, limit, amount);
            return;
        }
        let track = self.tile("subgame/hockshop/invest/dragbar_bk");
        let h = frame.size[1];
        frame.paint(&ui.get_window_draw_list(), [x, y], [w, h]);
        ui.set_cursor_screen_pos([x + 40., y + 48.]);
        ui.text(format!("投资额    可投 1 至 {limit} 文"));
        let pos = [x + (w - 404.) * 0.5, y + 100.];
        ui.set_cursor_screen_pos(pos);
        ui.set_next_item_width(404.);
        let padding = (37. - ui.text_line_height()).max(0.) * 0.5;
        let _pad = ui.push_style_var(StyleVar::FramePadding([4., padding]));
        if let Some(track) = track {
            track.paint(&ui.get_window_draw_list(), pos, track.size);
        }
        let _colors = track.map(|_| {
            [
                StyleColor::FrameBg,
                StyleColor::FrameBgHovered,
                StyleColor::FrameBgActive,
            ]
            .map(|c| ui.push_style_color(c, [0.; 4]))
        });
        ui.slider("##投资额", 0, limit, amount);
        ui.set_cursor_screen_pos([x, y]);
        ui.dummy([w, h]);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a single ImGui test thread"]
fn shipped_trade_controls_use_native_hit_boxes_and_only_commit_on_release() {
    use imgui::Condition;
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let owner = assets.ui_art().unwrap();
    let art = TradeArt(Some(&owner));
    let mut ctx = imgui::Context::create();
    ctx.set_ini_filename(None);
    ctx.io_mut().display_size = [960., 544.];
    ctx.fonts().build_rgba32_texture();
    for (name, size) in [
        ("ui/assistant/communal/bdicker0", [89., 26.]),
        ("ui/assistant/equip/bdk50", [84., 50.]),
        ("ui/assistant/equip/bdk92", [84., 50.]),
        ("subgame/hockshop/control/unrawbtn", [89., 25.]),
        ("subgame/hockshop/invest/invest_frame", [543., 234.]),
        ("subgame/hockshop/invest/dragbar_bk", [404., 37.]),
    ] {
        assert_eq!(art.tile(name).unwrap().size, size);
    }
    let mut amount = 0;
    let mut frame = |point, down, enabled, expected: &str| {
        ctx.io_mut().mouse_pos = point;
        ctx.io_mut().mouse_down[0] = down;
        let ui = ctx.frame();
        let clicked = ui
            .window("trade")
            .position([0., 0.], Condition::Always)
            .size([800., 510.], Condition::Always)
            .build(|| {
                ui.set_cursor_screen_pos([40., 40.]);
                let add = art.button(
                    ui,
                    "+",
                    "ui/assistant/communal/add",
                    "ui/assistant/communal/unadd",
                    enabled,
                );
                assert_eq!(ui.item_rect_size(), [22., 38.]);
                ui.set_cursor_screen_pos([40., 90.]);
                let row = art.row(ui, "test##42", false, false);
                ui.set_cursor_screen_pos([40., 150.]);
                art.investment(ui, 1000, &mut amount);
                (add, row, amount)
            })
            .unwrap();
        let tile = art
            .tile(&format!("ui/assistant/communal/{expected}"))
            .unwrap();
        let frame = ctx.render();
        assert!(
            frame
                .draw_lists()
                .flat_map(|l| l.vtx_buffer())
                .any(|v| v.pos == [40., 40.] && v.uv == [tile.uv[0], tile.uv[1]]),
            "{expected}"
        );
        clicked
    };
    let add = [52., 55.];
    assert!(!frame([20., 20.], false, true, "add0").0);
    assert!(!frame(add, true, false, "unadd").0);
    assert!(!frame(add, false, false, "unadd").0);
    assert!(!frame(add, false, true, "add1").0);
    assert!(!frame(add, true, true, "add2").0);
    assert!(frame(add, false, true, "add1").0);
    assert!(!frame([60., 100.], true, true, "add0").1);
    assert!(frame([60., 100.], false, true, "add0").1);
    let amount = frame([312., 268.], true, true, "add0").2;
    assert!((490..=510).contains(&amount), "{amount}");
    assert_eq!(frame([312., 268.], false, true, "add0").2, amount);
}
