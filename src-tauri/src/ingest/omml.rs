// SPDX-License-Identifier: GPL-3.0-or-later
//! Word equations (`m:oMath`) as text in one line, such as `(a+b)/c` or `∑_(i=1)^n x_i`.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::error::ParseError;
use super::parser::{attr, push_ref};

/// Elements nested deeper than this write only their text.
const MAX_DEPTH: usize = 64;

/// An open element. `m:e`, `m:num`, and the like end up in their parent's `args`.
#[derive(Default)]
struct Node {
    name: String,
    /// Text that belongs to no argument.
    text: String,
    args: Vec<(String, String)>,
    /// The `m:val` of each property that changes what is written.
    props: Vec<(String, String)>,
}

impl Node {
    fn arg(&self, name: &str) -> &str {
        let arg = self.args.iter().find(|(n, _)| n == name);
        arg.map_or("", |(_, text)| text.trim())
    }

    fn prop(&self, name: &str) -> Option<&str> {
        let prop = self.props.iter().find(|(n, _)| n == name);
        prop.map(|(_, val)| val.as_str())
    }

    fn all(&self, sep: &str) -> String {
        let args: Vec<&str> = self.args.iter().map(|(_, text)| text.trim()).collect();
        args.join(sep)
    }

    /// `_sub^sup`, without the ones that are empty.
    fn scripts(&self, sub: &str, sup: &str) -> String {
        [("_", sub), ("^", sup)]
            .iter()
            .filter(|(_, name)| !self.arg(name).is_empty())
            .map(|(mark, name)| format!("{mark}{}", group(self.arg(name))))
            .collect()
    }

    fn write(self, name: &str) -> String {
        let e = || group(self.arg("e"));
        // An accent goes on the character before it.
        let accent = |mark: &str| e() + mark;
        let chr = |name: &str, default: &'static str| match self.prop(name) {
            // The value is one character, or empty for none.
            Some(val) => val.chars().take(1).collect(),
            None => default.to_owned(),
        };
        let own = match name {
            "f" => {
                let bar = if self.prop("type") == Some("noBar") {
                    "¦"
                } else {
                    "/"
                };
                format!("{}{bar}{}", group(self.arg("num")), group(self.arg("den")))
            }
            "sSub" | "sSup" | "sSubSup" => e() + &self.scripts("sub", "sup"),
            "sPre" => format!("{}{}", self.scripts("sub", "sup"), e()),
            "limLow" => e() + &self.scripts("lim", ""),
            "limUpp" => e() + &self.scripts("", "lim"),
            "rad" => match self.arg("deg") {
                "" => format!("√({})", self.arg("e")),
                deg => format!("√[{deg}]({})", self.arg("e")),
            },
            "nary" => {
                let (op, limits) = (chr("chr", "∫"), self.scripts("sub", "sup"));
                let gap = if limits.is_empty() { "" } else { " " };
                format!("{op}{limits}{gap}{}", self.arg("e"))
            }
            "d" => {
                let inner = self.all(&chr("sepChr", "|"));
                format!("{}{inner}{}", chr("begChr", "("), chr("endChr", ")"))
            }
            "func" => format!("{} {}", self.arg("fName"), self.arg("e")),
            "m" => format!("[{}]", self.all("; ")),
            "mr" => self.all(", "),
            "eqArr" => self.all("; "),
            "acc" => accent(&chr("chr", "\u{302}")),
            "bar" if self.prop("pos") == Some("top") => accent("\u{305}"),
            "bar" => accent("\u{332}"),
            _ => String::new(),
        };
        own + &self.text
    }
}

/// Whether an element named `arg` is an argument of one named `parent`.
fn is_arg(parent: &str, arg: &str) -> bool {
    match arg {
        "num" | "den" => parent == "f",
        "sub" | "sup" => matches!(parent, "sSub" | "sSup" | "sSubSup" | "sPre" | "nary"),
        "deg" => parent == "rad",
        "lim" => matches!(parent, "limLow" | "limUpp"),
        "fName" => parent == "func",
        "mr" => parent == "m",
        "e" => matches!(
            parent,
            "sSub"
                | "sSup"
                | "sSubSup"
                | "sPre"
                | "nary"
                | "rad"
                | "limLow"
                | "limUpp"
                | "func"
                | "mr"
                | "eqArr"
                | "acc"
                | "bar"
                | "d"
        ),
        _ => false,
    }
}

/// `text` in parentheses, unless it reads as one thing already.
fn group(text: &str) -> String {
    let combining = |c| unicode_normalization::char::is_combining_mark(c);
    let word = |c: char| c.is_alphanumeric() || c == '.' || combining(c);
    if text.chars().all(word) || text.chars().count() == 1 || in_parentheses(text) {
        text.to_owned()
    } else {
        format!("({text})")
    }
}

/// Whether the first parenthesis closes at the very end.
fn in_parentheses(text: &str) -> bool {
    let mut depth = 0i32;
    text.starts_with('(')
        && text.char_indices().find_map(|(i, c)| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            (depth == 0).then_some(i + 1)
        }) == Some(text.len())
}

/// Reads up to the end of the open `m:oMath`. An element it does not know writes its text.
pub(super) fn read_math(r: &mut Reader<&[u8]>) -> Result<String, ParseError> {
    let mut stack = vec![Node::default()];
    // Open elements below `MAX_DEPTH`, which have no node.
    let mut flat = 0usize;
    // A malformed attribute counts as absent, so it cannot stop the file from being indexed.
    let prop = |stack: &mut [Node], e: &BytesStart| {
        if let ([.., node, props], Ok(Some(val))) = (stack, attr(e, "val")) {
            if props.name.ends_with("Pr") {
                node.props.push((e.local_name().as_ref().to_owned(), val));
            }
        }
    };
    loop {
        match r.read_event()? {
            Event::Start(e) => match e.local_name().as_ref() {
                // As in the text around it: no deleted text, no field codes.
                "del" | "moveFrom" | "instrText" | "delText" | "delInstrText" => {
                    r.read_to_end(e.name())?;
                }
                _ if stack.len() >= MAX_DEPTH => flat += 1,
                name => {
                    prop(&mut stack, &e);
                    stack.push(Node {
                        name: name.to_owned(),
                        ..Node::default()
                    });
                }
            },
            Event::Empty(e) => prop(&mut stack, &e),
            Event::Text(t) => {
                let in_t = flat > 0 || stack.last().is_some_and(|n| n.name == "t");
                let text = t.xml10_content();
                if let Some(node) = stack.last_mut().filter(|_| in_t || !text.trim().is_empty()) {
                    node.text.push_str(&text);
                }
            }
            Event::GeneralRef(g) => {
                if let Some(node) = stack.last_mut() {
                    push_ref(&mut node.text, &g)?;
                }
            }
            Event::End(_) if flat > 0 => flat -= 1,
            Event::End(_) if stack.len() > 1 => close(&mut stack),
            // The end of the equation, or of a file that never closes it.
            Event::End(_) | Event::Eof => {
                while stack.len() > 1 {
                    close(&mut stack);
                }
                return Ok(stack.pop().map(|n| n.text).unwrap_or_default());
            }
            _ => {}
        }
    }
}

/// Writes the innermost element into the one around it.
fn close(stack: &mut Vec<Node>) {
    let Some(mut node) = stack.pop() else { return };
    let name = std::mem::take(&mut node.name);
    let text = node.write(&name);
    if let Some(parent) = stack.last_mut() {
        if is_arg(&parent.name, &name) {
            parent.args.push((name, text));
        } else {
            parent.text.push_str(&text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn math(inner: &str) -> String {
        let xml = format!("<m:oMath>{inner}</m:oMath><after/>");
        let mut r = Reader::from_str(&xml);
        r.read_event().unwrap();
        let text = read_math(&mut r).unwrap();
        assert!(matches!(r.read_event().unwrap(), Event::Empty(_)));
        text
    }

    fn t(text: &str) -> String {
        format!("<m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>{text}</m:t></m:r>")
    }

    /// `name(args)`, each argument as its element, after the properties.
    fn el(name: &str, props: &[(&str, &str)], args: &[(&str, String)]) -> String {
        let props: String = props
            .iter()
            .map(|(n, v)| format!("<m:{n} m:val=\"{v}\"/>"))
            .collect();
        let args: String = args
            .iter()
            .map(|(n, body)| format!("<m:{n}>{body}</m:{n}>"))
            .collect();
        format!("<m:{name}><m:{name}Pr>{props}</m:{name}Pr>{args}</m:{name}>")
    }

    #[test]
    fn equations_are_written_in_one_line() {
        let sup = |e: &str, sup: &str| el("sSup", &[], &[("e", t(e)), ("sup", t(sup))]);
        let row = |a: &str, b: &str| format!("<m:e>{}</m:e><m:e>{}</m:e>", t(a), t(b));
        for (xml, want) in [
            (
                el("f", &[], &[("num", t("a+b")), ("den", t("c"))]),
                "(a+b)/c",
            ),
            (
                el(
                    "f",
                    &[("type", "noBar")],
                    &[("num", t("n")), ("den", t("k"))],
                ),
                "n¦k",
            ),
            (
                el(
                    "f",
                    &[],
                    &[("num", el("d", &[], &[("e", t("a+b"))])), ("den", t("2.5"))],
                ),
                "(a+b)/2.5",
            ),
            (sup("x", "2") + &t("+1"), "x^2+1"),
            (sup("a+b", "n-1"), "(a+b)^(n-1)"),
            (el("sSub", &[], &[("e", t("x")), ("sub", t("i"))]), "x_i"),
            (
                el(
                    "sSubSup",
                    &[],
                    &[("e", t("x")), ("sub", t("i")), ("sup", t("2"))],
                ),
                "x_i^2",
            ),
            (
                el(
                    "sPre",
                    &[],
                    &[("sub", t("6")), ("sup", t("14")), ("e", t("C"))],
                ),
                "_6^14C",
            ),
            (
                el(
                    "rad",
                    &[("degHide", "1")],
                    &[("deg", String::new()), ("e", t("x+1"))],
                ),
                "√(x+1)",
            ),
            (el("rad", &[], &[("deg", t("3")), ("e", t("x"))]), "√[3](x)"),
            (
                el(
                    "nary",
                    &[("chr", "∑")],
                    &[("sub", t("i=1")), ("sup", t("n")), ("e", sup("i", "2"))],
                ),
                "∑_(i=1)^n i^2",
            ),
            (
                el(
                    "nary",
                    &[],
                    &[("sub", t("0")), ("sup", t("1")), ("e", t("f dx"))],
                ),
                "∫_0^1 f dx",
            ),
            (
                el(
                    "func",
                    &[],
                    &[
                        (
                            "fName",
                            el("limLow", &[], &[("e", t("lim")), ("lim", t("x→0"))]),
                        ),
                        ("e", t("x")),
                    ],
                ),
                "lim_(x→0) x",
            ),
            (
                el(
                    "d",
                    &[("begChr", "["), ("endChr", "")],
                    &[("e", t("a")), ("e", t("b"))],
                ),
                "[a|b",
            ),
            (
                el("m", &[], &[("mr", row("1", "0")), ("mr", row("0", "1"))]),
                "[1, 0; 0, 1]",
            ),
            (
                el("eqArr", &[], &[("e", t("x=1")), ("e", t("y=2"))]),
                "x=1; y=2",
            ),
            (el("acc", &[], &[("e", t("x"))]), "x\u{302}"),
            (
                el("acc", &[("chr", "\u{303}")], &[("e", t("x"))]),
                "x\u{303}",
            ),
            (el("bar", &[("pos", "top")], &[("e", t("x"))]), "x\u{305}"),
            (t("a &lt; b &amp; c"), "a < b & c"),
        ] {
            assert_eq!(math(&xml), want);
        }
    }

    #[test]
    fn an_element_that_is_not_known_writes_its_text() {
        let xml = format!("<m:new><m:e>{}</m:e>\n <m:raw>b</m:raw></m:new>", t("a"));
        assert_eq!(math(&xml), "ab");
        // An argument in the wrong place, and a fraction without its parts.
        assert_eq!(
            math(&format!("<m:den>{}</m:den><m:f>{}</m:f>", t("x"), t("y"))),
            "x/y"
        );
        assert_eq!(math("<m:f m:bad></m:f>"), "/");
    }

    #[test]
    fn deleted_text_and_field_codes_stay_out() {
        let xml = format!(
            "{}<w:del>{}</w:del><w:ins>{}</w:ins><w:r><w:instrText>PAGE</w:instrText></w:r>",
            t("a"),
            t("-b"),
            t("+c"),
        );
        assert_eq!(math(&xml), "a+c");
    }

    #[test]
    fn deep_nesting_keeps_the_text() {
        let deep = 10_000;
        let xml = "<m:e>".repeat(deep) + &t("x") + &"</m:e>".repeat(deep);
        assert_eq!(math(&xml), "x");
    }

    #[test]
    fn a_malformed_equation() {
        let read = |xml: &str| {
            let mut r = Reader::from_str(xml);
            r.read_event().unwrap();
            read_math(&mut r)
        };
        // The file ends inside it.
        assert_eq!(read("<m:oMath><m:f><m:num><m:t>a</m:t>").unwrap(), "a/");
        assert!(matches!(
            read("<m:oMath><m:f></m:oMath>"),
            Err(ParseError::Xml(_))
        ));
    }
}
