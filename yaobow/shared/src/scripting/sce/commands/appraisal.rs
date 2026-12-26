mod native;
mod session;
#[cfg(test)]
mod tests;

use session::{Action, Outcome, Phase, Session};

use common::store_ext::StoreExt2;
use crosscom::ComRc;
use imgui::{Condition, MouseButton, Ui, WindowFlags};
use radiance::{
    comdef::{IEntity, IEntityExt, IScene, ISceneExt, ISceneManager, IStaticMeshComponent},
    input::Key,
    math::Vec3,
    scene::{Camera, CoreEntity, CoreScene},
};

use crate::{
    GameType,
    openpal3::{
        asset_manager::AssetManager,
        loaders::{pol::create_menu_preview, stats::StatsData},
    },
    scripting::sce::{SceCommand, SceState},
};

const ITEMS: [(u32, u32, &str, &str); 5] = [
    (6025, 6301, "流口完整", "流口有缺口"),
    (6021, 6302, "玉质清透，边缘薄", "玉质略浊，边缘厚"),
    (6023, 6303, "表面有细裂纹", "表面没有裂纹"),
    (6010, 6304, "鸟尾分叉，炉身十四孔", "鸟尾无分叉，炉身十六孔"),
    (6001, 6305, "底纹较暗，立柱较短", "底纹较亮，立柱较长"),
];
const ROOT: &str = "/basedata/basedata/SubGame/Appraise/Exhibit/Data";
const INPUT_RELEASE_TIME: f32 = 0.15;
const SAMPLE_NAMES: [&str; 2] = ["appraisal-sample-left", "appraisal-sample-right"];

#[derive(Clone, Default)]
pub struct SceCommandAppraisal {
    session: Session,
    preview: Option<ComRc<IScene>>,
    models: Vec<ComRc<IEntity>>,
    shown: Option<(usize, View)>,
    notes: [String; ITEMS.len()],
    inspect_bottom: bool,
    input_rearm: Option<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Single(bool),
    Pair(bool),
}

impl std::fmt::Debug for SceCommandAppraisal {
    fn fmt(&self, format: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        format
            .debug_struct("SceCommandAppraisal")
            .field("session", &self.session)
            .finish()
    }
}

impl SceCommand for SceCommandAppraisal {
    fn blocks_script(&self) -> bool {
        true
    }

    fn initialize(&mut self, scenes: ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() != GameType::PAL3
            || state
                .global_state()
                .persistent_state()
                .appraisal_attempted()
        {
            return;
        }
        state.global_state_mut().set_adv_input_enabled(false);
        self.notes = exhibit_notes(state.asset_mgr());
        let preview = CoreScene::create();
        scenes.push_scene(preview.clone());
        self.preview = Some(preview);
        self.input_rearm = Some(INPUT_RELEASE_TIME);
    }

    fn update(
        &mut self,
        scenes: ComRc<ISceneManager>,
        ui: &Ui,
        state: &mut SceState,
        delta: f32,
    ) -> bool {
        if self.preview.is_none() {
            return true;
        }
        if self.session.phase == Phase::Closed {
            self.close_preview(&scenes);
            return true;
        }
        if self.session.tick(delta) {
            self.input_rearm = Some(INPUT_RELEASE_TIME);
        }
        self.sync_view(state.asset_mgr(), ui.io().display_size);
        let input = state.input();
        let keys = [
            Key::GamePadL,
            Key::GamePadR,
            Key::GamePadWest,
            Key::GamePadEast,
            Key::GamePadStart,
            Key::GamePadSouth,
            Key::GamePadNorth,
            Key::GamePadDPadLeft,
            Key::GamePadDPadRight,
            Key::GamePadDPadUp,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Space,
            Key::Escape,
            Key::M,
        ];
        let active = ui.is_mouse_down(MouseButton::Left)
            || ui.is_mouse_released(MouseButton::Left)
            || keys.iter().any(|&key| {
                let k = input.get_key_state(key);
                !k.is_up() || k.released()
            });
        let ready = self.arm_input(active, delta);
        let pressed = |key| ready && input.get_key_state(key).pressed();
        let key_action = self.key_action(pressed);
        let flip = pressed(Key::GamePadDPadUp) || pressed(Key::Up);
        drop(input);
        let assets = state.asset_mgr().stats_data();
        let (click, flip_click) = self
            .native_controls(ui, state.asset_mgr(), ready)
            .unwrap_or_else(|| self.controls(ui, &assets, ready));
        self.spin(ui, delta, ready && key_action.is_none() && (flip || flip_click));
        if ready && let Some(action) = key_action.or(click) {
            if self.session.apply_story(
                action,
                &mut state.global_state_mut().persistent_state_mut(),
                &assets,
                rand::random,
            ) {
                self.input_rearm = Some(INPUT_RELEASE_TIME);
            }
        }
        false
    }
}

fn exhibit_notes(assets: &AssetManager) -> [String; ITEMS.len()] {
    let mut notes = std::array::from_fn(|i| ITEMS[i].2.to_owned());
    if let Ok(text) = assets
        .vfs()
        .read_to_end_from_gbk("/basedata/basedata/SubGame/Appraise/Exhibit/Appraise.dft")
    {
        for line in text.lines() {
            if let Some((key, value)) = line.trim().split_once('$')
                && let Some(i) = key
                    .trim()
                    .strip_prefix("Diffent")
                    .and_then(|s| s.parse::<usize>().ok())
                && let Some(note) = notes.get_mut(i)
                && let Some((detail, _)) = value.split_once('&')
            {
                *note = detail.to_owned();
            }
        }
    }
    notes
}

impl SceCommandAppraisal {
    fn key_action(&self, pressed: impl Fn(Key) -> bool) -> Option<Action> {
        let choosing = matches!(self.session.phase, Phase::Compare | Phase::AimLens);
        if pressed(Key::GamePadSouth) || pressed(Key::Escape) {
            Some(Action::Cancel)
        } else if pressed(Key::Space)
            || pressed(Key::GamePadStart)
            || pressed(Key::GamePadEast)
        {
            Some(Action::Confirm)
        } else if pressed(Key::GamePadNorth) || pressed(Key::M) {
            Some(Action::Lens)
        } else if choosing
            && (pressed(Key::GamePadWest) || pressed(Key::GamePadDPadLeft) || pressed(Key::Left))
        {
            Some(Action::Side(false))
        } else if choosing && (pressed(Key::GamePadDPadRight) || pressed(Key::Right)) {
            Some(Action::Side(true))
        } else if pressed(Key::GamePadL) || pressed(Key::GamePadDPadLeft) || pressed(Key::Left) {
            self.browse(false)
        } else if pressed(Key::GamePadR) || pressed(Key::GamePadDPadRight) || pressed(Key::Right) {
            self.browse(true)
        } else {
            None
        }
    }

    fn browse(&self, forward: bool) -> Option<Action> {
        let step = if forward { 1 } else { ITEMS.len() - 1 };
        (1..ITEMS.len())
            .map(|i| (self.session.round + step * i) % ITEMS.len())
            .find(|&i| !self.session.completed[i])
            .map(Action::Browse)
    }

    fn controls(&self, ui: &Ui, assets: &StatsData, ready: bool) -> (Option<Action>, bool) {
        use Phase::*;
        let [w, h] = ui.io().display_size;
        let s = &self.session;
        let i = s.round;
        let (_, _, genuine, fake) = ITEMS[i];
        let name = assets
            .item(ITEMS[i].0)
            .map_or("待鉴定藏品", |item| item.name.as_str());
        let mut action = None;
        let mut flip = false;
        let flags = WindowFlags::NO_DECORATION;
        let _disabled = ui.begin_disabled(!ready);
        let mut button = |label: &str, event| {
            if ui.button_with_size(label, [0., 36.]) {
                action = Some(event);
            }
        };
        if matches!(s.phase, Prompt | Verdict(_) | Result(_)) {
            ui.window("鉴宝##message")
                .position([w * 0.20, h * 0.25], Condition::Always)
                .size([w * 0.60, h * 0.50], Condition::Always)
                .flags(flags)
                .build(|| match s.phase {
                    Prompt => {
                        ui.text("要玩鉴定游戏吗？");
                        ui.text_wrapped("先看五件真品，再限时辨认真伪。答错或超时即结束，认对的藏品可获得对应赝品。");
                        ui.separator();
                        button("参加 ○", Action::Confirm);
                        ui.same_line();
                        button("跳过 ×", Action::Cancel);
                    }
                    Verdict(correct) => {
                        ui.text(format!("{name} · {}", if correct { "鉴定正确" } else { "鉴定失败" }));
                        if !correct { ui.text_wrapped(&self.notes[i]); }
                        button("继续 ○", Action::Confirm);
                    }
                    Result(outcome) => {
                        ui.text(match outcome {
                            Outcome::Wrong => "鉴定失败",
                            Outcome::Timeout => "时间已到",
                            Outcome::Won => "全部鉴定成功",
                        });
                        ui.text(format!("剩余 {} 秒    放大镜 {}    得分 {}", s.seconds, s.lenses, s.score()));
                        ui.text(format!("鉴定成功 {} / {}", s.completed.iter().filter(|&&yes| yes).count(), ITEMS.len()));
                        let prizes = s.rewards().filter_map(|id| assets.item(id).map(|item| item.name.as_str())).collect::<Vec<_>>();
                        ui.text_wrapped(format!("获得物品　{}", if prizes.is_empty() { "无".to_owned() } else { prizes.join("、") }));
                        button("返回剧情 ○", Action::Confirm);
                    }
                    _ => {}
                });
        } else {
            ui.window("鉴宝##exhibits")
                .position([w * 0.04, h * 0.02], Condition::Always)
                .size([w * 0.92, h * 0.20], Condition::Always)
                .flags(flags)
                .build(|| {
                    if s.phase == Study {
                        ui.text(format!("观察真品    {name}    开始鉴定后限时 60 秒"));
                    } else {
                        ui.text(format!(
                            "{name}    剩余 {} 秒    放大镜 {}    已鉴定 {} / 5",
                            s.seconds,
                            s.lenses,
                            s.rewards().count()
                        ));
                    }
                    if matches!(s.phase, Study | Compare) {
                        for (idx, &(id, _, _, _)) in ITEMS.iter().enumerate() {
                            if idx > 0 {
                                ui.same_line();
                            }
                            let _lock = ui.begin_disabled(s.completed[idx] || s.selected.is_some());
                            let title = assets.item(id).map_or("藏品", |item| item.name.as_str());
                            button(
                                &format!("{}{title}##pair{idx}", if idx == i { "▶ " } else { "" }),
                                Action::Browse(idx),
                            );
                        }
                    } else {
                        ui.text(if s.phase == AimLens {
                            "选择要放大的藏品"
                        } else {
                            "按住拖动可旋转藏品"
                        });
                    }
                });
            let footer = if s.phase == Study { 0.26 } else { 0.22 };
            ui.window("鉴宝##controls")
                .position([w * 0.04, h * (0.99 - footer)], Condition::Always)
                .size([w * 0.92, h * footer], Condition::Always)
                .flags(flags)
                .build(|| {
                    if matches!(s.phase, Study | Inspect(_)) {
                        if s.phase == Study {
                            ui.text_wrapped(&self.notes[i]);
                        } else if self.models.is_empty() {
                            ui.text(
                                if matches!(s.phase, Inspect(side) if side != s.genuine_right) {
                                    fake
                                } else {
                                    genuine
                                },
                            );
                        } else {
                            ui.text("按 ↑ 翻看器底，按住拖动旋转");
                        }
                        flip = ui.button_with_size(
                            if self.inspect_bottom {
                                "看正面 ↑"
                            } else {
                                "看底部 ↑"
                            },
                            [0., 36.],
                        );
                        ui.same_line();
                        button(
                            if s.phase == Study {
                                "开始鉴定 ○"
                            } else {
                                "收起放大镜 ○"
                            },
                            Action::Confirm,
                        );
                    } else {
                        if self.models.is_empty() {
                            let (l, r) = if s.genuine_right {
                                (fake, genuine)
                            } else {
                                (genuine, fake)
                            };
                            ui.text(format!("左 {l}     右 {r}"));
                        } else {
                            ui.text(if s.phase == AimLens {
                                "选择一侧查看，消耗一次放大机会"
                            } else {
                                "选出真品，再按确认。再次选择同侧可取消。"
                            });
                        }
                        button(
                            if s.selected == Some(false) {
                                "已选左 ←"
                            } else {
                                "左侧 ←"
                            },
                            Action::Side(false),
                        );
                        ui.same_line();
                        button(
                            if s.selected == Some(true) {
                                "已选右 →"
                            } else {
                                "右侧 →"
                            },
                            Action::Side(true),
                        );
                        ui.same_line();
                        if s.phase == AimLens {
                            button("取消 ×", Action::Cancel);
                        } else {
                            {
                                let _lock = ui.begin_disabled(s.lenses == 0);
                                button("放大镜 △", Action::Lens);
                            }
                            ui.same_line();
                            let _lock = ui.begin_disabled(s.selected.is_none());
                            button("确认 ○", Action::Confirm);
                        }
                    }
                });
        }
        (action, flip)
    }

    fn spin(&mut self, ui: &Ui, delta: f32, flip: bool) {
        let single = matches!(self.shown, Some((_, View::Single(_))));
        if flip && single {
            self.inspect_bottom = !self.inspect_bottom;
            if let Some(scene) = &self.preview {
                scene
                    .camera_mut()
                    .transform_mut()
                    .set_position(&Vec3::new(
                        0.,
                        if self.inspect_bottom { -205. } else { 48. },
                        280.,
                    ))
                    .look_at(&Vec3::new(0., 7., 0.));
            }
        }
        let drag = single && ui.is_mouse_down(MouseButton::Left) && !ui.is_any_item_active();
        let [x, y] = ui.io().mouse_delta;
        for entity in &self.models {
            if drag {
                entity
                    .transform()
                    .borrow_mut()
                    .rotate_axis_angle_local(&Vec3::new(1., 0., 0.), y.to_radians());
                entity
                    .transform()
                    .borrow_mut()
                    .rotate_axis_angle_local(&Vec3::UP, x.to_radians());
            } else if !matches!(self.session.phase, Phase::Inspect(_)) {
                entity
                    .transform()
                    .borrow_mut()
                    .rotate_axis_angle_local(&Vec3::UP, delta.min(0.1) * 0.45);
            }
        }
    }

    fn arm_input(&mut self, input_active: bool, delta: f32) -> bool {
        if let Some(remaining) = &mut self.input_rearm {
            if input_active {
                *remaining = INPUT_RELEASE_TIME;
            } else {
                *remaining -= delta.clamp(0., 0.05);
                if *remaining <= 0. {
                    self.input_rearm = None;
                }
            }
        }
        self.input_rearm.is_none()
    }

    fn close_preview(&mut self, scenes: &ComRc<ISceneManager>) {
        if let Some(preview) = self.preview.take()
            && scenes
                .scene()
                .is_some_and(|scene| std::ptr::eq(&*scene, &*preview))
        {
            scenes.pop_scene();
        }
        self.models.clear();
    }

    fn sync_view(&mut self, assets: &AssetManager, [width, height]: [f32; 2]) {
        let s = &self.session;
        let view = match s.phase {
            Phase::Study => Some(View::Single(false)),
            Phase::Inspect(right) => Some(View::Single(right != s.genuine_right)),
            Phase::Compare | Phase::AimLens => Some(View::Pair(s.genuine_right)),
            _ => None,
        };
        let shown = view.map(|v| (s.round, v));
        if self.shown == shown {
            return;
        }
        let Some(scene) = &self.preview else { return };
        for name in SAMPLE_NAMES {
            scene.remove_entities_by_name(name);
        }
        self.models.clear();
        self.shown = shown;
        let Some((round, view)) = shown else { return };
        self.inspect_bottom = false;
        let single = matches!(view, View::Single(_));
        let aspect = width.max(1.) / height.max(1.);
        {
            // The exhibit is within a few hundred units of the camera.
            let mut camera = Camera::new_with_params(0.5, aspect, 100., 500.);
            camera.set_orthographic(170.);
            camera
                .transform_mut()
                .set_position(&Vec3::new(0., 48., 280.))
                .look_at(&Vec3::new(0., 7., 0.));
            *scene.camera_mut() = camera;
        }
        let stats = assets.stats_data();
        let (real, fake, _, _) = ITEMS[round];
        for (index, name) in SAMPLE_NAMES
            .iter()
            .take(if single { 1 } else { 2 })
            .enumerate()
        {
            let right = index == 1;
            let counterfeit = match view {
                View::Single(fake) => fake,
                View::Pair(genuine_right) => right != genuine_right,
            };
            let item = stats.item(if counterfeit { fake } else { real });
            let result = item.and_then(|item| {
                let stem = item.model.to_ascii_lowercase();
                let texture = if counterfeit {
                    format!("d{stem}")
                } else {
                    stem.clone()
                };
                let result = create_menu_preview(
                    &assets.component_factory(),
                    assets.vfs(),
                    &format!("{ROOT}/{stem}.pol"),
                    Some(&format!("{ROOT}/{texture}.tga")),
                );
                result
                    .inspect_err(|err| log::warn!("PAL3 appraisal {stem}: {err:#}"))
                    .ok()
            });
            let Some(model) = result else {
                self.models.clear();
                break;
            };
            let root = CoreEntity::create((*name).into(), true);
            if let Some((min, max)) = model
                .get_component(IStaticMeshComponent::uuid())
                .and_then(|component| component.query_interface::<IStaticMeshComponent>())
                .and_then(|mesh| {
                    mesh.inner::<radiance::components::mesh::StaticMeshComponent>()
                        .model_bounds()
                })
            {
                let size = Vec3::sub(&max, &min);
                let scale =
                    (if single { 84. } else { 65. }) / size.x.max(size.y).max(size.z).max(1.);
                root.transform()
                    .borrow_mut()
                    .scale_local(&Vec3::new(scale, scale, scale));
                model
                    .transform()
                    .borrow_mut()
                    .set_position(&Vec3::scalar_mul(-0.5, &Vec3::add(&min, &max)));
            }
            root.transform().borrow_mut().set_position(&Vec3::new(
                if single {
                    0.
                } else if right {
                    37. * aspect
                } else {
                    -37. * aspect
                },
                2.,
                0.,
            ));
            root.attach(model);
            self.models.push(root);
        }
        for entity in &self.models {
            scene.add_entity(entity.clone());
        }
    }
}
