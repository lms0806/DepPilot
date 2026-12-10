use super::*;

impl DepPilotView {
    fn startup_check_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let enabled = self.config.settings.check_on_startup;
        settings_card("시작 시 보안 검사", "앱 시작 시 선택한 프로젝트를 스캔한 뒤 최신 버전과 OSV 검사를 실행합니다.")
            .child(div().flex().items_center().justify_between().gap_3()
                .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text("꺼두면 시작 시 프로젝트 스캔만 실행합니다. 주기적 자동 검사와는 별도 설정입니다.")))
                .child(Self::button(if enabled { "켜짐" } else { "꺼짐" })
                    .bg(rgb(if enabled { 0x2563eb } else { 0x334155 }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.config.settings.check_on_startup = !this.config.settings.check_on_startup;
                        this.save();
                        cx.notify();
                    }))))
    }
    pub(super) fn settings(&self, cx: &mut Context<Self>) -> gpui::Div {
        let enabled = self.config.settings.auto_scan;
        let same_file_system = self.config.settings.same_file_system;
        let selected_interval = self.config.settings.scan_interval_seconds;
        let mut language_options = div().flex().gap_2();
        for (language, label) in [(Language::English, "English"), (Language::Korean, "한국어")] {
            let selected = self.config.settings.language == language;
            language_options = language_options.child(
                Self::button(label)
                    .bg(rgb(if selected { 0x2563eb } else { 0x0f172a }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.config.settings.language = language;
                        i18n::set_korean(language == Language::Korean);
                        this.save();
                        cx.notify();
                    })),
            );
        }
        let mut intervals = div().flex().flex_wrap().gap_2();
        for (seconds, label) in [
            (600_u64, "10분"),
            (1_200, "20분"),
            (1_800, "30분"),
            (2_400, "40분"),
            (3_000, "50분"),
            (3_600, "60분"),
        ] {
            let selected = enabled && selected_interval == seconds;
            intervals = intervals.child(
                div()
                    .id(("auto-check-interval", seconds))
                    .px_4()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if selected { 0x3b82f6 } else { 0x334155 }))
                    .bg(rgb(if selected { 0x1e3a5f } else { 0x0f172a }))
                    .text_color(rgb(if selected { 0xbfdbfe } else { 0xcbd5e1 }))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x334155)))
                    .child(i18n::text(format!(
                        "{} {label}",
                        if selected { "●" } else { "○" }
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_auto_check_interval(seconds, cx);
                        cx.notify();
                    })),
            );
        }
        let automatic = settings_card("자동 검사", "라이브러리 최신 버전과 OSV 취약점을 주기적으로 확인합니다.")
            .child(div().flex().flex_wrap().items_center().justify_between().gap_3()
                .child(div().text_color(rgb(if enabled { 0x86efac } else { 0x94a3b8 })).child(
                    i18n::text(if enabled { format!("● {}마다 검사 중", interval_label(selected_interval)) } else { "○ 자동 검사 꺼짐".into() })))
                .child(div().id("toggle-auto-check").px_4().py_2().rounded_md()
                    .bg(rgb(if enabled { 0x2563eb } else { 0x334155 })).cursor_pointer()
                    .hover(|style| style.bg(rgb(0x1d4ed8)))
                    .child(i18n::text(if enabled { "켜짐  ●" } else { "꺼짐  ○" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if enabled { this.disable_auto_check(cx); }
                        else { this.set_auto_check_interval(selected_interval.max(600), cx); }
                        cx.notify();
                    }))))
            .child(div().text_sm().text_color(rgb(0xcbd5e1)).child(i18n::text("검사 간격 · 선택하면 자동 검사가 켜집니다")))
            .child(intervals)
            .child(settings_hint("활성화된 모든 등록 프로젝트를 다시 스캔합니다. 자동 검사를 꺼도 Dependencies에서 수동으로 검사할 수 있습니다."));
        let discovery = settings_card(
            "프로젝트 폴더 탐색",
            "폴더를 등록할 때 하위 프로젝트를 찾는 범위를 설정합니다.",
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(i18n::text("같은 파일시스템 안에서만 탐색"))
                        .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text(
                            "다른 드라이브나 마운트된 파일시스템으로 넘어가는 탐색을 제한합니다.",
                        ))),
                )
                .child(
                    div()
                        .id("same-file-system")
                        .px_4()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(if same_file_system { 0x2563eb } else { 0x334155 }))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(0x1d4ed8)))
                        .child(i18n::text(if same_file_system {
                            "켜짐  ●"
                        } else {
                            "꺼짐  ○"
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.config.settings.same_file_system =
                                !this.config.settings.same_file_system;
                            this.save();
                            cx.notify();
                        })),
                ),
        )
        .child(settings_hint(
            "다음 폴더 등록부터 적용됩니다. 이미 등록한 프로젝트는 유지됩니다.",
        ));
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_2xl().child("Settings"))
                    .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text(
                        "검사 주기와 프로젝트 탐색 방식을 설정하세요. 변경사항은 자동 저장됩니다.",
                    ))),
            )
            .child(settings_card("Language / 언어", "English / 한국어").child(language_options))
            .child(self.startup_check_card(cx))
            .child(automatic)
            .child(discovery)
    }
}

fn settings_card(title: &'static str, description: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_4()
        .p_5()
        .rounded_lg()
        .bg(rgb(0x1e293b))
        .border_1()
        .border_color(rgb(0x334155))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xl().child(i18n::text(title)))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x94a3b8))
                        .child(i18n::text(description)),
                ),
        )
}

fn settings_hint(text: &'static str) -> gpui::Div {
    div()
        .p_3()
        .rounded_md()
        .bg(rgb(0x0f172a))
        .text_sm()
        .text_color(rgb(0x94a3b8))
        .child(i18n::text(text))
}
