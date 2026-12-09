use super::*;

impl DepPilotView {
    pub(super) fn settings(&self, cx: &mut Context<Self>) -> gpui::Div {
        let selected_interval = self.config.settings.scan_interval_seconds;
        let auto_scan_enabled = self.config.settings.auto_scan;
        let interval_button = |seconds: u64, label: &'static str| {
            div()
                .id(("auto-check-interval", seconds as usize))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if auto_scan_enabled && selected_interval == seconds {
                    rgb(0x1d4ed8)
                } else {
                    rgb(0x1e293b)
                })
                .hover(|style| style.bg(rgb(0x334155)))
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_auto_check_interval(seconds, cx);
                    cx.notify();
                }))
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_2xl().child("Settings"))
            .child(
                Self::button(if self.config.settings.same_file_system {
                    "폴더 탐색: 다른 파일시스템으로 이동 제한 켜짐"
                } else {
                    "폴더 탐색: 다른 파일시스템으로 이동 제한 꺼짐"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.config.settings.same_file_system = !this.config.settings.same_file_system;
                    this.save();
                    cx.notify();
                })),
            )
            .child("다음 폴더 등록부터 적용됩니다. 켜면 다른 파일시스템의 하위 폴더를 탐색하지 않습니다. 기존 등록은 유지됩니다.")
            .child(format!(
                "최신 버전 + OSV 자동 검사: {}",
                if self.config.settings.auto_scan {
                    "켜짐"
                } else {
                    "꺼짐"
                }
            ))
            .child(format!(
                "현재 검사 간격: {}",
                if auto_scan_enabled {
                    interval_label(selected_interval)
                } else {
                    "사용 안 함".into()
                }
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .id("disable-auto-check")
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(if auto_scan_enabled {
                                rgb(0x1e293b)
                            } else {
                                rgb(0x1d4ed8)
                            })
                            .hover(|style| style.bg(rgb(0x334155)))
                            .cursor_pointer()
                            .child("X")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.disable_auto_check(cx);
                                cx.notify();
                            })),
                    )
                    .child(interval_button(600, "10분"))
                    .child(interval_button(1_200, "20분"))
                    .child(interval_button(1_800, "30분"))
                    .child(interval_button(2_400, "40분"))
                    .child(interval_button(3_000, "50분"))
                    .child(interval_button(3_600, "60분")),
            )
            .child("검사 시 활성화된 모든 등록 프로젝트를 다시 Scan합니다.")
            .child("프로젝트 목록은 등록 시 자동 저장됩니다.")
    }
}
