// The board at `/board`: the list's top-level todos as cards in columns,
// one per stage before done ("To do", "In progress") and Done. A card moves
// by dragging (`assets/board.js`) or by its buttons, which work without JS.
// Moving into Done is ticking it (`todos::set_done`, rolling a repeating
// todo's next copy, to do, the ticked one then history and off the board,
// as off the list); moving out unticks it and sets the stage, which a done
// todo keeps, to go back to.
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{Htmx, Retarget, SiteContent, page};
use time::{Date, Duration};

use crate::accounts::Owner;
use crate::dates;
use crate::db::Pool;
use crate::pages::Section;
use crate::todos::{self, Todo};

const SECTION: Section = Section {
    heading: "Board",
    back: ("/board", "Board"),
    log: "board",
};

// How long a done todo stays in Done (today and the six days before), so
// it doesn't fill with every todo ever ticked.
const DONE_FOR: Duration = Duration::days(7);

// The board's todos: the current, and the week's done, a repeating todo's
// ticked copies (history) among them, so a daily habit shows each day done.
async fn read(pool: &Pool, owner: Owner) -> Result<Vec<Todo>, crate::db::Error> {
    let today = dates::today();
    let since = today.checked_sub(DONE_FOR).unwrap_or(today);
    todos::with_done_since(pool, owner, since).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Todo,
    Doing,
    Done,
}

impl Column {
    const ALL: [Self; 3] = [Self::Todo, Self::Doing, Self::Done];

    const fn name(self) -> &'static str {
        match self {
            Self::Todo => "To do",
            Self::Doing => "In progress",
            Self::Done => "Done",
        }
    }

    // As forms send it, and as `todos.stage` stores the two before done.
    const fn key(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Done => "done",
        }
    }

    fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|column| column.key() == key)
    }

    fn of(todo: &Todo) -> Self {
        match (todo.done, todo.stage.as_str()) {
            (true, _) => Self::Done,
            (false, "doing") => Self::Doing,
            _ => Self::Todo,
        }
    }
}

// GET /board
pub async fn show(State(pool): State<Pool>, owner: Owner, content: SiteContent) -> Response {
    match read(&pool, owner).await {
        Ok(list) => {
            let body = html! {
                h1 { (SECTION.heading) }
                // What a move did, or why it didn't, said aloud; outside the
                // board, which a move replaces.
                p #board-status role="status" {}
                (board(&list, &content, dates::today(), None))
                script type="module" src=(content.asset_href("board.js")) {}
            };
            Html(page(SECTION.heading, &body, &content)).into_response()
        }
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

#[derive(Deserialize)]
pub struct Move {
    to: String,
}

// POST /board/{id}/move (`to`: a column's key): then, for htmx, the board
// (the whole board, as a move changes two columns) with the moved card
// focused and the move said in the status line; else back to the board.
// Only cards move: a sub-task, a repeating todo's history or a todo that's
// gone is refused as gone.
pub async fn move_to(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    hx: Htmx,
    Path(id): Path<i64>,
    Form(form): Form<Move>,
) -> Response {
    let refused = |status: StatusCode, text: &str| {
        // htmx: into the status line, the board left as it is (a dragged
        // card is put back by board.js, which reloads it).
        if hx.fragment() {
            (
                status,
                Retarget::new("#board-status", "innerHTML"),
                text.to_owned(),
            )
                .into_response()
        } else {
            SECTION.message(&content, status, text)
        }
    };
    let failed = |err: &crate::db::Error| {
        tracing::error!("{}: {err}", SECTION.log);
        refused(StatusCode::INTERNAL_SERVER_ERROR, crate::todos::UNAVAILABLE)
    };
    let Some(to) = Column::parse(&form.to) else {
        return refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Move it to To do, In progress or Done.",
        );
    };
    let card = match todos::find(&pool, owner, id).await {
        Ok(Some(todo)) if todo.parent_id.is_none() => Some(todo),
        Ok(_) => None,
        Err(err) => return failed(&err),
    };
    // Its title, for saying so: from before the move, as a repeating todo
    // ticked is history after it, and off the board.
    let title = card
        .as_ref()
        .map(|todo| todo.title.clone())
        .unwrap_or_default();
    let moved = match (card, to) {
        (None, _) => Ok(false),
        // Ticking: history is left alone (and doesn't roll), so ask first.
        (Some(_), Column::Done) => match todos::is_current(&pool, owner, id).await {
            Ok(true) => todos::set_done(&pool, owner, id, true)
                .await
                .map(|t| t.is_some()),
            other => other,
        },
        (Some(_), stage) => todos::move_to_stage(&pool, owner, id, stage.key()).await,
    };
    match moved {
        Ok(true) => {}
        Ok(false) => return refused(StatusCode::NOT_FOUND, "That todo's gone, or isn't a card."),
        Err(err) => return failed(&err),
    }
    if !hx.fragment() {
        return Redirect::to("/board").into_response();
    }
    match read(&pool, owner).await {
        Ok(list) => {
            // Moved, but not yet started (unticked, say): off the board.
            let waiting = list.iter().any(|t| t.id == id && t.not_yet(dates::today()));
            let said = if waiting {
                format!(
                    "Moved {title} to {}; not yet started, so off the board.",
                    to.name()
                )
            } else {
                format!("Moved {title} to {}.", to.name())
            };
            // Its contents swapped, not the element: a live region replaced
            // whole often goes unannounced.
            Html(html! {
                (board(&list, &content, dates::today(), Some((id, to))))
                p #board-status hx-swap-oob="innerHTML" { (said) }
            })
            .into_response()
        }
        Err(err) => failed(&err),
    }
}

// The columns: each top-level todo as a card in its own, with its sub-tasks
// counted. Done shows those ticked in the last week, history copies too.
// `moved`: the card a move just moved and its column, the card focused so a
// keyboard carries on from it; or, if it's no longer in its column (a
// repeating todo ticked: its next is to do), the column's heading.
fn board(
    list: &[Todo],
    content: &SiteContent,
    today: Date,
    moved: Option<(i64, Column)>,
) -> Markup {
    let recent = today.checked_sub(DONE_FOR).unwrap_or(today);
    let shown = |todo: &&Todo| {
        todo.parent_id.is_none() && (!todo.done || todo.done_on.is_some_and(|on| on > recent))
    };
    // What's not yet started is out of play: counted under To do, not shown.
    let (waiting, cards): (Vec<&Todo>, Vec<&Todo>) = list
        .iter()
        .filter(shown)
        .partition(|todo| todo.not_yet(today));
    // Each todo's sub-tasks, once for every card.
    let tree = todos::tree(list);
    let focus_card = moved
        .map(|(id, _)| id)
        .filter(|id| cards.iter().any(|t| t.id == *id));
    let focus_column = moved
        .filter(|_| focus_card.is_none())
        .map(|(_, column)| column);
    html! {
        div #board .wide {
            @for column in Column::ALL {
                @let here: Vec<&&Todo> = cards.iter().filter(|todo| Column::of(todo) == column).collect();
                section aria-labelledby=(format!("column-{}", column.key())) {
                    @let focused = focus_column == Some(column);
                    h2 id=(format!("column-{}", column.key()))
                        tabindex=[focused.then_some("-1")] autofocus[focused] { (column.name()) }
                    ul data-column=(column.key())
                        data-sortable=(content.asset_href("vendor/sortable.esm.js")) {
                        @for todo in &here {
                            (card(todo, &tree, column, today, focus_card == Some(todo.id)))
                        }
                    }
                    @if here.is_empty() {
                        p data-empty { "Nothing here." }
                    }
                    @if column == Column::ALL[0] && !waiting.is_empty() {
                        p data-waiting { (waiting.len()) " not yet started" }
                    }
                }
            }
        }
    }
}

fn card(todo: &Todo, tree: &todos::Tree<'_>, column: Column, today: Date, focused: bool) -> Markup {
    let subs = tree.get(&todo.id).map_or(&[][..], Vec::as_slice);
    let done = subs.iter().filter(|sub| sub.done).count();
    let action = format!("/board/{}/move", todo.id);
    // History (a repeating todo's ticked copy) stays where it is: no
    // buttons, no id for a drag to post, not draggable (board.js).
    let history = !todo.current;
    html! {
        li id=(format!("card-{}", todo.id)) data-id=[(!history).then_some(todo.id)]
            data-history[history]
            tabindex=[focused.then_some("-1")] autofocus[focused] {
            a href=(format!("/todos/{}/edit", todo.id)) { (todo.title) }
            @if let Some(at) = todo.at() {
                small data-place { (at) }
            }
            // History says when it was done, not when it was due: a week of
            // a daily habit is otherwise seven cards alike, and the date
            // says why it has no buttons.
            @if let Some(on) = todo.done_on.filter(|_| history) {
                small data-done-on { "done " (dates::label(on, today)) }
            } @else if let Some(due) = todo.due {
                (todos::due_date(todo.id, due, todo.done, today))
            }
            @if let Some(money) = todo.money() {
                small data-amount { (money) }
            }
            @if let Some(total) = todos::subtotal(tree, todo.id, &todo.currency) {
                small data-subtotal { (total) }
            }
            // (History's sub-tasks, under it, aren't read: no count.)
            @if !subs.is_empty() {
                small data-subtasks { (done) " of " (subs.len()) " done" }
            }
            @if !history {
                form method="post" action=(action)
                    hx-post=(action) hx-target="#board" hx-swap="outerHTML" {
                    @for other in Column::ALL.into_iter().filter(|other| *other != column) {
                        button.button-link name="to" value=(other.key())
                            aria-label=(format!("Move to {}: {}", other.name(), todo.title)) {
                            (other.name())
                        }
                    }
                }
            }
        }
    }
}

// The board's routes and nav entry.
pub fn mount(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use axum::routing::{get, post};
    use sherwood::accounts::signed_in;
    site.route("/board", signed_in(get(show)))
        .route("/board/{id}/move", signed_in(post(move_to)))
        .nav("/board", "Board")
}

#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use axum::http::StatusCode;
    use axum::http::header::LOCATION;
    use tower::ServiceExt as _;

    use crate::testing::*;

    async fn ssh_for_ada(
        pool: &crate::db::Pool,
    ) -> Result<sherwood::ScreenContext<crate::db::Pool>, BoxError> {
        crate::testing::ssh(pool, Some("ada")).await
    }

    // Which column card `id` is in on the board, if any.
    fn column_of(page: &str, id: i64) -> Option<String> {
        let card = format!(r#"id="card-{id}""#);
        page.split(r#"<section aria-labelledby="column-"#)
            .skip(1)
            .find(|column| column.contains(&card))
            .and_then(|column| column.split('"').next())
            .map(str::to_owned)
    }

    // Top-level todos are cards in their stage's column, sub-tasks counted
    // on them; buttons move a card (htmx: the board back), into Done is
    // ticking, back out unticks to the stage; a bad column or a gone todo
    // is refused.
    #[tokio::test]
    async fn cards_move_between_the_columns() -> TestResult {
        let pool = database().await?;
        let app = app_on(pool.clone()).await?;
        for (uri, form) in [
            ("/todos", "title=Milk"),
            ("/todos", "title=Bread"),
            ("/todos/1/subtasks", "title=Oat"),
        ] {
            app.clone().oneshot(post(uri, form, false)?).await?;
        }
        let board = || async { body_string(app.clone().oneshot(get("/board")?).await?).await };
        let page = board().await?;
        assert_eq!(column_of(&page, 1).as_deref(), Some("todo"), "{page}");
        assert_eq!(column_of(&page, 2).as_deref(), Some("todo"));
        assert_eq!(column_of(&page, 3), None, "a sub-task isn't a card");
        assert!(page.contains("0 of 1 done"), "{page}");
        assert!(
            page.contains(r#"aria-label="Move to In progress: Milk""#),
            "{page}"
        );

        let res = app
            .clone()
            .oneshot(post("/board/1/move", "to=doing", false)?)
            .await?;
        assert_eq!(
            res.headers().get(LOCATION).and_then(|v| v.to_str().ok()),
            Some("/board")
        );
        assert_eq!(column_of(&board().await?, 1).as_deref(), Some("doing"));
        let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
        assert!(
            list.contains(r#"<small id="stage-1" data-stage>in progress</small>"#),
            "{list}"
        );
        let ssh = crate::todos::ssh::text(ssh_for_ada(&pool).await?)
            .await?
            .to_string();
        assert!(ssh.contains("#1 ☐ Milk · in progress"), "{ssh}");

        let res = app
            .clone()
            .oneshot(post("/board/1/move", "to=done", true)?)
            .await?;
        let fragment = body_string(res).await?;
        assert!(
            fragment.starts_with(r#"<div class="wide" id="board">"#),
            "{fragment}"
        );
        assert_eq!(column_of(&fragment, 1).as_deref(), Some("done"));
        // The moved card focused, and the move said in the status line.
        assert!(
            fragment.contains(r#"<li id="card-1" data-id="1" tabindex="-1" autofocus>"#),
            "{fragment}"
        );
        assert!(
            fragment.contains(
                r#"<p id="board-status" hx-swap-oob="innerHTML">Moved Milk to Done.</p>"#
            ),
            "{fragment}"
        );
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM todos WHERE id = 1 AND done AND done_on IS NOT NULL"
            )
            .await?,
            1
        );

        app.clone()
            .oneshot(post("/board/1/move", "to=doing", false)?)
            .await?;
        assert_eq!(
            column_of(&board().await?, 1).as_deref(),
            Some("doing"),
            "unticked, back to its stage"
        );
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM todos WHERE id = 1 AND NOT done"
            )
            .await?,
            1
        );

        let res = app
            .clone()
            .oneshot(post("/board/1/move", "to=later", false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let res = app
            .clone()
            .oneshot(post("/board/99/move", "to=done", false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        Ok(())
    }

    // Into Done is ticking: a repeating todo rolls its next copy, to do,
    // and the one ticked is history, left off the board as off the list.
    // Done shows only the last week's.
    #[tokio::test]
    async fn done_rolls_a_repeating_todo_and_shows_a_week() -> TestResult {
        let pool = database().await?;
        let app = app_on(pool.clone()).await?;
        let today = crate::dates::today();
        let form = format!(
            "title=Bins&due={today}&place=&repeat_from=due&repeat_every=1&repeat_unit=week"
        );
        for (uri, form) in [
            ("/todos", "title=Bins"),
            ("/todos/1/edit", form.as_str()),
            ("/todos", "title=Milk"),
        ] {
            app.clone().oneshot(post(uri, form, false)?).await?;
        }
        app.clone()
            .oneshot(post("/board/1/move", "to=doing", false)?)
            .await?;
        // With htmx: said by its title, and the ticked copy (history, now)
        // focused in Done, where it stays the week.
        let res = app
            .clone()
            .oneshot(post("/board/1/move", "to=done", true)?)
            .await?;
        let fragment = body_string(res).await?;
        assert!(fragment.contains(">Moved Bins to Done.</p>"), "{fragment}");
        assert!(
            fragment.contains(r#"<li id="card-1" data-history tabindex="-1" autofocus>"#),
            "{fragment}"
        );
        let page = body_string(app.clone().oneshot(get("/board")?).await?).await?;
        assert_eq!(
            column_of(&page, 1).as_deref(),
            Some("done"),
            "history: {page}"
        );
        assert_eq!(
            column_of(&page, 3).as_deref(),
            Some("todo"),
            "the next copy, to do: {page}"
        );

        app.clone()
            .oneshot(post("/board/2/move", "to=done", false)?)
            .await?;
        let page = body_string(app.clone().oneshot(get("/board")?).await?).await?;
        assert_eq!(column_of(&page, 2).as_deref(), Some("done"), "{page}");
        // The last week: today and the six days before.
        let done_on = |days: i64| {
            let pool = pool.clone();
            async move {
                let sql =
                    format!("UPDATE todos SET done_on = '{today}'::date - {days} WHERE id = 2");
                exec(&pool, &sql).await
            }
        };
        done_on(6).await?;
        let page = body_string(app.clone().oneshot(get("/board")?).await?).await?;
        assert_eq!(
            column_of(&page, 2).as_deref(),
            Some("done"),
            "six days ago: {page}"
        );
        done_on(7).await?;
        let page = body_string(app.oneshot(get("/board")?).await?).await?;
        assert_eq!(column_of(&page, 2), None, "a week ago: {page}");
        Ok(())
    }

    // Only cards move: a sub-task, a repeating todo's history and a gone
    // todo are refused, changing nothing (ticking history from the list
    // makes no new copy either). For htmx a refusal goes to the status
    // line, the board left as it is: never a page inside the page.
    #[tokio::test]
    async fn only_cards_move_and_a_refusal_stays_in_the_status_line() -> TestResult {
        let pool = database().await?;
        let app = app_on(pool.clone()).await?;
        let today = crate::dates::today();
        let form = format!(
            "title=Bins&due={today}&place=&repeat_from=due&repeat_every=1&repeat_unit=week"
        );
        for (uri, form) in [
            ("/todos", "title=Bins"),
            ("/todos/1/edit", form.as_str()),
            ("/todos/1/done", "done=on"),
            ("/todos/2/subtasks", "title=Bag"),
        ] {
            app.clone().oneshot(post(uri, form, false)?).await?;
        }
        // 1 is history (2, its next copy, is open); 3 is 2's sub-task.
        let todos = "SELECT COUNT(*) FROM todos";
        assert_eq!(count(&pool, todos).await?, 3);
        for (id, to) in [
            (1, "done"),
            (1, "doing"),
            (3, "doing"),
            (3, "done"),
            (99, "done"),
        ] {
            let res = app
                .clone()
                .oneshot(post(
                    &format!("/board/{id}/move"),
                    &format!("to={to}"),
                    true,
                )?)
                .await?;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{id} {to}");
            let retarget = res
                .headers()
                .get("hx-retarget")
                .and_then(|v| v.to_str().ok());
            assert_eq!(retarget, Some("#board-status"), "{id} {to}");
            let body = body_string(res).await?;
            assert!(!body.contains("<nav"), "{body}");
        }
        assert_eq!(
            count(&pool, todos).await?,
            3,
            "history moved to Done made no copy"
        );
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM todos WHERE stage = 'doing'").await?,
            0
        );
        // The store refuses a sub-task itself too, not only the handler.
        let moved = crate::todos::move_to_stage(&pool, ADA, 3, "doing").await?;
        assert!(!moved, "a sub-task isn't a card");
        // With no open copy left in its series (2's rule dropped, 2 ticked),
        // ticking history from the list still makes no new copy.
        exec(&pool, "UPDATE todos SET repeat_every = NULL, repeat_unit = NULL, repeat_from = NULL WHERE id = 2").await?;
        app.clone()
            .oneshot(post("/todos/2/done", "done=on", false)?)
            .await?;
        app.clone()
            .oneshot(post("/todos/1/done", "done=on", false)?)
            .await?;
        assert_eq!(
            count(&pool, todos).await?,
            3,
            "nor ticking history from the list"
        );
        let res = app
            .oneshot(post("/board/2/move", "to=later", true)?)
            .await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!body_string(res).await?.contains("<nav"));
        Ok(())
    }

    // A daily habit ticked: its copy (history) in Done, not movable, its
    // next to do; one ticked eight days ago gone from Done.
    #[tokio::test]
    async fn done_shows_the_weeks_ticks_history_too() -> TestResult {
        let pool = database().await?;
        let app = app_on(pool.clone()).await?;
        for title in ["Workout", "Old"] {
            crate::todos::insert(&pool, crate::testing::ADA, title, None).await?;
        }
        exec(
            &pool,
            "UPDATE todos SET repeat_every = 1, repeat_unit = 'day', repeat_from = 'done'",
        )
        .await?;
        // A sub-task, one of two done, so a count would mislead.
        for title in ["Stretch", "Run"] {
            crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, title).await?;
        }
        exec(
            &pool,
            "UPDATE todos SET done = true, done_on = CURRENT_DATE WHERE title = 'Stretch'",
        )
        .await?;
        for id in [1, 2] {
            crate::todos::set_done(&pool, crate::testing::ADA, id, true).await?;
        }
        exec(&pool, "UPDATE todos SET done_on = done_on - 8 WHERE id = 2").await?;
        let page = body_string(app.clone().oneshot(get("/board")?).await?).await?;
        assert_eq!(column_of(&page, 1).as_deref(), Some("done"), "{page}");
        let card = page.split(r#"id="card-1""#).nth(1).unwrap_or_default();
        let card = card.split("</li>").next().unwrap_or_default();
        assert!(card.starts_with(" data-history"), "no id to drag: {card}");
        assert!(!card.contains("Move to"), "history doesn't move: {card}");
        let today = crate::dates::label(crate::dates::today(), crate::dates::today());
        assert!(
            card.contains(&format!("<small data-done-on>done {today}</small>")),
            "when: {card}"
        );
        assert!(!card.contains(" done</small>"), "no sub-task count: {card}");
        assert_eq!(column_of(&page, 5).as_deref(), Some("todo"), "its next");
        assert_eq!(column_of(&page, 2), None, "ticked eight days ago");
        // Its move is still refused, as gone.
        let res = app
            .oneshot(post("/board/1/move", "to=todo", false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        Ok(())
    }
}
