use std::env;
use std::fs;
use std::path::PathBuf;

const WIFI_VARIABLES: [&str; 2] = ["FRAME_WIFI_SSID", "FRAME_WIFI_PASSWORD"];

const FORWARDED_VARIABLES: [&str; 1] = ["FRAME_ROTATION"];

fn main() {
    embuild::espidf::sysenv::output();
    forward_wifi_credentials();
    forward_build_options();
}

fn forward_build_options() {
    for name in FORWARDED_VARIABLES {
        println!("cargo:rerun-if-env-changed={name}");
        if let Ok(value) = env::var(name) {
            println!("cargo:rustc-env={name}={value}");
        }
    }
}

fn forward_wifi_credentials() {
    for name in WIFI_VARIABLES {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let file_text = wifi_env_file().and_then(|path| {
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read_to_string(path).ok()
    });
    for name in WIFI_VARIABLES {
        let value = env::var(name)
            .ok()
            .or_else(|| file_text.as_deref().and_then(|text| lookup(text, name)));
        if let Some(value) = value {
            println!("cargo:rustc-env={name}={value}");
        }
    }
}

fn wifi_env_file() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("HOME")?).join(".config/ente/frame/wifi.env"))
}

fn lookup(text: &str, name: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.strip_prefix("export ").unwrap_or(line))
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == name)
        .map(|(_, value)| unquote(value.trim()).to_owned())
}

fn unquote(value: &str) -> &str {
    ['"', '\'']
        .iter()
        .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(value)
}
