//! Pages in the phone's measure: text, headings, links, simple forms and small pictures, in parts. The
//! rules are the same for all sites.

use crate::fetch::plainly;
use bb5_core::net::web::escape;
use html5ever::tendril::TendrilSink;
use html5ever::tree_builder::TreeBuilderOpts;
use html5ever::{parse_document, ParseOpts};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::collections::HashMap;
use std::rc::Rc;
use url::Url;

/// A part of a page takes the phone some seconds: this many bytes, and pictures.
const PART: usize = 8000;
const PICTURES: usize = 5;
/// The most parts, and the longest piece of text that stays in one.
const PARTS: usize = 80;
const PIECE: usize = 1500;
/// The most of a form.
const FORM: usize = 12_000;
const CHOICES: usize = 100;
/// Elements inside each other. Beyond that a page is broken, or means harm.
const DEEP: usize = 300;
/// Pictures smaller than that are decoration, or count visitors.
const TINY: u32 = 24;
/// So many short links in a row, and nothing else, are a menu.
const MENU: usize = 6;
const SHORT: usize = 40;
/// The main part of a page has at least so many letters.
const ENOUGH: usize = 200;

pub struct Page {
    pub title: String,
    /// What goes between the title and the way to other parts.
    pub parts: Vec<String>,
}

#[derive(Clone, PartialEq)]
enum Run {
    Text { words: String, link: Option<Rc<str>>, bold: bool },
    Picture { from: String, says: String, link: Option<Rc<str>> },
    Break,
}

struct Block {
    markup: String,
    letters: usize,
    pictures: usize,
    /// It may be a line of a menu.
    entry: bool,
}

struct Form {
    head: String,
    hidden: String,
    fields: String,
    sends: bool,
}

struct Writer {
    base: Url,
    blocks: Vec<Block>,
    line: Vec<Run>,
    link: Option<Rc<str>>,
    /// In a link to somewhere in the same page, which the phone is not given.
    inside: bool,
    /// Letters of this paragraph that are in no link of either kind.
    alone: usize,
    bold: usize,
    /// In entries of lists.
    lists: usize,
    /// The heading we are in.
    heading: Option<u8>,
    /// Spaces and lines count.
    exact: bool,
    form: Option<Form>,
    /// In a label whose words go with its field.
    muted: usize,
    /// Words for fields, by their names in the page.
    labels: HashMap<String, String>,
    /// Navigation is left out, for later.
    without: Vec<Handle>,
    title: String,
}

fn name(node: &Handle) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => &name.local,
        _ => "",
    }
}

fn attribute(node: &Handle, wanted: &str) -> Option<String> {
    match &node.data {
        NodeData::Element { attrs, .. } => attrs.borrow().iter().find(|a| &*a.name.local == wanted).map(|a| a.value.to_string()),
        _ => None,
    }
}

fn parent(node: &Handle) -> Option<Handle> {
    let up = node.parent.take();
    let found = up.as_ref().and_then(|p| p.upgrade());
    node.parent.set(up);
    found
}

/// Everything below a node, up to a depth.
fn each(node: &Handle, deep: usize, act: &mut impl FnMut(&Handle)) {
    act(node);
    if deep < DEEP {
        node.children.borrow().iter().for_each(|c| each(c, deep + 1, act));
    }
}

fn words(node: &Handle) -> String {
    let mut out = String::new();
    each(node, 0, &mut |n| match &n.data {
        NodeData::Text { contents } if !matches!(parent(n).as_ref().map_or("", name), "script" | "style" | "option") => {
            out.push_str(&contents.borrow());
            out.push(' ');
        }
        _ => {}
    });
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Without what the phone cannot show, or would not read: it reads strictly.
fn known(text: &str) -> String {
    let good = |c: &char| matches!(c, '\t' | '\n' | ' '..='\u{7e}' | '\u{a0}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}');
    // Signs that only tell how to set others.
    let silent = |c: &char| matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}');
    text.chars().filter(|c| good(c) && !silent(c)).collect()
}

fn clean(text: &str) -> String {
    escape(&known(text))
}

fn hidden(node: &Handle) -> bool {
    let style = attribute(node, "style").unwrap_or_default().to_ascii_lowercase().replace(' ', "");
    attribute(node, "hidden").is_some() || attribute(node, "aria-hidden").is_some_and(|v| v == "true") || style.contains("display:none") || style.contains("visibility:hidden")
}

const SKIPPED: [&str; 15] = ["script", "style", "template", "svg", "math", "canvas", "iframe", "object", "embed", "video", "audio", "head", "datalist", "map", "dialog"];
const BLOCKS: [&str; 38] = [
    "address", "article", "aside", "blockquote", "body", "caption", "center", "dd", "details", "dir", "div", "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6",
    "header", "hr", "legend", "li", "main", "menu", "nav", "ol", "p", "pre", "section", "summary", "table", "ul",
];

impl Writer {
    fn address(&self, to: &str) -> Option<String> {
        let to = to.trim();
        let url = self.base.join(to).ok().filter(|u| matches!(u.scheme(), "http" | "https") && !to.is_empty())?;
        Some(plainly(&url).into())
    }

    fn text(&mut self, text: &str) {
        if self.muted > 0 {
            return;
        }
        let text = &known(text);
        let (link, bold) = (self.link.clone(), self.bold > 0);
        if link.is_none() && !self.inside {
            self.alone += text.chars().filter(|c| c.is_alphanumeric()).count();
        }
        if self.exact {
            for (i, words) in text.split('\n').enumerate() {
                if i > 0 {
                    self.line.push(Run::Break);
                }
                // The phone joins spaces that follow each other.
                let words = words.replace('\t', "    ").replace("  ", " \u{a0}");
                self.line.push(Run::Text { words, link: link.clone(), bold });
                self.shorten();
            }
            return;
        }
        for word in text.split_inclusive(|c: char| c.is_ascii_whitespace()) {
            let bare = word.trim_matches(|c: char| c.is_ascii_whitespace());
            let gap = bare.len() < word.len();
            let ends = match self.line.last() {
                Some(Run::Text { words, .. }) => words.ends_with(' '),
                Some(Run::Picture { .. }) => false,
                _ => true,
            };
            if bare.is_empty() && ends {
                continue;
            }
            let word = if gap { format!("{bare} ") } else { bare.into() };
            match self.line.last_mut() {
                Some(Run::Text { words, link: l, bold: b }) if *l == link && *b == bold => words.push_str(&word),
                _ => self.line.push(Run::Text { words: word, link: link.clone(), bold }),
            }
            if gap {
                self.shorten();
            }
        }
    }

    /// Begin a new paragraph where one gets too long for a part.
    fn shorten(&mut self) {
        let length = |r: &Run| match r {
            Run::Text { words, link, .. } => words.len() + link.as_ref().map_or(0, |l| l.len()),
            _ => 40,
        };
        if self.line.iter().map(length).sum::<usize>() > PIECE {
            self.end();
        }
    }

    /// End a paragraph.
    fn end(&mut self) {
        let mut line = std::mem::take(&mut self.line);
        let alone = std::mem::take(&mut self.alone);
        let empty = |r: Option<&Run>| match r {
            Some(Run::Text { words, .. }) => words.trim().is_empty(),
            Some(Run::Break) => true,
            _ => false,
        };
        while empty(line.last()) {
            line.pop();
        }
        while empty(line.first()) {
            line.remove(0);
        }
        if let Some(Run::Text { words, .. }) = line.last_mut() {
            words.truncate(words.trim_end_matches(' ').len());
        }
        if line.is_empty() || line.iter().all(|r| matches!(r, Run::Text { words, .. } if matches!(words.trim(), "\u{2022}" | "|" | ""))) {
            return;
        }
        let (mut markup, mut letters, mut pictures) = (String::new(), 0, 0);
        for run in &line {
            let linked = |link: &Option<Rc<str>>, inside: String| match link {
                Some(to) => format!("<a href=\"{}\">{inside}</a>", clean(to)),
                None => inside,
            };
            markup += &match run {
                Run::Break => "<br/>".into(),
                Run::Text { words, link, bold } => {
                    letters += words.len();
                    // A space at the end of a link would be underlined.
                    let bare = words.trim_end_matches(' ');
                    let inside = if *bold && self.heading.is_none() { format!("<b>{}</b>", clean(bare)) } else { clean(bare) };
                    let inside = if bare.is_empty() { inside } else { linked(link, inside) };
                    format!("{inside}{}", if bare.len() < words.len() { " " } else { "" })
                }
                Run::Picture { from, says, link } => {
                    pictures += 1;
                    linked(link, format!("<img src=\"{}\" alt=\"{}\"/>", clean(from), clean(says)))
                }
            };
        }
        let around = self.heading.map_or("p".into(), |h| format!("h{}", h.clamp(2, 4)));
        self.blocks.push(Block { markup: format!("<{around}>{markup}</{around}>\n"), letters, pictures, entry: self.lists > 0 && self.heading.is_none() && pictures == 0 && alone == 0 && letters <= SHORT });
    }

    fn children(&mut self, node: &Handle, deep: usize) {
        node.children.borrow().iter().for_each(|c| self.walk(c, deep + 1));
    }

    fn walk(&mut self, node: &Handle, deep: usize) {
        if let NodeData::Text { contents } = &node.data {
            return self.text(&contents.borrow());
        }
        let name = name(node);
        if deep > DEEP || SKIPPED.contains(&name) || hidden(node) || self.without.iter().any(|w| Rc::ptr_eq(w, node)) {
            return;
        }
        let block = BLOCKS.contains(&name) || name == "tr";
        if block {
            self.end();
        }
        match name {
            "br" => self.line.push(Run::Break),
            "a" => {
                let to = attribute(node, "href");
                let inside = std::mem::replace(&mut self.inside, to.as_ref().is_some_and(|to| to.starts_with('#')));
                let to = to.filter(|_| !self.inside).and_then(|to| self.address(&to));
                let before = std::mem::replace(&mut self.link, to.map(Into::into));
                self.children(node, deep);
                self.link = before;
                self.inside = inside;
            }
            "b" | "strong" | "dt" | "th" | "legend" | "summary" => {
                self.bold += 1;
                self.children(node, deep);
                if block {
                    self.end();
                }
                self.bold -= 1;
                if name == "th" {
                    self.text(" ");
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let before = self.heading.replace(name.as_bytes()[1] - b'0');
                self.children(node, deep);
                self.end();
                self.heading = before;
            }
            "li" => {
                self.lists += 1;
                self.text("\u{2022} ");
                self.children(node, deep);
                self.end();
                self.lists -= 1;
            }
            "td" => {
                self.children(node, deep);
                self.text(" ");
            }
            "pre" => {
                let before = std::mem::replace(&mut self.exact, true);
                self.children(node, deep);
                self.end();
                self.exact = before;
            }
            "img" => self.picture(node),
            "form" if self.form.is_none() => self.form(node, deep),
            "label" => {
                let mut fields = 0;
                each(node, 0, &mut |n| fields += is_field(n) as usize);
                let known = attribute(node, "for").is_some_and(|f| self.labels.contains_key(&f));
                let mute = self.form.is_some() && (fields > 0 || known);
                self.muted += mute as usize;
                self.children(node, deep);
                self.muted -= mute as usize;
            }
            "input" | "select" | "textarea" | "button" => self.field(node),
            _ => self.children(node, deep),
        }
        if block {
            self.end();
        }
    }

    fn picture(&mut self, node: &Handle) {
        let size = |name| attribute(node, name).and_then(|s| s.trim().trim_end_matches("px").parse::<u32>().ok());
        let tiny = [size("width"), size("height")].iter().any(|s| s.is_some_and(|s| s < TINY));
        // Many pages put the address elsewhere until the picture comes into view.
        let listed = ["srcset", "data-srcset"].map(|n| attribute(node, n).map(|s| s.trim().split([' ', ',']).next().unwrap_or("").to_string()));
        let named = ["data-src", "data-original", "src"].map(|n| attribute(node, n));
        let good = |a: &String| !a.trim().is_empty() && !a.trim_start().starts_with("data:") && !a.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase().ends_with(".svg");
        let from = named.into_iter().chain(listed).flatten().find(good).and_then(|a| self.address(&a));
        let says = attribute(node, "alt").unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        match from {
            Some(from) if !tiny && self.muted == 0 => self.line.push(Run::Picture { from, says, link: self.link.clone() }),
            // A link needs something to choose.
            _ if self.link.is_some() => self.text(&says),
            _ => {}
        }
    }

    fn form(&mut self, node: &Handle, deep: usize) {
        let to = attribute(node, "action").unwrap_or_default();
        let to = self.address(&to).unwrap_or_else(|| plainly(&self.base).into());
        let post = attribute(node, "method").is_some_and(|m| m.eq_ignore_ascii_case("post"));
        self.form = Some(Form {
            head: format!("<form action=\"{}\" method=\"{}\"><p>", clean(&to), if post { "post" } else { "get" }),
            hidden: String::new(),
            fields: String::new(),
            sends: false,
        });
        self.children(node, deep);
        self.end();
        let Some(form) = self.form.take().filter(|f| f.sends || !f.fields.is_empty()) else { return };
        let send = if form.sends { "" } else { "<input type=\"submit\" value=\"Send\"/>" };
        let mut markup = format!("{}{}{}{send}</p></form>\n", form.head, form.hidden, form.fields);
        if markup.len() > FORM {
            markup = "<p>(A form that is too large for the phone.)</p>\n".into();
        }
        self.blocks.push(Block { markup, letters: 0, pictures: 0, entry: false });
    }

    fn field(&mut self, node: &Handle) {
        let get = |name| attribute(node, name);
        let kind = match name(node) {
            "input" => get("type").unwrap_or_default().to_ascii_lowercase(),
            "button" => get("type").map_or("submit".into(), |t| t.to_ascii_lowercase()),
            other => other.into(),
        };
        let mut above = None;
        let mut up = parent(node);
        for _ in 0..6 {
            let Some(at) = up else { break };
            if name(&at) == "label" {
                above = Some(words(&at)).filter(|w| !w.is_empty());
                break;
            }
            up = parent(&at);
        }
        let label = above
            .or_else(|| get("id").and_then(|id| self.labels.get(&id).cloned()))
            .or_else(|| ["aria-label", "placeholder", "title"].iter().find_map(|n| get(n)).filter(|w| !w.trim().is_empty()));
        let label = clean(label.unwrap_or_default().trim().trim_end_matches(':'));
        let named = get("name").filter(|n| !n.is_empty()).map(|n| format!(" name=\"{}\"", clean(&n)));
        let value = |or: &str| format!(" value=\"{}\"", clean(&get("value").unwrap_or(or.into())));
        let on = if get("checked").is_some() { " checked=\"checked\"" } else { "" };
        let head = if label.is_empty() { String::new() } else { format!("{label}:<br/>") };
        let Some(form) = self.form.as_mut().filter(|_| get("disabled").is_none()) else { return };
        let name_ = named.clone().unwrap_or_default();
        match &kind[..] {
            "hidden" => {
                if named.is_some() {
                    form.hidden += &format!("<input type=\"hidden\"{name_}{}/>", value(""));
                }
            }
            "submit" | "image" => {
                let says = Some(words(node)).filter(|w| !w.is_empty()).or_else(|| get("value")).or_else(|| get("alt")).or_else(|| get("aria-label")).or_else(|| get("title"));
                let says = says.filter(|s| !s.trim().is_empty()).unwrap_or("Send".into());
                // What a button says is also what it sends; only then may it have a name.
                let name_ = if name(node) == "button" && get("value").is_some_and(|v| v != says) { "" } else { &name_ };
                form.fields += &format!("<input type=\"submit\"{name_} value=\"{}\"/>", clean(&says));
                form.sends = true;
            }
            "button" | "reset" => {}
            "file" => form.fields += &format!("{head}(The phone cannot send files here.)<br/>"),
            _ if named.is_none() => {}
            "checkbox" | "radio" => form.fields += &format!("<input type=\"{kind}\"{name_}{}{on}/> {label}<br/>", value("on")),
            "select" => {
                let mut choices = String::new();
                let mut count = 0;
                each(node, 0, &mut |n| {
                    if self::name(n) == "option" && count < CHOICES {
                        count += 1;
                        let mut says = String::new();
                        n.children.borrow().iter().for_each(|c| if let NodeData::Text { contents } = &c.data { says.push_str(&contents.borrow()) });
                        let says = says.split_whitespace().collect::<Vec<_>>().join(" ");
                        let value = attribute(n, "value").unwrap_or_else(|| says.clone());
                        let chosen = if attribute(n, "selected").is_some() { " selected=\"selected\"" } else { "" };
                        choices += &format!("<option value=\"{}\"{chosen}>{}</option>", clean(&value), clean(&says));
                    }
                });
                if count > 0 {
                    let several = if get("multiple").is_some() { " multiple=\"multiple\"" } else { "" };
                    form.fields += &format!("{head}<select{name_}{several}>{choices}</select><br/>");
                }
            }
            "textarea" => {
                let mut inside = String::new();
                node.children.borrow().iter().for_each(|c| if let NodeData::Text { contents } = &c.data { inside.push_str(&contents.borrow()) });
                form.fields += &format!("{head}<textarea{name_} rows=\"3\" cols=\"20\">{}</textarea><br/>", clean(&inside));
            }
            _ => {
                let kind = if kind == "password" { "password" } else { "text" };
                form.fields += &format!("{head}<input type=\"{kind}\"{name_}{}/><br/>", value(""));
            }
        }
    }
}

fn is_field(node: &Handle) -> bool {
    matches!(name(node), "select" | "textarea") || name(node) == "input" && attribute(node, "type").is_none_or(|t| !t.eq_ignore_ascii_case("hidden"))
}

fn writer(base: &Url) -> Writer {
    Writer {
        base: base.clone(),
        blocks: Vec::new(),
        line: Vec::new(),
        link: None,
        inside: false,
        alone: 0,
        bold: 0,
        lists: 0,
        heading: None,
        exact: false,
        form: None,
        muted: 0,
        labels: HashMap::new(),
        without: Vec::new(),
        title: String::new(),
    }
}

/// A page in HTML, from this address.
pub fn html(page: &str, from: &Url) -> Page {
    // Scripts do not run on the phone, so what a page says instead of them counts.
    let options = ParseOpts { tree_builder: TreeBuilderOpts { scripting_enabled: false, ..Default::default() }, ..Default::default() };
    let document = parse_document(RcDom::default(), options).one(page).document;
    let mut out = writer(from);
    let (mut mains, mut articles, mut navigation, mut base) = (Vec::new(), Vec::new(), Vec::new(), None);
    each(&document, 0, &mut |node| {
        let role = attribute(node, "role").unwrap_or_default();
        match name(node) {
            "title" if out.title.is_empty() => out.title = words(node),
            "base" if base.is_none() => base = attribute(node, "href"),
            "label" => {
                if let Some(to) = attribute(node, "for") {
                    out.labels.insert(to, words(node));
                }
            }
            "main" if !hidden(node) => mains.push(node.clone()),
            _ if role == "main" => mains.push(node.clone()),
            "article" => articles.push(node.clone()),
            "nav" => navigation.push(node.clone()),
            _ if role == "navigation" => navigation.push(node.clone()),
            _ => {}
        }
    });
    if let Some(base) = base.and_then(|b| from.join(&b).ok()) {
        out.base = base;
    }
    // Labels are good only for fields that are there.
    let mut fields = Vec::new();
    each(&document, 0, &mut |n| if is_field(n) { fields.extend(attribute(n, "id")) });
    out.labels.retain(|id, says| fields.contains(id) && !says.is_empty());

    // The main part comes first, then the rest of the page, then the ways to other pages.
    let main = mains.into_iter().next().or(if articles.len() == 1 { articles.pop() } else { None });
    out.without = navigation.clone();
    let mut done = Vec::new();
    if let Some(main) = main {
        out.walk(&main, 0);
        out.end();
        if out.blocks.iter().map(|b| b.letters).sum::<usize>() >= ENOUGH {
            done.push(main);
        } else {
            out.blocks.clear();
        }
    }
    let split = out.blocks.len();
    out.without.extend(done.iter().cloned());
    out.walk_all(&document);
    let without = std::mem::take(&mut out.without);
    for node in navigation {
        // One inside another, or inside the main part, comes with it.
        out.without = without.iter().filter(|w| !Rc::ptr_eq(w, &node)).cloned().collect();
        out.walk(&node, 0);
        out.end();
    }
    if split > 0 && out.blocks.len() > split {
        out.blocks.insert(split, Block { markup: "<hr/>\n".into(), letters: 0, pictures: 0, entry: false });
    }
    menus(&mut out.blocks);
    finish(out)
}

/// Put menus behind everything else. A page that is little else keeps its order.
fn menus(blocks: &mut Vec<Block>) {
    let (mut rest, mut menus, mut row) = (Vec::new(), Vec::new(), Vec::new());
    let mut close = |row: &mut Vec<Block>, rest: &mut Vec<Block>| if row.len() >= MENU { menus.append(row) } else { rest.append(row) };
    for block in std::mem::take(blocks) {
        if block.entry {
            row.push(block);
        } else {
            close(&mut row, &mut rest);
            rest.push(block);
        }
    }
    close(&mut row, &mut rest);
    rest.append(&mut menus);
    *blocks = rest;
}

/// Plain text.
pub fn text(text: &str, from: &Url) -> Page {
    let mut out = writer(from);
    out.exact = true;
    out.text(text);
    out.end();
    finish(out)
}

impl Writer {
    fn walk_all(&mut self, document: &Handle) {
        self.children(document, 0);
        self.end();
    }
}

fn finish(out: Writer) -> Page {
    let mut parts = vec![String::new()];
    let mut pictures = 0;
    for block in out.blocks {
        let part = parts.last_mut().expect("a part");
        if !part.is_empty() && (part.len() + block.markup.len() > PART || pictures + block.pictures > PICTURES) {
            if parts.len() == PARTS {
                break;
            }
            parts.push(block.markup);
            pictures = block.pictures;
        } else {
            part.push_str(&block.markup);
            pictures += block.pictures;
        }
    }
    let title = if out.title.trim().is_empty() { out.base.host_str().unwrap_or("Page").to_string() } else { out.title };
    let title = known(&title).chars().take(120).collect();
    Page { title, parts }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple(page: &str) -> String {
        html(page, &Url::parse("https://a.test/dir/page?x").unwrap()).parts.concat().replace(">\n", ">")
    }

    /// Whether it reads as strict XHTML: every element ends, in order.
    fn check(markup: &str) {
        let mut open = Vec::new();
        for piece in markup.split('<').skip(1) {
            let (tag, after) = piece.split_once('>').unwrap();
            assert!(!after.contains('>') && tag.matches('"').count() % 2 == 0, "{piece}");
            if let Some(end) = tag.strip_prefix('/') {
                assert_eq!(open.pop(), Some(end), "{markup}");
            } else if !tag.ends_with('/') {
                open.push(tag.split(' ').next().unwrap());
            }
        }
        assert!(open.is_empty(), "{markup}");
    }

    #[test]
    fn text_and_links() {
        assert_eq!(
            simple("<title> A  title </title><h1>Big</h1>Some <b>bold</b>  text,\n<a href='../b?c=1&d'>a link </a>and <a href='#x'>none</a><a href='javascript:x()'>.</a><script>no</script><p hidden>no<p>P2<br>line"),
            "<h2>Big</h2><p>Some <b>bold</b> text, <a href=\"http://a.test/b?c=1&amp;d\">a link</a> and none.</p><p>P2<br/>line</p>"
        );
        assert_eq!(simple("<a href=/x><div>One</div><div>Two</div></a>"), "<p><a href=\"http://a.test/x\">One</a></p><p><a href=\"http://a.test/x\">Two</a></p>");
        assert_eq!(simple("<ul><li>a<li><li><p>b</ul><table><tr><th>N<th>M<tr><td>1<td>2</table>"), "<p>\u{2022} a</p><p>b</p><p><b>N</b> <b>M</b></p><p>1 2</p>");
        assert_eq!(simple("<pre><i>a</i><i> </i><i>b</i></pre>"), "<p>a b</p>");
        assert_eq!(simple("<pre>a\n  b &lt;\n</pre>"), "<p>a<br/> \u{a0}b &lt;</p>");
        assert_eq!(simple("\u{1}\u{200b}<p>\u{1f600}x\u{7}</p>"), "<p>x</p>");
        assert_eq!(simple("<noscript>No scripts</noscript>"), "<p>No scripts</p>");
        assert_eq!(simple(""), "");
    }

    #[test]
    fn pictures() {
        assert_eq!(
            simple("<a href=/x><img src=a.png alt='An \"A\"'></a><img src=b.svg><img src=c.png width=1><img src='data:x' data-src='//b.test/d.jpg'><img srcset='e.png 2x, f.png'>"),
            "<p><a href=\"http://a.test/x\"><img src=\"http://a.test/dir/a.png\" alt=\"An &quot;A&quot;\"/></a><img src=\"http://b.test/d.jpg\" alt=\"\"/><img src=\"http://a.test/dir/e.png\" alt=\"\"/></p>"
        );
        assert_eq!(simple("<a href=/x><img src=b.svg alt=Home></a>"), "<p><a href=\"http://a.test/x\">Home</a></p>");
    }

    #[test]
    fn forms() {
        let form = "<form action=/find><input type=hidden name=h value='\"1'><label for=q>Words:</label><div><input id=q name=q></div><label><input type=checkbox name=c checked> Only new</label>\
            <select name=s aria-label=Kind><option value=1 selected>One<option>Two</select><input type=button value=x><input name=off disabled><p>Hint</p><button>Go</button></form>";
        assert_eq!(
            simple(form),
            "<p>Hint</p><form action=\"http://a.test/find\" method=\"get\"><p><input type=\"hidden\" name=\"h\" value=\"&quot;1\"/>Words:<br/><input type=\"text\" name=\"q\" value=\"\"/><br/>\
             <input type=\"checkbox\" name=\"c\" value=\"on\" checked=\"checked\"/> Only new<br/>Kind:<br/><select name=\"s\"><option value=\"1\" selected=\"selected\">One</option><option value=\"Two\">Two</option></select><br/>\
             <input type=\"submit\" value=\"Go\"/></p></form>"
        );
        assert_eq!(
            simple("<form method=POST><input type=password name=p placeholder=Secret><textarea name=t>\na</textarea></form>"),
            "<form action=\"http://a.test/dir/page?x\" method=\"post\"><p>Secret:<br/><input type=\"password\" name=\"p\" value=\"\"/><br/><textarea name=\"t\" rows=\"3\" cols=\"20\">a</textarea><br/><input type=\"submit\" value=\"Send\"/></p></form>"
        );
        assert_eq!(simple("<form><input type=hidden name=x></form><input name=alone>"), "");
        assert!(simple(&format!("<form><input type=hidden name=x value={}><input name=y></form>", "a".repeat(20_000))).contains("too large"));
    }

    #[test]
    fn the_main_part_comes_first() {
        let long = "word ".repeat(60);
        let page = simple(&format!("<body><header>Top</header><nav><a href=/m>Menu</a></nav><main><nav>In</nav><p>{long}</main><footer>End</footer>"));
        let at = |what: &str| page.find(what).unwrap();
        assert!(at("word") < at("<hr/>") && at("<hr/>") < at("Top") && at("Top") < at("End") && at("End") < at("Menu"), "{page}");
        assert_eq!(page.matches("Menu").count() + page.matches("In<").count() + page.matches("Top").count(), 3, "{page}");
        // Too short to be the main part, so all stays in order.
        assert_eq!(simple("Top<main>Short</main>"), "<p>Top</p><p>Short</p>");
    }

    #[test]
    fn menus_come_last() {
        let menu = |to: &str| format!("<ul>{}</ul>", (0..6).map(|i| format!("<li><a href='{to}{i}'>Go {i}</a>")).collect::<String>());
        let page = simple(&format!("<h1>T</h1>{}{}<p>Words</p><ul><li><a href=/a>a</a><li><a href=/b>b</a> with words</ul>", menu("/x"), menu("#x")));
        assert!(page.starts_with("<h2>T</h2><p>Words</p><p>\u{2022} <a href=\"http://a.test/a\">a</a></p><p>\u{2022} <a href=\"http://a.test/b\">b</a> with words</p><p>\u{2022} <a href=\"http://a.test/x0\">Go 0</a></p>"), "{page}");
        assert_eq!(page.matches("Go ").count(), 12);
    }

    #[test]
    fn long_pages_have_parts() {
        let page = format!("<p>{}</p>{}", "many words ".repeat(3000), "<p><img src=a.jpg></p>".repeat(12));
        let page = html(&page, &Url::parse("http://a.test/").unwrap());
        assert!(page.parts.len() > 5 && page.parts.iter().all(|p| p.len() <= PART && p.matches("<img").count() <= PICTURES));
        assert_eq!((page.parts.concat().matches("many").count(), page.parts.concat().matches("<img").count()), (3000, 12));
        page.parts.iter().for_each(|p| check(p));
        assert_eq!(page.title, "a.test");
        assert!(text(&"line\n".repeat(5000), &Url::parse("http://a.test/").unwrap()).parts.len() > 3);
    }

    #[test]
    fn broken_pages() {
        std::thread::Builder::new().stack_size(crate::STACK).spawn(|| {
            check(&simple(&"<div><b><a href=x>".repeat(5000)));
            check(&simple(&"<table><tr><td>a".repeat(2000)));
        }).unwrap().join().unwrap();
        for page in ["<", "<a", "<a href='\"<>'>x", "<form><form><p></form>x</form>", "<label for=a><label for=a><input id=a name='<\"'>", "<select name=x><option><b>y", "</p></b></html>x", "<base href='::'><a href=y>z", "<img src='http://[' alt=x>"] {
            check(&simple(page));
        }
    }
}
