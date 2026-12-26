use super::*;
use crate::openpal3::ui_art::{Canvas, Tile};

impl SceCommandAppraisal {
    pub(super) fn native_controls(
        &self,
        ui: &Ui,
        assets: &AssetManager,
        ready: bool,
    ) -> Option<(Option<Action>, bool)> {
        use Phase::*;
        let s = &self.session;
        let art = assets.ui_art()?;
        let tile = |name: &str| art.atlas(&format!("subgame/appraise/{name}.tga"));
        let frame = tile(match s.phase {
            Study => "exhibit/exhibitbk",
            Inspect(_) => "do/exhibitzoom",
            Compare | AimLens => "do/doingbk",
            Closed => return None,
            _ => "exhibit/exhibitzoom",
        })?;
        let c = Canvas::new(ui);
        let data = assets.stats_data();
        let i = s.round;
        let title = data
            .item(ITEMS[i].0)
            .map_or("藏品", |item| item.name.as_str());
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|f| ui.push_font(f));
        let mut action = None;
        let mut flip = false;
        // The models render in the scene, underneath ImGui. Leave the viewing
        // aperture open instead of covering the POLs with the opaque center.
        if self.models.is_empty() {
            c.paint(ui, frame, 87., 78.);
        } else {
            let [w, h] = frame.size;
            for (x, y, dx, dy) in [
                (0., 0., w, 54.),
                (0., h - 64., w, 64.),
                (0., 54., 34., h - 118.),
                (w - 34., 54., 34., h - 118.),
            ] {
                c.paint(ui, frame.crop(x, y, dx, dy), 87. + x, 78. + y);
            }
        }
        if matches!(s.phase, Compare | AimLens | Inspect(_)) {
            if let Some(back) = tile("do/timebarbk") {
                c.paint(ui, back, 14., 0.);
            }
            if let Some(fill) = tile("do/timebarfo")
                && s.seconds > 0
            {
                c.paint(ui, fill.fraction(s.seconds as f32 / 60.), 14., 0.);
            }
        }
        let _padding = ui.push_style_var(imgui::StyleVar::WindowPadding([0., 0.]));
        ui.window("##pal3-appraisal")
            .position(c.origin, Condition::Always)
            .size([800. * c.scale, 600. * c.scale], Condition::Always)
            .no_decoration()
            .movable(false)
            .scrollable(false)
            .bg_alpha(0.)
            .build(|| {
                let _lock = ui.begin_disabled(!ready);
                let at = |x, y| ui.set_cursor_screen_pos(c.pos(x, y));
                let text = |x, y, label: &str| {
                    at(x, y);
                    ui.text_colored([1., 0.95, 0.76, 1.], label);
                };
                let button = |x, y, label: &str, size: [f32; 2], sprite: Option<Tile>| {
                    at(x, y);
                    let size = size.map(|v| v * c.scale);
                    if let Some(pic) = sprite {
                        let clicked = ui.invisible_button(label, size);
                        pic.paint(&ui.get_window_draw_list(), c.pos(x, y), size);
                        if ui.is_item_hovered() {
                            ui.tooltip_text(label.split("##").next().unwrap_or(label));
                        }
                        clicked
                    } else {
                        ui.button_with_size(label, size)
                    }
                };
                let state = |x, y, w, h| {
                    if !c.hit(ui, x, y, w, h) {
                        0
                    } else if ui.is_mouse_down(MouseButton::Left) {
                        2
                    } else {
                        1
                    }
                };
                let number = |x: f32, y: f32, n: u32| {
                    for (j, digit) in n.to_string().chars().enumerate() {
                        let x = x + j as f32 * 34.;
                        if let Some(pic) = tile(&format!("number/{digit}")) {
                            c.paint(ui, pic, x, y);
                        } else {
                            text(x, y, &digit.to_string());
                        }
                    }
                };
                let notes = |message: &str| {
                    if let Some(pic) = tile("exhibit/exhibitremark") {
                        c.paint(ui, pic, 167., 400.);
                    }
                    at(191., 418.);
                    let _wrap = ui.push_text_wrap_pos_with_pos(620. * c.scale);
                    ui.text_wrapped(message);
                };
                match s.phase {
                    Prompt => {
                        text(295., 190., "要玩鉴定游戏吗？");
                        text(
                            198.,
                            243.,
                            "先看五件真品，再限时辨认真伪。答错或超时即结束。",
                        );
                        for (x, base, event, label) in [
                            (240., "Yes", Action::Confirm, "参加"),
                            (470., "No", Action::Cancel, "跳过"),
                        ] {
                            let name = format!(
                                "ui/GameMainUI/MUIDialog/Normal/{base}{}.tga",
                                state(x, 344., 90., 26.)
                            );
                            if button(x, 344., label, [90., 26.], art.atlas(&name)) {
                                action = Some(event);
                            }
                        }
                    }
                    Verdict(correct) => {
                        text(
                            280.,
                            185.,
                            &format!(
                                "{title}    {}",
                                if correct {
                                    "鉴定正确"
                                } else {
                                    "鉴定失败"
                                }
                            ),
                        );
                        if !correct {
                            notes(&self.notes[i]);
                        }
                        if button(340., 325., "继续", [120., 36.], None) {
                            action = Some(Action::Confirm);
                        }
                    }
                    Result(outcome) => {
                        text(
                            320.,
                            140.,
                            match outcome {
                                Outcome::Wrong => "鉴定失败",
                                Outcome::Timeout => "时间已到",
                                Outcome::Won => "全部鉴定成功",
                            },
                        );
                        text(
                            245.,
                            199.,
                            &format!(
                                "剩余 {} 秒    放大镜 {}    鉴定成功 {} / 5",
                                s.seconds,
                                s.lenses,
                                s.completed.iter().filter(|&&v| v).count()
                            ),
                        );
                        text(255., 258., "得分");
                        number(338., 255., s.score());
                        let prizes = s
                            .rewards()
                            .filter_map(|id| data.item(id).map(|it| it.name.as_str()))
                            .collect::<Vec<_>>();
                        notes(&format!(
                            "获得物品　{}",
                            if prizes.is_empty() {
                                "无".to_string()
                            } else {
                                prizes.join("、")
                            }
                        ));
                        if button(340., 329., "返回剧情", [120., 36.], None) {
                            action = Some(Action::Confirm);
                        }
                    }
                    _ => {
                        if s.phase == Study {
                            text(320., 30., if cfg!(vita) { "L/R换藏品  ↑翻看  ○开始" } else { "观察真品" });
                        } else {
                            number(360., 30., s.seconds);
                            text(458., 33., &format!("秒    放大镜 ×{}", s.lenses));
                        }
                        text(335., 96., title);
                        if matches!(s.phase, Study | Compare) {
                            for (j, item) in ITEMS.iter().enumerate() {
                                let x = 240. + j as f32 * 69.;
                                let disabled = s.completed[j] || s.selected.is_some();
                                let _disabled = ui.begin_disabled(disabled);
                                let key = if disabled {
                                    "do/unqueue"
                                } else if s.round == j || c.hit(ui, x, 548., 39., 47.) {
                                    "do/queue1"
                                } else {
                                    "do/queue0"
                                };
                                let label =
                                    data.item(item.0).map_or("藏品", |it| it.name.as_str());
                                if button(
                                    x,
                                    548.,
                                    &format!("{label}##exhibit{j}"),
                                    [39., 47.],
                                    tile(key),
                                ) {
                                    action = Some(Action::Browse(j));
                                }
                            }
                        }
                        if matches!(s.phase, Study | Inspect(_)) {
                            if s.phase == Study {
                                notes(&self.notes[i]);
                            } else if self.models.is_empty() {
                                notes(
                                    if matches!(s.phase,Inspect(side) if side!=s.genuine_right) {
                                        ITEMS[i].3
                                    } else {
                                        ITEMS[i].2
                                    },
                                );
                            } else {
                                text(274., 450., if cfg!(vita) { "↑翻看器底  ○收起放大镜" } else { "按住拖动旋转，翻看器底" });
                            }
                            flip = button(
                                99.,
                                553.,
                                if self.inspect_bottom {
                                    "看正面"
                                } else {
                                    "看底部"
                                },
                                [101., 34.],
                                None,
                            );
                            let study = s.phase == Study;
                            let pic = if study {
                                tile(&format!("exhibit/do{}", state(585., 554., 116., 25.)))
                            } else {
                                None
                            };
                            if button(
                                585.,
                                554.,
                                if study {
                                    "开始鉴定"
                                } else {
                                    "收起放大镜"
                                },
                                [116., 25.],
                                pic,
                            ) {
                                action = Some(Action::Confirm);
                            }
                        } else {
                            for (right, x) in [(false, 176.), (true, 523.)] {
                                let selected = s.selected == Some(right);
                                let label = if right { "右侧" } else { "左侧" };
                                if self.models.is_empty() {
                                    text(
                                        x,
                                        280.,
                                        if right == s.genuine_right {
                                            ITEMS[i].2
                                        } else {
                                            ITEMS[i].3
                                        },
                                    );
                                }
                                if button(
                                    x,
                                    443.,
                                    label,
                                    [98., 21.],
                                    tile(if selected { "do/result1" } else { "do/result0" }),
                                ) {
                                    action = Some(Action::Side(right));
                                }
                                if selected {
                                    text(x + 18., 472., "已选中");
                                }
                            }
                            text(
                                273.,
                                409.,
                                if s.phase == AimLens {
                                    if cfg!(vita) { "← →放大一侧  ×取消" } else { "选择要放大的藏品" }
                                } else if cfg!(vita) {
                                    "L/R换物  ← →选真品  △放大  ○确认"
                                } else {
                                    "选出真品后确认，再点同侧取消"
                                },
                            );
                            if s.phase == AimLens {
                                if button(585., 551., "取消", [116., 36.], None) {
                                    action = Some(Action::Cancel);
                                }
                            } else {
                                let lens = if s.lenses == 0 {
                                    tile("do/unmagnifier")
                                } else {
                                    tile(&format!("do/magnifier{}", state(126., 529., 46., 64.)))
                                };
                                {
                                    let _disabled = ui.begin_disabled(s.lenses == 0);
                                    if button(126., 529., "放大镜", [46., 64.], lens) {
                                        action = Some(Action::Lens);
                                    }
                                }
                                let _disabled = ui.begin_disabled(s.selected.is_none());
                                if button(585., 551., "确认", [116., 36.], None) {
                                    action = Some(Action::Confirm);
                                }
                            }
                        }
                    }
                }
            });
        Some((action, flip))
    }
}
