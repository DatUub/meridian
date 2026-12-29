//! `KvReceipt` console-baseline checks from the clean-room specification.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KvReceipt {
    pub profile: Option<String>,
    pub output: Option<String>,
    pub internal: Option<String>,
    pub upscaler: Option<String>,
    pub scale_override: Option<bool>,
    pub shader_math_lowered: Option<bool>,
    pub native_f16: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaselineVerdict {
    Pass,
    Hold,
    Fail,
}

pub fn parse_bool_flag(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

/// Parse one `key=value` receipt line. Unknown keys are ignored.
pub fn parse_kv_receipt(line: &str) -> Option<KvReceipt> {
    let mut out = KvReceipt::default();
    let mut saw_any = false;
    for tok in line.split_whitespace() {
        let Some((key, raw)) = tok.split_once('=') else {
            continue;
        };
        let value = raw.trim_end_matches([',', ';', '.', ')']);
        match key.to_ascii_lowercase().as_str() {
            "profile" => {
                out.profile = Some(value.to_ascii_lowercase());
                saw_any = true;
            }
            "output" => {
                out.output = Some(value.to_ascii_lowercase());
                saw_any = true;
            }
            "internal" => {
                out.internal = Some(value.to_ascii_lowercase());
                saw_any = true;
            }
            "upscaler" => {
                out.upscaler = Some(value.to_ascii_lowercase());
                saw_any = true;
            }
            "scale_override" => {
                out.scale_override = parse_bool_flag(value);
                saw_any = true;
            }
            "shader_math_lowered" => {
                out.shader_math_lowered = parse_bool_flag(value);
                saw_any = true;
            }
            "native_f16" | "native_16" => {
                out.native_f16 = parse_bool_flag(value);
                saw_any = true;
            }
            _ => {}
        }
    }
    saw_any.then_some(out)
}

fn console_baseline(console: &str) -> Option<(&'static str, &'static str)> {
    match console.to_ascii_lowercase().as_str() {
        "series-s" | "ss" => Some(("1280x720", "1920x1080")),
        "series-x" | "sx" => Some(("2560x1440", "3840x2160")),
        _ => None,
    }
}

fn profile_console(profile: &str) -> Option<&'static str> {
    match profile.to_ascii_lowercase().as_str() {
        "series-s" | "ss" => Some("series-s"),
        "series-x" | "sx" => Some("series-x"),
        _ => None,
    }
}

/// Exact console sizes, no pixel slack. `native_16` is card capability only.
pub fn check_kv_baseline(console: &str, receipt: Option<&KvReceipt>) -> BaselineVerdict {
    let Some(receipt) = receipt else {
        return BaselineVerdict::Hold;
    };
    let Some((want_internal, want_output)) = console_baseline(console) else {
        return BaselineVerdict::Hold;
    };
    if let Some(profile) = receipt.profile.as_deref() {
        match profile_console(profile) {
            Some(found) if found != console_baseline_id(console) => return BaselineVerdict::Fail,
            None => return BaselineVerdict::Hold,
            _ => {}
        }
    }
    if receipt.scale_override == Some(true) {
        return BaselineVerdict::Fail;
    }
    match (receipt.internal.as_deref(), receipt.output.as_deref()) {
        (Some(internal), Some(output)) if internal == want_internal && output == want_output => {
            BaselineVerdict::Pass
        }
        (Some(_), Some(_)) => BaselineVerdict::Fail,
        _ => BaselineVerdict::Hold,
    }
}

fn console_baseline_id(console: &str) -> &'static str {
    match console.to_ascii_lowercase().as_str() {
        "series-x" | "sx" => "series-x",
        _ => "series-s",
    }
}

pub fn shader_math_is_lowered(receipt: &KvReceipt) -> bool {
    receipt.shader_math_lowered == Some(true)
}
