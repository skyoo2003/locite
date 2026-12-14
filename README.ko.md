# Locite

[English](README.md) · **한국어** · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

**내 문서에서 찾고, 출처까지 바로 확인하세요. 문서도 이미지도 Mac 밖으로 나가지 않습니다.**

Locite는 내가 고른 폴더의 문서를 색인하고 Mac 안에서만 검색합니다. 결과에는 늘 출처가 붙습니다. 어느 파일 몇 쪽, 어느 위치에서 나온 문장인지 원문 그대로 보여 줍니다.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.webp">
  <img src="docs/images/hero-light.webp" alt="Locite: 메인 창과 빠른 검색 패널이 이 Mac 안에서 출처가 달린 발췌를 찾는 모습">
</picture>

## 설치

```sh
brew install --cask skyoo2003/tap/locite
```

[GitHub Releases](https://github.com/skyoo2003/locite/releases)에서 DMG를 직접 받아도 됩니다. 릴리스에 서명은 했지만 아직 공증(notarization)을 받지 못해서, DMG로 설치한 앱을 처음 열면 macOS가 막습니다. **시스템 설정 > 개인정보 보호 및 보안**에서 **그래도 열기**를 누르면 됩니다. Homebrew로 설치했다면 이 단계는 건너뛰세요.

- 인터넷이 없는 Mac에 설치하기: [docs/offline-install.md](docs/offline-install.md)
- 소스로 빌드하기, 공식 빌드 검증하기: [docs/building.md](docs/building.md)
- 지원하는 macOS 버전: [SUPPORT.md](SUPPORT.md)

> **지금은 초기 릴리스(0.1.x)입니다.** Apple Silicon Mac 전용입니다. 1.0 계획은 아직 없어서 어느 릴리스에서든 호환되지 않는 변경이 생길 수 있습니다.

## 기능

- **색인**: 텍스트, Markdown, DOCX, PDF, 이미지(PNG, JPEG)를 읽습니다. 이미지나 스캔한 PDF는 macOS Vision으로 글자를 인식합니다. 파일이 바뀌면 색인도 바로 따라 바뀝니다.
- **하이브리드 검색**: 의미 검색(벡터)과 키워드 검색 결과를 질의에 맞는 비중으로 합칩니다. 로컬 크로스 인코더를 설치하면 순위를 한 번 더 다듬습니다. 키워드는 한국어, 영어, 일본어, 중국어를 각 언어에 맞게 나눠 찾습니다.
- **빠른 검색**: 어느 앱에서든 `Cmd+Shift+Space`를 누르면 검색 창이 뜹니다. 파일 열기, Finder에서 보기, 인용 복사까지 키보드로 끝납니다.
- **질문**: 빠른 검색에서 Tab을 누르고 질문을 입력한 뒤 Return을 누릅니다. 설정 > 모델에서 설치한 로컬 모델이 문서를 근거로 답하고, 모든 문장에 근거가 된 구절을 인용으로 붙입니다. 출처 없는 문장은 보여 주지 않습니다. 문서에 답이 없으면 없다고 말합니다. 라이브러리 창의 **질문** 탭에서 묻는 기능은 아직 없습니다.
- **비교와 변경 사항**: 한 질문에 대해 문서 2~5개가 각각 뭐라고 하는지 나란히 봅니다. 열마다 인용 구절과 요약이 붙고, 서로 어긋날 수 있는 부분을 표시합니다. 지난 7일이나 30일, 또는 표시해 둔 시점 이후에 추가, 변경, 이름 변경, 삭제된 문서도 볼 수 있습니다.
- **원문 보기**: 결과를 열면 라이브러리 창에서 인용한 페이지가 열리고 해당 구절이 강조됩니다. 2단 페이지와 표도 순서대로 읽습니다. 상세 창에는 관련 문서와 관련된 이유가 나옵니다.
- **안전한 복사와 공유**: 인용을 복사하기 전에 이메일, 전화번호, 카드 번호, 키 같은 개인정보를 찾아 가립니다. 인용 구절은 Markdown 파일 하나로 내보냅니다. 기본 설정에서는 개인정보를 가리고 파일 이름을 넣지 않습니다.
- **검색 연산자**: `"정확한 구절"`, `ext:pdf`, `type:image`, `folder:<이름>`, `after:2025-01`, `before:2026`, `changed:7d`. 입력한 연산자는 고칠 수 있는 필터 칩이 됩니다.
- **백그라운드 색인**: 검색하는 동안에는 색인을 잠시 미룹니다. 배터리로 쓰거나 저전력 모드이거나 Mac이 뜨거우면 천천히 돌립니다. 멈춰 두거나 정해 둔 시간에만 돌게 할 수도 있습니다.
- **오프라인 설치**: 릴리스마다 모델 키트를 함께 올립니다. 인터넷에 연결한 적 없는 Mac에서도 그대로 설치해 쓰면 됩니다.

## 개인정보

- **문서는 Mac 밖으로 나가지 않습니다.** 문서 내용, 청크, 임베딩, 검색어, 파일 경로 무엇도 네트워크로 보내지 않습니다. 텔레메트리도 없습니다.
- **인터넷에 연결하는 경우는 두 가지뿐입니다.** `huggingface.co`에서 모델을 받을 때와 `github.com`에서 업데이트를 확인할 때입니다. 둘 다 버튼을 눌러야만 연결합니다. 에어갭 모드는 기본으로 켜져 있고, 그 작업이 끝날 때까지만 잠깐 풀립니다.
- **색인은 암호화해서 저장합니다.** SQLCipher 데이터베이스 하나에 저장하고, 키는 macOS 키체인에 둡니다. 암호화하지 않은 캐시나 임시 파일은 만들지 않습니다.
- **등록한 폴더만 읽습니다.** 상위 폴더(`..`)로 빠져나가는 경로나 폴더 밖을 가리키는 심볼릭 링크는 따라가지 않습니다.
- **로그에도 남기지 않습니다.** 문서 본문, 검색어, 파일 이름, 키는 로그에 기록하지 않습니다.
- **직접 확인해 보세요.** 공식 빌드는 모두 이 저장소의 코드로만 만듭니다. [에어갭 검증 절차](docs/airgap-verification.md)를 따라 하면 15분 정도 걸립니다.

## 문서

자세한 문서는 영어로만 있습니다.

| 주제 | 문서 |
| --- | --- |
| 모듈 구조, 데이터 흐름, 네트워크 경계 | [docs/architecture.md](docs/architecture.md) |
| 개발 환경, 검사, 풀 리퀘스트 | [CONTRIBUTING.md](CONTRIBUTING.md) |
| 앞으로의 계획 | [docs/roadmap.md](docs/roadmap.md) |
| 릴리스별 변경 사항 | [CHANGELOG.md](CHANGELOG.md) |
| 아키텍처 결정 기록(ADR) | [docs/decisions.md](docs/decisions.md) |
| 검색 품질과 성능 | [evals/README.md](evals/README.md), [docs/benchmarks.md](docs/benchmarks.md) |
| 역할, 의사결정, 릴리스 절차 | [GOVERNANCE.md](GOVERNANCE.md) |
| 취약점 제보 | [SECURITY.md](SECURITY.md) |

## 후원

Locite는 무료 오픈 소스입니다. 쓰면서 도움이 되었다면 [GitHub Sponsors](https://github.com/sponsors/skyoo2003)나 [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003)로 후원해 주세요. 후원금은 프로젝트 유지보수에 쓰입니다. 보내 주신 마음에 감사드립니다. 후원하든 하지 않든 모든 기능은 누구에게나 똑같습니다.

### 고마운 분들

동의해 주신 후원자만, 원하시는 이름이나 계정으로 이곳에 적습니다. 빼 달라고 하시면 언제든 지웁니다.

아직 후원자가 없습니다.

## 기여

기여는 언제나 환영합니다. 먼저 [CONTRIBUTING.md](CONTRIBUTING.md)를 읽어 주세요. 모든 변경은 [CLAUDE.md](CLAUDE.md)의 절대 규칙과 [행동 강령](CODE_OF_CONDUCT.md)을 지켜야 합니다. 데이터가 Mac 밖으로 새는 경로를 찾았다면 공개 이슈로 올리지 말고 [SECURITY.md](SECURITY.md)의 안내대로 비공개로 알려 주세요.

## 라이선스

[GPL-3.0-or-later](LICENSE)입니다. 전체 소스를 같은 라이선스로 공개하기만 하면 상업적 용도를 포함해 자유롭게 포크하고 고치고 다시 배포해도 됩니다. 다만 포크를 배포할 때는 이름과 아이콘을 바꿔야 합니다([TRADEMARK.md](TRADEMARK.md)). 모델 가중치는 프로그램과 별개의 데이터 파일이고, 모델별 라이선스는 `models/catalog.json`에 적어 두었습니다.
