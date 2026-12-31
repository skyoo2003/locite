// SPDX-License-Identifier: GPL-3.0-or-later
//! Tells the older East Asian encodings apart (ADR-146). Each accepts most text of the others, so
//! decoding without an error proves little: the common characters of a language have to turn up.

use encoding_rs::{Encoding, BIG5, EUC_JP, EUC_KR, GB18030, SHIFT_JIS, WINDOWS_1252};

const KOREAN: &str = "이다의에는을를로하한고가지사리기어자서정시나대도과일해인은부여수보제아전스게장상원성용우주신경공관구동발방비법생선세소안업연오요위유으적조중치트파행화회개거국그내당되드들라러만면명모무문물미바분사습니까했있없않것음입ㅋㅎㅠㅜㅡ";
const KANJI: &str = "日一人年大十二本中長出三時行見月分後前生五間上東四今金九入学高円子外八六下来気小七山話女北午百書先名川千水男西木食車何南万毎白天母火右読友左休父雨会社事国者場合条項規定法用情報目的第手";
const KANA: &str = "あいうえおかがきぎくぐけげこごさざしじすずせぜそぞただちっつづてでとどなにぬねのはばぱアィイゥウェエォオカガキギクグケゲコゴサザシジスズセゼソゾタダチッツテデトドナニネノハバパヒビピフブプヘベペホボポマミムメモャヤュユョヨラリルレロワンー";
/// In EUC-JP the other kana are the jamo, Greek letters, and Roman numerals of CP949, so a Korean
/// list of those would look Japanese.
const LATE_HIRAGANA: &str = "ひびぴふぶへべほぼまみむめもゃやゅゆょよらりるれろわをん";
const SIMPLIFIED: &str = "的一是不了在人有我他这中大来上个国和也子时道说出而要于就下得可你年生自之后作里用行所然方成者多同三定法力理本长分公主对开发工动进民地能部度家电业其等应当规提供条第信息二以为或及将您文件";
const TRADITIONAL: &str = "的一是不了在人有我他這中大來上個國和也子時道說出而要於就下得可你年生自之後作裡用行所然方成者多同三定法力理本長分公主對開發工動進民地能部度家電業其等應當規提供條第資訊二以為或及將您文件";

const CANDIDATES: [(&Encoding, &[&str]); 4] = [
    (SHIFT_JIS, &[KANJI, KANA, LATE_HIRAGANA]),
    (EUC_JP, &[KANJI, LATE_HIRAGANA]),
    (GB18030, &[SIMPLIFIED]),
    (BIG5, &[TRADITIONAL]),
];
/// A candidate needs this many different common characters...
const MIN_DISTINCT: usize = 6;
/// ...as this share of its letters outside ASCII...
const MIN_SHARE: f32 = 0.1;
/// ...and this many times as many as the text has when read as Korean, plus `MIN_DISTINCT`.
const OVER_KOREAN: usize = 2;

/// The encoding of `bytes`, which are not UTF-8 or UTF-16. CP949, or Windows-1252 when CP949 does
/// not fit, unless the characters clearly speak for another.
pub fn legacy_encoding(bytes: &[u8]) -> &'static Encoding {
    let (usual, korean) = match common(bytes, EUC_KR, &[KOREAN]) {
        Some(c) => (EUC_KR, c.hits),
        None => (WINDOWS_1252, 0),
    };
    CANDIDATES
        .iter()
        .filter_map(|(enc, chars)| Some((*enc, common(bytes, enc, chars)?)))
        .max_by(|(_, a), (_, b)| a.share.total_cmp(&b.share))
        .filter(|(_, c)| {
            c.distinct >= MIN_DISTINCT
                && c.share >= MIN_SHARE
                && c.hits >= OVER_KOREAN * korean + MIN_DISTINCT
        })
        .map_or(usual, |(enc, _)| enc)
}

struct Common {
    hits: usize,
    distinct: usize,
    share: f32,
}

/// How many letters of `bytes` in `enc` are among `chars`. `None` when `enc` does not fit.
fn common(bytes: &[u8], enc: &'static Encoding, chars: &[&str]) -> Option<Common> {
    let text = enc.decode_without_bom_handling_and_without_replacement(bytes)?;
    let set: std::collections::HashSet<char> = chars.iter().flat_map(|s| s.chars()).collect();
    let (mut letters, mut hits) = (0usize, 0);
    let mut seen = std::collections::HashSet::new();
    for c in text.chars().filter(|c| !c.is_ascii() && c.is_alphabetic()) {
        letters += 1;
        if set.contains(&c) {
            hits += 1;
            seen.insert(c);
        }
    }
    Some(Common {
        hits,
        distinct: seen.len(),
        share: hits as f32 / letters.max(1) as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_as(text: &str, enc: &'static Encoding) -> &'static Encoding {
        let (bytes, _, unmappable) = enc.encode(text);
        assert!(!unmappable, "{} lacks a character of {text}", enc.name());
        legacy_encoding(&bytes)
    }

    #[test]
    fn long_enough_text_is_read_in_its_own_encoding() {
        let ja = "この法律において「個人情報」とは、生存する個人に関する情報であって、次の各号のいずれかに該当するものをいう。";
        let hans = "为了规范数据处理活动，保障数据安全，促进数据开发利用，保护个人、组织的合法权益，制定本法。";
        let hant = "為了規範數據處理活動，保障數據安全，促進數據開發利用，保護個人、組織的合法權益，制定本法。";
        for (enc, text) in [(SHIFT_JIS, ja), (EUC_JP, ja), (GB18030, hans), (BIG5, hant)] {
            assert_eq!(read_as(text, enc), enc, "{text}");
            let mixed = format!("README v1.2\n{text}\nSee section 3.\n");
            assert_eq!(read_as(&mixed, enc), enc, "{mixed}");
        }
    }

    #[test]
    fn text_too_short_to_decide_keeps_the_usual_encoding() {
        for (enc, text) in [
            (SHIFT_JIS, "契約書"),
            (SHIFT_JIS, "はい"),
            (EUC_JP, "契約書"),
            (EUC_JP, "ありがとう"),
            (GB18030, "合同"),
            (GB18030, "个人信息"),
            (BIG5, "合約"),
        ] {
            let got = read_as(text, enc);
            assert!([EUC_KR, WINDOWS_1252].contains(&got), "{text}");
        }
    }

    #[test]
    fn korean_is_never_read_as_another_encoding() {
        for text in [
            "가",
            "계약서",
            "제1조(목적) 이 법은 개인정보의 처리 및 보호에 관한 사항을 정함을 목적으로 한다.",
            "똠방각하 펲시콜라 쌰럅 뷁",
            "大韓民國은 民主共和國이다. 大韓民國의 主權은 國民에게 있다.",
            "契約書 甲 乙 賃貸借 保證金 住所 姓名 日時 場所 目的 條件 期間 金額",
            "ㅋㅋㅋㅋㅋㅋ ㅎㅎㅎ ㅠㅠ",
            "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ ㅏㅑㅓㅕㅗㅛㅜㅠㅡㅣ",
            "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩ αβγδεζηθικλμνξοπρστυφχψω",
            "ⅠⅡⅢⅣⅤⅥⅦⅧⅨⅩ ①②③④⑤ ㉠㉡㉢",
        ] {
            assert_eq!(read_as(text, EUC_KR), EUC_KR, "{text}");
        }
    }

    #[test]
    fn every_korean_line_of_the_eval_documents_stays_korean() {
        let evals = concat!(env!("CARGO_MANIFEST_DIR"), "/../evals/");
        let mut lines = 0;
        for dir in ["ko/corpus", "ko-office/corpus", "ko-predicate/corpus"] {
            for file in std::fs::read_dir(format!("{evals}{dir}")).unwrap() {
                let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
                for sample in text.lines().chain([text.as_str()]) {
                    let bytes = EUC_KR.encode(sample).0;
                    assert_eq!(legacy_encoding(&bytes), EUC_KR, "{sample}");
                    lines += 1;
                }
            }
        }
        assert!(lines > 4000);
    }

    #[test]
    fn every_japanese_and_chinese_eval_file_is_read_in_its_encoding() {
        let evals = concat!(env!("CARGO_MANIFEST_DIR"), "/../evals/");
        for (dir, encodings) in [
            ("ja/corpus", &[SHIFT_JIS, EUC_JP][..]),
            ("zh/corpus", &[GB18030]),
        ] {
            for file in std::fs::read_dir(format!("{evals}{dir}")).unwrap() {
                let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
                for enc in encodings {
                    assert_eq!(legacy_encoding(&enc.encode(&text).0), *enc);
                }
            }
        }
    }

    #[test]
    fn western_text_stays_windows_1252() {
        for text in [
            "«L’ÉTÉ» au café, déjà vu à Orléans où l’élève préfère être prêt",
            "Größere Übergänge müssen überprüft werden; Straße, Maß, Füße.",
            "El niño añadió: ¿cuándo llegará el señor Muñoz? ¡Mañana!",
        ] {
            let bytes = WINDOWS_1252.encode(text).0;
            let got = legacy_encoding(&bytes);
            assert!([EUC_KR, WINDOWS_1252].contains(&got), "{text}");
        }
    }
}
