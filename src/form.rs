// Form fields' error messages: an alert with an id the field names in its
// `aria-describedby` (with `aria-invalid`, which Drizzle styles), so a
// screen reader hears the message with the field.
use maud::{Markup, html};

// The id of `field`'s message: "title" gives "title-error".
pub fn error_id(field: &str) -> String {
    format!("{field}-error")
}

pub fn error(field: &str, message: &str) -> Markup {
    html! { div id=(error_id(field)) role="alert" { (message) } }
}
