// A kind and its form, and the check a name passes.
use serde::Deserialize;

use crate::todos::{self, Refusal, TextProblem};

#[derive(diesel::Queryable)]
pub struct Kind {
    pub id: i64,
    pub name: String,
}

// A kind's name, cleaned, or why not. `field` is the input it came from.
pub fn check(name: &str, field: &'static str) -> Result<String, Refusal> {
    todos::clean(name).map_err(|problem| Refusal {
        field,
        message: match problem {
            TextProblem::Empty => "Add a name.",
            TextProblem::Control => "Leave out special characters.",
            TextProblem::TooLong => "Keep the name to 200 characters.",
        },
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub(super) name: String,
}
