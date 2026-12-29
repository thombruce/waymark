// Rebuild when migrations change: `embed_migrations!` embeds them at compile
// time but doesn't tell Cargo to watch the directory.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
