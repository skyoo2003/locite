// SPDX-License-Identifier: GPL-3.0-or-later
//! Evidence packs (UC-08, ADR-050): cited excerpts sealed with a passphrase, built and opened in
//! memory. The format is docs/locitepack-format.md. Nothing here touches the file system.

use std::collections::HashMap;
use std::io::{Read, Write};

use age::secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::brand;
use crate::rag::embedder::hex;
use crate::rag::error::PackError;
use crate::rag::query_parser::civil_from_days;
use crate::rag::vector_store::ChunkDetail;
use crate::security::pii_guard::{self, MaskStyle};

pub const FORMAT_VERSION: u32 = 1;
pub const MIN_PASSPHRASE_CHARS: usize = 12;
pub const MAX_ITEMS: usize = 100;
/// Cap on a pack's encrypted and decrypted size.
pub const MAX_PACK_BYTES: u64 = 16 << 20;
/// scrypt log2(N) for every export: the reference age implementations' default. age's own
/// calibration would follow the machine and the build, so a debug build or a slow Mac sealed weaker.
pub const WORK_FACTOR: u8 = 18;
/// The highest scrypt log2(N) a pack may ask for: 4 times an export's cost, so any Mac opens a
/// pack from any other. scrypt here takes 2^(N + 10) bytes, so a hostile header can ask 1 GiB
/// at most (22 asked 4 GiB on every unlock attempt).
pub const MAX_WORK_FACTOR: u8 = 20;

const MANIFEST: &str = "manifest.json";
const ITEMS: &str = "items.json";

/// `manifest.json`. The keys are snake_case on disk and over IPC alike.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct Manifest {
    pub version: u32,
    /// RFC 3339 UTC, to the second.
    pub created_at: String,
    pub app_version: String,
    pub title: String,
    pub note: String,
    /// The number of entries in `items.json`.
    pub items: u32,
}

/// One cited excerpt, as in `items.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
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

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub struct Pack {
    pub manifest: Manifest,
    pub items: Vec<PackItem>,
}

impl Pack {
    /// A version-1 pack of `items`, created at `now_secs` (Unix seconds) by this app version.
    pub fn new(title: String, note: String, items: Vec<PackItem>, now_secs: i64) -> Self {
        let (days, secs) = (now_secs.div_euclid(86_400), now_secs.rem_euclid(86_400));
        let (y, m, d) = civil_from_days(days);
        Self {
            manifest: Manifest {
                version: FORMAT_VERSION,
                created_at: format!(
                    "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
                    secs / 3600,
                    secs / 60 % 60,
                    secs % 60
                ),
                app_version: env!("CARGO_PKG_VERSION").into(),
                title,
                note,
                items: items.len() as u32,
            },
            items,
        }
    }
}

/// The pack's passphrase (rule 6): zeroized on drop, no Debug or Display.
pub struct Passphrase(SecretString);

impl Passphrase {
    pub fn new(passphrase: String) -> Result<Self, PackError> {
        let secret = SecretString::from(passphrase);
        if secret.expose_secret().chars().count() < MIN_PASSPHRASE_CHARS {
            return Err(PackError::PassphraseTooShort);
        }
        Ok(Self(secret))
    }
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

/// The plaintext: a tar of `manifest.json` then `items.json`, headers zeroed.
fn tar(pack: &Pack) -> Result<Vec<u8>, PackError> {
    let manifest = serde_json::to_vec(&pack.manifest).map_err(|_| PackError::Corrupt)?;
    let items = serde_json::to_vec(&pack.items).map_err(|_| PackError::Corrupt)?;
    let mut tar = tar::Builder::new(Vec::new());
    for (name, data) in [(MANIFEST, manifest), (ITEMS, items)] {
        let mut h = tar::Header::new_ustar();
        h.set_entry_type(tar::EntryType::Regular);
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(0);
        h.set_uid(0);
        h.set_gid(0);
        tar.append_data(&mut h, name, data.as_slice())
            .map_err(|_| PackError::Corrupt)?;
    }
    tar.into_inner().map_err(|_| PackError::Corrupt)
}

/// The pack's file bytes: age, encrypted to `passphrase` at [`WORK_FACTOR`].
pub fn seal(pack: &Pack, passphrase: &Passphrase) -> Result<Vec<u8>, PackError> {
    seal_with(pack, passphrase, WORK_FACTOR)
}

/// [`seal`] at scrypt work factor `log_n`, so tests run fast.
pub(crate) fn seal_with(
    pack: &Pack,
    passphrase: &Passphrase,
    log_n: u8,
) -> Result<Vec<u8>, PackError> {
    if pack.items.len() > MAX_ITEMS {
        return Err(PackError::TooManyItems);
    }
    let plain = tar(pack)?;
    let mut recipient = age::scrypt::Recipient::new(passphrase.0.clone());
    recipient.set_work_factor(log_n);
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .map_err(|_| PackError::Corrupt)?;
    let mut out = Vec::new();
    let mut w = encryptor
        .wrap_output(&mut out)
        .map_err(|_| PackError::Corrupt)?;
    w.write_all(&plain).map_err(|_| PackError::Corrupt)?;
    w.finish().map_err(|_| PackError::Corrupt)?;
    if out.len() as u64 > MAX_PACK_BYTES {
        return Err(PackError::TooLarge);
    }
    Ok(out)
}

/// Decrypts and checks a pack's file bytes. Never returns a pack from altered or partial bytes.
pub fn open(bytes: &[u8], passphrase: &Passphrase) -> Result<Pack, PackError> {
    if bytes.len() as u64 > MAX_PACK_BYTES {
        return Err(PackError::TooLarge);
    }
    let decrypt_error = |e| match e {
        // The scrypt stanza did not unwrap: the passphrase is not the one it was sealed with.
        age::DecryptError::DecryptionFailed => PackError::WrongPassphrase,
        _ => PackError::Corrupt,
    };
    let mut identity = age::scrypt::Identity::new(passphrase.0.clone());
    identity.set_max_work_factor(MAX_WORK_FACTOR);
    let mut reader = age::Decryptor::new_buffered(bytes)
        .map_err(decrypt_error)?
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(decrypt_error)?;
    let mut plain = Vec::new();
    (&mut reader)
        .take(MAX_PACK_BYTES + 1)
        .read_to_end(&mut plain)
        .map_err(|_| PackError::Corrupt)?;
    if plain.len() as u64 > MAX_PACK_BYTES {
        return Err(PackError::TooLarge);
    }
    untar(&plain)
}

fn untar(plain: &[u8]) -> Result<Pack, PackError> {
    let mut files = Vec::new();
    let mut archive = tar::Archive::new(plain);
    for entry in archive.entries().map_err(|_| PackError::Corrupt)? {
        let mut entry = entry.map_err(|_| PackError::Corrupt)?;
        let expected = [MANIFEST, ITEMS]
            .get(files.len())
            .ok_or(PackError::Corrupt)?;
        if !entry.header().entry_type().is_file() || *entry.path_bytes() != *expected.as_bytes() {
            return Err(PackError::Corrupt);
        }
        let mut data = Vec::new();
        entry
            .read_to_end(&mut data)
            .map_err(|_| PackError::Corrupt)?;
        files.push(data);
    }
    let [manifest, items] = <[Vec<u8>; 2]>::try_from(files).map_err(|_| PackError::Corrupt)?;

    // The version first, so a newer pack is reported as one rather than as damaged.
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    let Version { version } = serde_json::from_slice(&manifest).map_err(|_| PackError::Corrupt)?;
    if version != FORMAT_VERSION {
        return Err(PackError::UnsupportedVersion(version));
    }
    let manifest: Manifest = serde_json::from_slice(&manifest).map_err(|_| PackError::Corrupt)?;
    let items: Vec<PackItem> = serde_json::from_slice(&items).map_err(|_| PackError::Corrupt)?;
    if items.len() > MAX_ITEMS {
        return Err(PackError::TooManyItems);
    }
    let numbered = items.iter().zip(1..).all(|(it, n)| it.cite_no == n);
    if items.is_empty() || manifest.items as usize != items.len() || !numbered {
        return Err(PackError::Corrupt);
    }
    Ok(Pack { manifest, items })
}

/// The same items as an unencrypted Markdown document, with no paths.
pub fn to_markdown(pack: &Pack) -> String {
    let m = &pack.manifest;
    let line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = line(&m.title);
    let mut out = format!(
        "# {}\n\n",
        if title.is_empty() { "Evidence" } else { &title }
    );
    if !m.note.trim().is_empty() {
        out += &format!("{}\n\n", m.note.trim());
    }
    out += &format!(
        "Created {} with {} {}. {} items. This file is not encrypted.\n",
        m.created_at,
        brand::APP_NAME,
        m.app_version,
        m.items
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

    const PASS: &str = "zq-correct-horse-7731";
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

    fn pass(s: &str) -> Passphrase {
        Passphrase::new(s.into()).unwrap()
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
        Pack::new("Zq title".into(), "Zq note".into(), items, 1_796_551_200)
    }

    fn seal_fast(pack: &Pack, p: &Passphrase) -> Vec<u8> {
        seal_with(pack, p, 2).unwrap()
    }

    #[test]
    fn round_trips_and_stamps_the_manifest() {
        let pack = sample();
        assert_eq!(pack.manifest.created_at, "2026-12-06T10:00:00Z");
        assert_eq!(pack.manifest.items, 3);
        assert_eq!(pack.manifest.app_version, env!("CARGO_PKG_VERSION"));
        let sealed = seal_fast(&pack, &pass(PASS));
        assert!(sealed.starts_with(b"age-encryption.org/v1\n"));
        assert_eq!(open(&sealed, &pass(PASS)).unwrap(), pack);
    }

    #[test]
    fn an_export_is_sealed_at_the_fixed_work_factor_and_opens() {
        let pack = sample();
        let sealed = seal(&pack, &pass(PASS)).unwrap();
        let stanza = sealed
            .split(|&b| b == b'\n')
            .find(|l| l.starts_with(b"-> scrypt "))
            .unwrap();
        assert!(stanza.ends_with(format!(" {WORK_FACTOR}").as_bytes()));
        assert_eq!(open(&sealed, &pass(PASS)).unwrap(), pack);
    }

    /// A header asking work factor 21 (2 GiB of scrypt memory) is refused before scrypt runs.
    #[test]
    fn a_header_asking_work_factor_21_is_refused_at_once() {
        let sealed = seal_fast(&sample(), &pass(PASS));
        let text = String::from_utf8_lossy(&sealed).into_owned();
        let stanza = text.lines().find(|l| l.starts_with("-> scrypt ")).unwrap();
        let raised = format!("{} {}", stanza.rsplit_once(' ').unwrap().0, 21);
        let at = sealed
            .windows(stanza.len())
            .position(|w| w == stanza.as_bytes())
            .unwrap();
        let mut bad = sealed[..at].to_vec();
        bad.extend_from_slice(raised.as_bytes());
        bad.extend_from_slice(&sealed[at + stanza.len()..]);
        let started = std::time::Instant::now();
        assert!(matches!(open(&bad, &pass(PASS)), Err(PackError::Corrupt)));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn a_wrong_passphrase_is_reported_as_one() {
        let sealed = seal_fast(&sample(), &pass(PASS));
        assert!(matches!(
            open(&sealed, &pass("zq-wrong-horse-7731")),
            Err(PackError::WrongPassphrase)
        ));
    }

    #[test]
    fn a_short_passphrase_is_refused() {
        assert!(matches!(
            Passphrase::new("elevenchars".into()),
            Err(PackError::PassphraseTooShort)
        ));
        // Characters, not bytes: 12 Hangul syllables pass.
        assert!(Passphrase::new("가나다라마바사아자차카타".into()).is_ok());
    }

    #[test]
    fn a_flipped_byte_in_the_header_or_payload_never_opens() {
        let sealed = seal_fast(&sample(), &pass(PASS));
        let header_end = sealed.windows(4).position(|w| w == b"\n---").unwrap();
        for at in [30, header_end / 2, header_end + 10, sealed.len() - 20] {
            let mut bad = sealed.clone();
            bad[at] ^= 0x01;
            assert!(open(&bad, &pass(PASS)).is_err(), "byte {at} flipped");
        }
    }

    #[test]
    fn a_truncated_file_never_opens() {
        let sealed = seal_fast(&sample(), &pass(PASS));
        for len in [0, 10, sealed.len() / 2, sealed.len() - 1] {
            assert!(matches!(
                open(&sealed[..len], &pass(PASS)),
                Err(PackError::Corrupt)
            ));
        }
        assert!(matches!(
            open(b"not a pack at all", &pass(PASS)),
            Err(PackError::Corrupt)
        ));
    }

    /// The tar before encryption and the sealed file hold no path, folder, file, or user name.
    #[test]
    fn no_path_folder_file_or_user_name_is_in_the_pack() {
        let pack = sample();
        let plain = tar(&pack).unwrap();
        let sealed = seal_fast(&pack, &pass(PASS));
        let mut needles = vec![
            FOLDER_PATH.to_owned(),
            "Zq-Root-Vault-4410".into(),
            FOLDER_LABEL.into(),
            REL_PATH.into(),
            "Zq-Deals-2041".into(),
            "Zq-Subdir-5521".into(),
            "Zq-Contract-9902".into(),
        ];
        // Short user names would match encrypted bytes by chance.
        if let Ok(user) = std::env::var("USER") {
            if user.len() >= 4 {
                needles.push(user);
            }
        }
        for bytes in [&plain, &sealed] {
            for n in &needles {
                assert!(
                    !bytes.windows(n.len()).any(|w| w == n.as_bytes()),
                    "{n} found"
                );
            }
        }
        let md = to_markdown(&pack);
        for n in &needles {
            assert!(!md.contains(n.as_str()), "{n} in Markdown");
        }
    }

    #[test]
    fn the_tar_holds_the_two_files_with_zeroed_headers() {
        let plain = tar(&sample()).unwrap();
        let mut archive = tar::Archive::new(plain.as_slice());
        let names: Vec<_> = archive
            .entries()
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let h = e.header();
                assert_eq!(
                    (h.mtime().unwrap(), h.uid().unwrap(), h.gid().unwrap()),
                    (0, 0, 0)
                );
                assert_eq!(h.mode().unwrap(), 0o644);
                assert_eq!(h.username_bytes(), Some(&b""[..]));
                assert_eq!(h.groupname_bytes(), Some(&b""[..]));
                String::from_utf8(e.path_bytes().into_owned()).unwrap()
            })
            .collect();
        assert_eq!(names, [MANIFEST, ITEMS]);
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
        let md = to_markdown(&Pack::new(
            String::new(),
            String::new(),
            vec![it.clone()],
            0,
        ));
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
    fn readers_reject_other_versions_counts_and_entries() {
        let pack = sample();
        let reseal = |manifest: &[u8], items: &[u8], extra: bool| {
            let mut tar = tar::Builder::new(Vec::new());
            let mut files = vec![(MANIFEST, manifest), (ITEMS, items)];
            if extra {
                files.push(("extra.txt", b"x"));
            }
            for (name, data) in files {
                let mut h = tar::Header::new_ustar();
                h.set_size(data.len() as u64);
                h.set_mode(0o644);
                tar.append_data(&mut h, name, data).unwrap();
            }
            untar(&tar.into_inner().unwrap())
        };
        let items = serde_json::to_vec(&pack.items).unwrap();
        let manifest = |m: &Manifest| serde_json::to_vec(m).unwrap();

        assert!(reseal(&manifest(&pack.manifest), &items, false).is_ok());
        assert!(matches!(
            reseal(&manifest(&pack.manifest), &items, true),
            Err(PackError::Corrupt)
        ));
        let v2 = br#"{"version":2,"something_new":true}"#;
        assert!(matches!(
            reseal(v2, &items, false),
            Err(PackError::UnsupportedVersion(2))
        ));
        let mut wrong_count = pack.manifest.clone();
        wrong_count.items = 2;
        assert!(matches!(
            reseal(&manifest(&wrong_count), &items, false),
            Err(PackError::Corrupt)
        ));
        let mut extra_key: serde_json::Value = serde_json::to_value(&pack.manifest).unwrap();
        extra_key["host"] = "zq-host".into();
        assert!(matches!(
            reseal(&serde_json::to_vec(&extra_key).unwrap(), &items, false),
            Err(PackError::Corrupt)
        ));
        // Swapped order.
        assert!(matches!(
            reseal(&items, &manifest(&pack.manifest), false),
            Err(PackError::Corrupt)
        ));
    }

    #[test]
    fn markdown_lists_each_item_with_its_head_and_hash() {
        let pack = sample();
        let md = to_markdown(&pack);
        assert!(md.starts_with("# Zq title\n\nZq note\n\n"));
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
