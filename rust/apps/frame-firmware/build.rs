use std::env;

const FORWARDED_VARIABLES: [&str; 3] = ["FRAME_WIFI_SSID", "FRAME_WIFI_PASSWORD", "FRAME_ROTATION"];

fn main() {
    embuild::espidf::sysenv::output();
    for name in FORWARDED_VARIABLES {
        println!("cargo:rerun-if-env-changed={name}");
        if let Ok(value) = env::var(name) {
            println!("cargo:rustc-env={name}={value}");
        }
    }
}
