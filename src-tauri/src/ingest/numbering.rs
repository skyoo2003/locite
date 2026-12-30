// SPDX-License-Identifier: GPL-3.0-or-later
//! The automatic numbers of a DOCX's lists and headings, counted from `word/numbering.xml` and
//! `word/styles.xml` the way Word does (ADR-139). A wrong clause number is worse than none, so a
//! number with any part that is not known for sure is `None`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::mem::take;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::error::ParseError;
use super::parser::attr;

/// Word has nine list levels.
const LEVELS: usize = 9;
/// Word's limit for the text of a level.
const MAX_TEXT_CHARS: usize = 255;
/// Styles between a paragraph's own and the one that sets its list. Word allows 11.
const MAX_STYLE_DEPTH: usize = 16;

/// How a count is written, by its name in ECMA-376 Part 1, 17.18.59 (`ST_NumberFormat`).
#[derive(Clone, Copy, PartialEq)]
enum Format {
    Unknown,
    Bullet,
    Decimal,
    DecimalZero,
    Roman {
        upper: bool,
    },
    /// Each character in turn, then each doubled, and so on.
    Repeated(&'static str),
    /// Each character in turn, then the first again. The standard doubles them, but Word does not.
    Cycle(&'static str),
    /// Each character in turn, then decimal numbers.
    Enclosed(&'static str),
    /// Decimal places with these digits, from zero.
    Digits(&'static str),
    /// Numerals with a sign for each power of ten.
    Counting(&'static Counting),
    /// Up to 99 as `Counting`, then decimal places with its digits.
    ShortCounting(&'static Counting),
    KoreanLegal,
}

#[derive(PartialEq)]
struct Counting {
    /// From zero.
    digits: &'static str,
    /// The signs of 10, 100, and 1,000.
    powers: [&'static str; 3],
    one: One,
    /// Whether a gap between places is written as one zero.
    zero: bool,
}

/// Where the digit one is written before the sign of a power of ten.
#[derive(Clone, Copy, PartialEq)]
enum One {
    Always,
    /// Everywhere but in 10 to 19.
    NotInTeens,
    Never,
}

const HAN: &str = "〇一二三四五六七八九";
const HAN_ZERO: &str = "零一二三四五六七八九";
const HAN_CIRCLE: &str = "○一二三四五六七八九";

static KOREAN: Counting = Counting {
    digits: "영일이삼사오육칠팔구",
    powers: ["십", "백", "천"],
    one: One::Never,
    zero: false,
};
static JAPANESE: Counting = Counting {
    digits: HAN,
    powers: ["十", "百", "千"],
    one: One::Never,
    zero: false,
};
static JAPANESE_LEGAL: Counting = Counting {
    digits: "〇壱弐参四伍六七八九",
    powers: ["拾", "百", "阡"],
    one: One::Always,
    zero: false,
};
static CHINESE: Counting = Counting {
    digits: HAN_CIRCLE,
    powers: ["十", "百", "千"],
    one: One::NotInTeens,
    zero: true,
};
static CHINESE_THOUSAND: Counting = Counting {
    digits: HAN,
    ..CHINESE
};
static CHINESE_LEGAL: Counting = Counting {
    digits: "零壹贰叁肆伍陆柒捌玖",
    powers: ["拾", "佰", "仟"],
    one: One::Always,
    zero: true,
};
static TAIWANESE_THOUSAND: Counting = Counting {
    digits: HAN_ZERO,
    ..CHINESE
};
static TAIWANESE_LEGAL: Counting = Counting {
    digits: "零壹貳參肆伍陸柒捌玖",
    powers: ["拾", "佰", "仟"],
    one: One::Always,
    zero: true,
};

impl Format {
    fn named(name: &str) -> Self {
        use Format::*;
        match name {
            "bullet" => Bullet,
            "decimal" => Decimal,
            "decimalZero" => DecimalZero,
            "lowerRoman" => Roman { upper: false },
            "upperRoman" => Roman { upper: true },
            "lowerLetter" => Repeated("abcdefghijklmnopqrstuvwxyz"),
            "upperLetter" => Repeated("ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
            "ganada" => Cycle("가나다라마바사아자차카타파하"),
            "chosung" => Cycle("ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ"),
            "decimalEnclosedCircle" => Enclosed("①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮"),
            "decimalEnclosedCircleChinese" => Enclosed("①②③④⑤⑥⑦⑧⑨⑩"),
            "ideographEnclosedCircle" => Enclosed("㈠㈡㈢㈣㈤㈥㈦㈧㈨㈩"),
            "ideographDigital" | "japaneseDigitalTenThousand" => Digits(HAN),
            "koreanDigital" => Digits(KOREAN.digits),
            "koreanDigital2" => Digits(HAN_ZERO),
            "taiwaneseDigital" => Digits(HAN_CIRCLE),
            "koreanCounting" => Counting(&KOREAN),
            "koreanLegal" => KoreanLegal,
            "japaneseCounting" => Counting(&JAPANESE),
            "japaneseLegal" => Counting(&JAPANESE_LEGAL),
            "chineseCounting" | "taiwaneseCounting" => ShortCounting(&CHINESE),
            "chineseCountingThousand" => Counting(&CHINESE_THOUSAND),
            "chineseLegalSimplified" => Counting(&CHINESE_LEGAL),
            "taiwaneseCountingThousand" => Counting(&TAIWANESE_THOUSAND),
            "ideographLegalTraditional" => Counting(&TAIWANESE_LEGAL),
            _ => Unknown,
        }
    }

    fn write(self, n: u32) -> Option<String> {
        // The largest count of a Word list.
        if n > 32_767 {
            return None;
        }
        match self {
            Self::Decimal => return Some(n.to_string()),
            Self::DecimalZero => return Some(format!("{n:02}")),
            Self::Digits(set) if n < 10_000 => return Some(digits(set, n)),
            Self::Digits(_) => return None,
            _ if n == 0 => return None,
            // Word's signs above these are not known for every number.
            Self::Counting(_) | Self::ShortCounting(_) | Self::KoreanLegal if n >= 10_000 => {
                return None;
            }
            _ => {}
        }
        let at = n as usize - 1;
        match self {
            Self::Roman { upper } => {
                let text = roman(n);
                Some(if upper { text.to_uppercase() } else { text })
            }
            Self::Repeated(set) => {
                let size = set.chars().count();
                let c = set.chars().nth(at % size)?;
                // Longer ones were not compared with Word.
                (n <= 200).then(|| c.to_string().repeat(at / size + 1))
            }
            Self::Cycle(set) => set.chars().nth(at % set.chars().count()).map(String::from),
            Self::Enclosed(set) => Some(match set.chars().nth(at) {
                Some(c) => c.to_string(),
                None => n.to_string(),
            }),
            Self::Counting(c) => Some(c.write(n)),
            Self::ShortCounting(c) if n < 100 => Some(c.write(n)),
            Self::ShortCounting(c) => Some(digits(c.digits, n)),
            Self::KoreanLegal if n >= 100 => Some(KOREAN.write(n)),
            Self::KoreanLegal => {
                const ONES: [&str; 10] = [
                    "", "하나", "둘", "셋", "넷", "다섯", "여섯", "일곱", "여덟", "아홉",
                ];
                const TENS: [&str; 10] = [
                    "", "열", "스물", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔",
                ];
                let n = n as usize;
                Some(format!("{}{}", TENS.get(n / 10)?, ONES[n % 10]))
            }
            _ => None,
        }
    }
}

impl Counting {
    fn write(&self, n: u32) -> String {
        let mut out = String::new();
        let mut gap = false;
        for place in (0..=3).rev() {
            let digit = n / 10_u32.pow(place) % 10;
            if digit == 0 {
                gap = !out.is_empty();
                continue;
            }
            if take(&mut gap) && self.zero {
                out.extend(self.digits.chars().next());
            }
            let sign = place.checked_sub(1).map(|p| self.powers[p as usize]);
            let bare = digit == 1
                && sign.is_some()
                && match self.one {
                    One::Always => false,
                    One::NotInTeens => n < 20,
                    One::Never => true,
                };
            if !bare {
                out.extend(self.digits.chars().nth(digit as usize));
            }
            out.push_str(sign.unwrap_or_default());
        }
        out
    }
}

fn digits(set: &str, n: u32) -> String {
    let n = n.to_string();
    let digit = |b: u8| set.chars().nth(usize::from(b - b'0'));
    n.bytes().filter_map(digit).collect()
}

fn roman(mut n: u32) -> String {
    const SIGNS: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (value, sign) in SIGNS {
        out.push_str(&sign.repeat((n / value) as usize));
        n %= value;
    }
    out
}

/// One level of a list (`w:lvl`).
#[derive(PartialEq)]
struct Level {
    /// Word shows no number for it, nor for a level that has its number.
    broken: bool,
    start: u32,
    format: Format,
    text: String,
    /// `w:lvlRestart`: 0 for never, else the 1-based level whose use restarts this one.
    restart: Option<usize>,
    /// Every number in the text is decimal (`w:isLgl`).
    legal: bool,
    /// The paragraph style that puts a paragraph on this level.
    style: Option<String>,
    /// The text is in a font of symbols.
    symbols: bool,
    /// The number is in capitals (`w:caps`).
    caps: bool,
    /// The number is hidden (`w:vanish`).
    hidden: bool,
}

/// A `w:num`: a definition, and the levels it changes.
struct List {
    /// The `w:abstractNumId` that has the levels.
    definition: u32,
    /// The `w:abstractNumId` that has the counts. Lists of one definition share them.
    counts: u32,
    starts: BTreeMap<usize, u32>,
    levels: BTreeMap<usize, Level>,
}

#[derive(Default)]
struct Definition {
    levels: BTreeMap<usize, Level>,
    /// The numbering style that has the levels instead (`w:numStyleLink`).
    link: Option<String>,
    /// `w:nsid`. Definitions with the same one are the same to Word.
    same_as: Option<String>,
}

#[derive(Default)]
struct StyleList {
    /// `w:caps`
    caps: Option<bool>,
    based_on: Option<String>,
    num_id: Option<u32>,
    level: Option<u8>,
}

#[derive(Default)]
pub struct Numbering {
    definitions: HashMap<u32, Definition>,
    lists: HashMap<u32, List>,
    styles: HashMap<String, StyleList>,
    /// The style of a paragraph that names none.
    default_style: Option<String>,
}

fn number<T: std::str::FromStr>(e: &BytesStart, name: &str) -> Result<Option<T>, ParseError> {
    Ok(attr(e, name)?.and_then(|v| v.trim().parse().ok()))
}

fn is_on(e: &BytesStart) -> Result<bool, ParseError> {
    let val = attr(e, "val")?;
    Ok(!matches!(val.as_deref(), Some("0" | "false" | "off")))
}

/// Whether the text of a level has only the numbers of its own level and those above, in order.
/// Word shows nothing for others, or leaves out a part.
fn well_formed(text: &str, at: usize) -> bool {
    let mut last = 0;
    text.split('%').skip(1).all(|part| {
        let level = part.chars().next().and_then(|c| c.to_digit(10));
        let shown = level.map_or(0, |d| d as usize);
        let ok = shown > last && shown <= at + 1;
        last = shown;
        ok
    })
}

impl Numbering {
    pub fn parse(numbering_xml: &str, styles_xml: &str) -> Result<Self, ParseError> {
        let mut out = Self::default();
        out.read_styles(styles_xml)?;
        out.read_lists(numbering_xml)?;
        out.join_definitions();
        // A linked definition has no levels of its own, so its lists use those of the style's.
        let linked = |list: &List| {
            let style = out.definitions.get(&list.definition)?.link.as_ref()?;
            let target = out.lists.get(&out.styles.get(style)?.num_id?)?;
            Some(target.definition)
        };
        let lists = out.lists.iter();
        let links: Vec<_> = lists
            .filter_map(|(id, l)| Some((*id, linked(l)?)))
            .collect();
        for (id, definition) in links {
            out.lists
                .entry(id)
                .and_modify(|l| l.definition = definition);
        }
        Ok(out)
    }

    /// Definitions with one `w:nsid` share their counts. If their levels differ, it is not known
    /// what Word shows, so their lists show nothing.
    fn join_definitions(&mut self) {
        let mut first: BTreeMap<&str, u32> = BTreeMap::new();
        let mut ids: Vec<_> = self.definitions.keys().copied().collect();
        ids.sort_unstable();
        let mut joined = HashMap::new();
        for id in ids {
            let definition = &self.definitions[&id];
            let Some(nsid) = definition.same_as.as_deref() else {
                continue;
            };
            let to = *first.entry(nsid).or_insert(id);
            let same = self.definitions[&to].levels == definition.levels
                && self.definitions[&to].link == definition.link;
            joined.insert(id, same.then_some(to));
        }
        let unknown: HashSet<_> = joined
            .iter()
            .filter(|(_, to)| to.is_none())
            .filter_map(|(id, _)| self.definitions[id].same_as.clone())
            .collect();
        self.lists.retain(|_, list| {
            if let Some(Some(to)) = joined.get(&list.counts) {
                list.counts = *to;
            }
            let definition = self.definitions.get(&list.definition);
            let nsid = definition.and_then(|d| d.same_as.as_ref());
            !nsid.is_some_and(|nsid| unknown.contains(nsid))
        });
    }

    fn read_styles(&mut self, xml: &str) -> Result<(), ParseError> {
        let mut r = Reader::from_str(xml);
        r.config_mut().expand_empty_elements = true;
        let mut id = String::new();
        // The old properties of a tracked change are in here too.
        let mut old = false;
        loop {
            match r.read_event()? {
                Event::Eof => return Ok(()),
                Event::Start(e) => {
                    let tag = e.local_name();
                    if tag.as_ref() == "style" {
                        id = attr(&e, "styleId")?.unwrap_or_default();
                        let paragraph = attr(&e, "type")?.as_deref() == Some("paragraph");
                        let default = attr(&e, "default")?;
                        if paragraph && matches!(default.as_deref(), Some("1" | "true" | "on")) {
                            self.default_style = Some(id.clone());
                        }
                        self.styles.insert(id.clone(), StyleList::default());
                    }
                    let Some(style) = self.styles.get_mut(&id).filter(|_| !old) else {
                        continue;
                    };
                    match tag.as_ref() {
                        "basedOn" => style.based_on = attr(&e, "val")?,
                        "numId" => style.num_id = number(&e, "val")?,
                        "ilvl" => style.level = number(&e, "val")?,
                        "caps" => style.caps = Some(is_on(&e)?),
                        "pPrChange" => old = true,
                        _ => {}
                    }
                }
                Event::End(e) => match e.local_name().as_ref() {
                    "pPrChange" => old = false,
                    "style" => id.clear(),
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn read_lists(&mut self, xml: &str) -> Result<(), ParseError> {
        let mut r = Reader::from_str(xml);
        r.config_mut().expand_empty_elements = true;
        let mut definition: Option<(u32, Definition)> = None;
        let mut list: Option<(u32, List)> = None;
        // The level of the open `w:lvlOverride`.
        let mut changed: Option<usize> = None;
        let mut level: Option<(usize, Level)> = None;
        // The first `w:numFmt` of a level. A second is a fallback that Word does not use.
        let mut has_format = false;
        loop {
            let event = r.read_event()?;
            match &event {
                Event::Eof => return Ok(()),
                Event::Start(e) => match e.local_name().as_ref() {
                    "abstractNum" => {
                        let id = number(e, "abstractNumId")?;
                        definition = id.map(|id| (id, Definition::default()));
                    }
                    "num" => {
                        list = number(e, "numId")?.map(|id| {
                            let list = List {
                                definition: u32::MAX,
                                counts: u32::MAX,
                                starts: BTreeMap::new(),
                                levels: BTreeMap::new(),
                            };
                            (id, list)
                        });
                    }
                    "lvlOverride" => changed = number(e, "ilvl")?,
                    "lvl" => {
                        has_format = false;
                        level = number(e, "ilvl")?.map(|at| {
                            let level = Level {
                                broken: false,
                                start: 0,
                                format: Format::Decimal,
                                text: String::new(),
                                restart: None,
                                legal: false,
                                style: None,
                                symbols: false,
                                caps: false,
                                hidden: false,
                            };
                            (at, level)
                        });
                    }
                    tag => {
                        if let Some((_, level)) = &mut level {
                            match tag {
                                "start" => level.start = number(e, "val")?.unwrap_or(0),
                                "numFmt" if !has_format => {
                                    has_format = true;
                                    let name = attr(e, "val")?.unwrap_or_default();
                                    level.format = Format::named(&name);
                                }
                                "lvlRestart" => level.restart = number(e, "val")?,
                                "isLgl" => level.legal = is_on(e)?,
                                "pStyle" => level.style = attr(e, "val")?,
                                "lvlText" => {
                                    let text = attr(e, "val")?.unwrap_or_default();
                                    if text.chars().nth(MAX_TEXT_CHARS).is_none() {
                                        level.text = text;
                                    }
                                }
                                "caps" => level.caps = is_on(e)?,
                                "vanish" => level.hidden = is_on(e)?,
                                "rFonts" => {
                                    level.symbols = attr(e, "ascii")?.is_some_and(|font| {
                                        ["Symbol", "Wingdings", "Webdings"]
                                            .iter()
                                            .any(|symbols| font.starts_with(symbols))
                                    });
                                }
                                _ => {}
                            }
                        } else if let Some((_, list)) = &mut list {
                            match (tag, changed) {
                                ("abstractNumId", _) => {
                                    list.definition = number(e, "val")?.unwrap_or(u32::MAX);
                                    list.counts = list.definition;
                                }
                                ("startOverride", Some(at)) => {
                                    list.starts.insert(at, number(e, "val")?.unwrap_or(0));
                                }
                                _ => {}
                            }
                        } else if let Some((_, definition)) = &mut definition {
                            match tag {
                                "numStyleLink" => definition.link = attr(e, "val")?,
                                "nsid" => definition.same_as = attr(e, "val")?,
                                _ => {}
                            }
                        }
                    }
                },
                _ => {}
            }
            if let Event::End(e) = &event {
                match e.local_name().as_ref() {
                    "abstractNum" => self.definitions.extend(definition.take()),
                    "num" => self.lists.extend(list.take()),
                    "lvlOverride" => changed = None,
                    "lvl" => {
                        if let Some((at, level)) = &mut level {
                            let restart = level.restart.is_some_and(|r| r > 0 && r >= *at);
                            level.broken = restart || !well_formed(&level.text, *at);
                        }
                        let levels = match (&mut list, &mut definition) {
                            (Some((_, list)), _) => &mut list.levels,
                            (None, Some((_, definition))) => &mut definition.levels,
                            (None, None) => continue,
                        };
                        levels.extend(level.take());
                    }
                    _ => {}
                }
            }
        }
    }

    fn level<'a>(&'a self, list: &'a List, at: usize) -> Option<&'a Level> {
        let own = list.levels.get(&at);
        own.or_else(|| self.definitions.get(&list.definition)?.levels.get(&at))
    }

    /// The style of a paragraph and those it is based on.
    fn chain<'a>(&'a self, style: Option<&str>) -> Vec<(&'a String, &'a StyleList)> {
        let mut styles = Vec::new();
        let named = style.filter(|id| self.styles.contains_key(*id));
        let mut next = named.or(self.default_style.as_deref());
        while let Some((id, style)) = next.and_then(|id| self.styles.get_key_value(id)) {
            styles.push((id, style));
            if styles.len() == MAX_STYLE_DEPTH {
                break;
            }
            next = style.based_on.as_deref();
        }
        styles
    }

    /// The list and level of a paragraph, from its style and the `w:numPr` of its own.
    pub fn place(
        &self,
        style: Option<&str>,
        num_id: Option<u32>,
        level: Option<u8>,
    ) -> Option<(u32, u8)> {
        let mut styles = self.chain(style);
        if let Some(at) = styles.iter().position(|(_, s)| s.num_id.is_some()) {
            styles.truncate(at + 1);
        }
        let of_styles = || styles.last()?.1.num_id;
        let num_id = num_id.or_else(of_styles).filter(|id| *id > 0)?;
        let level = level.or_else(|| styles.iter().find_map(|(_, style)| style.level));
        if level.is_none() {
            // The level of a style is its `w:ilvl`, or 0. Word does not number the paragraph when
            // the list has the style on another level.
            let list = self.lists.get(&num_id);
            let linked = |at| self.level(list?, at)?.style.as_ref();
            let other = |at| styles.iter().any(|(id, _)| linked(at) == Some(*id));
            if !other(0) && (1..LEVELS).any(other) {
                return None;
            }
        }
        Some((num_id, level.unwrap_or(0).min(LEVELS as u8 - 1)))
    }

    /// Whether a style writes its text in capitals.
    pub fn caps(&self, style: Option<&str>) -> bool {
        let styles = self.chain(style);
        let caps = styles.iter().find_map(|(_, style)| style.caps);
        caps.unwrap_or(false)
    }

    pub fn counters(&self) -> Counters<'_> {
        Counters {
            numbering: self,
            counts: HashMap::new(),
            restarted: HashSet::new(),
        }
    }
}

/// What Word shows before a paragraph of a list, or before a note.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub text: String,
    /// It is a count that belongs in the index. A bullet names nothing, and people ask for what a
    /// note says, not for its number.
    pub counted: bool,
}

/// The number of the next footnote, or of the next endnote (ADR-141). Empty when it is not known
/// for sure.
#[derive(Default)]
pub struct NoteNumbers(Option<(Format, u32)>);

impl NoteNumbers {
    /// `kind` is "footnote" or "endnote".
    pub fn parse(kind: &str, document_xml: &str, settings_xml: &str) -> Result<Self, ParseError> {
        let tag = format!("{kind}Pr");
        let mut all = NoteSettings::default();
        all.read(settings_xml, &tag)?;
        let mut formats = take(&mut all.formats);
        if formats.is_empty() {
            // The standard says decimal for both, but Word numbers endnotes i, ii, iii.
            let format = if kind == "endnote" {
                "lowerRoman"
            } else {
                "decimal"
            };
            formats.push(format.to_owned());
        }
        // Few documents need the second read.
        if all.by_section || document_xml.contains(&tag) {
            all.read(document_xml, &tag)?;
        }
        // The formats of the sections come before the one of the whole document.
        if !all.formats.is_empty() && all.formats.len() >= all.sections {
            formats = all.formats;
        } else {
            formats.append(&mut all.formats);
        }
        let known = !all.unknown
            && !(all.by_section && all.sections > 1)
            && formats.iter().all(|f| *f == formats[0]);
        Ok(Self(known.then(|| (Format::named(&formats[0]), 1))))
    }

    pub fn next(&mut self) -> Option<Marker> {
        let (format, n) = self.0?;
        self.0 = Some((format, n + 1));
        let text = format.write(n)?;
        Some(Marker {
            text,
            counted: false,
        })
    }

    /// The numbers from here on are not known.
    pub fn stop(&mut self) {
        self.0 = None;
    }
}

/// What `w:footnotePr` or `w:endnotePr` says about the numbers, in one place or in several.
#[derive(Default)]
struct NoteSettings {
    formats: Vec<String>,
    sections: usize,
    /// The numbers start again in each section.
    by_section: bool,
    /// They start again on each page, or not at 1.
    unknown: bool,
}

impl NoteSettings {
    fn read(&mut self, xml: &str, tag: &str) -> Result<(), ParseError> {
        let mut r = Reader::from_str(xml);
        r.config_mut().expand_empty_elements = true;
        let mut inside = false;
        loop {
            match r.read_event()? {
                Event::Eof => return Ok(()),
                Event::End(e) if e.local_name().as_ref() == tag => inside = false,
                Event::Start(e) => {
                    let val = attr(&e, "val")?.unwrap_or_default();
                    match e.local_name().as_ref() {
                        "sectPr" => self.sections += 1,
                        name if name == tag => inside = true,
                        "numFmt" if inside => self.formats.push(val),
                        "numRestart" if inside => {
                            self.by_section |= val == "eachSect";
                            self.unknown |= val == "eachPage";
                        }
                        "numStart" if inside => self.unknown |= val != "1",
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

/// The counts at one point of a document.
pub struct Counters<'a> {
    numbering: &'a Numbering,
    /// The last number of each level, by definition. `None` when it starts again.
    counts: HashMap<u32, [Option<u32>; LEVELS]>,
    /// Lists whose own starts have been used. Word does so once, for the first level that has one.
    restarted: HashSet<u32>,
}

impl Counters<'_> {
    /// Counts the next paragraph of a list and returns its marker. Call it for every numbered
    /// paragraph, in order, also when the number is not shown.
    pub fn next(&mut self, num_id: u32, level: u8) -> Option<Marker> {
        let at = usize::from(level);
        let list = self.numbering.lists.get(&num_id)?;
        let counts = self.counts.entry(list.counts).or_default();
        let start = |at: usize| {
            // A level that the list replaces has its own start.
            let own = list
                .starts
                .get(&at)
                .filter(|_| !list.levels.contains_key(&at));
            own.copied()
                .or_else(|| Some(self.numbering.level(list, at)?.start))
        };
        if list.starts.contains_key(&at) && self.restarted.insert(num_id) {
            *counts.get_mut(at)? = None;
        }
        // The levels above that had no paragraph count as used, so their next number is the second.
        for (above, count) in counts.iter_mut().enumerate().take(at) {
            *count = count.or_else(|| start(above));
        }
        *counts.get_mut(at)? = match counts[at] {
            Some(last) => Some(last.saturating_add(1)),
            None => start(at),
        };
        for (deeper, count) in counts.iter_mut().enumerate().skip(at + 1) {
            let level = self.numbering.level(list, deeper);
            let restart = level.and_then(|l| l.restart).filter(|r| *r <= deeper);
            if at < restart.unwrap_or(deeper) {
                *count = None;
            }
        }
        let level = |at| self.numbering.level(list, at).filter(|l| !l.broken);
        let own = level(at).filter(|l| !l.hidden)?;
        if own.format == Format::Bullet {
            let private = |c| matches!(c, '\u{e000}'..='\u{f8ff}');
            let text = if own.symbols || own.text.contains(private) {
                "•"
            } else {
                own.text.trim()
            };
            return (!text.is_empty() && !text.contains('%')).then(|| Marker {
                text: text.to_owned(),
                counted: false,
            });
        }
        let mut out = String::new();
        let mut parts = own.text.split('%');
        out.extend(parts.next());
        for part in parts {
            let mut part = part.chars();
            let shown = part.next()?.to_digit(10)?.checked_sub(1)? as usize;
            let format = level(shown)?.format;
            let format = if own.legal && format != Format::DecimalZero {
                Format::Decimal
            } else {
                format
            };
            out.push_str(&format.write(counts[shown]?)?);
            out.push_str(part.as_str());
        }
        let out = out.trim();
        let text = if own.caps {
            out.to_uppercase()
        } else {
            out.to_owned()
        };
        (!text.is_empty()).then(|| Marker {
            text,
            counted: own.text.contains('%'),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(at: usize, format: &str, text: &str, more: &str) -> String {
        format!(
            r#"<w:lvl w:ilvl="{at}"><w:start w:val="1"/><w:numFmt w:val="{format}"/>{more}<w:lvlText w:val="{text}"/></w:lvl>"#
        )
    }

    fn definition(id: u32, inner: &str) -> String {
        format!(r#"<w:abstractNum w:abstractNumId="{id}">{inner}</w:abstractNum>"#)
    }

    fn list(id: u32, definition: u32, over: &str) -> String {
        format!(r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{definition}"/>{over}</w:num>"#)
    }

    fn start_at(at: usize, start: u32) -> String {
        format!(
            r#"<w:lvlOverride w:ilvl="{at}"><w:startOverride w:val="{start}"/></w:lvlOverride>"#
        )
    }

    fn numbering(lists: &str, styles: &str) -> Numbering {
        Numbering::parse(
            &format!("<w:numbering>{lists}</w:numbering>"),
            &format!("<w:styles>{styles}</w:styles>"),
        )
        .unwrap()
    }

    /// The number of each paragraph, given as its list and level, or "" when it is not shown.
    fn count(numbering: &Numbering, paragraphs: &[(u32, u8)]) -> Vec<String> {
        let mut counters = numbering.counters();
        let numbers = paragraphs.iter().map(|&(id, at)| counters.next(id, at));
        numbers
            .map(|marker| marker.map_or(String::new(), |m| m.text))
            .collect()
    }

    fn of_one(levels: &[String], order: &[u8]) -> Vec<String> {
        let lists = definition(0, &levels.concat()) + &list(1, 0, "");
        let order: Vec<_> = order.iter().map(|at| (1, *at)).collect();
        count(&numbering(&lists, ""), &order)
    }

    fn three(more: &str) -> Vec<String> {
        vec![
            level(0, "decimal", "%1.", ""),
            level(1, "decimal", "%1.%2", ""),
            level(2, "decimal", "%1.%2.%3", more),
        ]
    }

    #[test]
    fn formats_are_written_as_word_does() {
        for (name, numbers) in [
            ("decimal", "1 2 10 21 100"),
            ("decimalZero", "01 02 10 21 100"),
            ("lowerRoman", "i ii x xxi c"),
            ("upperRoman", "I II X XXI C"),
            ("lowerLetter", "a b j u vvvv"),
            ("upperLetter", "A B J U VVVV"),
            ("ganada", "가 나 차 사 나"),
            ("chosung", "ㄱ ㄴ ㅊ ㅅ ㄴ"),
            ("decimalEnclosedCircle", "① ② ⑩ 21 100"),
            ("decimalEnclosedCircleChinese", "① ② ⑩ 21 100"),
            ("ideographEnclosedCircle", "㈠ ㈡ ㈩ 21 100"),
            ("koreanDigital", "일 이 일영 이일 일영영"),
            ("koreanDigital2", "一 二 一零 二一 一零零"),
            ("koreanCounting", "일 이 십 이십일 백"),
            ("koreanLegal", "하나 둘 열 스물하나 백"),
            ("chineseCounting", "一 二 十 二十一 一○○"),
            ("chineseCountingThousand", "一 二 十 二十一 一百"),
            ("chineseLegalSimplified", "壹 贰 壹拾 贰拾壹 壹佰"),
            ("taiwaneseCounting", "一 二 十 二十一 一○○"),
            ("taiwaneseCountingThousand", "一 二 十 二十一 一百"),
            ("taiwaneseDigital", "一 二 一○ 二一 一○○"),
            ("ideographDigital", "一 二 一〇 二一 一〇〇"),
            ("ideographLegalTraditional", "壹 貳 壹拾 貳拾壹 壹佰"),
            ("japaneseCounting", "一 二 十 二十一 百"),
            ("japaneseDigitalTenThousand", "一 二 一〇 二一 一〇〇"),
            ("japaneseLegal", "壱 弐 壱拾 弐拾壱 壱百"),
        ] {
            let format = Format::named(name);
            let written = [1, 2, 10, 21, 100].map(|n| format.write(n).unwrap_or("-".into()));
            assert_eq!(written.join(" "), numbers, "{name}");
        }
        for (name, n, number) in [
            ("decimalEnclosedCircle", 15, "⑮"),
            ("decimalEnclosedCircle", 16, "16"),
            ("decimalEnclosedCircleChinese", 11, "11"),
            ("ganada", 15, "가"),
            ("chineseCountingThousand", 105, "一百〇五"),
            ("chineseCountingThousand", 1010, "一千〇一十"),
            ("taiwaneseCountingThousand", 105, "一百零五"),
            ("ideographLegalTraditional", 1011, "壹仟零壹拾壹"),
            ("koreanLegal", 2026, "이천이십육"),
            ("koreanCounting", 1111, "천백십일"),
            ("japaneseCounting", 1111, "千百十一"),
            ("upperRoman", 2026, "MMXXVI"),
            ("decimal", 32_767, "32767"),
        ] {
            let written = Format::named(name).write(n);
            assert_eq!(written.as_deref(), Some(number), "{name} {n}");
        }
        for name in ["koreanCounting", "koreanDigital", "chineseCounting"] {
            assert_eq!(Format::named(name).write(10_000), None, "{name}");
        }
    }

    #[test]
    fn a_number_with_an_unknown_part_is_blank_but_counted() {
        let levels = [
            level(0, "ordinalText", "%1.", ""),
            level(1, "decimal", "%1.%2", ""),
            level(2, "decimal", "%2.%3", ""),
            level(3, "decimal", "%1.%4", "<w:isLgl/>"),
        ];
        let numbers = of_one(&levels, &[0, 0, 1, 1, 2, 3]);
        assert_eq!(numbers, ["", "", "", "", "2.1", "2.1"]);
        // Word shows the first form of the format, and an older reader the fallback.
        let custom = r#"<w:lvl w:ilvl="0"><w:start w:val="1"/><mc:AlternateContent><mc:Choice Requires="w14"><w:numFmt w:val="custom" w:format="001, 002, 003, ..."/></mc:Choice><mc:Fallback><w:numFmt w:val="decimal"/></mc:Fallback></mc:AlternateContent><w:lvlText w:val="%1."/></w:lvl>"#;
        assert_eq!(of_one(&[custom.into()], &[0]), [""]);
        // An undefined level, and an undefined list.
        assert_eq!(of_one(&three("")[..1], &[0, 1, 0]), ["1.", "", "2."]);
        assert_eq!(count(&numbering("", ""), &[(1, 0)]), [""]);
        assert_eq!(count(&numbering("", ""), &[(1, 200)]), [""]);
    }

    #[test]
    fn levels_restart_as_they_say() {
        let order = [0, 1, 2, 2, 1, 2, 0, 1, 2];
        let shown = |more: &str| of_one(&three(more), &order).join(" ");
        assert_eq!(shown(""), "1. 1.1 1.1.1 1.1.2 1.2 1.2.1 2. 2.1 2.1.1");
        let restart = |at: u32| shown(&format!(r#"<w:lvlRestart w:val="{at}"/>"#));
        assert_eq!(restart(0), "1. 1.1 1.1.1 1.1.2 1.2 1.2.3 2. 2.1 2.1.4");
        assert_eq!(restart(1), "1. 1.1 1.1.1 1.1.2 1.2 1.2.3 2. 2.1 2.1.1");
        // Word shows no number for a level that names the one right above, itself, or a deeper one.
        for at in [2, 3, 5] {
            assert_eq!(restart(at), "1. 1.1   1.2  2. 2.1 ");
        }
    }

    #[test]
    fn a_level_above_that_was_skipped_counts_as_used() {
        let shown = |order: &[u8]| of_one(&three(""), order).join(" ");
        assert_eq!(
            shown(&[2, 2, 1, 2, 0, 1, 2]),
            "1.1.1 1.1.2 1.2 1.2.1 2. 2.1 2.1.1"
        );
        assert_eq!(shown(&[0, 2, 1, 0, 0, 2]), "1. 1.1.1 1.2 2. 3. 3.1.1");
    }

    #[test]
    fn a_list_uses_its_own_starts_once() {
        let two = |over: &str| {
            let lists = definition(0, &three("").concat()) + &list(1, 0, "") + &list(2, 0, over);
            let order = [
                (1, 0),
                (1, 0),
                (1, 1),
                (2, 1),
                (2, 1),
                (2, 0),
                (2, 1),
                (1, 0),
            ];
            count(&numbering(&lists, ""), &order).join(" ")
        };
        assert_eq!(
            two(&(start_at(0, 1) + &start_at(1, 1))),
            "1. 2. 2.1 2.1 2.2 3. 3.1 4."
        );
        assert_eq!(two(&start_at(0, 7)), "1. 2. 2.1 2.2 2.3 7. 7.1 8.");
        assert_eq!(two(&start_at(1, 4)), "1. 2. 2.1 2.4 2.5 3. 3.4 4.");
        // The start of a level that the list replaces wins.
        let replaced = level(1, "decimal", "(%2)", "");
        let over = format!(
            r#"<w:lvlOverride w:ilvl="1"><w:startOverride w:val="9"/>{replaced}</w:lvlOverride>"#
        );
        assert_eq!(two(&over), "1. 2. 2.1 (1) (2) 3. (1) 4.");
    }

    #[test]
    fn definitions_with_one_nsid_are_the_same() {
        let nsid = r#"<w:nsid w:val="2ABCDEF1"/>"#;
        let shown = |second: &str| {
            let lists = definition(0, &(nsid.to_owned() + &three("").concat()))
                + &definition(1, &(nsid.to_owned() + second))
                + &list(1, 0, "")
                + &list(2, 1, "");
            count(&numbering(&lists, ""), &[(1, 0), (1, 0), (2, 0)]).join(" ")
        };
        assert_eq!(shown(&three("").concat()), "1. 2. 3.");
        // Not compared with Word, so blank.
        assert_eq!(shown(&level(0, "upperRoman", "%1.", "")), "  ");
    }

    #[test]
    fn a_level_without_a_start_begins_at_zero() {
        let text = r#"<w:lvl w:ilvl="0"><w:lvlText w:val="%1."/></w:lvl>"#;
        assert_eq!(of_one(&[text.into()], &[0, 0]), ["0.", "1."]);
    }

    #[test]
    fn lists_of_one_definition_share_their_counts() {
        let replaced = level(0, "upperLetter", "(%1)", "");
        let lists = definition(0, &three("").concat())
            + &list(1, 0, "")
            + &list(2, 0, "")
            + &list(3, 0, &(start_at(0, 7) + &start_at(1, 4)))
            + &list(
                4,
                0,
                &format!(r#"<w:lvlOverride w:ilvl="0">{replaced}</w:lvlOverride>"#),
            );
        let lists = numbering(&lists, "");
        let paragraphs = [
            (1, 0),
            (2, 0),
            (3, 0),
            (3, 1),
            (3, 0),
            (3, 1),
            (1, 0),
            (4, 0),
            (4, 1),
        ];
        let numbers = count(&lists, &paragraphs);
        assert_eq!(
            numbers,
            ["1.", "2.", "7.", "7.4", "8.", "8.4", "9.", "(J)", "J.1"]
        );
    }

    #[test]
    fn legal_numbers_are_decimal() {
        let levels = [
            level(0, "upperRoman", "제%1조", ""),
            level(1, "decimalZero", "%1.%2", ""),
            level(2, "ganada", "%1.%2.%3", "<w:isLgl/>"),
        ];
        assert_eq!(of_one(&levels, &[0, 1, 2]), ["제I조", "I.01", "1.01.1"]);
    }

    #[test]
    fn the_text_around_a_number_is_kept() {
        let levels = [level(
            0,
            "lowerRoman",
            "Art. %1: 100",
            "<w:rPr><w:caps/></w:rPr>",
        )];
        assert_eq!(of_one(&levels, &[0]), ["ART. I: 100"]);
        // Word leaves out these numbers, or a part of them.
        for text in ["100%", "%1%", "%0", "%x %1", "%2", "%1 %1"] {
            assert_eq!(
                of_one(&[level(0, "decimal", text, "")], &[0]),
                [""],
                "{text}"
            );
        }
        assert_eq!(of_one(&[level(0, "bullet", "%1", "")], &[0]), [""]);
        let hidden = [level(0, "decimal", "%1.", "<w:rPr><w:vanish/></w:rPr>")];
        assert_eq!(of_one(&hidden, &[0]), [""]);
        assert_eq!(of_one(&[level(0, "decimal", "", "")], &[0]), [""]);
        let long = "x".repeat(MAX_TEXT_CHARS + 1);
        assert_eq!(of_one(&[level(0, "decimal", &long, "")], &[0]), [""]);
    }

    #[test]
    fn bullets_of_a_symbol_font_are_dots() {
        let font = |name: &str| format!(r#"<w:rPr><w:rFonts w:ascii="{name}"/></w:rPr>"#);
        for (text, font, shown) in [
            ("\u{f0b7}", font("Symbol"), "•"),
            ("l", font("Wingdings 2"), "•"),
            ("o", font("Courier New"), "o"),
            ("※", String::new(), "※"),
        ] {
            assert_eq!(of_one(&[level(0, "bullet", text, &font)], &[0]), [shown]);
        }
        let levels = [
            level(0, "bullet", "-", ""),
            level(1, "decimal", "%1.%2", ""),
        ];
        assert_eq!(of_one(&levels, &[0, 1]), ["-", ""]);
    }

    #[test]
    fn only_a_marker_with_a_count_is_a_number() {
        for (format, text, counted) in [
            ("bullet", "•", false),
            ("decimal", "Note", false),
            ("decimal", "제%1조", true),
        ] {
            let lists = definition(0, &level(0, format, text, "")) + &list(1, 0, "");
            let marker = numbering(&lists, "").counters().next(1, 0).unwrap();
            assert_eq!(marker.counted, counted, "{text}");
        }
    }

    #[test]
    fn styles_put_paragraphs_in_lists() {
        let style = |id: &str, based_on: &str, inner: &str| {
            format!(
                r#"<w:style w:type="paragraph" w:styleId="{id}"><w:basedOn w:val="{based_on}"/><w:pPr>{inner}<w:pPrChange><w:pPr><w:numPr><w:numId w:val="9"/></w:numPr></w:pPr></w:pPrChange></w:pPr></w:style>"#
            )
        };
        let linked =
            |at, id: &str| level(at, "decimal", "%1", &format!(r#"<w:pStyle w:val="{id}"/>"#));
        let lists = definition(
            0,
            &(linked(0, "One") + &linked(1, "Two") + &linked(2, "Four")),
        ) + &list(1, 0, "");
        let styles = style("One", "", r#"<w:numPr><w:numId w:val="1"/></w:numPr>"#)
            + &style("Two", "One", r#"<w:numPr><w:ilvl w:val="4"/></w:numPr>"#)
            + &style("Three", "One", r#"<w:numPr><w:ilvl w:val="2"/></w:numPr>"#)
            + &style("Child", "Two", "")
            + &style("Four", "", r#"<w:numPr><w:numId w:val="1"/></w:numPr>"#)
            + &style("Off", "One", r#"<w:numPr><w:numId w:val="0"/></w:numPr>"#)
            + &style("LoopA", "LoopB", "")
            + &style("LoopB", "LoopA", "");
        let n = numbering(&lists, &styles);
        for (style, num_id, level, place) in [
            (Some("One"), None, None, Some((1, 0))),
            // Its own level wins over the one that the list gives it.
            (Some("Two"), None, None, Some((1, 4))),
            (Some("Three"), None, None, Some((1, 2))),
            (Some("Child"), None, None, Some((1, 4))),
            // The list has it on level 1, and it does not say so itself.
            (Some("Four"), None, None, None),
            (Some("Four"), None, Some(1), Some((1, 1))),
            (Some("Off"), None, None, None),
            (Some("LoopA"), None, None, None),
            (Some("Missing"), None, None, None),
            (None, None, None, None),
            (Some("One"), Some(0), None, None),
            (Some("One"), None, Some(3), Some((1, 3))),
            (Some("One"), Some(5), Some(2), Some((5, 2))),
            (None, Some(5), None, Some((5, 0))),
            (None, Some(5), Some(200), Some((5, 8))),
        ] {
            assert!(
                n.place(style, num_id, level) == place,
                "{style:?} {num_id:?} {level:?}"
            );
        }
    }

    #[test]
    fn a_numbering_style_has_the_levels_of_its_link() {
        let lists = definition(0, &three("").concat())
            + &definition(1, r#"<w:numStyleLink w:val="Outline"/>"#)
            + &list(1, 0, "")
            + &list(2, 1, "");
        let style = r#"<w:style w:type="numbering" w:styleId="Outline"><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>"#;
        assert_eq!(
            count(&numbering(&lists, style), &[(2, 0), (2, 1), (1, 0)]),
            ["1.", "1.1", "1."]
        );
    }
}
