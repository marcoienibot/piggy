//! Postiz takes and stores texts as HTML, and Mastodon shows them like that.

/// Every line becomes a paragraph, because that is how the editor of Postiz writes line breaks.
pub fn from_text(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let line = line.replace('&', "&amp;");
        let line = line.replace('<', "&lt;").replace('>', "&gt;");
        format!("<p>{line}</p>")
    });
    let html: String = lines.collect();
    if html.is_empty() {
        "<p></p>".into()
    } else {
        html
    }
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
        ("&#39;", "'"),
        ("&#x27;", "'"),
        ("&amp;", "&"),
    ] {
        text = text.replace(entity, character);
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
    }
}
