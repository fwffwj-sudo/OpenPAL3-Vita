mod font;
mod screen;

pub struct Platform {
    pub(crate) pad_pointer: std::rc::Rc<std::cell::RefCell<crate::input::pad_pointer::PadPointer>>,
    quit_requested: std::rc::Rc<std::cell::Cell<bool>>,
}

impl Platform {
    pub fn new() -> Self {
        Self {
            pad_pointer: Default::default(),
            quit_requested: std::rc::Rc::new(std::cell::Cell::new(false)),
        }
    }

    pub fn initialize(&mut self) {
        let stack_free = unsafe {
            vitasdk_sys::psp2::kernel::threadmgr::thread::sceKernelGetThreadStackFreeSize(0)
        };
        if stack_free >= 0 {
            log::info!("vita: main thread has {stack_free} bytes of free stack at startup");
        } else {
            log::warn!("vita: cannot query main thread stack: {stack_free:#x}");
        }
    }

    pub fn run_event_loop<F: FnMut()>(&self, mut update_engine: F) {
        loop {
            if self.quit_requested.get() {
                break;
            }
            update_engine();
        }
    }

    pub fn request_exit(&self) {
        self.quit_requested.set(true);
    }

    pub fn set_title(&self, _: &str) {}

    pub fn dpi_scale(&self) -> f32 {
        1.
    }

    pub fn logical_inner_extent(&self) -> Option<(u32, u32)> {
        // Vita has a fixed framebuffer; SceneScaleMode is not
        // applicable on this backend.
        None
    }

    pub fn show_error_dialog(title: &str, msg: &str) {
        log::error!("panic: {}", msg);

        use std::fmt::Write;

        let Some(mut screen) = screen::DebugScreen::new() else {
            return;
        };
        let _ = screen.write_str(msg);

        std::thread::sleep(std::time::Duration::from_secs(100));
    }
}
