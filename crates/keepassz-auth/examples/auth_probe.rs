//! Manual check of OS authentication on this machine:
//! `cargo run -p keepassz-auth --example auth_probe [unlock|verify|persist|forget]`
//!
//! `persist` creates the Windows Hello credential of Keep after restart (replacing it), saves a
//! test secret to it and reads it back: two rounds of the Windows Hello dialog. `forget`
//! deletes the credential.
use secrecy::{ExposeSecret as _, SecretString};

fn main() {
    println!("availability: {:?}", keepassz_auth::availability());
    println!("persist_supported: {}", keepassz_auth::persist::supported());
    let purpose = match std::env::args().nth(1).as_deref() {
        Some("unlock") => keepassz_auth::Purpose::Unlock,
        Some("verify") => keepassz_auth::Purpose::VerifyUser,
        Some("persist") => return persist(),
        Some("forget") => return keepassz_auth::persist::delete_hello_key(),
        _ => return,
    };
    let started = std::time::Instant::now();
    let result = keepassz_auth::authenticate(purpose, "verify the auth probe");
    println!(
        "authenticate({purpose:?}): {result:?} after {:?}",
        started.elapsed()
    );
}

fn persist() {
    use keepassz_auth::persist::HelloKey;
    let started = std::time::Instant::now();
    let key = match HelloKey::create() {
        Ok(key) => key,
        Err(e) => return println!("create: {e:?} after {:?}", started.elapsed()),
    };
    println!("create: ok after {:?}", started.elapsed());
    let sealed = key
        .seal(&SecretString::from("auth probe secret".to_string()))
        .expect("seal");
    let started = std::time::Instant::now();
    match key.open(&sealed) {
        Ok(secret) => println!(
            "open: {:?} after {:?}",
            secret.expose_secret(),
            started.elapsed()
        ),
        Err(e) => println!("open: {e:?} after {:?}", started.elapsed()),
    }
}
