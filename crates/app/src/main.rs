#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    gpui_platform::application().run(deppilot_ui::open);
}
