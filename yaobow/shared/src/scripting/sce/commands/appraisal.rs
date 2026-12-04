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
    openpal3::{asset_manager::AssetManager, loaders::pol::create_menu_preview},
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
    round: usize,
    correct: [bool; ITEMS.len()],
    fake_on_right: bool,
    inspect_bottom: bool,
    preview: Option<ComRc<IScene>>,
    models: Vec<ComRc<IEntity>>,
    advance_pending: bool,
    exit_pending: bool,
    input_rearm: Option<f32>,
}

impl std::fmt::Debug for SceCommandAppraisal {
    fn fmt(&self, format: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        format.debug_struct("SceCommandAppraisal").field("round", &self.round).finish()
    }
}

impl SceCommand for SceCommandAppraisal {
    fn blocks_script(&self) -> bool {
        true
    }

    fn initialize(&mut self, scenes: ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() == GameType::PAL3 {
            state.appraisal_succeeded = false;
            state.global_state_mut().set_adv_input_enabled(false);
            let preview = CoreScene::create();
            self.show_round(&preview, state.asset_mgr(), state.ui.ui().io().display_size);
            scenes.push_scene(preview.clone());
            self.preview = Some(preview);
            self.input_rearm = Some(INPUT_RELEASE_TIME);
            log::info!("PAL3 appraisal started");
        }
    }

    fn update(&mut self, scenes: ComRc<ISceneManager>, ui: &Ui, state: &mut SceState, delta: f32) -> bool {
        if state.asset_mgr().game() != GameType::PAL3 {
            return true;
        }
        if self.exit_pending {
            self.close_preview(&scenes);
            return true;
        }
        let [width, height] = ui.io().display_size;
        if self.advance_pending {
            self.advance_pending = false;
            self.round += 1;
            let preview = self.preview.as_ref().unwrap().clone();
            for name in SAMPLE_NAMES {
                preview.remove_entities_by_name(name);
            }
            self.models.clear();
            if self.round < ITEMS.len() {
                self.show_round(&preview, state.asset_mgr(), [width, height]);
            }
            self.input_rearm = Some(INPUT_RELEASE_TIME);
        }
        let (left, right, start) = {
            let input = state.input();
            (
                input.get_key_state(Key::GamePadWest),
                input.get_key_state(Key::GamePadEast),
                input.get_key_state(Key::GamePadStart),
            )
        };
        // A contact or button must finish before the next set of controls is armed.
        let input_active = ui.is_mouse_down(MouseButton::Left)
            || ui.is_mouse_released(MouseButton::Left)
            || [left, right, start].iter().any(|key| !key.is_up() || key.released());
        let ready = self.arm_input(input_active, delta);

        if self.round == ITEMS.len() {
            let score = self.correct.iter().filter(|&&correct| correct).count();
            let mut done = false;
            ui.window("鉴宝结果")
                .position([width * 0.27, height * 0.30], Condition::Always)
                .size([width * 0.46, height * 0.42], Condition::Always)
                .flags(WindowFlags::NO_MOVE | WindowFlags::NO_RESIZE | WindowFlags::NO_COLLAPSE)
                .build(|| {
                    ui.text(format!("找出 {score} / {} 件赝品", ITEMS.len()));
                    ui.text("辨出的赝品会收入背包。");
                    let _disabled = ui.begin_disabled(!ready);
                    done = ui.button_with_size("返回剧情", [width * 0.32, 45.]);
                });
            if ready && (done || start.pressed()) {
                let assets = state.asset_mgr().stats_data();
                let mut persistent = state.global_state_mut().persistent_state_mut();
                for (index, (_, id, _, _)) in ITEMS.iter().enumerate() {
                    if self.correct[index] && !persistent.inventory().contains(*id) {
                        persistent.grant_world_item(*id as i32, &assets);
                    }
                }
                drop(persistent);
                state.appraisal_succeeded = score == ITEMS.len();
                log::info!("PAL3 appraisal finished: {score}/{}", ITEMS.len());
                self.exit_pending = true;
            }
            return false;
        }

        let (real, _, true_detail, fake_detail) = ITEMS[self.round];
        let stats = state.asset_mgr().stats_data();
        let name = stats.item(real).map_or("待鉴定藏品", |item| item.name.as_str());
        let mut selection = if ready && left.pressed() {
            Some(false)
        } else if ready && right.pressed() {
            Some(true)
        } else {
            None
        };
        ui.window("鉴宝")
            .position([width * 0.08, height * 0.03], Condition::Always)
            .size([width * 0.84, height * 0.17], Condition::Always)
            .flags(WindowFlags::NO_DECORATION)
            .build(|| {
                ui.text(format!("{} / {}   {name}", self.round + 1, ITEMS.len()));
                ui.text("比较两件藏品，找出赝品");
                ui.same_line();
                let _disabled = ui.begin_disabled(!ready);
                if ui.button(if self.inspect_bottom { "看正面" } else { "翻看底部" }) {
                    self.inspect_bottom = !self.inspect_bottom;
                    if let Some(scene) = &self.preview {
                        scene.camera_mut().transform_mut()
                            .set_position(&Vec3::new(0., if self.inspect_bottom { -94. } else { 48. }, 280.))
                            .look_at(&Vec3::new(0., 7., 0.));
                    }
                }
            });
        for right in [false, true] {
            let x = if right { 0.53 } else { 0.08 };
            ui.window(if right { "右侧藏品" } else { "左侧藏品" })
                .position([width * x, height * 0.76], Condition::Always)
                .size([width * 0.39, height * 0.21], Condition::Always)
                .flags(WindowFlags::NO_DECORATION)
                .build(|| {
                    if self.models.is_empty() {
                        ui.text(if right == self.fake_on_right { fake_detail } else { true_detail });
                    }
                    let _disabled = ui.begin_disabled(!ready);
                    let label = if right { "选右侧 ○" } else { "选左侧 □" };
                    if ui.button_with_size(format!("{label}##appraisal{}", self.round), [width * 0.35, 44.]) {
                        selection = Some(right);
                    }
                });
        }
        for entity in &self.models {
            entity.transform().borrow_mut().rotate_axis_angle_local(&Vec3::UP, delta.min(0.1) * 0.45);
        }
        if let Some(right) = selection {
            self.correct[self.round] = right == self.fake_on_right;
            log::info!("PAL3 appraisal submitted round {}", self.round + 1);
            self.advance_pending = true;
        }
        false
    }
}

impl SceCommandAppraisal {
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
            && scenes.scene().is_some_and(|scene| std::ptr::eq(&*scene, &*preview))
        {
            scenes.pop_scene();
        }
        self.models.clear();
    }

    fn show_round(&mut self, scene: &ComRc<IScene>, assets: &AssetManager, [width, height]: [f32; 2]) {
        self.fake_on_right = rand::random();
        self.inspect_bottom = false;
        let aspect = width.max(1.) / height.max(1.);
        {
            // The exhibit is within a few hundred units of the camera.
            let mut camera = Camera::new_with_params(0.5, aspect, 100., 500.);
            camera.set_orthographic(170.);
            camera.transform_mut()
                .set_position(&Vec3::new(0., 48., 280.))
                .look_at(&Vec3::new(0., 7., 0.));
            *scene.camera_mut() = camera;
        }
        let stats = assets.stats_data();
        let (real, fake, _, _) = ITEMS[self.round];
        for (index, name) in SAMPLE_NAMES.iter().enumerate() {
            let right = index == 1;
            let counterfeit = right == self.fake_on_right;
            let item = stats.item(if counterfeit { fake } else { real });
            let result = item.and_then(|item| {
                let stem = item.model.to_ascii_lowercase();
                let texture = if counterfeit { format!("d{stem}") } else { stem.clone() };
                let result = create_menu_preview(
                    &assets.component_factory(), assets.vfs(),
                    &format!("{ROOT}/{stem}.pol"), Some(&format!("{ROOT}/{texture}.tga")),
                );
                result.inspect_err(|err| log::warn!("PAL3 appraisal {stem}: {err:#}")).ok()
            });
            let Some(model) = result else {
                self.models.clear();
                break;
            };
            let root = CoreEntity::create((*name).into(), true);
            if let Some((min, max)) = model.get_component(IStaticMeshComponent::uuid())
                .and_then(|component| component.query_interface::<IStaticMeshComponent>())
                .and_then(|mesh| mesh.inner::<radiance::components::mesh::StaticMeshComponent>().model_bounds())
            {
                let size = Vec3::sub(&max, &min);
                let scale = 65. / size.x.max(size.y).max(size.z).max(1.);
                root.transform().borrow_mut().scale_local(&Vec3::new(scale, scale, scale));
                model.transform().borrow_mut().set_position(
                    &Vec3::scalar_mul(-0.5, &Vec3::add(&min, &max)),
                );
            }
            root.transform().borrow_mut()
                .set_position(&Vec3::new(if right { 37. * aspect } else { -37. * aspect }, 2., 0.));
            root.attach(model);
            self.models.push(root);
        }
        for entity in &self.models {
            scene.add_entity(entity.clone());
        }
    }
}
