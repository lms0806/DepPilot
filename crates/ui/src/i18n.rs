use deppilot_core::redaction::redact;
use std::cmp::Reverse;
use std::sync::atomic::{AtomicBool, Ordering};

static KOREAN: AtomicBool = AtomicBool::new(false);

/// Translate only application-generated prefixes, keeping advisory prose intact.
pub(super) fn advisory_summary(value: Option<&str>) -> String {
    let Some(value) = value else {
        return text("설명 없음");
    };
    if KOREAN.load(Ordering::Relaxed) {
        return value.to_owned();
    }
    if let Some(rest) = value.strip_prefix("cargo audit 경고 ") {
        return format!("cargo audit warning {rest}");
    }
    if let Some(rest) = value.strip_prefix("영향 범위: ") {
        return format!("Affected versions: {rest}");
    }
    value.to_owned()
}

pub(super) fn status(value: &str) -> String {
    diagnostic(translated_status(value))
}

/// Diagnostic output is masked independently of the selected UI language.
pub(super) fn diagnostic(value: impl AsRef<str>) -> String {
    redact(value.as_ref())
}

fn translated_status(value: &str) -> String {
    if KOREAN.load(Ordering::Relaxed) {
        return value.to_owned();
    }
    english_status(value)
}

fn english_status(value: &str) -> String {
    if value == "폴더 탐색 진행 중..." {
        return "Discovering projects...".into();
    }
    if value == "Git 작업 진행 중..." {
        return "Git operation in progress...".into();
    }
    if let Some(error) = value.strip_prefix("Commit 완료 · Git 새로고침 실패: ") {
        return format!("Commit complete · Git refresh failed: {error}");
    }
    if let Some(error) = value.strip_prefix("Git 작업 실패: ") {
        return format!("Git operation failed: {error}");
    }
    for (source, target) in STATUS_TEMPLATES {
        let parts = source.split("{}").collect::<Vec<_>>();
        let Some(first) = parts.first() else {
            continue;
        };
        let Some(mut rest) = value.strip_prefix(first) else {
            continue;
        };
        let mut captures = Vec::new();
        let mut valid = true;
        for part in parts.iter().skip(1) {
            if part.is_empty() {
                captures.push(rest);
                rest = "";
            } else if let Some((capture, tail)) = rest.split_once(part) {
                captures.push(capture);
                rest = tail;
            } else {
                valid = false;
                break;
            }
        }
        if valid && rest.is_empty() {
            let mut result = target.to_string();
            for capture in captures {
                result = result.replacen("{}", capture, 1);
            }
            return result;
        }
    }
    text(value)
}

const STATUS_TEMPLATES: &[(&str, &str)] = &[
    ("버전·OSV 검사 진행 중: {}", "Version & OSV scan: {}"),
    ("npm audit 실행 중: {}", "Running npm audit: {}"),
    ("cargo audit 실행 중: {}", "Running cargo audit: {}"),
    ("업데이트 진행 중: {}", "Updating projects: {}"),
    ("Git 새로고침 중: {}", "Refreshing Git: {}"),
    ("Git diff 조회 중: {}", "Loading Git diff: {}"),
    ("Git unstage 중: {}", "Unstaging: {}"),
    ("Git stage 중: {}", "Staging: {}"),
    ("Git 전체 stage 중: {}", "Staging all changes: {}"),
    ("Git 전체 unstage 중: {}", "Unstaging all changes: {}"),
    ("Git 되돌리기 중: {}", "Discarding changes: {}"),
    ("변경 사항 되돌리기 완료: {}", "Changes discarded: {}"),
    ("Git 커밋 중: {}", "Committing: {}"),
    (
        "의존성 Scan 시작: 프로젝트 {}개",
        "Starting dependency scan: {} projects",
    ),
    (
        "의존성 Scan 진행 중: {}/{} · {}",
        "Scanning dependencies: {}/{} · {}",
    ),
    (
        "확인 완료: 취약점 {}개, 요청 실패 {}건",
        "Check complete: {} vulnerabilities, {} failed requests",
    ),
    (
        "프로젝트 {}개에서 의존성 {}개를 찾았습니다",
        "Scanned {} projects; found {} dependencies",
    ),
    (
        "의존성 {}개 · 분석 오류 {}건",
        "{} dependencies · {} scan errors",
    ),
    ("프로젝트 {}개를 등록했습니다", "Registered {} projects"),
    (
        "프로젝트 {}개를 모두 선택했습니다",
        "Selected all {} projects",
    ),
    (
        "프로젝트 {}개 등록을 삭제했습니다 (폴더는 유지됨)",
        "Removed {} registrations (folders kept)",
    ),
    (
        "프로젝트 {}개 업데이트 시작...",
        "Starting updates for {} projects...",
    ),
    ("업데이트 중: {}", "Updating: {}"),
    ("검증 실행 중: {} · {}", "Validating: {} · {}"),
    (
        "선택한 프로젝트 {}개의 검증을 실행 중...",
        "Validating {} selected projects...",
    ),
    (
        "프로젝트 검증 완료: 성공 {}개, 실패 {}개",
        "Validation complete: {} passed, {} failed",
    ),
    (
        "업데이트·검증 완료: 성공 {}개, 실패 {}개",
        "Update and validation complete: {} passed, {} failed",
    ),
    (
        "업데이트·검증 완료: 성공 {}개, 실패 {}개 · 중단 요청됨",
        "Update and validation complete: {} passed, {} failed · stop requested",
    ),
    (
        "업데이트한 프로젝트 재분석 오류 {}건",
        "{} errors rescanning the updated project",
    ),
    (
        "자동 검사 간격을 {}로 설정했습니다",
        "Automatic check interval set to {}",
    ),
    ("설정 로드 실패: {}", "Failed to load settings: {}"),
    ("설정 저장 실패: {}", "Failed to save settings: {}"),
    ("선택 상태 저장 실패: {}", "Failed to save selection: {}"),
    ("Commit 완료: {}", "Commit complete: {}"),
    ("Commit 실패: {}", "Commit failed: {}"),
    ("diff 조회 실패: {}", "Failed to load diff: {}"),
];

#[cfg(test)]
#[path = "../tests/unit/i18n_tests.rs"]
mod tests;

pub(super) fn set_korean(value: bool) {
    KOREAN.store(value, Ordering::Relaxed);
}

pub(super) fn text(value: impl AsRef<str>) -> String {
    let value = value.as_ref();
    if KOREAN.load(Ordering::Relaxed) {
        return match value {
            "Settings" => "설정",
            "Security" => "보안",
            "Git Diff" => "Git 변경 사항",
            "Dashboard" => "개요",
            _ => value,
        }
        .to_owned();
    }
    let mut translated = value.to_owned();
    let mut entries = TRANSLATIONS.iter().collect::<Vec<_>>();
    entries.sort_by_key(|(ko, _)| Reverse(ko.len()));
    for (ko, en) in entries {
        translated = translated.replace(ko, en);
    }
    translated
}

const TRANSLATIONS: &[(&str, &str)] = &[
    ("전체 Stage 완료", "All changes staged"),
    ("전체 Unstage 완료", "All changes unstaged"),
    (
        "이 파일의 변경 사항을 되돌릴까요?",
        "Discard changes to this file?",
    ),
    (
        "새 파일이 삭제됩니다. 이 작업은 취소할 수 없습니다.",
        "The untracked file will be deleted. This cannot be undone.",
    ),
    (
        "스테이징하지 않은 변경 사항이 삭제됩니다. 스테이징된 내용은 유지됩니다. 이 작업은 취소할 수 없습니다.",
        "Unstaged changes will be discarded. Staged content will be kept. This cannot be undone.",
    ),
    ("되돌리기", "Discard"),
    ("취소", "Cancel"),
    ("SSH 원격 프로젝트", "SSH remote projects"),
    (
        "원격 하위 프로젝트를 탐색하는 중...",
        "Discovering remote subprojects...",
    ),
    ("원격 프로젝트 등록 완료", "Remote projects registered"),
    ("세션 연결", "Connect session"),
    ("상위 폴더", "Parent folder"),
    ("이동", "Go"),
    ("현재 폴더 등록", "Add current folder"),
    ("연결 해제", "Disconnect"),
    (
        "세션에 연결하면 서버의 폴더와 파일이 표시됩니다",
        "Connect a session to browse the server's folders and files",
    ),
    ("SSH 폴더를 불러오는 중...", "Loading SSH folder..."),
    (
        "서버 폴더를 선택한 뒤 현재 폴더 등록을 누르세요",
        "Browse to a folder and select Add current folder",
    ),
    (
        "프로젝트 탭에 원격 폴더를 등록했습니다. 선택 후 Scan을 실행하세요.",
        "Remote folder added to Projects. Select it and run Scan.",
    ),
    ("세션", "Sessions"),
    ("전체 선택 / 해제", "Select / deselect all"),
    (
        "SSH 세션을 등록하고 선택하세요. 로컬 프로젝트와 별도로 관리됩니다.",
        "Register and select SSH sessions. They are managed separately from local projects.",
    ),
    ("세션 이름", "Session name"),
    ("호스트", "Host"),
    ("포트 (기본 22)", "Port (default: 22)"),
    ("사용자 이름", "Username"),
    ("개인키 파일", "Private key file"),
    ("파일 선택", "Browse"),
    (
        "세션 이름과 사용자 이름을 입력하고, 호스트에는 서버 주소만 입력하세요",
        "Enter a session name and username, and use only the server address in Host.",
    ),
    ("SSH 원격 프로젝트", "SSH remote projects"),
    ("SSH 프로젝트 등록", "Add SSH project"),
    (
        "SSH 키 인증과 known_hosts 등록, 서버의 SFTP 지원이 필요합니다. Python 설치는 필요하지 않습니다. 비밀번호는 저장하지 않습니다.",
        "Requires SSH key authentication, a known host, and SFTP support on the server. Python is not required. Passwords are not stored.",
    ),
    (
        "이미 등록된 SSH 프로젝트입니다",
        "This SSH project is already registered",
    ),
    (
        "SSH 프로젝트를 등록했습니다. Scan을 실행하면 서버의 manifest와 lock 파일을 읽습니다.",
        "SSH project registered. Scan to read remote manifests and lockfiles.",
    ),
    ("커밋 준비", "Prepare commit"),
    (
        "개 파일이 커밋에 포함됩니다",
        "files included in this commit",
    ),
    ("개 변경 파일", "changed files"),
    (
        "파일의 +로 커밋에 포함하고, −로 제외하세요. 메시지를 입력한 뒤 커밋합니다.",
        "Use + to stage and − to unstage files. Enter a message, then commit.",
    ),
    (
        "변경사항을 확인하고 커밋할 파일을 선택하세요",
        "Review changes and choose which files to commit",
    ),
    ("변경 파일이 없습니다", "No unstaged changes"),
    (
        "+를 눌러 커밋할 파일을 추가하세요",
        "Use + to stage files for your commit",
    ),
    (
        "U 새 파일 · M 수정 · A 추가 · D 삭제 · R 이름 변경",
        "U Untracked · M Modified · A Added · D Deleted · R Renamed",
    ),
    (
        "Git 작업은 선택 프로젝트가 속한 저장소 전체에 적용됩니다. 위 목록에서 작업 대상을 변경할 수 있습니다.",
        "Git operations apply to the entire repository containing this project. Switch targets using the list above.",
    ),
    (
        "스캔된 프로젝트 · 작업 대상을 선택하세요",
        "Scanned projects · select a Git target",
    ),
    (
        "프로젝트 탭에서 먼저 스캔하세요",
        "Scan projects in Projects first",
    ),
    ("현재 작업 프로젝트", "Active project"),
    ("선택된 프로젝트가 없습니다", "No project selected"),
    (
        "Git 작업은 선택 프로젝트가 속한 저장소 전체에 적용됩니다. 작업 대상을 바꾸려면 프로젝트 탭에서 선택하세요.",
        "Git operations apply to the entire repository containing this project. Select a different project in Projects to change the target.",
    ),
    ("업데이트 목표", "Update target"),
    ("PATCH만", "PATCH only"),
    ("MINOR까지", "Up to MINOR"),
    ("지정 버전", "Specific version"),
    ("취약점 수정 버전", "Security fix"),
    ("목표 버전 (예: 1.2.3)", "Target version (e.g. 1.2.3)"),
    (
        "선택한 모든 패키지에 같은 지정 버전을 적용합니다",
        "Apply the same specific version to all selected packages",
    ),
    (
        "최신 버전은 기존 ^·~·고정 버전 표기를 유지합니다",
        "Latest keeps the existing ^, ~ or exact requirement style",
    ),
    (
        "현재 MAJOR·MINOR 내 가장 높은 안정 버전으로 고정합니다",
        "Pin the highest stable version within the current MAJOR and MINOR",
    ),
    (
        "현재 MAJOR 내 가장 높은 안정 버전으로 고정합니다 (0.x도 MAJOR 기준)",
        "Pin the highest stable version within the current MAJOR (including 0.x)",
    ),
    (
        "현재보다 높은 공개 버전을 입력하세요. 시험판도 지정할 수 있으며 해당 버전으로 고정합니다",
        "Enter a published version higher than the current version. Explicit prereleases are allowed. The version will be pinned",
    ),
    (
        "공개된 안정 수정 후보 중 OSV 재검사에서 취약점이 없는 최소 버전으로 고정합니다",
        "Pin the lowest published stable fix candidate with no vulnerabilities reported by an OSV recheck",
    ),
    (
        "업데이트 목표 버전 확인 중...",
        "Resolving update targets...",
    ),
    (
        "목표 버전을 확인하고 업데이트 실행을 승인하세요",
        "Review target versions and approve the update",
    ),
    (
        "목표 버전이 변경되었습니다. 다시 업데이트 계획을 확인하세요",
        "The target version changed. Preview the update plan again",
    ),
    (" (고정)", " (pinned)"),
    ("시작 시 보안 검사", "Check updates and security on startup"),
    (
        "앱 시작 시 선택한 프로젝트를 스캔한 뒤 최신 버전과 OSV 검사를 실행합니다.",
        "Check latest versions and OSV after scanning the selected projects when the app starts.",
    ),
    (
        "꺼두면 시작 시 프로젝트 스캔만 실행합니다. 주기적 자동 검사와는 별도 설정입니다.",
        "When disabled, startup only scans projects. This setting is independent of scheduled checks.",
    ),
    (
        "최신 버전 조회 완료 · 보안 검사 진행 중...",
        "Latest versions loaded · security checks in progress...",
    ),
    ("최신 버전 조회 진행 중", "Checking latest versions"),
    ("OSV 검사 진행 중", "Checking OSV vulnerabilities"),
    (
        "이 버전을 사용하는 라이브러리",
        "Libraries using this version",
    ),
    ("의존 경로를 불러오는 중...", "Loading dependency paths..."),
    ("경로 조회 실패", "Failed to load dependency paths"),
    ("프로젝트 전체", "Entire project"),
    ("최신 버전 조회", "Latest version lookup"),
    ("OSV 취약점 조회", "OSV vulnerability lookup"),
    ("audit 응답 형식 오류", "Invalid audit response"),
    ("audit 결과 파싱 실패", "Failed to parse audit results"),
    ("audit 명령 실패", "Audit command failed"),
    ("선택한", "Selected"),
    (
        "패키지를 프로젝트별로 업데이트하고 검증합니다. 실패·취소 시 manifest와 lock 파일을 복원합니다. 빌드 산출물과 스크립트 부수 효과는 복원하지 않습니다.",
        "packages will be updated and validated per project. Manifest and lock files are restored on failure or cancellation. Build outputs and script side effects are not restored.",
    ),
    (
        "라이브러리를 확인된 최신 버전으로 변경합니다. 실행 승인이 필요합니다.",
        "libraries will be updated to the checked latest versions. Confirmation is required.",
    ),
    ("개가 발견되었습니다.", " found."),
    ("초", " sec"),
    ("개", ""),
    ("건", ""),
    ("다음 작업", "Next steps"),
    ("프로젝트 현황", "Project overview"),
    ("보안 현황", "Security overview"),
    ("등록 프로젝트", "Registered projects"),
    ("확인한 의존성", "Scanned dependencies"),
    ("발견된 취약점", "Detected vulnerabilities"),
    ("업데이트 가능", "Updates available"),
    ("검사 진행 중", "Checking"),
    ("검사 완료", "Check complete"),
    ("일부 검사 미완료", "Some checks incomplete"),
    ("검사 전", "Not checked"),
    ("아직 검사하지 않음", "Never checked"),
    ("마지막 검사", "Last checked"),
    (
        "Projects에서 하나 이상의 프로젝트를 선택하세요.",
        "Select one or more projects in Projects.",
    ),
    (
        "선택한 프로젝트의 Scan을 실행하세요.",
        "Scan the selected projects.",
    ),
    (
        "최신 버전 및 보안 검사 완료",
        "Update and security checks complete",
    ),
    ("의존성 Scan 완료", "Dependency scan complete"),
    (
        "개를 찾았습니다. Dependencies에서 최신 버전 + OSV 검사를 실행하세요.",
        " found. Run Check updates & security in Libraries.",
    ),
    ("프로젝트를 먼저 선택하세요", "Select projects first"),
    ("커밋 메시지를 입력하세요", "Enter a commit message"),
    (
        "Git 변경 파일 조회에 실패했습니다",
        "Failed to load Git changes",
    ),
    ("선택 없음", "Nothing selected"),
    (
        "프로젝트를 선택하고 Scan하세요.",
        "Select and scan a project.",
    ),
    ("Unstage 완료", "Unstage complete"),
    ("Stage 완료", "Stage complete"),
    ("업데이트 트랜잭션", "Update transaction"),
    ("업데이트 및 검증", "Update and validation"),
    (
        "프로젝트별 버전 확인 및 업데이트",
        "Check and update versions per project",
    ),
    (
        "작업 완료 또는 중단 처리 후 프로젝트 등록·삭제·선택·Scan을 변경할 수 있습니다.",
        "Wait for the task to finish or stop before changing or scanning projects.",
    ),
    (
        "일부 폴더를 읽지 못했습니다. 접근 권한과 경로를 확인한 뒤 폴더를 다시 등록하세요.",
        "Some folders could not be read. Check paths and permissions, then register them again.",
    ),
    ("알 수 없음", "Unknown"),
    ("먼저 의존성을 스캔하세요", "Scan dependencies first"),
    (
        "최신 버전과 취약점을 확인 중...",
        "Checking latest versions and vulnerabilities...",
    ),
    ("먼저 프로젝트를 선택하세요", "Select projects first"),
    (
        "업데이트할 라이브러리를 먼저 선택하세요",
        "Select libraries to update first",
    ),
    (
        "선택한 프로젝트를 찾을 수 없습니다",
        "The selected project could not be found",
    ),
    (
        "검증할 프로젝트를 먼저 선택하세요",
        "Select projects to validate first",
    ),
    ("프로젝트 검증을 중단했습니다", "Project validation stopped"),
    (
        "현재 검증 프로세스에 중단을 요청했습니다",
        "Stop requested for the current validation process",
    ),
    (
        "업데이트한 프로젝트의 의존성만 다시 읽었습니다",
        "Reloaded dependencies for the updated project",
    ),
    (
        "모든 프로젝트 선택을 해제했습니다",
        "Deselected all projects",
    ),
    ("등록된 프로젝트가 없습니다", "No registered projects"),
    (
        "삭제할 프로젝트를 먼저 선택하세요",
        "Select projects to remove first",
    ),
    (
        "자동 검사 대기: 선택한 활성 프로젝트가 없습니다",
        "Automatic checks paused: no selected enabled projects",
    ),
    (
        "자동 검사 완료: 확인할 의존성이 없습니다",
        "Automatic check complete: no dependencies to check",
    ),
    (
        "예약된 최신 버전 + OSV 검사를 시작합니다",
        "Starting scheduled update and OSV checks",
    ),
    ("자동 검사를 껐습니다", "Automatic checks disabled"),
    ("준비됨", "Ready"),
    (
        "왼쪽 목록에서 취약점을 선택하세요. 영향 범위, 수정 버전과 보안 권고를 여기서 확인할 수 있습니다.",
        "Select a vulnerability on the left to view affected versions, fixes and the advisory.",
    ),
    (
        "검사가 완료되었으며 발견된 취약점이 없습니다.",
        "Check complete. No vulnerabilities found.",
    ),
    (
        "성공한 검사에서는 취약점이 없지만, 확인하지 못한 항목이 있습니다.",
        "No vulnerabilities in completed checks. Some checks could not be completed.",
    ),
    (
        "Dependencies에서 최신 버전 + OSV 검사를 실행하세요.",
        "Run Check updates & security in Libraries.",
    ),
    (
        "추가 설명이 제공되지 않았습니다.",
        "No additional description provided.",
    ),
    (
        "수정 버전 정보가 제공되지 않았습니다. 보안 권고를 확인하세요.",
        "No fix version provided. Check the advisory.",
    ),
    (
        "제공된 영향 범위 정보 없음",
        "No affected version information provided",
    ),
    ("커밋 메시지 입력", "Enter a commit message"),
    ("표시할 diff가 없습니다.", "No diff to display."),
    ("파일을 선택하세요", "Select a file"),
    ("관련 식별자", "Related identifiers"),
    ("영향받는 버전", "Affected versions"),
    ("수정 버전", "Fixed versions"),
    ("별칭 없음", "No aliases"),
    ("최신 버전", "Latest version"),
    ("현재 버전", "Current version"),
    ("전체 선택", "Select all"),
    ("설정을 저장했습니다", "Settings saved"),
    ("작업 진행 중", "Working"),
    ("확인 완료", "Check complete"),
    ("요청 실패", "Request failures"),
    ("등록", "Registered"),
    ("선택", "Selected"),
    ("전체", "Total"),
    ("성공", "Passed"),
    ("실패", "Failed"),
    ("명령", "Commands"),
    ("취약점", "Vulnerabilities"),
    ("의존성", "Dependencies"),
    ("분", " min"),
    (
        "검사 주기와 프로젝트 탐색 방식을 설정하세요. 변경사항은 자동 저장됩니다.",
        "Manage scanning and project discovery. Changes are saved automatically.",
    ),
    (
        "라이브러리 최신 버전과 OSV 취약점을 주기적으로 확인합니다.",
        "Periodically check for library updates and OSV vulnerabilities.",
    ),
    (
        "선택한 활성 프로젝트만 다시 스캔합니다. 자동 검사를 꺼도 Dependencies에서 수동으로 검사할 수 있습니다.",
        "Rescan only selected enabled projects. Manual checks remain available in Libraries.",
    ),
    (
        "다른 드라이브나 마운트된 파일시스템으로 넘어가는 탐색을 제한합니다.",
        "Prevent discovery from crossing into other drives or mounted filesystems.",
    ),
    (
        "다음 폴더 등록부터 적용됩니다. 이미 등록한 프로젝트는 유지됩니다.",
        "Applies to future folder registrations. Existing projects are kept.",
    ),
    (
        "폴더를 등록할 때 하위 프로젝트를 찾는 범위를 설정합니다.",
        "Choose how subprojects are discovered when registering folders.",
    ),
    (
        "검사 간격 · 선택하면 자동 검사가 켜집니다",
        "Check interval · selecting an interval enables automatic checks",
    ),
    (
        "같은 파일시스템 안에서만 탐색",
        "Stay on the same filesystem",
    ),
    ("프로젝트 폴더 탐색", "Project discovery"),
    ("모든 프로젝트 선택", "Select all projects"),
    ("전체 선택 해제", "Deselect all"),
    ("선택 프로젝트 Scan", "Scan selected projects"),
    ("선택 프로젝트 검증", "Validate selected projects"),
    ("선택 항목 업데이트", "Update selected"),
    ("최신 버전 + OSV 검사", "Check updates & security"),
    ("업데이트 실행 승인", "Confirm update"),
    ("선택 등록 삭제", "Remove selected"),
    ("+ 폴더 등록", "+ Add folders"),
    ("최신 버전 숨기기", "Hide up-to-date"),
    ("검증 실행 중...", "Validating..."),
    ("작업 진행중...", "Working..."),
    ("처리 중...", "Working..."),
    ("검증 중단", "Stop validation"),
    ("검증 결과", "Validation results"),
    ("새로고침", "Refresh"),
    ("닫기", "Close"),
    ("상세 설명", "Description"),
    ("취약점 상세", "Vulnerability details"),
    ("취약점 결과", "Vulnerabilities"),
    ("보안 권고 원문 보기 ↗", "Open security advisory ↗"),
    ("아직 불러온 라이브러리가 없습니다", "No libraries loaded"),
    (
        "프로젝트 탭에서 항목을 선택한 뒤 ‘선택 프로젝트 Scan’을 실행하세요.",
        "Select projects and run Scan selected projects.",
    ),
    ("자동 검사 꺼짐", "Automatic checks disabled"),
    ("마다 검사 중", " check interval"),
    ("자동 검사", "Automatic checks"),
    ("켜짐", "On"),
    ("꺼짐", "Off"),
    ("선택됨", "Selected"),
    ("상세 보기 →", "View details →"),
    ("설명 없음", "No description"),
    ("공지 링크 없음", "No advisory link"),
    ("확인 전", "Not checked"),
    ("lock 없음", "No locked version"),
    ("개요", "Overview"),
    ("라이브러리", "Libraries"),
    ("프로젝트", "Projects"),
    ("보안", "Security"),
    ("설정", "Settings"),
    ("검사 실패", "Check failures"),
    ("생략된 검사", "Skipped checks"),
    (
        "설치 버전을 확인할 수 없어 OSV 검사를 생략했습니다",
        "OSV check skipped because the installed version is unknown",
    ),
    (
        "패키지 관리자를 확인할 수 없어 audit를 생략했습니다",
        "Audit skipped because the package manager is unknown",
    ),
    ("업데이트 실패", "Update failed"),
    ("크레이트", "Crate"),
];
