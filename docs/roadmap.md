# Roadmap

Locite is at 0.1. There is no 1.0 planned for now. Releases stay on 0.x, so a minor version can carry breaking changes. Items below have no dates.

## Released

| Version | Date | Highlights |
| --- | --- | --- |
| 0.1.0 | 2026-11-30 | Encrypted storage, Air-Gap guard, ingestion with OCR, hybrid search, quick search, model manager, offline kit, signed manual updates |
| 0.1.1 | 2026-11-30 | Downloads and updates lift Air-Gap per click, embedding model picker, Cmd+Q keeps the tray running |

[CHANGELOG.md](../CHANGELOG.md) has the full list.

## Next release

Already on `main`, listed under Unreleased in the changelog:

- Cross-encoder reranker for the top hits (ADR-040).
- Keyword analysis for Korean, Japanese, and Chinese, and English stemming (ADR-036).
- Chunks embedded with their file name and section path.
- Qwen3-Embedding-0.6B as an optional embedding model (ADR-042).

## Planned

| Theme | Items |
| --- | --- |
| Answers | Single-question Q&A with a citation on every sentence, summaries |
| Search | Filter chips, PII warning and masking |
| History and comparison | Change history (UC-05), compare view (UC-01) |
| Trust and sharing | Evidence and conflicts (UC-06), `.locitepack` (UC-08) |
| Document understanding | Layout OCR and jump to coordinates (UC-02), related documents (UC-07) |
| Distribution | Notarization, once sponsorship covers the Apple Developer Program ([funding.md](funding.md)) |
| Verification | A manual Air-Gap run by a person ([airgap-verification.md](airgap-verification.md)) |

## How the work runs

1. The shared rules live in [CLAUDE.md](../CLAUDE.md) at the repository root.
2. Each task runs in a fresh session and is committed when its definition of done passes.
3. Each week ends with a security review of that week's changes. Every external pull request gets a review against the absolute rules.
4. One hour each week goes to triaging issues and pull requests.

## Open decisions

- **Trademark search.** The project was renamed from Hush to Locite (ADR-012). A trademark search (KIPRIS, USPTO) is still to do. See [TRADEMARK.md](../TRADEMARK.md).
- **Relicensing.** Contributions come in under the DCO with no CLA, so copyright stays with each contributor, and any later relicensing or dual licensing needs every contributor's consent. Today there is one contributor. If that option should stay open, decide on a CLA before accepting outside contributions.
- **Funding goals.** The sponsorship channels are open (`.github/FUNDING.yml`). The stage amounts in [funding.md](funding.md) are still `TODO`. Check fees and Korean payout and tax conditions, then fill them in.
