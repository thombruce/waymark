// The signed-in account, as handlers take it.
use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use sherwood::accounts::SignedIn;

use super::model::User;

// The signed-in account, for a handler: its data is the only data it sees.
// A newtype, so it can't be passed where a todo's or a place's id goes, and
// made only here (from the session, or an SSH visitor's account), so a
// handler can't conjure one from a number. (Behind `signed_in`, so there
// always is one; otherwise a 401.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner(pub(in crate::accounts) i64);

impl Owner {
    // Its id, for queries.
    pub const fn id(self) -> i64 {
        self.0
    }

    // ada, for tests (`testing::ADA`).
    #[cfg(test)]
    pub(crate) const fn for_tests(id: i64) -> Self {
        Self(id)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Owner {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
        let SignedIn(user) = SignedIn::<User>::from_request_parts(parts, state).await?;
        Ok(Self(user.id))
    }
}
