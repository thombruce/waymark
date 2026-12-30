// A place and its form: a name, an optional address, its point; the
// checks a draft passes.

use serde::Deserialize;

use crate::db::Refused;
use crate::todos::{self, Refusal, TextProblem};

pub struct Place {
    pub id: i64,
    pub name: String,
    pub address: Option<String>,
    // Where it is, once located.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

// A place's form as submitted; an empty address is none.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub(super) name: String,
    pub(super) address: String,
    // The edit page's: the kinds ticked, and a new one's name (empty for
    // none). Read from the form's pairs, as `kinds` repeats.
    #[serde(skip)]
    pub(super) kinds: Vec<i64>,
    #[serde(skip)]
    pub(super) new_kind: String,
}

impl Draft {
    pub(super) fn from_pairs(pairs: Vec<(String, String)>) -> Self {
        let mut draft = Self::default();
        for (key, value) in pairs {
            match key.as_str() {
                "name" => draft.name = value,
                "address" => draft.address = value,
                "kinds" => draft.kinds.extend(value.trim().parse::<i64>().ok()),
                "new_kind" => draft.new_kind = value,
                _ => {}
            }
        }
        draft
    }
}

// A name another place has (ignoring case): the unique index refuses it,
// so there's no check-then-insert race.
pub(super) const DUPLICATE: Refusal = Refusal {
    field: "name",
    message: "You already have a place with that name.",
};

pub(super) fn is_duplicate(err: &crate::db::Error) -> bool {
    err.is_unique_violation()
}

// The name and address, cleaned, or which is wrong and why.
pub(super) fn check(draft: &Draft) -> Result<(String, Option<String>), Refusal> {
    let name = todos::clean(&draft.name).map_err(|problem| Refusal {
        field: "name",
        message: match problem {
            TextProblem::Empty => "Add a name.",
            TextProblem::Control => "Leave out special characters.",
            TextProblem::TooLong => "Keep the name to 200 characters.",
        },
    })?;
    let address = match todos::clean(&draft.address) {
        Ok(address) => Some(address),
        Err(TextProblem::Empty) => None,
        Err(problem) => {
            return Err(Refusal {
                field: "address",
                message: match problem {
                    TextProblem::TooLong => "Keep the address to 200 characters.",
                    TextProblem::Control | TextProblem::Empty => "Leave out special characters.",
                },
            });
        }
    };
    Ok((name, address))
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Pick {
    // `lat,lon` from the list, or empty for none of these.
    pub(super) pick: String,
    // The address the list was found for. Missing (a page from before it
    // was sent), it's empty, so never the place's: the answer is dropped as
    // stale, which is safe.
    pub(super) address: String,
}
