// SPDX-License-Identifier: GPL-3.0-or-later
//! Evidence packs (UC-08, ADR-070): cited excerpts, PII-masked by default, as one Markdown
//! document. Nothing here touches the file system.

use std::collections::HashMap;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::brand;
use crate::rag::embedder::hex;
use crate::rag::error::PackError;
use crate::rag::query_parser::civil_from_days;
use crate::security::pii_guard::{self, MaskStyle};
use crate::storage::vector_store::ChunkDetail;

pub const MAX_ITEMS: usize = 100;

/// One cited excerpt.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PackItem {
    pub cite_no: u32,
    /// `Document A`.. per source document, or its file name when the user opts in.
    pub file_label: String,
    pub page: Option<u32>,
    pub section: Option<String>,
    /// The source chunk's whole text, PII-masked when masking is on.
    pub snippet: String,
    /// True when the snippet or section had at least one value masked.
    pub masked: bool,
    /// SHA-256 of the chunk text (`chunks.sha256`), lowercase hex, and so of `snippet`. None when
    /// the snippet is masked: with the rest of the text known, a hash of the unmasked chunk
    /// gives a short masked value (a phone number) back to a brute-force search.
    pub sha256_of_source_chunk: Option<String>,
}

pub struct Pack {
    pub title: String,
    pub note: String,
    /// Unix seconds.
    pub created_at: i64,
    pub items: Vec<PackItem>,
}

/// `details` in citation order as pack items: labels per document, masking, and hashes.
pub fn items(
    details: &[&ChunkDetail],
    mask_pii: bool,
    include_file_names: bool,
) -> Result<Vec<PackItem>, PackError> {
    if details.len() > MAX_ITEMS {
        return Err(PackError::TooManyItems);
    }
    let mut labels = HashMap::new();
    details
        .iter()
        .zip(1..)
        .map(|(d, cite_no)| {
            let next = labels.len();
            let file_label = labels
                .entry(d.doc_id.0)
                .or_insert_with(|| {
                    if include_file_names {
                        d.rel_path.rsplit('/').next().unwrap_or_default().to_owned()
                    } else {
                        format!("Document {}", letters(next))
                    }
                })
                .clone();
            let (snippet, snippet_masked) = mask(&d.text, mask_pii)?;
            let section = d
                .section_path
                .as_deref()
                .map(|s| mask(s, mask_pii))
                .transpose()?;
            Ok(PackItem {
                cite_no,
                file_label,
                page: d.page,
                masked: snippet_masked || section.as_ref().is_some_and(|s| s.1),
                section: section.map(|s| s.0),
                sha256_of_source_chunk: (!snippet_masked).then(|| hex(&Sha256::digest(&snippet))),
                snippet,
            })
        })
        .collect()
}

/// 0 → `A`, 25 → `Z`, 26 → `AA`, as spreadsheet columns.
fn letters(mut n: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(char::from(b'A' + (n % 26) as u8));
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out.iter().rev().collect()
}

/// `text` with every PII value labelled when `on`, and whether anything was.
fn mask(text: &str, on: bool) -> Result<(String, bool), PackError> {
    if !on {
        return Ok((text.to_owned(), false));
    }
    let found = pii_guard::scan(text).map_err(|_| PackError::Pii)?;
    Ok((
        pii_guard::mask(text, &found, MaskStyle::Label),
        !found.is_empty(),
    ))
}

/// The pack as an unencrypted Markdown document, with no paths.
pub fn to_markdown(pack: &Pack) -> String {
    let (days, secs) = (
        pack.created_at.div_euclid(86_400),
        pack.created_at.rem_euclid(86_400),
    );
    let (y, m, d) = civil_from_days(days);
    let line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = line(&pack.title);
    let mut out = format!(
        "# {}\n\n",
        if title.is_empty() { "Evidence" } else { &title }
    );
    if !pack.note.trim().is_empty() {
        out += &format!("{}\n\n", pack.note.trim());
    }
    out += &format!(
        "Created {y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z with {} {}. {} items. This file is not encrypted.\n",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        brand::APP_NAME,
        env!("CARGO_PKG_VERSION"),
        pack.items.len()
    );
    for it in &pack.items {
        out += &format!("\n## [{}] {}", it.cite_no, line(&it.file_label));
        if let Some(p) = it.page {
            out += &format!(", p.{p}");
        }
        if let Some(s) = &it.section {
            out += &format!(", {}", line(s));
        }
        out += "\n\n";
        for l in it.snippet.lines() {
            out += &format!("> {l}\n");
        }
        out += &match &it.sha256_of_source_chunk {
            Some(h) => format!(
                "\nSHA-256 of the source chunk: `{h}`{}\n",
                if it.masked { " (section masked)" } else { "" }
            ),
            None => "\nExcerpt masked, so it carries no source hash.\n".to_owned(),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::DocId;

    const FOLDER_PATH: &str = "/Volumes/Zq-Root-Vault-4410";
    const FOLDER_LABEL: &str = "Zq Label Shelf 8832";
    const REL_PATH: &str = "Zq-Deals-2041/Zq-Subdir-5521/Zq-Contract-9902.txt";

    fn detail(doc: i64, text: &str, page: Option<u32>, section: Option<&str>) -> ChunkDetail {
        ChunkDetail {
            doc_id: DocId(doc),
            text: text.into(),
            page,
            section_path: section.map(Into::into),
            rel_path: REL_PATH.into(),
            folder_label: FOLDER_LABEL.into(),
            mtime: Some(1),
        }
    }

    fn sample() -> Pack {
        let a = detail(
            1,
            "Synthetic clause: notice is thirty (30) days.",
            Some(7),
            None,
        );
        let b = detail(
            2,
            "Synthetic clause: write to zq.tester@example.com for notices.",
            None,
            Some("Zq Terms > Notices"),
        );
        let items = items(&[&a, &b, &a], true, false).unwrap();
        Pack {
            title: "Zq title".into(),
            note: "Zq note".into(),
            created_at: 1_796_551_200,
            items,
        }
    }

    #[test]
    fn no_path_folder_file_or_user_name_is_in_the_pack() {
        let mut needles = vec![
            FOLDER_PATH.to_owned(),
            "Zq-Root-Vault-4410".into(),
            FOLDER_LABEL.into(),
            REL_PATH.into(),
            "Zq-Deals-2041".into(),
            "Zq-Subdir-5521".into(),
            "Zq-Contract-9902".into(),
        ];
        // A short user name could match other text by chance.
        if let Ok(user) = std::env::var("USER") {
            if user.len() >= 4 {
                needles.push(user);
            }
        }
        let md = to_markdown(&sample());
        for n in &needles {
            assert!(!md.contains(n.as_str()), "{n} in Markdown");
        }
    }

    #[test]
    fn an_unmasked_snippet_verifies_against_its_chunk_hash() {
        let pack = sample();
        let [plain, masked, again] = &pack.items[..] else {
            panic!("three items")
        };
        assert!(!plain.masked);
        assert_eq!(
            Some(hex(&Sha256::digest(plain.snippet.as_bytes()))),
            plain.sha256_of_source_chunk
        );
        assert!(masked.masked);
        assert!(masked.snippet.contains("[REDACTED:EMAIL]"));
        assert!(!masked.snippet.contains("zq.tester@example.com"));
        // The same chunk cited twice keeps its label and hash.
        assert_eq!(
            (
                again.cite_no,
                &again.file_label,
                &again.sha256_of_source_chunk
            ),
            (3, &plain.file_label, &plain.sha256_of_source_chunk)
        );

        let unmasked = detail(2, "Synthetic: zq.tester@example.com", None, None);
        let it = &items(&[&unmasked], false, false).unwrap()[0];
        assert!(!it.masked && it.snippet == unmasked.text);
    }

    /// The masked value must not be recoverable by hashing guesses against the stored hash.
    #[test]
    fn a_masked_snippet_carries_no_hash_of_its_unmasked_text() {
        let d = detail(1, "Synthetic: call 010-2345-6789 after noon.", None, None);
        let it = &items(&[&d], true, false).unwrap()[0];
        assert!(it.masked && !it.snippet.contains("2345"));
        assert_eq!(it.sha256_of_source_chunk, None);
        let md = to_markdown(&Pack {
            title: String::new(),
            note: String::new(),
            created_at: 0,
            items: vec![it.clone()],
        });
        assert!(!md.contains(&hex(&Sha256::digest(d.text.as_bytes()))));
        assert!(md.contains("Excerpt masked, so it carries no source hash."));
    }

    #[test]
    fn a_section_with_pii_is_masked_too() {
        let d = detail(
            1,
            "Synthetic text.",
            None,
            Some("Contact zq.tester@example.com"),
        );
        let it = &items(&[&d], true, false).unwrap()[0];
        assert!(it.masked);
        assert_eq!(it.section.as_deref(), Some("Contact [REDACTED:EMAIL]"));
        // The snippet itself is whole, so its hash stays.
        assert_eq!(
            it.sha256_of_source_chunk,
            Some(hex(&Sha256::digest(b"Synthetic text.")))
        );
    }

    #[test]
    fn documents_are_labelled_a_to_z_then_aa_unless_file_names_are_included() {
        let docs: Vec<_> = (0..28)
            .map(|i| detail(i, "Synthetic.", None, None))
            .collect();
        let refs: Vec<_> = docs.iter().chain([&docs[0]]).collect();
        let labels: Vec<_> = items(&refs, false, false)
            .unwrap()
            .into_iter()
            .map(|it| it.file_label)
            .collect();
        assert_eq!(labels[0], "Document A");
        assert_eq!(labels[25], "Document Z");
        assert_eq!(labels[26], "Document AA");
        assert_eq!(labels[27], "Document AB");
        assert_eq!(labels[28], "Document A");
        assert_eq!(letters(26 * 27), "AAA");

        let named = items(&refs[..1], false, true).unwrap();
        assert_eq!(named[0].file_label, "Zq-Contract-9902.txt");
    }

    #[test]
    fn markdown_lists_each_item_with_its_head_and_hash() {
        let pack = sample();
        let md = to_markdown(&pack);
        assert!(md.starts_with("# Zq title\n\nZq note\n\n"));
        assert!(md.contains("Created 2026-12-06T10:00:00Z with "));
        assert!(md.contains(
            "\n## [1] Document A, p.7\n\n> Synthetic clause: notice is thirty (30) days.\n"
        ));
        assert!(md.contains("\n## [2] Document B, Zq Terms > Notices\n"));
        let hash = pack.items[0].sha256_of_source_chunk.as_deref().unwrap();
        assert!(md.contains(&format!("SHA-256 of the source chunk: `{hash}`\n")));
        assert!(md.contains("Excerpt masked, so it carries no source hash."));
    }

    #[test]
    fn more_than_max_items_is_refused() {
        let d = detail(1, "Synthetic.", None, None);
        let refs = vec![&d; MAX_ITEMS + 1];
        assert!(matches!(
            items(&refs, false, false),
            Err(PackError::TooManyItems)
        ));
        assert_eq!(
            items(&refs[..MAX_ITEMS], false, false).unwrap().len(),
            MAX_ITEMS
        );
    }
}
