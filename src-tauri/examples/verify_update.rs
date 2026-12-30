use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use std::{error::Error, fs};

fn decode(value: &str) -> Result<String, Box<dyn Error>> {
    Ok(String::from_utf8(STANDARD.decode(value.trim())?)?)
}

fn main() -> Result<(), Box<dyn Error>> {
    let zip = std::env::args().nth(1).ok_or("missing update archive")?;
    let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))?;
    let public = decode(config["plugins"]["updater"]["pubkey"].as_str().ok_or("missing updater key")?)?;
    let raw = STANDARD.decode(public.lines().nth(1).ok_or("missing key data")?)?;
    if raw.get(2..10) != Some(&0x941DA758C5244BE8u64.to_le_bytes()[..]) {
        return Err("unexpected updater key ID".into());
    }
    let signature = Signature::decode(&decode(&fs::read_to_string(format!("{zip}.sig"))?)?)?;
    PublicKey::decode(&public)?.verify(&fs::read(zip)?, &signature, false)?;
    Ok(())
}
