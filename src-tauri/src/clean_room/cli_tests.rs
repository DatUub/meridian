use super::cli::{cli_shadow_text, logged_shader_opt};
use super::shadow::format_audit_diff;
use std::fs;
use std::path::PathBuf;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "clean-room-cli-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("measured/run")).unwrap();
        fs::create_dir_all(dir.join("warmup/run")).unwrap();
        Self(dir)
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn help_and_bad_arguments_emit_no_shadow() {
    assert!(cli_shadow_text(&["--help".into()], 0).is_none());
    assert!(cli_shadow_text(&["--freecam".into(), "x.json".into()], 4).is_none());
}

#[test]
fn cli_shadow_reuses_the_audit_format() {
    let dir = Dir::new("format");
    dir.write(
        "freecam.json",
        r#"{"console":"series-s","complete":true,"measured":{"complete":true,"frames":2,"game_exit_code":0}}"#,
    );
    dir.write(
        "gate_receipt.json",
        r#"{"valid":true,"runStatus":"COMPLETED","findings":[{},{}]}"#,
    );
    dir.write(
        "warmup/run/game-stderr.txt",
        "host device: vendor policy shader_opt=32767 float_bits=0\n",
    );
    dir.write(
        "measured/run/game-stderr.txt",
        "profile=series-s internal=1280x720 output=1920x1080\n",
    );
    dir.write(
        "measured/run/frames.csv",
        "ProcessID,SwapChainAddress,PresentRuntime,CPUStartQPC,MsBetweenPresents,MsGPUBusy\n10,0x1,DXGI,100,16.0,8.0\n10,0x1,DXGI,200,16.0,8.0\n",
    );
    let freecam = dir.0.join("freecam.json");
    let text = cli_shadow_text(
        &[
            "--freecam".into(),
            freecam.to_string_lossy().into_owned(),
            "--run".into(),
            dir.0
                .join("measured/run/result.json")
                .to_string_lossy()
                .into_owned(),
        ],
        0,
    )
    .expect("shadow text");
    assert!(text.contains("clean-room-shadow audit:"), "{text}");
    assert!(text.contains("legacy: status=VALID"), "{text}");
    assert!(text.contains("findings=2"), "{text}");
    assert!(text.contains("clean_room: status=VALID"), "{text}");
    assert!(!text.contains("g1b="), "{text}");
}

#[test]
fn shader_opt_parser_reads_the_vendor_policy_value() {
    let line = "host device: vendor policy shader_opt=32767 float_bits=0";
    assert_eq!(logged_shader_opt(line), Some(32767));
    assert_eq!(logged_shader_opt("shader_opt=0"), Some(0));
    assert_eq!(logged_shader_opt("no mask here"), None);
    // 32767 = 0x7FFF. Bits 256 and 512 are the fast-math passes in the
    // vodka-continued / tequila `shader_opt` sources.
    assert_ne!(32767 & 256, 0);
    assert_ne!(32767 & 512, 0);
    assert_ne!(32767 & 16384, 0);
}

#[test]
fn format_audit_diff_stays_the_shared_shadow_block() {
    let view = super::shadow::LegacyAuditView {
        overall: "INVALID",
        finding_count: 0,
        manual_review: false,
        crash_code: None,
        frames: 0,
        completed: false,
        console: "series-s",
        cold_log: "",
        measured_log: "",
        game_exit_code: None,
        watchdog: false,
    };
    let text = format_audit_diff(&view, None);
    assert!(text.starts_with("clean-room-shadow audit:"), "{text}");
}
