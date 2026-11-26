//! Manual check of OS authentication on this machine:
//! `cargo run -p keepassz-auth --example auth_probe [unlock|verify]`
fn main() {
    println!("availability: {:?}", keepassz_auth::availability());
    let purpose = match std::env::args().nth(1).as_deref() {
        Some("unlock") => keepassz_auth::Purpose::Unlock,
        Some("verify") => keepassz_auth::Purpose::VerifyUser,
        _ => return,
    };
    let started = std::time::Instant::now();
    let result = keepassz_auth::authenticate(purpose, "verify the auth probe");
    println!(
        "authenticate({purpose:?}): {result:?} after {:?}",
        started.elapsed()
    );
}
