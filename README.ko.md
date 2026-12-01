# Locite

[English](README.md) · **한국어** · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

**내 문서를 검색하고 출처가 달린 답을 확인할 수 있습니다. 사용자의 문서나 이미지 등의 파일은 인터넷으로 나가지 않습니다.**

Locite는 사용자가 고른 폴더를 색인하고, 모든 검색을 기기 안에서 처리합니다. 검색 결과마다 파일, 페이지, 위치, 원문 발췌가 출처로 붙습니다.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/main-search-results-dark.webp">
  <img src="site/assets/screens/main-search-results-light.webp" alt="Locite 메인 창: 검색 결과와 출처가 달린 발췌">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/quick-search-preview-dark.webp">
  <img src="site/assets/screens/quick-search-preview-light.webp" alt="Cmd+Shift+Space로 여는 빠른 검색 패널">
</picture>

## 설치

```sh
brew install --cask skyoo2003/tap/locite
```

[GitHub Releases](https://github.com/skyoo2003/locite/releases)에서 DMG를 직접 내려받아도 됩니다. 릴리스는 서명되어 있지만 아직 공증(notarization)을 받지 않았기 때문에, 내려받은 DMG로 설치한 앱을 처음 열면 macOS가 실행을 막습니다. 이때 **시스템 설정 > 개인정보 보호 및 보안**에서 **그래도 열기**를 누르세요. Homebrew로 설치하면 이 과정이 필요 없습니다.

- 네트워크가 없는 Mac: [docs/offline-install.md](docs/offline-install.md)
- 소스에서 빌드하기, 공식 빌드 검증하기: [docs/building.md](docs/building.md)
- 지원하는 macOS 버전: [SUPPORT.md](SUPPORT.md)

> **상태: 초기 릴리스(0.1.x).** 색인, 하이브리드 검색, 빠른 검색, 에어갭 가드는 지금 동작합니다. 출처를 단 질의응답과 요약은 아직 만들지 않았습니다. Apple Silicon Mac에서만 동작하며, 1.0 계획은 아직 없으며, 어느 릴리스에서든 호환되지 않는 변경이 생길 수 있습니다.

## 기능

- **색인.** 텍스트, Markdown, DOCX, PDF, 이미지(PNG, JPEG)를 색인합니다. 이미지와 스캔한 PDF는 macOS Vision으로 OCR합니다. 파일이 바뀌면 폴더 감시기가 색인을 바로 갱신합니다.
- **하이브리드 검색.** 벡터 검색과 키워드 검색 결과를 RRF로 합치고, 원하면 로컬 크로스 인코더로 순위를 다시 매깁니다. 키워드 분석은 영어, 한국어, 일본어, 중국어를 지원합니다.
- **빠른 검색.** 어디서든 `Cmd+Shift+Space`를 누르면 검색 창이 열립니다. 키보드만으로 파일을 열거나 Finder에서 보거나 인용을 복사할 수 있습니다.
- **검색 연산자.** `"정확한 구절"`, `ext:pdf`, `type:image`, `folder:<이름>`, `after:2025-01`, `before:2026`.
- **백그라운드 색인.** 검색할 때는 색인 작업이 자원을 양보합니다. 배터리로 동작하거나 저전력 모드이거나 Mac의 온도가 높으면 속도를 늦춥니다. 일시 정지하거나 정해진 시간에만 돌게 할 수도 있습니다.
- **오프라인 설치.** 릴리스마다 모델 키트가 함께 나오므로, 인터넷에 한 번도 연결하지 않은 Mac에도 설치해 쓸 수 있습니다.

## 개인정보 보호

- **문서에 관한 어떤 정보도 기기를 떠나지 않습니다.** 문서 내용, 청크, 임베딩, 검색어, 파일 경로를 네트워크로 보내지 않으며, 텔레메트리도 없습니다.
- **네트워크 요청은 두 가지뿐입니다.** `huggingface.co`에서 모델을 내려받는 요청과 `github.com`에서 업데이트를 확인하는 요청이며, 둘 다 사용자가 해당 버튼을 눌렀을 때만 보냅니다. 에어갭 모드는 기본으로 켜져 있고, 그 작업 하나가 진행되는 동안에만 잠시 풀립니다.
- **저장 데이터 암호화.** 색인은 SQLCipher 데이터베이스 하나에 저장하고, 키는 macOS 키체인에 보관합니다. 평문 캐시나 임시 파일은 만들지 않습니다.
- **허용된 경로만 읽기.** 사용자가 등록한 폴더 안의 파일만 읽습니다. `..` 경로나 폴더 밖을 가리키는 심볼릭 링크는 거부합니다.
- **로그 보호.** 로그에는 문서 본문, 검색어, 파일 이름, 키가 남지 않습니다.
- **직접 검증 가능.** 이 저장소가 모든 공식 빌드의 소스 전체입니다. 15분 정도면 [에어갭을 직접 검증](docs/airgap-verification.md)할 수 있습니다.

## 문서

상세 문서는 영어로만 제공합니다.

| 주제 | 문서 |
| --- | --- |
| 모듈 구조, 데이터 흐름, 네트워크 경계 | [docs/architecture.md](docs/architecture.md) |
| 개발 환경, 검사, 풀 리퀘스트 | [CONTRIBUTING.md](CONTRIBUTING.md) |
| 앞으로의 계획 | [docs/roadmap.md](docs/roadmap.md) |
| 릴리스별 변경 사항 | [CHANGELOG.md](CHANGELOG.md) |
| 아키텍처 결정 기록(ADR) | [docs/decisions.md](docs/decisions.md) |
| 검색 품질과 성능 | [eval/README.md](eval/README.md), [docs/benchmarks.md](docs/benchmarks.md) |
| 역할, 의사결정, 릴리스 절차 | [GOVERNANCE.md](GOVERNANCE.md) |
| 취약점 제보 | [SECURITY.md](SECURITY.md) |

## 후원

Locite는 무료입니다. 모든 기능이 누구에게나 똑같이 동작하며, 기능 잠금, 사용량 제한, 업그레이드 안내, 결제 코드가 없습니다. 후원금은 [GitHub Sponsors](https://github.com/sponsors/skyoo2003)와 [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003)로 받아 코드 서명과 유지보수에 씁니다. 후원해도 앱에 추가되는 것은 없습니다. 후원 목표와 분기별 보고는 [docs/funding.md](docs/funding.md)에 있습니다.

### 감사한 분들

아직 후원자가 없습니다.

## 기여

기여를 환영합니다. [CONTRIBUTING.md](CONTRIBUTING.md)부터 읽어 주세요. 모든 변경은 [CLAUDE.md](CLAUDE.md)의 절대 규칙과 [행동 강령](CODE_OF_CONDUCT.md)을 지켜야 합니다. 데이터가 기기 밖으로 나가는 경로를 발견하면 공개 이슈 대신 [SECURITY.md](SECURITY.md)에 적힌 대로 비공개로 제보해 주세요.

## 라이선스

[GPL-3.0-or-later](LICENSE)를 따릅니다. 전체 소스를 같은 라이선스로 함께 배포한다면 상업적 용도를 포함해 Locite를 포크하고 수정하고 재배포할 수 있습니다. 배포하는 포크는 다른 이름과 아이콘을 써야 합니다([TRADEMARK.md](TRADEMARK.md)). 모델 가중치는 프로그램과 별개의 데이터 파일이며, 각 모델의 라이선스는 `models/catalog.json`에 기록되어 있습니다.
