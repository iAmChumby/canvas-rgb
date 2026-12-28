//! #1150: no name from an effect file carries a control, invisible or right-to-left character.

use canvas_html::HtmlEffect;
use canvas_proto::{Effect, PropKind, Props};

/// U+202E turns the text after it around; U+200B shows as nothing.
const HTML: &str = concat!(
    "<title>\u{202e}porD\u{200b}knI</title>",
    "<meta description=\"a\u{202e}b\">",
    "<meta property=\"mode\" label=\"Mo\u{202e}de\" type=\"combobox\" values=\"Fa\u{200b}st,Slow\" default=\"Fa\u{200b}st\">",
    "<meta property=\"words\" label=\"Words\u{2066}\" type=\"textfield\" default=\"h\u{202e}i\">",
    "<canvas id=\"c\" width=\"8\" height=\"8\"></canvas><script>var x = 1;</script>"
);

#[test]
fn names_from_the_file_have_no_invisible_or_right_to_left_characters() {
    assert_eq!(canvas_html::title(HTML).as_deref(), Some(" porD knI"));
    let schema = HtmlEffect::from_source("t", HTML, &Props::new()).expect("loads").schema();
    assert_eq!(schema.name, " porD knI");
    assert_eq!(schema.description, "a b");
    let labels: Vec<&str> = schema.properties.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["Mo de", "Words "]);
    let choices: Vec<(Vec<String>, String)> = schema
        .properties
        .iter()
        .filter_map(|p| match &p.kind {
            PropKind::Choice { options, default } => Some((options.clone(), default.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        choices,
        [(vec!["Fa st".to_string(), "Slow".to_string()], "Fa st".to_string()), (vec!["h i".to_string()], "h i".to_string())]
    );
}
