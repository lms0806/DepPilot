use super::*;
use deppilot_services::ssh;
use deppilot_storage::config::SshProject;

impl DepPilotView {
    fn browse_ssh(&mut self, source: SshProject, path: Option<String>, cx: &mut Context<Self>) {
        if !self.start_operation(OperationKind::FolderDiscovery) {
            return;
        }
        self.status = i18n::text("SSH 폴더를 불러오는 중...");
        let connection = source.clone();
        let task = cx
            .background_executor()
            .spawn(async move { ssh::list_directory(&connection, path.as_deref()) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.work.operation.finish();
                match result {
                    Ok(listing) => {
                        this.ssh_path_input
                            .update(cx, |input, cx| input.set_text(listing.path.clone(), cx));
                        if !this.config.ssh_sessions.iter().any(|saved| {
                            saved.session_name == source.session_name
                                && saved.host == source.host
                                && saved.port == source.port
                                && saved.username == source.username
                        }) {
                            this.config.ssh_sessions.push(source.clone());
                            this.save();
                        }
                        this.ssh_connected = Some(source);
                        this.ssh_browser = Some(listing);
                        this.page = Page::Projects;
                        this.status = i18n::text("서버 폴더를 선택한 뒤 현재 폴더 등록을 누르세요");
                    }
                    Err(error) => this.status = error,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn ssh_folder_browser(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (Some(source), Some(listing)) = (&self.ssh_connected, &self.ssh_browser) else {
            return div().child(i18n::text(
                "세션에 연결하면 서버의 폴더와 파일이 표시됩니다",
            ));
        };
        let mut folders = div().flex().flex_col().gap_1();
        for (index, name) in listing.directories.iter().enumerate() {
            let path = format!("{}/{}", listing.path.trim_end_matches('/'), name);
            let source = source.clone();
            folders = folders.child(
                div()
                    .id(("ssh-directory", index))
                    .p_2()
                    .rounded_md()
                    .when(!self.work.operation.is_busy(), |control| {
                        control.cursor_pointer()
                    })
                    .when(self.work.operation.is_busy(), |control| {
                        control.cursor_default()
                    })
                    .when(!self.work.operation.is_busy(), |control| {
                        control.hover(|style| style.bg(rgb(0x334155)))
                    })
                    .child(format!("▸ {name}/"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.browse_ssh(source.clone(), Some(path.clone()), cx)
                    })),
            );
        }
        let parent = listing
            .path
            .rsplit_once('/')
            .map(|(path, _)| if path.is_empty() { "/" } else { path })
            .unwrap_or("/")
            .to_owned();
        let parent_source = source.clone();
        div()
            .p_4()
            .rounded_md()
            .bg(rgb(0x172033))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .child(format!("{} · {}", source.session_name, listing.path)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Self::button_enabled("상위 폴더", !self.work.operation.is_busy()).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.browse_ssh(parent_source.clone(), Some(parent.clone()), cx)
                            }),
                        ),
                    )
                    .child(div().flex_1().min_w_0().child(self.ssh_path_input.clone()))
                    .child(
                        Self::button_enabled("이동", !self.work.operation.is_busy()).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(source) = &this.ssh_connected {
                                    let path =
                                        this.ssh_path_input.read(cx).text().trim().to_owned();
                                    if !path.starts_with('/') {
                                        this.status =
                                            "Enter an absolute remote folder path.".into();
                                        cx.notify();
                                        return;
                                    }
                                    this.browse_ssh(source.clone(), Some(path), cx);
                                }
                            }),
                        ),
                    )
                    .child(
                        Self::button_enabled("현재 폴더 등록", !self.work.operation.is_busy())
                            .on_click(cx.listener(|this, _, _, cx| this.register_ssh_folder(cx))),
                    ),
            )
            .child(
                div()
                    .id("ssh-folder-scroll-guard")
                    .min_h_0()
                    .flex_shrink_0()
                    .on_scroll(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "ssh-folder-entries-{}-{}-{}-{}",
                                source.host, source.port, source.username, listing.path
                            )))
                            .max_h(px(360.))
                            .min_h_0()
                            .flex_shrink_0()
                            .overflow_y_scroll()
                            .child(folders)
                            .children(listing.files.iter().map(|file| {
                                div()
                                    .p_2()
                                    .text_sm()
                                    .text_color(rgb(0x94a3b8))
                                    .child(file.clone())
                            })),
                    ),
            )
            .child(
                Self::button_enabled("연결 해제", !self.work.operation.is_busy()).on_click(
                    cx.listener(|this, _, _, cx| {
                        if this.work.operation.is_busy() {
                            return;
                        }
                        this.ssh_connected = None;
                        this.ssh_browser = None;
                        cx.notify();
                    }),
                ),
            )
    }

    fn register_ssh_folder(&mut self, cx: &mut Context<Self>) {
        if self.work.operation.is_busy() {
            return;
        }
        let (Some(mut source), Some(listing)) = (self.ssh_connected.clone(), &self.ssh_browser)
        else {
            return;
        };
        source.path = listing.path.clone();
        if !self.start_operation(OperationKind::FolderDiscovery) {
            return;
        }
        source.root_group = Some(format!(
            "{}@{}:{}:{}",
            source.username, source.host, source.port, source.path
        ));
        self.status = i18n::text("원격 하위 프로젝트를 탐색하는 중...");
        let discovery = source.clone();
        let task = cx
            .background_executor()
            .spawn(async move { ssh::discover_projects(&discovery) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.work.operation.finish();
                match result {
                    Ok(paths) => {
                        let root_label = format!(
                            "{}:{}",
                            source.session_name,
                            source
                                .path
                                .rsplit('/')
                                .next()
                                .filter(|name| !name.is_empty())
                                .unwrap_or("/")
                        );
                        let mut added = 0_usize;
                        for path in paths {
                            if this.config.projects.iter().any(|project| {
                                project.ssh.as_ref().is_some_and(|saved| {
                                    saved.host == source.host
                                        && saved.port == source.port
                                        && saved.username == source.username
                                        && saved.path == path
                                })
                            }) {
                                continue;
                            }
                            let mut remote = source.clone();
                            remote.path = path.clone();
                            this.dependency_list_dirty = true;
                            this.config.projects.push(RegisteredProject {
                                ssh: Some(remote),
                                id: new_project_id(),
                                name: path
                                    .rsplit('/')
                                    .next()
                                    .filter(|name| !name.is_empty())
                                    .unwrap_or("/")
                                    .to_owned(),
                                path: PathBuf::from(path),
                                enabled: true,
                                detected_from: Some(root_label.clone()),
                            });
                            added = added.saturating_add(1);
                        }
                        this.save();
                        this.status =
                            format!("{}: {}", i18n::text("원격 프로젝트 등록 완료"), added);
                    }
                    Err(error) => this.status = error,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn sessions(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_2xl().child(i18n::text("세션")))
            .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text(
                "SSH 세션을 등록하고 선택하세요. 로컬 프로젝트와 별도로 관리됩니다.",
            )))
            .child(self.ssh_project_form(cx))
            .children(
                self.config
                    .ssh_sessions
                    .iter()
                    .enumerate()
                    .map(|(index, source)| {
                        let source = source.clone();
                        div()
                            .id(("ssh-saved-session", index))
                            .p_3()
                            .rounded_md()
                            .bg(rgb(0x1e293b))
                            .when(!self.work.operation.is_busy(), |control| {
                                control.cursor_pointer()
                            })
                            .when(self.work.operation.is_busy(), |control| {
                                control.cursor_default()
                            })
                            .child(format!(
                                "{} · {}@{}:{}",
                                source.session_name, source.username, source.host, source.port
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.browse_ssh(source.clone(), None, cx)
                            }))
                    }),
            )
    }
    pub(super) fn ssh_project_form(&self, cx: &mut Context<Self>) -> gpui::Div {
        div().p_4().rounded_md().bg(rgb(0x172033)).flex().flex_col().gap_3()
            .child(div().child(i18n::text("SSH 원격 프로젝트")))
            .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text("SSH 키 인증과 known_hosts 등록, 서버의 SFTP 지원이 필요합니다. Python 설치는 필요하지 않습니다. 비밀번호는 저장하지 않습니다.")))
            .child(div().text_sm().child(i18n::text("세션 이름")))
            .child(self.ssh_name_input.clone())
            .child(div().text_sm().child(i18n::text("호스트")))
            .child(self.ssh_host_input.clone())
            .child(div().text_sm().child(i18n::text("포트 (기본 22)")))
            .child(self.ssh_port_input.clone())
            .child(div().text_sm().child(i18n::text("사용자 이름")))
            .child(self.ssh_user_input.clone())
            .child(div().text_sm().child(i18n::text("개인키 파일")))
            .child(div().flex().gap_2().child(div().flex_1().min_w_0().child(self.ssh_key_input.clone()))
                .child(Self::button("파일 선택").on_click(cx.listener(|_, _, _, cx| {
                    let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Select SSH private key".into()) });
                    cx.spawn(async move |view, cx| {
                        if let Ok(Ok(Some(paths))) = receiver.await
                            && let Some(path) = paths.first() {
                                let _ = view.update(cx, |this, cx| this.ssh_key_input.update(cx, |input, cx| input.set_text(path.to_string_lossy().into_owned(), cx)));
                        }
                    }).detach();
                }))))
            .child(Self::button_enabled("세션 연결", !self.work.operation.is_busy()).on_click(cx.listener(|this, _, _, cx| {
                if this.work.operation.is_busy() { return; }
                let port_text = this.ssh_port_input.read(cx).text().trim();
                let port = if port_text.is_empty() { Ok(22) } else { port_text.parse::<u16>() };
                let Ok(port) = port else { this.status = "SSH port must be between 1 and 65535.".into(); cx.notify(); return; };
                let source = SshProject { root_group: None, session_name: this.ssh_name_input.read(cx).text().trim().to_owned(),
                    port,
                    username: this.ssh_user_input.read(cx).text().trim().to_owned(),
                    private_key: Some(PathBuf::from(this.ssh_key_input.read(cx).text().trim())),
                    host: this.ssh_host_input.read(cx).text().trim().to_owned(),
                    path: "/".into(),
                };
                if source.session_name.is_empty() || source.username.is_empty() || source.host.contains('@') {
                    this.status = i18n::text("세션 이름과 사용자 이름을 입력하고, 호스트에는 서버 주소만 입력하세요"); cx.notify(); return;
                }
                if let Err(error) = ssh::validate(&source) { this.status = error; cx.notify(); return; }
                this.browse_ssh(source, None, cx);
            })))
    }
}
