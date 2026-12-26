use super::{SceCommandUnavailableActivity, shop::DealConfig};
use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandShowChatRest {
    config_file: String,
    enough_money_proc: u32,
    not_enough_money_proc: u32,
    after_rest_proc: u32,
}

impl SceCommand for SceCommandShowChatRest {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        ui: &Ui,
        state: &mut SceState,
        delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() != crate::GameType::PAL3 {
            return true;
        }
        // Until paid lodging is available, speak to the keeper directly.
        // M_ID is the conversation, not one of opcode 119's payment callbacks.
        match state.asset_mgr().shop_config(&self.config_file) {
            Ok(config) => {
                let chat = u32::from(DealConfig::parse(&config).merchant_id);
                let callbacks = [
                    self.enough_money_proc,
                    self.not_enough_money_proc,
                    self.after_rest_proc,
                ];
                if chat != 0
                    && Some(chat) != state.context().current_proc_id()
                    && !callbacks.contains(&chat)
                    && state.context().has_proc(chat)
                {
                    log::info!("PAL3 inn {} conversation {chat}", self.config_file);
                    state.call_proc(chat);
                    return true;
                }
                log::warn!("Invalid PAL3 inn conversation {chat} in {}", self.config_file);
            }
            Err(error) => log::warn!("Cannot read PAL3 inn {}: {error:#}", self.config_file),
        }
        SceCommandUnavailableActivity::Lodging.update(scene_manager, ui, state, delta_sec)
    }
}

impl SceCommandShowChatRest {
    pub fn new(
        config_file: String,
        enough_money_proc: u32,
        not_enough_money_proc: u32,
        after_rest_proc: u32,
    ) -> Self {
        Self {
            config_file,
            enough_money_proc,
            not_enough_money_proc,
            after_rest_proc,
        }
    }
}
