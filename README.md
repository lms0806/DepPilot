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

## 코드 구조

`deppilot-ui`는 화면 렌더링, 사용자 선택, 백그라운드 작업 시작과 결과 반영을 담당합니다.
업데이트·보안 검사·검증·의존성 분석 로직은 GPUI에 의존하지 않는 `deppilot-services`에 있습니다.

- `UpdatePlanner`: 선택한 의존성의 실행 계획과 기존 변경 보호 대상 결정
- `UpdateExecutor`: 업데이트·검증을 하나의 파일 트랜잭션으로 실행
- `SecurityScanService`: Registry/OSV/audit 결과 수집, 오류 유지, 중복 제거와 정렬
- `ValidationRunner`: 명령 탐지·실행·취소·실패 시 중단 정책 및 진행 이벤트 전달
- `scan`: Node/Cargo 의존성 분석과 프로젝트 식별 정보 구성

서비스 테스트는 모의 backend와 실행 함수를 주입하여 외부 API 호출·패키지 설치 없이 실행합니다.
`cargo test -p deppilot-services --locked`로 UI를 빌드하지 않고 실행할 수 있습니다.

## 검증

선택 항목 업데이트는 프로젝트별로 manifest/lock 파일을 백업한 뒤 업데이트와 검증을 실행합니다.
Cargo는 check/test/clippy, Node는 존재하는 build/test/lint 스크립트를 실행하며,
명령 실패·검증 취소·검증 명령 부재 시 해당 프로젝트의 파일을 복원합니다.
다른 프로젝트의 성공한 업데이트는 유지합니다. 빌드 산출물, node_modules, 스크립트의
외부 부수 효과와 앱 강제 종료는 복원 대상이 아닙니다. 업데이트 명령 실행 중 중단 요청은
명령이 종료된 뒤 처리됩니다. 검증 결과는 Projects에서 확인할 수 있습니다.

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```
