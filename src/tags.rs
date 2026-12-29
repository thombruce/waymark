// Tags (`+ski-trip`): what a todo is for, several per todo, a sub-task
// having its parent's too. Typed in a title when adding ("Buy gloves
// +ski-trip"), or on a todo's edit page. Names are single words of ASCII
// letters, digits, `-` and `_`, starting with a letter (ASCII, so case is
// ignored throughout, as SQLite's NOCASE does, and a name is safe in a URL
// as it is), unique ignoring case, shown with their `+`. Each has a page,
// `/tags/{name}`: a checklist of its todos (`checklist`), with a form to
// add one tagged.
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::html;
use serde::Deserialize;
use sherwood::{Htmx, SiteContent, page};
use sqlx::{SqliteConnection, SqlitePool};

use crate::checklist;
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

// Give a todo these tags (as well as any it has), creating new ones (or
// reusing one by name, ignoring case).
pub async fn add(
    conn: &mut SqliteConnection,
    todo: i64,
    tags: &[String],
) -> Result<(), sqlx::Error> {
    for tag in tags {
        sqlx::query("INSERT INTO tags (name) VALUES (?) ON CONFLICT DO NOTHING")
            .bind(tag)
            .execute(&mut *conn)
            .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO todo_tags (todo_id, tag_id)
             SELECT ?, id FROM tags WHERE name = ? COLLATE NOCASE",
        )
        .bind(todo)
        .bind(tag)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

// Make a todo's tags exactly these.
pub async fn set(
    conn: &mut SqliteConnection,
    todo: i64,
    tags: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM todo_tags WHERE todo_id = ?")
        .bind(todo)
        .execute(&mut *conn)
        .await?;
    add(conn, todo, tags).await
}

// A tag by name (ignoring case): its id and name as stored.
async fn find(pool: &SqlitePool, name: &str) -> Result<Option<(i64, String)>, sqlx::Error> {
    sqlx::query_as("SELECT id, name FROM tags WHERE name = ? COLLATE NOCASE")
        .bind(name)
        .fetch_optional(pool)
        .await
}

fn page_url(name: &str) -> String {
    format!("/tags/{name}")
}

// `?adding=1`: back from adding one, so the cursor goes to the next.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Again {
    adding: String,
}

// GET /tags/{name}[?adding=1] — the tag's todos as a checklist (its
// sub-tasks too, and a tagged todo's sub-tasks), open first, done ones
// sinking; a form to add one with the tag.
pub async fn show(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(name): Path<String>,
    Query(again): Query<Again>,
) -> Response {
    let focus = !again.adding.is_empty();
    tag_page(&pool, &content, &name, StatusCode::OK, "", None, focus).await
}

// The tag's page; `draft` and `problem` a refused add's.
async fn tag_page(
    pool: &SqlitePool,
    content: &SiteContent,
    name: &str,
    status: StatusCode,
    draft: &str,
    problem: Option<&str>,
    focus: bool,
) -> Response {
    let read = async {
        let Some((id, name)) = find(pool, name).await? else {
            return Ok(None);
        };
        Ok::<_, sqlx::Error>(Some((name, todos::tagged(pool, id).await?)))
    };
    let (name, todos) = match read.await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(content),
        Err(err) => return unavailable(content, &err),
    };
    let url = page_url(&name);
    let body = html! {
        h1 { "+" (name) }
        form method="post" action=(url) {
            @if let Some(problem) = problem {
                div id="title-error" role="alert" { (problem) }
            }
            label for="title" { "New todo +" (name) }
            input id="title" name="title" value=(draft) required maxlength="1000" autocomplete="off"
                autofocus[focus || problem.is_some()]
                aria-invalid=[problem.map(|_| "true")]
                aria-describedby=[problem.map(|_| "title-error")];
            button { "Add" }
        }
        (checklist::section(content, &format!("{url}/tick"), &todos))
    };
    (status, Html(page(&format!("+{name}"), &body, content))).into_response()
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Adding {
    title: String,
}

// POST /tags/{name} — a todo with the tag (and any others typed), then back
// to the page, the cursor in the field for the next. Only to a tag that
// exists; a refused title is shown with its message.
pub async fn add_todo(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(name): Path<String>,
    Form(form): Form<Adding>,
) -> Response {
    let name = match find(&pool, &name).await {
        Ok(Some((_, name))) => name,
        Ok(None) => return gone(&content),
        Err(err) => return unavailable(&content, &err),
    };
    let (title, mut tags) = match title_and_tags(&form.title) {
        Ok(checked) => checked,
        Err(message) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return tag_page(
                &pool,
                &content,
                &name,
                status,
                &form.title,
                Some(message),
                true,
            )
            .await;
        }
    };
    tags.insert(0, name.clone());
    match todos::insert_tagged(&pool, &title, None, &tags).await {
        Ok(_) => Redirect::to(&format!("{}?adding=1", page_url(&name))).into_response(),
        Err(err) => unavailable(&content, &err),
    }
}

// POST /tags/{name}/tick — tick on the tag's checklist.
pub async fn tick(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(name): Path<String>,
    Form(form): Form<checklist::Tick>,
) -> Response {
    // Only on a tag that exists, by its stored name.
    let (id, name) = match find(&pool, &name).await {
        Ok(Some(found)) => found,
        Ok(None) => {
            let back = ("/todos", "Back to the list");
            return checklist::gone(&hx, &content, "There's no such tag.", back);
        }
        Err(err) => return checklist::failed(&hx, &content, &err),
    };
    if let Err(err) = checklist::apply(&pool, &form).await {
        return checklist::failed(&hx, &content, &err);
    }
    if !hx.fragment() {
        return Redirect::to(&page_url(&name)).into_response();
    }
    match todos::tagged(&pool, id).await {
        Ok(todos) => {
            let url = format!("{}/tick", page_url(&name));
            Html(checklist::contents(&content, &url, &todos, None).into_string()).into_response()
        }
        Err(err) => checklist::failed(&hx, &content, &err),
    }
}

fn gone(content: &SiteContent) -> Response {
    message(content, StatusCode::NOT_FOUND, "There's no such tag.")
}

fn unavailable(content: &SiteContent, err: &sqlx::Error) -> Response {
    tracing::error!("tags: {err}");
    message(
        content,
        StatusCode::INTERNAL_SERVER_ERROR,
        todos::UNAVAILABLE,
    )
}

fn message(content: &SiteContent, status: StatusCode, text: &str) -> Response {
    let body = html! {
        h1 { "Tags" }
        p role="alert" { (text) }
        p { a href="/todos" { "Back to the list" } }
    };
    (status, Html(page("Tags", &body, content))).into_response()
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
