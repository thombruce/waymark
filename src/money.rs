// Money: amounts in a currency's minor units (pence), signed (in is
// positive, out negative), in the account's one currency
// (`users.currency`, a code). Read from a form as a positive amount and a
// direction; said as a bank statement does: costs plain ("£12.00"),
// income marked ("+£2,400.00").

// How many minor-unit digits a currency has (pence: 2; yen: 0).
fn digits(currency: &str) -> u32 {
    match currency {
        "JPY" | "KRW" | "ISK" => 0,
        _ => 2,
    }
}

// The same, as a width for formatting.
fn width(currency: &str) -> usize {
    usize::try_from(digits(currency)).unwrap_or(2)
}

// Its symbol, before the amount; else the code and a space ("CHF 12.00").
fn symbol(currency: &str) -> String {
    match currency {
        "GBP" => "£".to_owned(),
        "EUR" => "€".to_owned(),
        "USD" => "$".to_owned(),
        "JPY" => "¥".to_owned(),
        code => format!("{code} "),
    }
}

// An amount said: "£12.00" out, "+£2,400.00" in.
pub fn format(amount: i64, currency: &str) -> String {
    let scale = 10_u64.pow(digits(currency));
    let whole = amount.unsigned_abs();
    let (major, minor) = (
        whole.checked_div(scale).unwrap_or(0),
        whole.checked_rem(scale).unwrap_or(0),
    );
    // Thousands grouped by commas.
    let major = major.to_string();
    let mut grouped = String::new();
    for (i, c) in major.chars().enumerate() {
        let left = major.len().saturating_sub(i);
        if i > 0 && left % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if amount > 0 { "+" } else { "" };
    let places = width(currency);
    if places == 0 {
        format!("{sign}{}{grouped}", symbol(currency))
    } else {
        format!("{sign}{}{grouped}.{minor:0places$}", symbol(currency))
    }
}

// The form's amount as minor units, positive: digits, and at most the
// currency's places after a "."; empty is none. A direction signs it.
pub fn parse(text: &str, currency: &str) -> Result<Option<i64>, &'static str> {
    const REFUSED: &str = "Use digits, and a . before the smaller units (12.50).";
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let places = digits(currency);
    let (major, minor) = text.split_once('.').unwrap_or((text, ""));
    let all_digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if major.is_empty() || !all_digits(major) || !all_digits(minor) {
        return Err(REFUSED);
    }
    if (places == 0 && text.contains('.')) || minor.len() > width(currency) {
        return Err(if places == 0 {
            "Use whole units: this currency has none smaller."
        } else {
            REFUSED
        });
    }
    // Up to a trillion units: far past any todo, and well inside i64.
    if major.len() > 12 {
        return Err("That's too large an amount.");
    }
    let scale = 10_i64.pow(places);
    let minor_scale = 10_i64.pow(places.saturating_sub(u32::try_from(minor.len()).unwrap_or(0)));
    let major: i64 = major.parse().map_err(|_| REFUSED)?;
    let minor: i64 = if minor.is_empty() {
        0
    } else {
        minor.parse().map_err(|_| REFUSED)?
    };
    major
        .checked_mul(scale)
        .and_then(|m| {
            minor
                .checked_mul(minor_scale)
                .and_then(|n| m.checked_add(n))
        })
        // Nothing is no amount, as empty is.
        .map(|amount| (amount != 0).then_some(amount))
        .ok_or("That's too large an amount.")
}

// Which way it goes: a cost (out, stored negative) or income (in).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Cost,
    Income,
}

impl Direction {
    // As a form sends it; anything else is the type's default.
    pub fn from_form(value: &str, default: Self) -> Self {
        match value {
            "income" => Self::Income,
            "cost" => Self::Cost,
            _ => default,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Cost => "cost",
            Self::Income => "income",
        }
    }

    // A stored amount's direction.
    pub const fn of(amount: i64) -> Self {
        if amount > 0 { Self::Income } else { Self::Cost }
    }

    // A positive amount, signed (None if it can't be: one past `i64::MAX`,
    // which `parse` never gives).
    pub const fn sign(self, amount: i64) -> Option<i64> {
        match self {
            Self::Cost => amount.checked_neg(),
            Self::Income => Some(amount),
        }
    }
}

// A stored amount as the form shows it: positive, no symbol ("12.50").
pub fn field(amount: i64, currency: &str) -> String {
    let places = digits(currency);
    let scale = 10_u64.pow(places);
    let whole = amount.unsigned_abs();
    let (major, minor) = (
        whole.checked_div(scale).unwrap_or(0),
        whole.checked_rem(scale).unwrap_or(0),
    );
    let places = width(currency);
    if places == 0 {
        major.to_string()
    } else {
        format!("{major}.{minor:0places$}")
    }
}

// A form's amount and direction, checked: none, or minor units signed by
// the direction (`default` when the form names none: a todo's a cost, an
// event's income). A refusal names the `amount` field.
pub fn check(
    amount: &str,
    direction: &str,
    default: Direction,
    currency: &str,
) -> Result<Option<i64>, sherwood::form::Refusal> {
    let refused = |message| sherwood::form::Refusal {
        field: "amount",
        message,
    };
    let amount = parse(amount, currency).map_err(refused)?;
    let direction = Direction::from_form(direction, default);
    amount
        .map(|amount| {
            direction
                .sign(amount)
                .ok_or_else(|| refused("That's too large an amount."))
        })
        .transpose()
}

// The "Amount (optional)" fieldset: a refusal's message first (at its
// field), the amount in `currency`, and which way, `default` unless the
// draft says otherwise. Empty saves none.
pub fn fields(
    currency: &str,
    amount: &str,
    direction: &str,
    default: Direction,
    problem: Option<sherwood::form::Refusal>,
) -> maud::Markup {
    let marks = sherwood::form::Marks::of(problem, "amount");
    let direction = Direction::from_form(direction, default);
    maud::html! {
        fieldset {
            legend { "Amount (optional)" }
            @if let Some(problem) = problem.filter(|p| p.field == "amount") {
                (problem.error())
            }
            label for="amount" { "In " (currency) }
            input id="amount" name="amount" value=(amount) inputmode="decimal"
                autocomplete="off" placeholder="12.50"
                autofocus[marks.focus]
                aria-invalid=[marks.invalid] aria-describedby=[marks.described];
            @for (value, label) in [(Direction::Cost, "A cost"), (Direction::Income, "Income")] {
                @let id = format!("direction-{}", value.key());
                div {
                    input type="radio" id=(id) name="direction" value=(value.key())
                        checked[direction == value];
                    label for=(id) { (label) }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction, field, format, parse};

    #[test]
    fn amounts_read_as_a_statement_does() {
        assert_eq!(format(-1200, "GBP"), "£12.00");
        assert_eq!(format(240_000, "GBP"), "+£2,400.00");
        assert_eq!(format(-123_456_789, "EUR"), "€1,234,567.89");
        assert_eq!(format(0, "GBP"), "£0.00");
        assert_eq!(format(-5, "USD"), "$0.05");
        assert_eq!(format(-1500, "JPY"), "¥1,500");
        assert_eq!(format(-999, "CHF"), "CHF 9.99");
        assert_eq!(format(i64::MIN, "GBP"), "£92,233,720,368,547,758.08");
    }

    #[test]
    fn a_form_amount_is_digits_and_smaller_units() {
        assert_eq!(parse("", "GBP"), Ok(None));
        assert_eq!(parse(" 12 ", "GBP"), Ok(Some(1200)));
        assert_eq!(parse("12.5", "GBP"), Ok(Some(1250)));
        assert_eq!(parse("12.05", "GBP"), Ok(Some(1205)));
        assert_eq!(parse("0.99", "GBP"), Ok(Some(99)));
        assert_eq!(parse("0", "GBP"), Ok(None), "nothing is none");
        assert_eq!(parse("0.00", "GBP"), Ok(None));
        assert_eq!(parse("12.", "GBP"), Ok(Some(1200)));
        assert_eq!(parse("1500", "JPY"), Ok(Some(1500)));
        for refused in ["12.345", "-5", "£5", "1,200", ".5", "1e3", "x"] {
            assert!(parse(refused, "GBP").is_err(), "{refused}");
        }
        assert!(parse("1.5", "JPY").is_err());
        assert!(parse("1234567890123", "GBP").is_err(), "too large");
        assert_eq!(
            parse("999999999999.99", "GBP"),
            Ok(Some(99_999_999_999_999))
        );
    }

    #[test]
    fn a_direction_signs_and_reads_back() {
        assert_eq!(Direction::Cost.sign(1200), Some(-1200));
        assert_eq!(Direction::Income.sign(1200), Some(1200));
        assert_eq!(Direction::Cost.sign(i64::MIN), None);
        assert_eq!(Direction::of(-1), Direction::Cost);
        assert_eq!(Direction::of(1), Direction::Income);
        assert_eq!(
            Direction::from_form("nonsense", Direction::Cost),
            Direction::Cost
        );
        assert_eq!(field(-1205, "GBP"), "12.05");
        assert_eq!(field(1500, "JPY"), "1500");
    }
}
