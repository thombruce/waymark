// A kind's edit page, /kinds/{id}/edit: renaming and deleting.
use crate::accounts::Owner;
use crate::db::Pool;
use crate::db::Refused;
use crate::pages::Section;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use sherwood::SiteContent;

use super::html::edit_page;
use super::model::{Draft, check};
use super::store::{find, remove, rename};
use crate::todos::Refusal;

// GET /kinds/{id}/edit
pub async fn edit(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match find(&pool, owner, id).await {
        Ok(Some(name)) => edit_page(&content, id, &name, None, StatusCode::OK),
        Ok(None) => gone(&content),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// POST /kinds/{id}/edit — rename, then back to the places page.
pub async fn save(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(draft): Form<Draft>,
) -> Response {
    let name = match check(&draft.name, "name") {
        Ok(name) => name,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft.name, Some(refusal), status);
        }
    };
    match rename(&pool, owner, id, &name).await {
        Ok(true) => Redirect::to("/places").into_response(),
        Ok(false) => gone(&content),
        Err(err) if err.is_unique_violation() => {
            let refusal = Refusal {
                field: "name",
                message: "You already have a kind with that name.",
            };
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(&content, id, &draft.name, Some(refusal), status)
        }
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// POST /kinds/{id}/delete — places stop being it; its todos stay, without
// a kind (ON DELETE CASCADE and SET NULL).
pub async fn delete(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match remove(&pool, owner, id).await {
        Ok(()) => Redirect::to("/places").into_response(),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

const SECTION: Section = Section {
    heading: "Kinds of place",
    back: ("/places", "Back to places"),
    log: "kinds",
};

fn gone(content: &SiteContent) -> Response {
    SECTION.message(
        content,
        StatusCode::NOT_FOUND,
        "That kind of place is gone.",
    )
}
