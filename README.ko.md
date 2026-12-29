<div align="center">
  <img src="docs/images/logo.png" width="112" alt="SlimStudio">
  <h1>SlimStudio</h1>
  <p><b>코드는 AI가 쓰고, 당신은 한번 들여다보면 됩니다.</b></p>
  <p>Git, 실행, 디버깅, 간단한 편집을 작은 앱 하나로. IDE 전체를 열 필요가 없습니다.</p>
  <p><a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <b>한국어</b></p>
</div>

**“코드는 전부 AI가 썼어요. 저는 한번 쓱 봤을 뿐이에요.”**

한번 보더라도 제대로 봐야 합니다. 무엇이 바뀌었는지, 서비스가 제대로 뜨는지, 무엇을 반영할지, 그리고 어느 줄을 누가, 언제, 왜 바꿨는지 말입니다.

그러자고 메모리를 잔뜩 먹는 IDE를 통째로 켤 필요는 없습니다. 그 Git 창과 실행 창, 그리고 가벼운 편집기면 됩니다.

**그래서 SlimStudio입니다.** 커밋 그래프, 줄 단위 blame, 나란히 보는 diff, 3-way 병합, 변경 목록, 대화형 리베이스까지 익숙한 기능에 실행 구성, Java·Node.js·Python·Go·Rust 디버거, 터미널, 검색을 더했습니다. 코드는 AI에게 맡기고, 히스토리는 직접 챙기세요.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-en-dark.png">
  <img src="docs/images/main-en-light.png" alt="SlimStudio 메인 창: 변경 목록, 줄별 주석, 커밋 그래프">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/debug-en-dark.png">
  <img src="docs/images/debug-en-light.png" alt="SlimStudio로 자체 릴리스 스크립트 디버깅: 중단점, 줄 끝의 값, 호출 스택, 변수">
</picture>

## 기능

### Git

- **히스토리 감사**: 브랜치, 작성자, 날짜, 경로, 텍스트로 거를 수 있는 커밋 그래프. 파일, 디렉터리, 선택 영역의 히스토리. Git Blame 주석. 원하는 리비전 시점의 저장소 탐색
- **변경 검토**: 나란히 보기와 통합 보기, 단어 단위 강조. 브랜치, 리비전, 로컬 파일 비교
- **세밀한 커밋**: 변경 목록 또는 스테이징 영역. 선택한 블록과 줄만 커밋. amend, fixup, squash. 커밋 전 검사. GPG 서명
- **히스토리 수정**: 대화형 리베이스, 메시지 수정, squash, drop, cherry-pick, revert, reset, 커밋 취소
- **충돌 해결**: 충돌하지 않는 변경을 자동으로 적용할 수 있는 3-way 병합
- **브랜치와 원격**: 즐겨찾기, 비교, 정리를 지원하는 브랜치 메뉴. worktree와 태그. fetch, pull, push, 여러 저장소를 한 번에 업데이트
- **작업 잠시 치워 두기**: 셸프(Shelf), stash, 패치 내보내기와 가져오기
- **어느 운영체제에서나 편안하게**: Apple 디자인 가이드라인을 따르는 차분한 화면을 Windows, macOS, Linux에서. 밝은 테마와 어두운 테마. 영어와 중국어 간체 화면

### 실행과 디버깅

- **실행 구성**: Java 메인 클래스, JAR, Maven, Gradle, npm, Node.js, Python, Go, Cargo, 셸 명령, 여러 개를 한 번에 시작하는 복합 구성. 자동으로 찾고, `.idea`, `.vscode`, `.claude`에서 가져오거나, `main` 옆 아이콘으로 바로 실행
- **디버거**: Java, Node.js(JavaScript와 TypeScript), Python, Go, Rust 지원. 조건부, 로그, 예외 중단점. 단계별 실행, 호출 스택, 변수, 조사식, 식 계산. npm 스크립트와 자식 프로세스. 실행 중인 프로그램에 연결. Java는 핫스왑도 지원
- **콘솔**: 스택 트레이스에서 소스로 이동, 프레임워크 프레임 접기, 포트 준비 표시, 테스트 결과, 스레드 덤프, 포트를 쓰는 프로세스 확인
- **Maven**: 수명 주기, 프로필, 테스트 건너뛰기, 오프라인 모드, 의존성 트리
- **SDK**: 설치된 JDK, Maven, Gradle, Node.js, Python, Go, Rust를 자동으로 찾고, 프로젝트마다 버전을 선택

### 편집과 찾기

- **가벼운 편집기**: 구문 강조, 접기, 개요, Markdown 미리보기. 파일 작업이 가능한 파일 트리. 로컬 히스토리
- **검색**: 전체 텍스트 검색과 바꾸기, 이름으로 파일 열기
- **코드 이해**: 소스의 타입을 따라가 올바른 정의로 이동하고 멤버를 자동 완성합니다. 더 정확한 결과가 필요하면 Java, TypeScript, Python, Go, Rust 언어 서버를 켤 수 있습니다. 기본값은 꺼짐이며, 필요할 때만 설치하고, 쓰지 않으면 자동으로 멈춥니다
- **터미널과 HTTP 요청**: 내장 터미널. `.http` 파일의 요청을 환경을 바꿔 가며 바로 전송
- **창 배치는 마음대로**: 도구 창을 고정하거나, 자동으로 숨기거나, 띄울 수 있습니다. 찾기, 실행, 터미널, Git, Maven은 별도 창으로 꺼내 다른 화면에 둘 수 있습니다
- **AI 리뷰**: AI에게 맡기기 전에 라운드를 시작하면 그 뒤에 바뀐 내용을 커밋 여부와 관계없이 한눈에 볼 수 있습니다. 줄에 의견을 남겨 한 번에 돌려주세요
- **프로젝트를 그대로 가져오기**: IDEA, PyCharm, GoLand, WebStorm 등에서 열었던 프로젝트를 고르면 SDK, Maven 설정, 실행 구성까지 함께 열립니다
- **어디서든 열기**: 시스템의 “연결 프로그램”, `slimstudio 파일:줄` 명령, `slimstudio://` 링크를 지원합니다. 파일 하나는 작은 창에서 열리고, 한 번 클릭하면 프로젝트 전체로 전환됩니다
- **AI 클라이언트용**: 선택해서 켜는 로컬 MCP 서버. Claude Code 등에서 저장된 구성을 시작하고, 출력을 읽고, 변경을 보고, 리뷰 의견을 받아 가고, 검색할 수 있습니다. 기본값은 꺼짐

## 다운로드

설치 파일은 모두 [최신 릴리스](https://github.com/baymax-teams/slimstudio/releases/latest)에서 받을 수 있습니다.

| 플랫폼 | 파일 | 참고 |
| --- | --- | --- |
| Windows 10 이상(Intel, AMD) | `SlimStudio_0.6.3_windows-x86_64-setup.exe` | 코드 서명이 없어 SmartScreen 경고가 뜰 수 있습니다. **추가 정보 → 실행**을 선택하세요. |
| Windows 11(ARM) | `SlimStudio_0.6.3_windows-aarch64-setup.exe` | 위와 같습니다. |
| macOS 12 이상(Intel) | `SlimStudio_0.6.3_macos-x86_64.dmg` | 서명되었으며 Apple 공증을 받았습니다. SlimStudio를 응용 프로그램 폴더로 끌어다 놓고 열면 됩니다. |
| macOS 12 이상(Apple Silicon) | `SlimStudio_0.6.3_macos-aarch64.dmg` | 위와 같습니다. |
| Linux(Intel, AMD) | `SlimStudio_0.6.3_linux-x86_64.AppImage` | 최신 배포판에서 동작합니다. 실행 권한을 준 뒤 실행하세요. `.deb`와 `.rpm`도 있습니다. |

새 버전 확인과 설치는 앱 안에서 할 수 있습니다(**Help → Check for Updates**). 자동 확인은 설정에서 끌 수 있습니다.

SlimStudio는 컴퓨터에 설치된 Git을 사용합니다. **Git 2.19 이상**이 필요합니다.

## 소스에서 빌드

Node.js(20.19+ / 22.12+), Rust 1.93 이상, 운영체제에 맞는 [Tauri 사전 요구 사항](https://tauri.app/start/prerequisites/)이 필요합니다.

```bash
npm install

# 개발 모드로 실행
npm run app:dev

# 현재 운영체제용 설치 파일
npm run app:build

# 테스트
npm test
cargo test -p slimstudio-core
```

Tauri 2, Rust, React, TypeScript로 만들었습니다.

## 현재 상태

초기 버전(0.6.3)입니다. 모든 변경은 Windows, macOS, Linux(Intel과 ARM)에서 자동으로 테스트합니다. 일상적인 사용은 지금까지 주로 Windows 11(x64)에서 이루어졌습니다. 문제가 있으면 [Issues](https://github.com/baymax-teams/slimstudio/issues)에 알려 주세요.

## 라이선스

[Apache License 2.0](LICENSE). 사용한 서드파티 코드, 아이콘, 글꼴의 출처와 라이선스는 [NOTICE](NOTICE)에 정리되어 있습니다.
