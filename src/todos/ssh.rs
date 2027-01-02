// The todo list over SSH: Sherwood's default terminal layout shows it as a
// route screen (`Site::screen`), and its actions (`Site::action`) are the
// list's writes, a key each. Todos are picked by their id (`#17`), not their
// place in the list: the screen can be stale (it reloads on `r` or after an
// action), and a place would then pick a different todo than the one seen.
use crate::accounts::Owner;
use crate::db::Pool;
use sherwood::Outcome;
use sherwood::ScreenContext;
use sherwood::ratatui::style::{Modifier, Style};
use sherwood::ratatui::text::{Line, Text};
use time::Date;

use crate::dates;
use crate::todos::{self, Direction, Todo};

// The screen: each todo with its id, ticked off ones crossed out, its
// sub-tasks indented under it (always shown: a screen holds no state to
// open and close them with).
pub async fn text(ctx: ScreenContext<Pool>) -> Result<Text<'static>, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Text::from(crate::accounts::SSH_SIGN_IN));
    };
    let todos = todos::todos(&pool, owner).await?;
    let dim = Style::default().add_modifier(Modifier::DIM);
    let mut lines = vec![
        Line::styled("Todos", Style::default().add_modifier(Modifier::BOLD)),
        Line::styled("Pick a todo by its #number.", dim),
        Line::default(),
    ];
    let today = dates::today();
    // In list order, depth first: each todo, then its sub-tasks, theirs.
    // A todo not yet started is left out with its sub-tasks (as the web's
    // "Not yet"), counted at the end.
    let subs = todos::tree(&todos);
    let waiting: std::collections::HashSet<i64> = todos
        .iter()
        .filter(|t| t.parent_id.is_none() && t.not_yet(today))
        .map(|t| t.id)
        .collect();
    let parents: std::collections::HashMap<i64, Option<i64>> =
        todos.iter().map(|t| (t.id, t.parent_id)).collect();
    let top = |mut id: i64| {
        while let Some(Some(parent)) = parents.get(&id) {
            id = *parent;
        }
        id
    };
    let shown: Vec<&Todo> = todos
        .iter()
        .filter(|t| !waiting.contains(&top(t.id)))
        .collect();
    if shown.is_empty() {
        lines.push(Line::from(if waiting.is_empty() {
            "Nothing to do."
        } else {
            "Nothing to do now."
        }));
    }
    for todo in shown {
        let own = subs.get(&todo.id).map_or(&[][..], Vec::as_slice);
        lines.push(line(todo, own, today));
    }
    if !waiting.is_empty() {
        lines.push(Line::default());
        lines.push(Line::styled(
            format!("{} not yet started", waiting.len()),
            dim,
        ));
    }
    Ok(Text::from(lines))
}

// One todo's line: indented two spaces a level, one with sub-tasks saying
// how many are done.
fn line(todo: &Todo, subs: &[&Todo], today: Date) -> Line<'static> {
    let dim = Style::default().add_modifier(Modifier::DIM);
    let mark = if todo.done { "☑" } else { "☐" };
    let indent = "  ".repeat(usize::try_from(todo.depth).unwrap_or(0));
    let mut line = format!("{indent}#{} {mark} {}", todo.id, todo.title);
    if todo.in_progress() {
        line.push_str(" · in progress");
    }
    if let Some(at) = todo.at() {
        line.push_str(" · ");
        line.push_str(&at);
    }
    // A sub-task starting later than its todo, as on the web.
    if let Some(starts) = todo.starts_later(today) {
        line.push_str(" · from ");
        line.push_str(&dates::label(starts, today));
    }
    // When it's due, as on the web: "· 30 Dec", ", overdue" if not done.
    if let Some(due) = todo.due {
        line.push_str(" · ");
        line.push_str(&dates::label(due, today));
        if !todo.done && due < today {
            line.push_str(", overdue");
        }
    }
    if let Some(rule) = todo.repeat() {
        line.push_str(" · ↻ ");
        line.push_str(&rule.label());
    }
    if let Some(money) = todo.money() {
        line.push_str(" · ");
        line.push_str(&money);
    }
    if !subs.is_empty() {
        let done = subs.iter().filter(|sub| sub.done).count();
        line.push_str(" · ");
        line.push_str(&done.to_string());
        line.push_str(" of ");
        line.push_str(&subs.len().to_string());
        line.push_str(" done");
    }
    if todo.done {
        Line::styled(line, dim.add_modifier(Modifier::CROSSED_OUT))
    } else {
        Line::from(line)
    }
}

// `a`: the input is the new todo's title.
pub async fn add(ctx: ScreenContext<Pool>, input: String) -> Result<Outcome, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Outcome::Rejected(crate::accounts::SSH_SIGN_IN.to_owned()));
    };
    match todos::validate(&input) {
        Ok(title) => todos::insert(&pool, owner, &title, None)
            .await
            .map(|_| Outcome::Done),
        Err(problem) => Ok(Outcome::Rejected(problem.to_owned())),
    }
}

// `s`: a sub-task. The input is its todo's id and the title (`17 Milk`).
pub async fn subtask(ctx: ScreenContext<Pool>, input: String) -> Result<Outcome, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Outcome::Rejected(crate::accounts::SSH_SIGN_IN.to_owned()));
    };
    let input = input.trim();
    let input = input.strip_prefix('#').map_or(input, str::trim_start);
    let (number, title) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
    let title = match todos::validate(title) {
        Ok(checked) => checked,
        Err(_) if number.parse::<i64>().is_err() => {
            return Ok(Outcome::Rejected(
                "Type a todo's #number, then the sub-task (17 Milk).".to_owned(),
            ));
        }
        Err(problem) => return Ok(Outcome::Rejected(problem.to_owned())),
    };
    match pick(&pool, owner, number).await? {
        Ok(id)
            if todos::insert_subtask(&pool, owner, id, &title)
                .await?
                .is_some() =>
        {
            Ok(Outcome::Done)
        }
        Ok(id) => Ok(Outcome::Rejected(format!(
            "#{id} is as deep as sub-tasks go ({} levels).",
            todos::MAX_DEPTH
        ))),
        Err(rejected) => Ok(rejected),
    }
}

// `d`: tick off (or un-tick) the todo with that id.
pub async fn done(ctx: ScreenContext<Pool>, input: String) -> Result<Outcome, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Outcome::Rejected(crate::accounts::SSH_SIGN_IN.to_owned()));
    };
    match pick(&pool, owner, &input).await? {
        Ok(id) => todos::toggle_done(&pool, owner, id)
            .await
            .map(|_| Outcome::Done),
        Err(rejected) => Ok(rejected),
    }
}

// `w`: when it's due. The input is the id and a date (`17 2026-12-30`), or
// the id alone to clear its date.
pub async fn due(ctx: ScreenContext<Pool>, input: String) -> Result<Outcome, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Outcome::Rejected(crate::accounts::SSH_SIGN_IN.to_owned()));
    };
    // A leading `#` may have a space after it, as for the other keys.
    let input = input.trim();
    let input = input.strip_prefix('#').map_or(input, str::trim_start);
    let mut words = input.split_whitespace();
    let (Some(number), date, None) = (words.next(), words.next(), words.next()) else {
        return Ok(Outcome::Rejected(
            "Type a todo's #number, then a date (2026-12-30) or nothing to clear it.".to_owned(),
        ));
    };
    let Ok(id) = number.parse::<i64>() else {
        return Ok(Outcome::Rejected("Type a todo's #number.".to_owned()));
    };
    let due = match date.map(dates::parse) {
        None => None,
        Some(Some(due)) => Some(due),
        Some(None) => {
            return Ok(Outcome::Rejected(
                "Type the date as 2026-12-30, a date that exists.".to_owned(),
            ));
        }
    };
    // One write of the date alone: it can't undo a title edited meanwhile,
    // and a todo deleted meanwhile is refused rather than "done".
    match todos::set_due(&pool, owner, id, due).await? {
        Some(Ok(())) => Ok(Outcome::Done),
        Some(Err(starts)) => Ok(Outcome::Rejected(format!(
            "#{id} starts {}: give a date on or after it.",
            dates::label(starts, dates::today())
        ))),
        None => Ok(Outcome::Rejected(format!("There's no todo #{id}."))),
    }
}

// `x`: delete the todo with that id.
pub async fn delete(ctx: ScreenContext<Pool>, input: String) -> Result<Outcome, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Outcome::Rejected(crate::accounts::SSH_SIGN_IN.to_owned()));
    };
    match pick(&pool, owner, &input).await? {
        Ok(id) => todos::remove(&pool, owner, id)
            .await
            .map(|()| Outcome::Done),
        Err(rejected) => Ok(rejected),
    }
}

// `k` and `j`: move the todo with that id up or down one. At either end
// that's refused rather than silently doing nothing.
pub async fn move_by(
    ctx: ScreenContext<Pool>,
    input: String,
    direction: Direction,
) -> Result<Outcome, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Outcome::Rejected(crate::accounts::SSH_SIGN_IN.to_owned()));
    };
    let id = match pick(&pool, owner, &input).await? {
        Ok(id) => id,
        Err(rejected) => return Ok(rejected),
    };
    if todos::swap_with_neighbour(&pool, owner, id, direction).await? {
        return Ok(Outcome::Done);
    }
    let message = match direction {
        Direction::Up => "It's already at the top.",
        Direction::Down => "It's already at the bottom.",
    };
    Ok(Outcome::Rejected(message.to_owned()))
}

// The id typed (`17` or `#17`), if that todo exists; else the refusal to
// show, with the prompt left open.
async fn pick(
    pool: &Pool,
    owner: Owner,
    input: &str,
) -> Result<Result<i64, Outcome>, crate::db::Error> {
    let input = input.trim();
    let Ok(id) = input
        .strip_prefix('#')
        .unwrap_or(input)
        .trim()
        .parse::<i64>()
    else {
        return Ok(Err(Outcome::Rejected("Type a todo's #number.".to_owned())));
    };
    if todos::is_current(pool, owner, id).await? {
        Ok(Ok(id))
    } else {
        Ok(Err(Outcome::Rejected(format!("There's no todo #{id}."))))
    }
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{add, delete, done, move_by, subtask, text};
    use crate::todos::Direction;
    use sherwood::Outcome;
    use sherwood::ratatui::style::Modifier;

    type TestResult = crate::testing::TestResult;

    async fn lines(pool: &crate::db::Pool) -> Result<Vec<String>, sherwood::testing::BoxError> {
        let text = text(crate::testing::ssh(pool, Some("ada")).await?).await?;
        Ok(text.lines.iter().skip(3).map(ToString::to_string).collect())
    }

    fn rejected(outcome: &Outcome) -> Option<&str> {
        match outcome {
            Outcome::Rejected(message) => Some(message),
            Outcome::Done => None,
        }
    }

    #[tokio::test]
    async fn the_terminal_lists_and_edits_by_id() -> TestResult {
        let pool = crate::testing::database().await?;
        assert_eq!(lines(&pool).await?, ["Nothing to do."]);

        for title in ["Milk", "Eggs", "Bread"] {
            assert!(matches!(
                add(
                    crate::testing::ssh(&pool, Some("ada")).await?,
                    title.to_owned()
                )
                .await?,
                Outcome::Done
            ));
        }
        let blank = add(
            crate::testing::ssh(&pool, Some("ada")).await?,
            "  ".to_owned(),
        )
        .await?;
        assert_eq!(rejected(&blank), Some("Add a title."));
        assert_eq!(
            lines(&pool).await?,
            ["#1 ☐ Milk", "#2 ☐ Eggs", "#3 ☐ Bread"]
        );

        assert!(matches!(
            done(
                crate::testing::ssh(&pool, Some("ada")).await?,
                " 2 ".to_owned()
            )
            .await?,
            Outcome::Done
        ));
        let text = text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
        let eggs = text.lines.get(4).ok_or("no line for Eggs")?;
        assert_eq!(eggs.to_string(), "#2 ☑ Eggs");
        assert!(eggs.style.add_modifier.contains(Modifier::CROSSED_OUT));

        // Ids stay with their todos as they move.
        for (input, direction) in [("3", Direction::Up), ("#1", Direction::Down)] {
            let outcome = move_by(
                crate::testing::ssh(&pool, Some("ada")).await?,
                input.to_owned(),
                direction,
            )
            .await?;
            assert!(matches!(outcome, Outcome::Done), "{input}");
        }
        assert_eq!(
            lines(&pool).await?,
            ["#3 ☐ Bread", "#1 ☐ Milk", "#2 ☑ Eggs"]
        );
        // Past either end is refused, not silently ignored.
        let top = move_by(
            crate::testing::ssh(&pool, Some("ada")).await?,
            "3".to_owned(),
            Direction::Up,
        )
        .await?;
        assert_eq!(rejected(&top), Some("It's already at the top."));
        let bottom = move_by(
            crate::testing::ssh(&pool, Some("ada")).await?,
            "2".to_owned(),
            Direction::Down,
        )
        .await?;
        assert_eq!(rejected(&bottom), Some("It's already at the bottom."));

        assert!(matches!(
            delete(
                crate::testing::ssh(&pool, Some("ada")).await?,
                "#3".to_owned()
            )
            .await?,
            Outcome::Done
        ));
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk", "#2 ☑ Eggs"]);

        // An id that's gone (a stale screen) is refused, never another todo.
        for (input, message) in [
            ("3", "There's no todo #3."),
            ("0", "There's no todo #0."),
            ("two", "Type a todo's #number."),
        ] {
            let outcome = delete(
                crate::testing::ssh(&pool, Some("ada")).await?,
                input.to_owned(),
            )
            .await?;
            assert_eq!(rejected(&outcome), Some(message), "{input}");
        }
        assert_eq!(lines(&pool).await?.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn an_id_is_never_reused() -> TestResult {
        let pool = crate::testing::database().await?;
        for title in ["Milk", "Eggs"] {
            add(
                crate::testing::ssh(&pool, Some("ada")).await?,
                title.to_owned(),
            )
            .await?;
        }
        // The newest todo goes; a new one mustn't take its id, or a screen
        // still showing #2 would act on it.
        delete(
            crate::testing::ssh(&pool, Some("ada")).await?,
            "2".to_owned(),
        )
        .await?;
        add(
            crate::testing::ssh(&pool, Some("ada")).await?,
            "Rent".to_owned(),
        )
        .await?;
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk", "#3 ☐ Rent"]);
        let stale = delete(
            crate::testing::ssh(&pool, Some("ada")).await?,
            "2".to_owned(),
        )
        .await?;
        assert_eq!(rejected(&stale), Some("There's no todo #2."));
        assert_eq!(lines(&pool).await?.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_sets_and_clears_due_dates() -> TestResult {
        let pool = crate::testing::database().await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Milk", None).await?;
        assert!(matches!(
            super::due(
                crate::testing::ssh(&pool, Some("ada")).await?,
                "#1 2099-10-01".to_owned()
            )
            .await?,
            Outcome::Done
        ));
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk · 1 Oct 2099"]);
        assert!(matches!(
            super::due(
                crate::testing::ssh(&pool, Some("ada")).await?,
                " 1 ".to_owned()
            )
            .await?,
            Outcome::Done
        ));
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk"]);
        // "# 1", with a space, as the other keys take it.
        assert!(matches!(
            super::due(
                crate::testing::ssh(&pool, Some("ada")).await?,
                "# 1 2099-10-01".to_owned()
            )
            .await?,
            Outcome::Done
        ));
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk · 1 Oct 2099"]);
        for (input, starts) in [
            ("1 2026-02-30", "Type the date"),
            ("1 tomorrow", "Type the date"),
            ("1 2026-12-30 extra", "Type a todo's"),
            ("", "Type a todo's"),
            ("9 2026-12-30", "There's no todo #9."),
        ] {
            let outcome = super::due(
                crate::testing::ssh(&pool, Some("ada")).await?,
                input.to_owned(),
            )
            .await?;
            assert!(
                rejected(&outcome).is_some_and(|m| m.starts_with(starts)),
                "{input}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_shows_sub_tasks_under_their_todo() -> TestResult {
        let pool = crate::testing::database().await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Groceries", None).await?;
        assert!(matches!(
            subtask(
                crate::testing::ssh(&pool, Some("ada")).await?,
                "#1 Milk".to_owned()
            )
            .await?,
            Outcome::Done
        ));
        assert!(matches!(
            subtask(
                crate::testing::ssh(&pool, Some("ada")).await?,
                "1 Bread".to_owned()
            )
            .await?,
            Outcome::Done
        ));
        crate::todos::toggle_done(&pool, crate::testing::ADA, 2).await?;
        assert_eq!(
            lines(&pool).await?,
            [
                "#1 ☐ Groceries · 1 of 2 done",
                "  #2 ☑ Milk",
                "  #3 ☐ Bread"
            ]
        );
        // Under a sub-task, and so on to `MAX_DEPTH` levels, each indented a
        // level more; then refused. A title is needed.
        for (parent, title) in [(3, "Rye"), (4, "Sourdough"), (5, "Starter")] {
            let added = subtask(
                crate::testing::ssh(&pool, Some("ada")).await?,
                format!("{parent} {title}"),
            )
            .await?;
            assert!(matches!(added, Outcome::Done), "{title}");
        }
        assert_eq!(
            lines(&pool).await?,
            [
                "#1 ☐ Groceries · 1 of 2 done",
                "  #2 ☑ Milk",
                "  #3 ☐ Bread · 0 of 1 done",
                "    #4 ☐ Rye · 0 of 1 done",
                "      #5 ☐ Sourdough · 0 of 1 done",
                "        #6 ☐ Starter"
            ]
        );
        let Outcome::Rejected(deepest) = subtask(
            crate::testing::ssh(&pool, Some("ada")).await?,
            "6 Flour".to_owned(),
        )
        .await?
        else {
            return Err("added past the deepest level".into());
        };
        assert_eq!(deepest, "#6 is as deep as sub-tasks go (5 levels).");
        assert!(matches!(
            subtask(
                crate::testing::ssh(&pool, Some("ada")).await?,
                "1".to_owned()
            )
            .await?,
            Outcome::Rejected(_)
        ));
        assert!(matches!(
            subtask(
                crate::testing::ssh(&pool, Some("ada")).await?,
                "Milk".to_owned()
            )
            .await?,
            Outcome::Rejected(_)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_shows_kinds_of_place() -> TestResult {
        let pool = crate::testing::database().await?;
        crate::testing::exec(
            &pool,
            "INSERT INTO kinds (user_id, name) VALUES (1, 'supermarket')",
        )
        .await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Milk", None).await?;
        crate::testing::exec(
            &pool,
            "INSERT INTO todo_kinds (user_id, todo_id, kind_id) VALUES (1, 1, 1)",
        )
        .await?;
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk · at any supermarket"]);
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_ticks_repeating_todos_into_their_next() -> TestResult {
        let pool = crate::testing::database().await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Water the plants", None).await?;
        crate::testing::exec(
            &pool,
            "UPDATE todos SET repeat_every = 1, repeat_unit = 'week', repeat_from = 'done'",
        )
        .await?;
        assert_eq!(
            lines(&pool).await?,
            ["#1 ☐ Water the plants · ↻ a week after done"]
        );
        assert!(matches!(
            done(
                crate::testing::ssh(&pool, Some("ada")).await?,
                "1".to_owned()
            )
            .await?,
            Outcome::Done
        ));
        let lines = lines(&pool).await?;
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines
                .first()
                .is_some_and(|l| l.starts_with("#2 ☐ Water the plants · ")),
            "{lines:?}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_shows_places() -> TestResult {
        let pool = crate::testing::database().await?;
        crate::testing::exec(
            &pool,
            "INSERT INTO places (user_id, name) VALUES (1, 'Tesco')",
        )
        .await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Milk", None).await?;
        crate::testing::exec(
            &pool,
            "INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 1, 1)",
        )
        .await?;
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk · at Tesco"]);
        // And its amount.
        crate::testing::exec(&pool, "UPDATE todos SET amount = -120").await?;
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk · at Tesco · £1.20"]);
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_shows_due_dates() -> TestResult {
        let pool = crate::testing::database().await?;
        let past = crate::dates::parse("2001-01-02").ok_or("date")?;
        crate::todos::insert(&pool, crate::testing::ADA, "Renew passport", Some(past)).await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Milk", None).await?;
        assert_eq!(
            lines(&pool).await?,
            ["#1 ☐ Renew passport · 2 Jan 2001, overdue", "#2 ☐ Milk"]
        );
        done(
            crate::testing::ssh(&pool, Some("ada")).await?,
            "1".to_owned(),
        )
        .await?;
        assert_eq!(
            lines(&pool).await?.first().map(String::as_str),
            Some("#1 ☑ Renew passport · 2 Jan 2001")
        );
        Ok(())
    }
}
