#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use deppilot_integrations::transaction;
use std::{env, path::Path};

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == "--recover-update") {
        return args
            .next()
            .ok_or_else(|| "복구 기록 경로가 필요합니다".to_owned())
            .and_then(|path| transaction::recover(Path::new(&path)));
    }
    gpui_platform::application().run(deppilot_ui::open);
    Ok(())
}
