# The .locitepack format, version 1

> **Retired.** Locite 0.1.5 to 0.1.9 made and opened these files. Later versions do neither
> (ADR-070). This page stays so that anyone who has a pack can open it with the `age` tool.

A `.locitepack` file carries cited evidence out of Locite: a title, a note, and a numbered list of
excerpts, each with a document label, its page or section, and the SHA-256 of the chunk it came
from. It is encrypted with a passphrase. It never carries paths, folder names, original files,
vectors, internal ids, or anything about the device or its user. This page is the public
specification (ADR-050); any program can read and write the format from it.

## File

The file is an [age v1](https://age-encryption.org/v1) file in binary form (not ASCII-armored),
encrypted to a single passphrase (scrypt) recipient. Locite requires a passphrase of at least 12
characters, to export and to open.

Locite seals every pack at scrypt work factor 18 (log2 N), the default of the reference age
implementations, and opens a pack whose work factor is at most 20 (ADR-052). A reader should accept at least 18.

The plaintext is a tar archive (ustar headers) with exactly two regular files, in this order:

1. `manifest.json`
2. `items.json`

Every header has mtime 0, uid 0, gid 0, mode `0644`, and empty user and group names, so the tar
says nothing about who made it or when. A reader rejects an archive with any other entry, a
duplicate, a link, a directory, or the two files in another order.

With the [age](https://github.com/FiloSottile/age) command-line tool:

```sh
age -d evidence.locitepack | tar -xO items.json
```

## manifest.json

```json
{
  "version": 1,
  "created_at": "2026-12-06T10:00:00Z",
  "app_version": "0.1.4",
  "title": "Notice periods",
  "note": "Clauses from the three supplier contracts.",
  "items": 3
}
```

| Key | Type | Meaning |
| --- | --- | --- |
| `version` | integer | Format version, `1`. A reader rejects a version it does not know. |
| `created_at` | string | RFC 3339 UTC time, to the second, ending in `Z`. |
| `app_version` | string | Version of the app that wrote the pack. |
| `title` | string | At most 120 characters. May be empty. |
| `note` | string | At most 2,000 characters. May be empty. |
| `items` | integer | Number of entries in `items.json`. A reader rejects a mismatch. |

Unknown keys are an error.

## items.json

An array of 1 to 100 items, ordered by `cite_no` from 1 with no gaps:

```json
[
  {
    "cite_no": 1,
    "file_label": "Document A",
    "page": 7,
    "section": null,
    "snippet": "Either party may terminate this agreement with thirty (30) days written notice.",
    "masked": false,
    "sha256_of_source_chunk": "<64 lowercase hex digits, or null when the snippet is masked>"
  }
]
```

| Key | Type | Meaning |
| --- | --- | --- |
| `cite_no` | integer | Citation number, from 1. |
| `file_label` | string | `Document A`, `Document B`, ... one letter per distinct source document in order of first appearance; after `Z` come `AA`, `AB`, ... (spreadsheet style). When the user opts in, the file name instead: the last path component only. |
| `page` | integer or null | 1-based page, when the source has pages. |
| `section` | string or null | The heading path of the excerpt, when the source has one. |
| `snippet` | string | The full text of the source chunk. |
| `masked` | boolean | True when at least one value in `snippet` or `section` was replaced by `[REDACTED:<KIND>]` (for example `[REDACTED:EMAIL]`). |
| `sha256_of_source_chunk` | string or null | SHA-256 of the chunk text, in lowercase hex. Null when a value in `snippet` was masked. |

Unknown keys are an error.

### Verifying an excerpt

When `sha256_of_source_chunk` is present, it equals `sha256(snippet)` over the snippet's UTF-8
bytes. A reader who indexes the same document version gets the same chunk hash, so they can confirm
the excerpt is unchanged. A masked snippet carries no hash. The rest of its text is known, so a hash
of the unmasked chunk would let anyone recover a short masked value, such as a phone number, by
hashing guesses (ADR-052). An item whose `section` alone was masked keeps its hash, and `masked` is
true.

## Never in a pack

- Paths, absolute or relative, and directory names.
- Folder names or folder labels.
- The original files, embeddings, or the search index.
- Document, chunk, or folder ids.
- Host name, user name, operating system, or any other device information.
- File names, unless the user turns on "Include file names".

## Limits

A reader rejects a file larger than 16 MiB, encrypted or decrypted, and more than 100 items.

## Markdown export

Locite can also export the same items as a Markdown file. It is not encrypted and is not a
`.locitepack`; it is for pasting into other documents. It holds the title, the note, the creation
time and app version, and per item a `## [n] <file_label>, p.<page>` heading (the section follows
when present), the snippet as a block quote, and its hash. It contains no paths.
