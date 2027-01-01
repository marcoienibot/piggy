//! Postiz and WordPress take and store texts as HTML, and Mastodon shows them like that.

use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, TextMergeStream};
use url::Url;

/// Every line becomes a paragraph, because that is how the editor of Postiz writes line breaks.
pub fn from_text(text: &str) -> String {
    let lines = text.lines().map(|line| format!("<p>{}</p>", escape(line)));
    let html: String = lines.collect();
    if html.is_empty() {
        "<p></p>".into()
    } else {
        html
    }
}

/// The text for a place that takes HTML.
pub fn escape(text: &str) -> String {
    let text = text.replace('&', "&amp;");
    text.replace('<', "&lt;").replace('>', "&gt;")
}

/// The text for between the quotation marks of an attribute.
pub fn attribute(text: &str) -> String {
    escape(text).replace('"', "&quot;")
}

/// What Markdown looks like on a page. As on Dev.to, a line break stays one, and an address becomes a link. HTML in it
/// stays what was typed: an agent can have written it, and `Vec<String>` is no tag.
pub fn from_markdown(text: &str) -> String {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    // How many things around this text have addresses that are no links.
    let mut depth = 0;
    let mut is_first_line = false;
    let events = TextMergeStream::new(Parser::new_ext(text, options)).flat_map(|mut event| {
        if let Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) = &mut event
            && !is_safe(dest_url)
        {
            *dest_url = CowStr::Borrowed("");
        }
        match &event {
            Event::Start(Tag::HtmlBlock) => {
                is_first_line = true;
                return vec![Event::Start(Tag::Paragraph)];
            }
            Event::End(TagEnd::HtmlBlock) => return vec![Event::End(TagEnd::Paragraph)],
            Event::Html(lines) => {
                let mut texts = Vec::new();
                for line in lines.lines() {
                    if !std::mem::take(&mut is_first_line) {
                        texts.push(Event::HardBreak);
                    }
                    texts.push(Event::Text(CowStr::from(line.to_owned())));
                }
                return texts;
            }
            Event::InlineHtml(tag) => return vec![Event::Text(tag.clone())],
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. }) => depth += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => depth -= 1,
            Event::Text(text) if depth == 0 => return with_links(text),
            Event::SoftBreak => return vec![Event::HardBreak],
            _ => {}
        }
        vec![event]
    });
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events);
    html
}

/// Not an address that runs a script, which a click on a link could start.
fn is_safe(address: &str) -> bool {
    // One without a scheme is a page of the same site.
    let url = Url::parse(address);
    url.map_or(true, |url| {
        ["http", "https", "mailto", "tel"].contains(&url.scheme())
    })
}

fn with_links<'a>(text: &str) -> Vec<Event<'a>> {
    let text_event = |text: &str| Event::Text(CowStr::from(text.to_owned()));
    let mut events = Vec::new();
    let mut rest = text;
    while let Some(start) = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| rest.find(scheme))
        .min()
    {
        let (before, link) = rest.split_at(start);
        let link = piggy_rules::address(before.chars().next_back(), link);
        events.push(text_event(before));
        rest = &rest[before.len() + link.len()..];
        if link.ends_with("://") {
            events.push(text_event(link));
            continue;
        }
        events.push(Event::Start(Tag::Link {
            link_type: LinkType::Autolink,
            dest_url: CowStr::from(link.to_owned()),
            title: CowStr::Borrowed(""),
            id: CowStr::Borrowed(""),
        }));
        events.push(text_event(link));
        events.push(Event::End(TagEnd::Link));
    }
    events.push(text_event(rest));
    events
}

/// The text without its tags. Only good enough to compare it with another text.
pub fn to_text(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        text.push(' ');
        rest = rest[start..].split_once('>').map_or("", |(_, after)| after);
    }
    text.push_str(rest);
    // The ampersand is the last one, so that `&amp;lt;` does not become `<`.
    for (entity, character) in [
        ("&nbsp;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
    ] {
        text = text.replace(entity, character);
    }
    with_characters(&text).replace("&amp;", "&")
}

/// The text with the characters that numbers stand for. WordPress writes emoji like that if its database is old.
fn with_characters(text: &str) -> String {
    let character = |number: &str| {
        let number = match number.strip_prefix(['x', 'X']) {
            Some(number) => u32::from_str_radix(number, 16),
            None => number.parse(),
        };
        char::from_u32(number.ok()?)
    };
    let mut parts = text.split("&#");
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let known = part.split_once(';');
        match known.and_then(|(number, rest)| Some((character(number)?, rest))) {
            Some((character, rest)) => {
                text.push(character);
                text.push_str(rest);
            }
            None => {
                text.push_str("&#");
                text.push_str(part);
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_keeps_its_lines_and_characters() {
        for (text, html) in [
            ("Hi", "<p>Hi</p>"),
            ("", "<p></p>"),
            (
                "One\nTwo\n\nThree",
                "<p>One</p><p>Two</p><p></p><p>Three</p>",
            ),
            ("One\r\nTwo\n", "<p>One</p><p>Two</p>"),
            (
                "1 < 2 && <b>\"bold\"</b> &lt;",
                "<p>1 &lt; 2 &amp;&amp; &lt;b&gt;\"bold\"&lt;/b&gt; &amp;lt;</p>",
            ),
        ] {
            assert_eq!(from_text(text), html);
            let words = |text: &str| text.split_whitespace().collect::<String>();
            assert_eq!(words(&to_text(html)), words(text));
        }
        assert_eq!(
            to_text("<p>Tom&#39;s<br>caf\u{e9}</p").trim(),
            "Tom's caf\u{e9}"
        );
        assert_eq!(
            to_text("&#x1F35E; &#127838; &#38;lt; &# &#x110000; &#no; &amp;#39;"),
            "🍞 🍞 &lt; &# &#x110000; &#no; &#39;"
        );
    }

    #[test]
    fn markdown_becomes_a_page() {
        let link = |url: &str| format!("<a href=\"{url}\">{url}</a>");
        let (a, b) = (
            link("https://a.example/x_y_z"),
            link("http://b.example/(1)"),
        );
        for (text, html) in [
            ("", String::new()),
            ("# Bread\n\nIt is **good**.", "<h1>Bread</h1>\n<p>It is <strong>good</strong>.</p>\n".into()),
            // A line break stays one.
            ("One\nTwo", "<p>One<br />\nTwo</p>\n".into()),
            ("~~Old~~ 1 < 2 & 3", "<p><del>Old</del> 1 &lt; 2 &amp; 3</p>\n".into()),
            // HTML is text like any other, wherever it is.
            (
                "Use `Vec<T>` or Vec<String> & <b>*go*</b>",
                "<p>Use <code>Vec&lt;T&gt;</code> or Vec&lt;String&gt; &amp; &lt;b&gt;<em>go</em>&lt;/b&gt;</p>\n".into(),
            ),
            (
                "<script>\nalert(1)\n</script>\n\nHi",
                "<p>&lt;script&gt;<br />\nalert(1)<br />\n&lt;/script&gt;</p>\n<p>Hi</p>\n".into(),
            ),
            (
                "<a href=\"https://a.example\">a</a>",
                "<p>&lt;a href=\"https://a.example\"&gt;a&lt;/a&gt;</p>\n".into(),
            ),
            // Nor can a link run something.
            (
                "[a](javascript:alert(1)) [b](/b) [c](mailto:c@d.example)",
                "<p><a href=\"\">a</a> <a href=\"/b\">b</a> <a href=\"mailto:c@d.example\">c</a></p>\n".into(),
            ),
            // An address becomes a link, without what stands around it.
            (
                "See https://a.example/x_y_z, or (http://b.example/(1)).",
                format!("<p>See {a}, or ({b}).</p>\n"),
            ),
            (
                "[https://a.example/x_y_z] “https://a.example/x_y_z”…",
                format!("<p>[{a}] “{a}”…</p>\n"),
            ),
            ("https://a.example/x_y_z", format!("<p>{a}</p>\n")),
            // An underscore can be its last character, or a sign for slanted text.
            (
                "https://a.example/x_ _https://a.example/x_y_z_",
                format!("<p>{} <em>{a}</em></p>\n", link("https://a.example/x_")),
            ),
            (
                "http://a.example/?b=1&c=2",
                "<p><a href=\"http://a.example/?b=1&amp;c=2\">http://a.example/?b=1&amp;c=2</a></p>\n".into(),
            ),
            ("Write https:// first", "<p>Write https:// first</p>\n".into()),
            // These are links already, or no text.
            (
                "[http://a.example](http://b.example) `http://c.example`",
                "<p><a href=\"http://b.example\">http://a.example</a> <code>http://c.example</code></p>\n".into(),
            ),
            (
                "    http://a.example",
                "<pre><code>http://a.example</code></pre>\n".into(),
            ),
        ] {
            assert_eq!(from_markdown(text), html, "{text}");
        }
    }

    #[test]
    fn an_attribute_ends_where_it_should() {
        assert_eq!(
            attribute("a \"b\" <c> & d"),
            "a &quot;b&quot; &lt;c&gt; &amp; d"
        );
    }
}
