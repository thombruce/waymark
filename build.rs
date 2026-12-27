// Rebuild when migrations change: `sqlx::migrate!` embeds them at compile time
// but doesn't tell Cargo to watch the directory.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
