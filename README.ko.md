<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="96" height="96" alt="">

# Locite

**내 문서에 물어보세요. 답변은 로컬에서, 출처는 문장마다.**

의미나 키워드로 검색할 수도 있습니다. 문서는 Mac 밖으로 나가지 않습니다.

[![CI](https://github.com/skyoo2003/locite/actions/workflows/ci.yml/badge.svg)](https://github.com/skyoo2003/locite/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/skyoo2003/locite)](https://github.com/skyoo2003/locite/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[웹사이트](https://skyoo2003.github.io/locite/ko/) · [설치](#설치) · [기능](#기능) · [개인정보](#개인정보) · [문서](#문서) · [기여](#기여)

[English](README.md) · **한국어** · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.webp">
  <img src="docs/images/hero-light.webp" alt="Locite: 메인 창과 빠른 검색 패널이 이 Mac 안에서 출처가 달린 발췌를 찾는 모습">
</picture>

## 왜 Locite인가

- **모든 일이 Mac 안에서 끝납니다.** 색인, 검색, 답변 모두 로컬 모델로 처리합니다. 문서 내용, 검색어, 파일 경로 무엇도 네트워크로 보내지 않고, 텔레메트리도 없습니다.
- **모든 답에 출처가 붙습니다.** 검색 결과와 답변의 문장마다 파일, 페이지, 구절을 인용합니다. 출처 없는 문장은 보여 주지 않습니다.
- **누구에게나 무료입니다.** GPL로 공개한 오픈 소스입니다. 유료 플랜도, 잠긴 기능도 없습니다.

## 설치

Locite는 Apple Silicon Mac에서 돌아갑니다([SUPPORT.md](SUPPORT.md)). [Homebrew](https://brew.sh)로 설치하세요.

```sh
brew install --cask skyoo2003/tap/locite
```

다른 방법으로 설치할 수도 있습니다.

| 방법 | 시작하는 곳 |
| --- | --- |
| DMG | [GitHub Releases](https://github.com/skyoo2003/locite/releases)에서 내려받기 |
| 인터넷 없이 | DMG와 모델 키트로 [오프라인 설치](docs/offline-install.md) |
| 소스 | [직접 빌드](docs/building.md) |

> [!NOTE]
> 릴리스에 서명은 했지만 아직 공증(notarization)을 받지 못해서, DMG로 설치한 앱을 처음 열면 macOS가 막습니다. **시스템 설정 > 개인정보 보호 및 보안**에서 **그래도 열기**를 누르세요. Homebrew로 설치하면 이 단계가 필요 없습니다.

초기 릴리스(0.1.x)라서 어느 릴리스에서든 호환되지 않는 변경이 생길 수 있습니다.

### 처음 시작하기

1. **폴더를 고릅니다.** Locite는 추가한 폴더만 읽고, 파일이 바뀌면 색인에 반영합니다.
2. **모델을 추가합니다.** 검색 모델을 한 번 내려받거나 [모델 키트](docs/offline-install.md)에서 가져옵니다. 질문 기능을 쓰려면 답변 모델이 하나 더 필요하며, 이 모델은 선택 사항입니다.
3. **어느 앱에서든 검색합니다.** `Cmd+Shift+Space`를 누르고 찾을 내용을 입력하거나, Tab을 눌러 질문합니다.

## 기능

### 검색과 질문

- **검색**: 텍스트, Markdown, DOCX, PDF, 이미지 파일을 찾습니다. 스캔한 문서도 macOS Vision이나 직접 고른 Qwen3-VL이나 Gemma 4 모델로 글자를 인식해 찾습니다. Word 문서의 각주와 미주는 읽지만 메모, 머리글, 바닥글은 읽지 않습니다. 의미와 키워드를 함께 보고, 키워드는 한국어, 영어, 일본어, 중국어에 맞게 나눠 찾습니다.
- **빠른 검색**: 어느 앱에서든 `Cmd+Shift+Space`로 엽니다. 파일 열기, Finder에서 보기, 인용 복사까지 키보드로 끝납니다.
- **질문**: 빠른 검색에서 Tab을 누르면 로컬 모델이 문서와 문서가 가리키는 조문, 별표, 파일을 근거로 답하고, 문장마다 인용을 붙입니다. 문서에 답이 없으면 없다고 말합니다. 라이브러리 창의 질문 탭에서도 답하고, 이어서 질문할 수 있습니다.
- **입력하면서 거르기**: `ext:pdf`, `type:image`, `folder:<이름>`, `after:2025-01`, `changed:7d`, `"정확한 구절"`.

### 읽기, 비교, 공유

- **원문 보기**: 결과를 열면 인용한 페이지에서 해당 구절이 강조되고, 옆에 관련 문서가 나옵니다. 검색어를 비우면 즐겨찾기와 최근에 연 문서, 그와 비슷한 문서가 보입니다.
- **비교와 변경 추적**: 한 질문에 대해 문서 2~5개가 뭐라고 하는지 나란히 보고, 어긋날 수 있는 부분을 표시합니다. 특정 날짜나 표시해 둔 시점 이후 추가, 변경, 이름 변경, 삭제된 문서도 봅니다.
- **안전한 복사와 공유**: 인용을 복사하거나 Markdown으로 내보내기 전에 이메일, 전화번호, 카드 번호, 키 같은 개인정보를 가립니다.

### 색인과 모델

- **백그라운드 색인**: 검색하는 동안에는 색인을 미루고, 배터리로 쓰거나 Mac이 뜨거우면 천천히 돌립니다.
- **모델 선택**: 설정 › 모델에서 고릅니다. 답변 모델은 모두 MIT 또는 Apache-2.0 라이선스입니다.

| 용도 | 고를 수 있는 모델 |
| --- | --- |
| 검색 | bge-small, multilingual-e5, Qwen3-Embedding, EmbeddingGemma 2 |
| 순위 | mmarco, bge-reranker-v2-m3, Qwen3-Reranker |
| 답변 | Phi-4-mini, Qwen3, Gemma 4 |
| 스캔한 페이지 읽기 | Apple Vision, Qwen3-VL, Gemma 4 |

## 개인정보

- **연결은 두 가지뿐이고, 둘 다 버튼을 눌러야 합니다.** `huggingface.co`에서 모델을 받을 때와 `github.com`에서 업데이트를 확인할 때만 인터넷에 연결합니다. 에어갭 모드는 기본으로 켜져 있고, 그 작업이 끝날 때까지만 잠깐 풀립니다.
- **색인은 암호화합니다.** SQLCipher 데이터베이스 하나에 저장하고, 키는 macOS 키체인에 둡니다. 즐겨찾기와 최근 90일 동안 연 문서의 기록도 여기에만 둡니다. 연 문서의 기록은 설정 › 개인정보에서 끄거나 지울 수 있습니다. 문서를 연 검색의 검색어는 같은 곳에서 직접 켰을 때만 보관합니다. 암호화하지 않은 캐시나 임시 파일은 만들지 않습니다.
- **등록한 폴더만 읽습니다.** `..`로 빠져나가는 경로나 폴더 밖을 가리키는 심볼릭 링크는 따라가지 않습니다.
- **로그에도 남기지 않습니다.** 문서 본문, 검색어, 파일 이름, 키는 로그에 기록하지 않습니다.
- **직접 확인해 보세요.** 공식 빌드는 모두 이 저장소의 코드로만 만들고, [에어갭 검증 절차](docs/airgap-verification.md)는 15분 정도 걸립니다.

## 문서

자세한 문서는 영어로만 있습니다.

| 알고 싶은 것 | 문서 |
| --- | --- |
| 모듈 구조, 데이터 흐름, 네트워크 경계 | [docs/architecture.md](docs/architecture.md) |
| 지금 구조가 된 이유(ADR) | [docs/decisions.md](docs/decisions.md) |
| 앞으로의 계획과 바뀐 점 | [docs/roadmap.md](docs/roadmap.md), [CHANGELOG.md](CHANGELOG.md) |
| 검색 품질과 성능 | [evals/README.md](evals/README.md), [docs/benchmarks.md](docs/benchmarks.md) |
| 역할, 의사결정, 릴리스 절차 | [GOVERNANCE.md](GOVERNANCE.md) |

## 기여

Locite는 공개적으로 만들고, 크기와 상관없이 모든 도움이 소중합니다. 버그 제보, 내 Mac에서 잰 벤치마크([#36](https://github.com/skyoo2003/locite/issues/36)), 풀 리퀘스트 모두 환영합니다. Rust, Node.js 26, pnpm이 있는 Apple Silicon Mac에서 소스로 실행하려면:

```sh
pnpm install
bash scripts/fetch-pdfium.sh
pnpm tauri dev
```

풀 리퀘스트를 열기 전에 확인해 주세요.

- 검사 방법과 풀 리퀘스트 절차는 [CONTRIBUTING.md](CONTRIBUTING.md)에 있습니다.
- 무엇부터 할지 고민된다면 [good first issue](https://github.com/skyoo2003/locite/labels/good%20first%20issue)에서 골라 보세요.
- 모든 변경은 [CLAUDE.md](CLAUDE.md)의 절대 규칙과 [행동 강령](CODE_OF_CONDUCT.md)을 지켜야 합니다.

데이터가 Mac 밖으로 새는 경로를 찾았다면 공개 이슈 대신 [SECURITY.md](SECURITY.md)의 안내대로 비공개로 알려 주세요.

## 후원

Locite는 무료입니다. 도움이 되었다면 [GitHub Sponsors](https://github.com/sponsors/skyoo2003)나 [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003)로 후원해 주세요. 후원금은 유지보수에 쓰이고, 후원 여부와 상관없이 모든 기능은 누구에게나 똑같습니다.

### 고마운 분들

동의해 주신 후원자만, 원하시는 이름이나 계정으로 이곳에 적습니다. 빼 달라고 하시면 언제든 지웁니다.

아직 후원자가 없습니다.

## 라이선스

[GPL-3.0-or-later](LICENSE)입니다. 전체 소스를 같은 라이선스로 공개하기만 하면 상업적 용도를 포함해 자유롭게 포크하고 고치고 다시 배포해도 됩니다. 포크를 배포할 때는 이름과 아이콘을 바꿔야 합니다([TRADEMARK.md](TRADEMARK.md)). 모델 가중치는 프로그램과 별개의 데이터 파일이고, 모델별 라이선스는 `models/catalog.json`에 있습니다.
