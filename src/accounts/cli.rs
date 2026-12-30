// The account commands (sign-up is closed): `waymark add-user NAME` and
// `waymark set-password NAME`, the password read from standard input, so
// it stays out of the shell's history:
//
//   read -rs pw && printf '%s' "$pw" | waymark add-user ada
use super::model::{check_password, check_username};
use super::store;
use crate::db::{Pool, Refused};

pub const COMMANDS: [&str; 2] = ["add-user", "set-password"];

pub const USAGE: &str =
    "usage: waymark [add-user NAME | set-password NAME] (the password on stdin)";

// What to say when it's done, or why it isn't.
pub async fn run(pool: &Pool, command: &str, name: &str, password: &str) -> Result<String, String> {
    check_password(password)?;
    let password = password.to_owned();
    let hash = tokio::task::spawn_blocking(move || password_auth::generate_hash(password))
        .await
        .map_err(|err| err.to_string())?;
    match command {
        "add-user" => {
            check_username(name)?;
            match store::insert(pool, name, &hash).await {
                Ok(_) => Ok(format!("Added {name}.")),
                Err(err) if err.is_unique_violation() => Err(format!("{name} is taken.")),
                Err(err) => Err(err.to_string()),
            }
        }
        "set-password" => match store::set_password(pool, name, &hash).await {
            Ok(true) => Ok(format!("Changed {name}'s password (their sessions end).")),
            Ok(false) => Err(format!("There's no {name}.")),
            Err(err) => Err(err.to_string()),
        },
        _ => Err(USAGE.to_owned()),
    }
}
