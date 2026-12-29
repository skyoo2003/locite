# Locite voice

Every string in the app follows these rules: the web UI in `src/lib/i18n.ts` and the menu and tray labels in `src-tauri/src/desktop/strings.rs`. `src/lib/i18n.voice.test.ts` checks the rules that a machine can check. A failing test names the key and the word.

## Sound like a calm colleague

- Plain words. Say what happened, then what the user can do. Stop there.
- Calm. No exclamation marks, no "Oops", no "Uh-oh", and no "Sorry" in place of an explanation.
- No blame. The user did nothing wrong. Write "That folder is already in the list", not "You added a folder twice".
- Short. One thought per sentence. Two sentences fit most messages.
- Honest. Never promise what the app cannot check. Write "It may be on an external drive", not "Your drive is disconnected".

## Say what happened and what to do

An error or a blocked action has two parts. The first sentence says what happened. The second sentence says what to do, or what the app does next.

| Instead of | Write |
|---|---|
| Something went wrong. | Search did not finish. Try again. |
| Error: hash mismatch | The file did not pass its integrity check, so it was not installed. Download it again, or import the original file. |
| Folder unavailable | This folder cannot be reached. If it is on an external drive, connect the drive. |

A state that needs nothing from the user says only what happened: "Up to date."

## Use the user's words, not ours

| Internal word | In the UI (en) | In the UI (ko) |
|---|---|---|
| embedding model | search model | 검색 모델 |
| reranker | ranking model | 순위 모델 |
| LLM | answer model | 답변 모델 |
| chunk | passage | 구절 |
| embedding, vector | (leave out; say "search data" when needed) | 검색 데이터 |
| IPC, command, backend | (leave out) | (쓰지 않음) |
| hash, SHA-256 checksum | integrity check | 무결성 검사 |
| OCR | reading text in a scan | 스캔에서 글자 읽기 |
| worker | (say what runs: "1 file at a time") | 한 번에 파일 1개 |
| index (verb) | index | 색인 |

Keep the words that the user sees elsewhere on macOS: Finder, Low Power Mode, keychain, PDF. Keep "Air-Gap" as the product's own name for its offline switch.

## Grammar and form

- English buttons and menu items use title case: "Add Folder…", "Check for Updates". Everything else uses sentence case.
- An ellipsis (…) ends a button that opens a window, a picker, or a confirmation before it acts.
- Numbers are digits: "3 files", "파일 3개".
- Korean uses the polite 합니다 style in sentences and the noun form in labels: "색인 멈추기", "다시 시도".
- Korean uses one word per thing: 색인 (never 인덱스 or 인덱싱), 화면 for Appearance.
- No em dashes in sentences. The AI label ("AI summary — check the sources") is the one fixed exception, set by the trust UI in DESIGN.md.
- Legal text keeps its legal wording. The GPL warranty line keeps "ABSOLUTELY NO WARRANTY".
- "제공된 로컬 문서에서 확인되지 않음" is fixed by CLAUDE.md rule 7. Never reword it.

## Examples

| Situation | en | ko |
|---|---|---|
| No folders yet | Add a folder to search | 검색할 폴더를 추가하세요 |
| Search model missing | This needs the search model. Install it in Settings › Models. | 검색 모델이 필요합니다. 설정 › 모델에서 설치하세요. |
| Encrypted PDF or Word file | Protected by a password. Remove the password in the app that opens the file, such as Preview or Word, and it is indexed on its own. | 암호로 보호되어 있습니다. 미리보기나 Word처럼 파일을 여는 앱에서 암호를 없애면 자동으로 색인합니다. |
| Blocked by Air-Gap | Air-Gap is on, so nothing can be downloaded. Turn it off for this download, or import the file instead. | 에어갭이 켜져 있어 내려받을 수 없습니다. 이 다운로드에만 에어갭을 끄거나, 파일을 직접 가져오세요. |
| Copied | Citation copied | 인용을 복사했습니다 |
| Indexing finished | Indexing finished. 120 documents are ready to search. | 색인을 마쳤습니다. 문서 120개를 검색할 수 있습니다. |

## Checked by the test

`src/lib/i18n.voice.test.ts` fails when an en or ko string has:

- an exclamation mark;
- one of the internal words: embedding, chunk, IPC, vector, reranker, worker, SHA-256, checksum, 임베딩, 청크, 벡터, 리랭커, 작업자, 인덱스, 인덱싱;
- an en and a ko string with different `{placeholder}` names.

The test cannot check tone, blame, or whether a message says what to do. Review those by reading the strings against this page.
