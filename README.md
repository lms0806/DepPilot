# DepPilot

여러 프로젝트의 의존성, 보안 취약점, 업데이트와 Git 작업을 한곳에서 관리하는 Rust/GPUI 네이티브 데스크톱 애플리케이션입니다.

## 현재 구현

- Rust workspace와 GPUI 앱 진입점
- Node.js(`package.json`) / Rust(`Cargo.toml`) 프로젝트 자동 탐색
- 직접/개발 의존성 파싱과 SemVer 업데이트 분류
- npm Registry / crates.io 최신 버전 조회 클라이언트
- OSV.dev 취약점 조회 클라이언트
- 읽기 전용 Git 상태 확인
- OS별 설정 디렉터리의 원자적 JSON 설정 저장

## 실행

```powershell
cargo run -p deppilot
```

## 사용 순서

1. 왼쪽 `Projects`를 클릭합니다.
2. `+ 폴더 등록`을 눌러 Node.js 또는 Rust 프로젝트 폴더를 선택합니다.
3. 등록된 프로젝트를 클릭해 선택한 뒤 `선택 프로젝트 Scan`을 누릅니다.
4. `Dependencies`에서 현재 설치 버전을 확인합니다.
5. `최신 버전 + OSV 검사`로 Registry 최신 버전과 OSV 취약점을 조회합니다.
6. `Security`에서 발견된 취약점을, `Git`에서 브랜치와 작업 트리 상태를 확인합니다.

등록 프로젝트는 Windows 사용자 설정 디렉터리의 `config.json`에 자동 저장되어 다음 실행 때 복원됩니다.

## 검증

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```
