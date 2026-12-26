//! SVG as text: its words for colouring and moving around, and a plain tree for rewriting it without losing anything.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// Brackets, slashes and equal signs.
    Mark,
    Tag,
    Name,
    /// With its quotes.
    Value,
    Text,
    Comment,
    Entity,
    /// Declarations, `<?…?>`, `<!…>` and CDATA.
    Other,
}

/// The words of a text that need not be well formed. White space between them is left out, but not inside text.
pub fn words(t: &str) -> Vec<(Range<usize>, Word)> {
    let b = t.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let until = |from: usize, end: &str| t[from..].find(end).map_or(t.len(), |k| from + k + end.len());
    while i < b.len() {
        if b[i] != b'<' {
            let end = t[i..].find('<').map_or(t.len(), |k| i + k);
            // Entities stand out from the text around them.
            let mut at = i;
            while at < end {
                let next = t[at..end].find('&').map_or(end, |k| at + k);
                if next > at {
                    out.push((at..next, Word::Text));
                }
                at = next;
                if at < end {
                    let stop = t[at..end]
                        .find([';', ' ', '\n'])
                        .map_or(end, |k| at + k + (b[at + k] == b';') as usize)
                        .max(at + 1);
                    out.push((at..stop, Word::Entity));
                    at = stop;
                }
            }
            i = end;
            continue;
        }
        let rest = &t[i..];
        if rest.starts_with("<!--") {
            let e = until(i + 4, "-->");
            out.push((i..e, Word::Comment));
            i = e;
        } else if rest.starts_with("<![CDATA[") {
            let e = until(i, "]]>");
            out.push((i..e, Word::Other));
            i = e;
        } else if rest.starts_with("<?") {
            let e = until(i, "?>");
            out.push((i..e, Word::Other));
            i = e;
        } else if rest.starts_with("<!") {
            // A document type may hold declarations in square brackets, with quotes and comments in them.
            let (mut k, mut deep, mut quote) = (i + 2, 0, 0u8);
            while k < b.len() {
                match b[k] {
                    c if quote != 0 => quote = if c == quote { 0 } else { quote },
                    b'-' if deep > 0 && t[k..].starts_with("--") && b[k - 1] == b'!' => k = until(k + 2, "-->") - 1,
                    c @ (b'"' | b'\'') => quote = c,
                    b'[' => deep += 1,
                    b']' => deep -= 1,
                    b'>' if deep <= 0 => break,
                    _ => {}
                }
                k += 1;
            }
            let e = (k + 1).min(t.len());
            out.push((i..e, Word::Other));
            i = e;
        } else {
            let open = i + 1 + rest[1..].starts_with('/') as usize;
            out.push((i..open, Word::Mark));
            i = open;
            let name = |from: usize| {
                t[from..]
                    .find(|c: char| c.is_whitespace() || "<>/=\"'".contains(c))
                    .map_or(t.len(), |k| from + k)
            };
            let e = name(i);
            if e > i {
                out.push((i..e, Word::Tag));
                i = e;
            }
            while i < b.len() && b[i] != b'<' {
                match b[i] {
                    b'>' => {
                        out.push((i..i + 1, Word::Mark));
                        i += 1;
                        break;
                    }
                    b'/' | b'=' => {
                        out.push((i..i + 1, Word::Mark));
                        i += 1;
                    }
                    q @ (b'"' | b'\'') => {
                        // A value never closed ends with the tag, so that the rest keeps its colours.
                        let to = t[i + 1..].find(q as char).map(|k| i + 2 + k);
                        let e = to.unwrap_or_else(|| t[i..].find(['>', '\n']).map_or(t.len(), |k| i + k).max(i + 1));
                        out.push((i..e, Word::Value));
                        i = e;
                    }
                    c if c.is_ascii_whitespace() => i += 1,
                    _ => {
                        let e = name(i).max(i + t[i..].chars().next().map_or(1, char::len_utf8));
                        out.push((i..e, Word::Name));
                        i = e;
                    }
                }
            }
        }
    }
    out
}

/// An element as it stands in the text.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub name: String,
    /// From its first bracket to its last.
    pub all: Range<usize>,
    /// The end of the opening tag.
    pub head: usize,
    pub attrs: Vec<(Range<usize>, Range<usize>)>,
    pub depth: usize,
}
/// Every element, in the order they open. Unclosed ones reach to the end of what is around them.
pub fn spots(t: &str) -> Vec<Spot> {
    let mut out: Vec<Spot> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let w = words(t);
    let mut i = 0;
    while i < w.len() {
        if w[i].1 != Word::Mark || !t[w[i].0.clone()].starts_with('<') {
            i += 1;
            continue;
        }
        let start = w[i].0.start;
        let closing = &t[w[i].0.clone()] == "</";
        i += 1;
        let mut name = String::new();
        let mut attrs: Vec<(Range<usize>, Range<usize>)> = Vec::new();
        let (mut end, mut alone) = (start + 1, false);
        while i < w.len() {
            let (r, k) = &w[i];
            let s = &t[r.clone()];
            match k {
                Word::Tag => name = s.into(),
                Word::Name => attrs.push((r.clone(), r.end..r.end)),
                Word::Value => {
                    if let Some(a) = attrs.last_mut()
                        && a.1.is_empty()
                    {
                        let shut = s.len() > 1 && s.ends_with(['"', '\'']);
                        a.1 = r.start + 1..r.end - shut as usize;
                    }
                }
                Word::Mark if s.starts_with('<') => break,
                Word::Mark => alone = s == "/" || (s == ">" && alone),
                _ => break,
            }
            end = r.end;
            i += 1;
            if s == ">" && *k == Word::Mark {
                break;
            }
        }
        if closing {
            if let Some(k) = open.iter().rposition(|k| out[*k].name == name) {
                for j in open.drain(k..) {
                    out[j].all.end = end;
                }
            }
        } else if !name.is_empty() {
            out.push(Spot {
                name,
                all: start..if alone { end } else { t.len() },
                head: end,
                attrs,
                depth: open.len(),
            });
            if !alone {
                open.push(out.len() - 1);
            }
        }
    }
    out
}

// ---- A tree to rewrite ---------------------------------------------------------------------------------------------

/// Values and texts stay as written, with their entities.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Bit>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Bit {
    El(El),
    Text(String),
    Comment(String),
    Other(String),
}
impl El {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str())
    }
    pub fn set(&mut self, k: &str, v: String) {
        match self.attrs.iter_mut().find(|a| a.0 == k) {
            Some(a) => a.1 = v,
            None => self.attrs.push((k.into(), v)),
        }
    }
    pub fn take(&mut self, k: &str) -> Option<String> {
        let i = self.attrs.iter().position(|a| a.0 == k)?;
        Some(self.attrs.remove(i).1)
    }
    pub fn els(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|k| match k {
            Bit::El(e) => Some(e),
            _ => None,
        })
    }
    /// This element and all in it.
    pub fn each<'a>(&'a self, f: &mut impl FnMut(&'a El)) {
        f(self);
        self.els().for_each(|e| e.each(f));
    }
    pub fn each_mut(&mut self, f: &mut impl FnMut(&mut El)) {
        f(self);
        for k in &mut self.kids {
            if let Bit::El(e) = k {
                e.each_mut(f);
            }
        }
    }
}
/// What stands before the root, the root, and what follows it.
pub struct Tree {
    pub before: Vec<Bit>,
    pub root: El,
    pub after: Vec<Bit>,
}

const LARGEST: usize = 64 << 20;

/// Deep files are followed by recursion, which needs more room than a worker thread has.
pub fn roomy<T: Send>(f: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(s, f)
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "The source could not be processed".to_string())?
    })
}

/// What is wrong with a text, with the line it concerns.
pub fn check(t: &str) -> Result<(), (String, u32)> {
    if t.len() > LARGEST {
        return Err(("The source is too large".into(), 1));
    }
    let o = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: 5_000_000,
        ..Default::default()
    };
    match roxmltree::Document::parse_with_options(t, o) {
        Err(e) => Err((e.to_string(), e.pos().row)),
        Ok(d) if d.root_element().tag_name().name() != "svg" => Err((
            "The outermost element must be <svg>".into(),
            d.text_pos_at(d.root_element().range().start).row,
        )),
        Ok(d) => {
            // The parser is patient; other programs are not.
            let deep = d.descendants().map(|n| n.ancestors().take(1001).count()).max();
            match deep {
                Some(n) if n > 1000 => Err(("Elements are nested too deeply".into(), 1)),
                _ => Ok(()),
            }
        }
    }
}

/// The tree of a well-formed text.
pub fn tree(t: &str) -> Result<Tree, String> {
    check(t).map_err(|e| e.0)?;
    let w = words(t);
    let mut stack = vec![El::default()];
    let mut i = 0;
    while i < w.len() {
        let (r, k) = w[i].clone();
        let s = &t[r];
        i += 1;
        let last = stack.last_mut().ok_or("The elements do not close")?;
        match k {
            Word::Text | Word::Entity => match last.kids.last_mut() {
                Some(Bit::Text(v)) => v.push_str(s),
                _ => last.kids.push(Bit::Text(s.into())),
            },
            Word::Comment => last.kids.push(Bit::Comment(s.into())),
            Word::Other => last.kids.push(Bit::Other(s.into())),
            Word::Mark if s == "</" => {
                while i < w.len() && &t[w[i].0.clone()] != ">" {
                    i += 1;
                }
                i += 1;
                let done = stack.pop().ok_or("The elements do not close")?;
                let up = stack.last_mut().ok_or("The elements do not close")?;
                up.kids.push(Bit::El(done));
            }
            Word::Mark => {
                let mut e = El::default();
                let mut alone = false;
                while i < w.len() {
                    let (r, k) = w[i].clone();
                    let s = &t[r];
                    i += 1;
                    match k {
                        Word::Tag => e.name = s.into(),
                        Word::Name => e.attrs.push((s.into(), String::new())),
                        Word::Value => {
                            if let Some(a) = e.attrs.last_mut() {
                                a.1 = s[1..s.len() - 1].replace('"', "&quot;");
                            }
                        }
                        _ if s == "/" => alone = true,
                        _ if s == ">" => break,
                        _ => {}
                    }
                }
                if alone {
                    last.kids.push(Bit::El(e));
                } else {
                    stack.push(e);
                }
            }
            _ => return Err("The source could not be understood".into()),
        }
    }
    let mut all = std::mem::take(&mut stack[0].kids);
    let at = all.iter().position(|k| matches!(k, Bit::El(_)));
    let at = at.ok_or("There is no element")?;
    let after = all.split_off(at + 1);
    let Some(Bit::El(root)) = all.pop() else {
        return Err("There is no element".into());
    };
    Ok(Tree {
        before: all,
        root,
        after,
    })
}

/// Elements in which white space can be seen.
fn wordy(e: &El) -> bool {
    let own = e.name.rsplit(':').next().unwrap_or("");
    matches!(own, "text" | "style" | "script" | "title" | "desc" | "foreignObject")
        || e.get("xml:space") == Some("preserve")
        || e.kids.iter().any(|k| match k {
            Bit::Text(t) => !t.trim().is_empty(),
            Bit::Other(_) => true,
            _ => false,
        })
}

/// The text of a tree; `airy` puts every element on its own line, otherwise nothing that is not needed is written.
pub fn print(t: &Tree, airy: bool) -> String {
    fn el(e: &El, out: &mut String, level: usize, airy: bool, exact: bool) {
        *out += "<";
        *out += &e.name;
        for (k, v) in &e.attrs {
            *out += " ";
            *out += k;
            *out += "=\"";
            *out += v;
            *out += "\"";
        }
        let exact = exact || wordy(e);
        let shown = |k: &&Bit| exact || !matches!(k, Bit::Text(t) if t.trim().is_empty());
        if !e.kids.iter().any(|k| shown(&k)) {
            *out += "/>";
            return;
        }
        *out += ">";
        for k in e.kids.iter().filter(shown) {
            if !exact {
                line(out, level + 1, airy);
            }
            bit(k, out, level + 1, airy, exact);
        }
        if !exact {
            line(out, level, airy);
        }
        *out += "</";
        *out += &e.name;
        *out += ">";
    }
    fn line(out: &mut String, level: usize, airy: bool) {
        if airy {
            out.push('\n');
            out.extend(std::iter::repeat_n("  ", level));
        }
    }
    fn bit(k: &Bit, out: &mut String, level: usize, airy: bool, exact: bool) {
        match k {
            Bit::El(e) => el(e, out, level, airy, exact),
            Bit::Text(s) | Bit::Comment(s) | Bit::Other(s) => *out += s,
        }
    }
    let mut out = String::new();
    let around = |v: &[Bit], out: &mut String| {
        for k in v.iter().filter(|k| !matches!(k, Bit::Text(_))) {
            bit(k, out, 0, airy, false);
            line(out, 0, airy);
        }
    };
    around(&t.before, &mut out);
    el(&t.root, &mut out, 0, airy, false);
    if airy {
        out.push('\n');
    }
    around(&t.after, &mut out);
    out
}

/// The same source with one element on each line.
pub fn tidy_lines(t: &str) -> Result<String, String> {
    roomy(|| Ok(print(&tree(t)?, true)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ODD: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE svg [<!ENTITY a \"b>c\"> <!-- ]> -->]>\n<svg xmlns='http://www.w3.org/2000/svg' a='\"'>\
        <!-- <g> --><g id=\"x\"><path d=\"M0 0\"/>\n</g><text> a &amp; <tspan>b</tspan> </text></svg>";

    #[test]
    fn words_cover_the_source_and_never_fail() {
        let w = words(ODD);
        let gaps: String = {
            let mut at = 0;
            let mut s = String::new();
            for (r, _) in &w {
                s += &ODD[at..r.start];
                at = r.end;
            }
            s + &ODD[at..]
        };
        assert!(gaps.trim().is_empty(), "{gaps:?}");
        assert!(w.contains(&(ODD.find("&amp;").unwrap()..ODD.find("&amp;").unwrap() + 5, Word::Entity)));
        // Cut off anywhere, also inside letters of several bytes.
        let long = ODD.replace("a &amp;", "ä€&");
        for i in (0..=long.len()).filter(|i| long.is_char_boundary(*i)) {
            words(&long[..i]);
            spots(&long[..i]);
        }
        words("<é =é/ '\"");
    }

    #[test]
    fn elements_know_their_place() {
        let s = spots(ODD);
        let v: Vec<_> = s
            .iter()
            .map(|e| (e.name.as_str(), e.depth, &ODD[e.all.clone()]))
            .collect();
        assert_eq!(v[1], ("g", 1, "<g id=\"x\"><path d=\"M0 0\"/>\n</g>"));
        assert_eq!(v[2], ("path", 2, "<path d=\"M0 0\"/>"));
        assert_eq!(&ODD[s[2].attrs[0].1.clone()], "M0 0");
        assert_eq!(v[4].1, 2);
        assert_eq!(s.len(), 5);
    }

    #[test]
    fn printing_changes_only_white_space_that_nobody_sees() {
        let once = tidy_lines(ODD).unwrap();
        assert_eq!(tidy_lines(&once).unwrap(), once);
        assert!(
            once.contains("\n  <g id=\"x\">\n    <path d=\"M0 0\"/>\n  </g>\n"),
            "{once}"
        );
        assert!(once.contains("<text> a &amp; <tspan>b</tspan> </text>"));
        assert!(once.contains("a=\"&quot;\"") && once.contains("<!ENTITY a \"b>c\">"));
        assert!(tidy_lines("<svg><g></svg>").is_err());
        assert_eq!(check("<svg>\n<g>\n</svg>").unwrap_err().1, 3);
    }
}
