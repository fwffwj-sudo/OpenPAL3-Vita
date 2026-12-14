use std::path::PathBuf;

#[cfg(vita)]
pub const VITA_BETA_BUILD: Option<&str> = option_env!("OPENPAL3_VITA_BETA_BUILD");

#[cfg(vita)]
fn vita_data_dir() -> PathBuf {
    if VITA_BETA_BUILD.is_some() {
        PathBuf::from("ux0:/data/yaobow-beta")
    } else {
        PathBuf::from("ux0:/data/yaobow")
    }
}

pub fn save_dir() -> PathBuf {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        dirs::data_dir().unwrap().join("yaobow")
    }

    #[cfg(target_os = "android")]
    {
        PathBuf::from(
            ndk_glue::native_activity()
                .external_data_path()
                .to_str()
                .unwrap(),
        )
        .join("yaobow")
    }

    #[cfg(vita)]
    {
        vita_data_dir()
    }
}

pub fn config_dir() -> PathBuf {
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos",
        target_os = "android"
    ))]
    {
        dirs::config_dir().unwrap().join("yaobow")
    }

    #[cfg(vita)]
    {
        vita_data_dir()
    }
}
