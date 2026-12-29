// Tag names and `+tags` in titles.

use crate::todos;

// Longest tag name (in ASCII, bytes are characters), and most tags on one
// todo.
const MAX_NAME: usize = 50;

const MAX_TAGS: usize = 20;

// A tag name as typed (with or without its `+`), if it's one.
pub fn name(word: &str) -> Option<&str> {
    let name = word.strip_prefix('+').unwrap_or(word);
    let mut chars = name.chars();
    let first = chars.next()?;
    let valid = first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && name.len() <= MAX_NAME;
    valid.then_some(name)
}

// A title as typed when adding: the `+tag` words taken out as tags, the rest
// the title ("Buy gloves +ski-trip"). Only a word starting `+` and then a
// letter counts, so "+44 7700…" stays.
pub fn split(title: &str) -> (String, Vec<String>) {
    let mut words = Vec::new();
    let mut tags: Vec<String> = Vec::new();
    for word in title.split_whitespace() {
        match word.starts_with('+').then(|| name(word)).flatten() {
            Some(tag) if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) => {
                tags.push(tag.to_owned());
            }
            Some(_) => {}
            None => words.push(word),
        }
    }
    (words.join(" "), tags)
}

// A title as typed when adding: the title (checked) and its tags, or why
// not: more than 20 tags, or no title besides them.
pub fn title_and_tags(raw: &str) -> Result<(String, Vec<String>), &'static str> {
    let (text, tags) = split(raw);
    if tags.len() > MAX_TAGS {
        return Err("Keep it to 20 tags.");
    }
    match todos::validate(&text) {
        Ok(title) => Ok((title, tags)),
        Err(_) if text.trim().is_empty() && !tags.is_empty() => Err("Add a title as well as tags."),
        Err(message) => Err(message),
    }
}

// The edit page's field ("ski-trip budget", `+` and commas optional): the
// tags, once each, or why not.
pub fn parse_list(text: &str) -> Result<Vec<String>, &'static str> {
    let mut tags: Vec<String> = Vec::new();
    for word in text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
    {
        let tag = name(word).ok_or("Tags are single words: letters, digits, - and _.")?;
        if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            tags.push(tag.to_owned());
        }
    }
    if tags.len() > MAX_TAGS {
        return Err("Keep it to 20 tags.");
    }
    Ok(tags)
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{name, parse_list, split, title_and_tags};

    #[test]
    fn tags_are_taken_from_a_title() {
        assert_eq!(
            split("Buy gloves +ski-trip +Budget"),
            (
                "Buy gloves".to_owned(),
                vec!["ski-trip".to_owned(), "Budget".to_owned()]
            )
        );
        // Not a tag: a number, a lone +, punctuation; repeats once.
        assert_eq!(
            split("Call +44 7700 + now +a,b"),
            ("Call +44 7700 + now +a,b".to_owned(), vec![])
        );
        assert_eq!(
            split("+x Milk +X"),
            ("Milk".to_owned(), vec!["x".to_owned()])
        );
    }

    #[test]
    fn tag_lists_are_words() {
        assert_eq!(
            parse_list("+ski-trip, budget  Budget"),
            Ok(vec!["ski-trip".to_owned(), "budget".to_owned()])
        );
        assert_eq!(parse_list(""), Ok(vec![]));
        assert!(parse_list("ski trip!").is_err());
        assert!(parse_list("9lives").is_err());
        // ASCII only: so "café" isn't a tag, and stays in a title.
        assert_eq!(name("+cafe_2"), Some("cafe_2"));
        assert_eq!(name("+café"), None);
        assert_eq!(split("Coffee +café"), ("Coffee +café".to_owned(), vec![]));
        assert_eq!(name(&"a".repeat(51)), None);
        let many = (0..21)
            .map(|n| format!("t{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(parse_list(&many).is_err());
    }

    #[test]
    fn a_title_needs_words_besides_tags_and_at_most_twenty() {
        assert_eq!(
            title_and_tags("Milk +shop"),
            Ok(("Milk".to_owned(), vec!["shop".to_owned()]))
        );
        assert_eq!(title_and_tags("+shop"), Err("Add a title as well as tags."));
        assert_eq!(title_and_tags("  "), Err("Add a title."));
        let many = (0..21)
            .map(|n| format!("+t{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            title_and_tags(&format!("x {many}")),
            Err("Keep it to 20 tags.")
        );
    }
}
