#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    gpui::Application::new().run(deppilot_ui::open);
}
