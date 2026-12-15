//! Foreground workflow state and GPUI task orchestration.
//! Rendering and input entities remain owned by the view.
use super::*;
use std::mem::take;

impl DepPilotView {
    pub(super) fn check_network(&mut self, cx: &mut Context<Self>) {
        let audit_projects = self
            .selected_projects
            .iter()
            .filter_map(|index| self.config.projects.get(*index).cloned())
            .collect();
        self.check_network_for(audit_projects, cx);
    }

    pub(super) fn check_network_for(
        &mut self,
        audit_projects: Vec<RegisteredProject>,
        cx: &mut Context<Self>,
    ) {
        if self.work.operation.is_busy() {
            return;
        }
        if self.dependencies.is_empty() {
            self.status = "먼저 의존성을 스캔하세요".into();
            return;
        }
        if !self.start_operation(OperationKind::SecurityScan) {
            return;
        }
        // Invalidate the old deadline and count a full interval from this check's start.
        self.restart_auto_check(cx);
        self.security_checked = false;
        self.status = "최신 버전과 취약점을 확인 중...".into();
        self.request_failures.clear();
        self.scan_checks.clear();
        let rows = self.dependencies.clone();
        let (progress_tx, progress_rx) = mpsc::channel();
        self.track_task_progress(progress_rx, cx);
        let task = cx.background_executor().spawn(async move {
            SecurityScanService::latest_versions(rows, |label| {
                let _ = progress_tx.send(label.replace("버전·OSV 검사", "최신 버전 조회"));
            })
        });
        cx.spawn(async move |view, cx| {
            let latest = task.await;
            let _ = view.update(cx, |this, cx| {
                this.dependency_list_dirty = true;
                this.dependencies = latest.dependencies.clone();
                this.request_failures = latest.failures.clone();
                this.status = i18n::text("최신 버전 조회 완료 · 보안 검사 진행 중...");
                cx.notify();
            });
            let (security_tx, security_rx) = mpsc::channel();
            let _ = view.update(cx, |this, cx| this.track_task_progress(security_rx, cx));
            let task = cx.background_executor().spawn(async move {
                SecurityScanService::security_only(latest.dependencies, audit_projects, |label| {
                    let _ = security_tx.send(label.replace("버전·OSV 검사", "OSV 검사"));
                })
            });
            let mut result = task.await;
            result.failures.extend(latest.failures);
            result.checks.extend(latest.checks);
            let _ = view.update(cx, |this, cx| {
                this.dependency_list_dirty = true;
                this.dependencies = result.dependencies;
                this.vulnerabilities = result.findings;
                this.request_failures = result.failures;
                this.scan_checks = result.checks;
                this.security_checked = true;
                this.work.operation.finish();
                this.config.settings.last_scan_unix_seconds = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|duration| duration.as_secs());
                let save_error = this.config.save(&this.config_path).err();
                this.status = format!(
                    "확인 완료: 취약점 {}개, 요청 실패 {}건",
                    this.vulnerabilities.len(),
                    this.request_failures.len()
                );
                if let Some(error) = save_error {
                    this.status
                        .push_str(&format!(" · 마지막 검사 시각 저장 실패: {error}"));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn execute_upgrade(&mut self, cx: &mut Context<Self>) {
        if self.work.operation.is_busy() {
            return;
        }
        if !self.work.operation.awaiting_confirmation() {
            return;
        }
        if self.target_version_input.read(cx).text().trim() != self.work.prepared_exact_version {
            self.work.operation.dismiss_confirmation();
            self.status = i18n::text("목표 버전이 변경되었습니다. 다시 업데이트 계획을 확인하세요");
            return;
        }
        let mut plans = Vec::new();
        for plan in take(&mut self.work.prepared_upgrade_plans) {
            match UpdatePlanner::prepare(plan.index, plan.project, plan.updates) {
                Ok(plan) => plans.push(plan),
                Err(error) => {
                    self.work.operation.dismiss_confirmation();
                    self.status = error;
                    return;
                }
            }
        }
        if plans.is_empty() {
            self.work.operation.dismiss_confirmation();
            return;
        }
        if !self.start_operation(OperationKind::Update) {
            return;
        }
        self.work.operation.dismiss_confirmation();
        self.status = format!("프로젝트 {}개 업데이트 시작...", plans.len());
        let Some(cancel) = self.work.operation.cancel_token() else {
            return;
        };
        self.work.operation.set_progress(
            self.work.operation.id(),
            ValidationProgress {
                project_name: "업데이트 트랜잭션".into(),
                command_label: "업데이트 및 검증".into(),
            },
        );
        cx.spawn(async move |view, cx| {
            let mut succeeded = Vec::new();
            let mut errors = Vec::new();
            let mut validation_results = Vec::new();
            let total = plans.len();
            for (position, plan) in plans.into_iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let project = plan.project.clone();
                let name = project.name.clone();
                let _ = view.update(cx, |this, cx| {
                    this.status = format!(
                        "업데이트 진행 중: {}/{} · {name}",
                        position.saturating_add(1),
                        total
                    );
                    cx.notify();
                });
                let command_cancel = Arc::clone(&cancel);
                let (progress_tx, progress_rx) = mpsc::channel();
                let _ = view.update(cx, |this, cx| {
                    this.track_validation_progress(name.clone(), progress_rx, cx);
                });
                let task = cx.background_executor().spawn(async move {
                    let validation_result =
                        UpdateExecutor::execute(&plan, &command_cancel, |label| {
                            let _ = progress_tx.send(label.to_owned());
                        });
                    let (rows, errors) = scan::project_dependencies(0, &plan.project);
                    (validation_result, rows, errors)
                });
                let (validation_result, rows, scan_errors) = task.await;
                let result = validation_result.error.clone();
                validation_results.push(validation_result);
                let _ = view.update(cx, |this, cx| {
                    this.apply_updated_project_scan(&project, rows, &scan_errors);
                    cx.notify();
                });
                match result {
                    None => succeeded.push(project),
                    Some(error) => errors.push(format!("{name}: {error}")),
                }
            }
            let _ = view.update(cx, |this, cx| {
                this.work.operation.finish();
                this.work.upgrade_errors = errors;
                if this.close_after_update {
                    this.close_after_update = false;
                    let rollback_failed = this.work.upgrade_errors.iter().any(|error| {
                        !error.contains("manifest/lock 파일을 업데이트 전 상태로 복원했습니다")
                            && !error.contains("Remote manifests and lockfiles restored")
                    });
                    if !rollback_failed {
                        cx.quit();
                    }
                }
                this.work.validation_results = validation_results;
                this.status = format!(
                    "업데이트·검증 완료: 성공 {}개, 실패 {}개{}",
                    succeeded.len(),
                    this.work.upgrade_errors.len(),
                    if cancel.load(Ordering::Relaxed) {
                        " · 중단 요청됨"
                    } else {
                        ""
                    }
                );
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn track_task_progress(&self, receiver: Receiver<String>, cx: &mut Context<Self>) {
        let operation_id = self.work.operation.id();
        cx.spawn(async move |view, cx| {
            loop {
                let mut latest = None;
                loop {
                    match receiver.try_recv() {
                        Ok(label) => latest = Some(label),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                if let Some(label) = latest
                    && view
                        .update(cx, |this, cx| {
                            if this.work.operation.is_current(operation_id) {
                                this.status = label;
                                cx.notify();
                            }
                        })
                        .is_err()
                {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
    }

    pub(super) fn start_operation(&mut self, kind: OperationKind) -> bool {
        self.work.start(kind)
    }

    pub(super) fn restart_auto_check(&mut self, cx: &mut Context<Self>) {
        self.work.auto_check_generation = self.work.auto_check_generation.wrapping_add(1);
        if !self.config.settings.auto_scan {
            return;
        }
        let generation = self.work.auto_check_generation;
        let interval = Duration::from_secs(self.config.settings.scan_interval_seconds.max(1));
        let timer = cx.background_executor().timer(interval);
        cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |this, cx| {
                if this.work.auto_check_generation != generation || !this.config.settings.auto_scan
                {
                    return;
                }
                if !this.work.operation.is_busy() {
                    this.run_auto_check(cx);
                }
                this.restart_auto_check(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn run_auto_check(&mut self, cx: &mut Context<Self>) {
        if self.work.operation.is_busy() {
            return;
        }
        let indices = self
            .config
            .projects
            .iter()
            .enumerate()
            .filter_map(|(index, project)| {
                (project.enabled && self.selected_projects.contains(&index)).then_some(index)
            })
            .collect::<Vec<_>>();
        if indices.is_empty() {
            self.status = "자동 검사 대기: 선택한 활성 프로젝트가 없습니다".into();
            return;
        }
        self.start_dependency_scan_for(indices, true, cx);
    }

    pub(super) fn set_auto_check_interval(&mut self, seconds: u64, cx: &mut Context<Self>) {
        self.config.settings.auto_scan = true;
        self.config.settings.scan_interval_seconds = seconds;
        self.config.settings.scan_interval_minutes = seconds / 60;
        self.save();
        self.status = format!(
            "자동 검사 간격을 {}로 설정했습니다",
            interval_label(seconds)
        );
        self.restart_auto_check(cx);
    }

    pub(super) fn disable_auto_check(&mut self, cx: &mut Context<Self>) {
        self.config.settings.auto_scan = false;
        self.save();
        self.status = "자동 검사를 껐습니다".into();
        self.restart_auto_check(cx);
    }
}
