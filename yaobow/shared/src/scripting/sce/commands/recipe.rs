//! PAL3 Specify_Compos (111). The following Let commits a one-time
//! story flag, so block it until a party member has accepted the recipe.
use super::{SceCommandDlg, SceCommandDlgSel};
use crate::openpal3::states::persistent_state::Formula;
use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Clone, Debug)]
pub struct SceCommandRecipe {
    product: u32,
    picker: Option<SceCommandDlgSel>,
    roles: Vec<i32>,
    learned: Option<SceCommandDlg>,
}

impl SceCommandRecipe {
    pub fn new(product: i32) -> Self {
        Self {
            product: product as u32,
            picker: None,
            roles: Vec::new(),
            learned: None,
        }
    }
}

impl SceCommand for SceCommandRecipe {
    fn blocks_script(&self) -> bool {
        true
    }

    fn update(
        &mut self,
        manager: ComRc<ISceneManager>,
        ui: &Ui,
        state: &mut SceState,
        dt: f32,
    ) -> bool {
        if let Some(message) = &mut self.learned {
            return message.update(manager, ui, state, dt);
        }
        if state.asset_mgr().game() != crate::GameType::PAL3 {
            return true;
        }
        let data = state.asset_mgr().stats_data();
        let Some(item) = data.item(self.product) else {
            return true;
        };
        let names = ["景天", "雪见", "龙葵", "紫萱", "长卿"];
        if self.picker.is_none() {
            let saved = state.global_state().persistent_state();
            if saved.formulas.contains_key(&self.product) {
                return true;
            }
            self.roles = saved
                .party()
                .members()
                .filter(|&id| saved.can_learn_formula(id))
                .collect();
            if self.roles.is_empty() || data.formula(self.product).is_none() {
                log::warn!("PAL3 unavailable recipe {} or empty party", self.product);
                return true;
            }
            drop(saved);
            state.global_state_mut().set_adv_input_enabled(false);
            state.clear_dialog_avatar();
            let mut options: Vec<_> = self
                .roles
                .iter()
                .map(|&learner| {
                    let chance = Formula { learner, practice: 0 }.next_percent(self.product);
                    format!("{}学炼{}（首次{}%）", names[learner as usize], item.name, chance)
                })
                .collect();
            options.reverse();
            self.picker = Some(SceCommandDlgSel::new(options));
        }
        let Some(index) = self.picker.as_mut().unwrap().choose(ui, state) else {
            return false;
        };
        let role = self.roles[index];
        if state
            .global_state_mut()
            .persistent_state_mut()
            .learn_formula(self.product, role)
        {
            log::info!("PAL3 recipe learned product={} role={role}", self.product);
            self.learned = Some(SceCommandDlg::new(format!(
                "{}学会了{}的炼制方法。",
                names[role as usize], item.name
            )));
            false
        } else {
            true
        }
    }
}
