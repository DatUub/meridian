use super::gates::{pattern, record, GateVerdict, SyncEvidence};

pub(super) fn evaluate(measured: &str, complete: bool, frames: u64) -> GateVerdict {
    let mut e = SyncEvidence::default();
    let counters = pattern!(
        r"\b(waits_passed_unmet|unmet_waits|forced_submissions|presents_waited_unmet)\s*=\s*([0-9]+)\b(?:[^.]|$)"
    );
    for c in counters.captures_iter(measured) {
        let Ok(n) = c[2].parse() else { continue };
        let dest = match c[1].to_ascii_lowercase().as_str() {
            "forced_submissions" => &mut e.forced,
            "presents_waited_unmet" => &mut e.presents,
            _ => &mut e.waits,
        };
        record(dest, n);
    }
    e.bypass = pattern!(
        r"a wait on the presenting queue was not met|held submission runs anyway|\bforced_wait\b"
    )
    .is_match(measured);
    // Generic per-frame unmet-wait rate check: any non-zero fractional rate indicates a bypassed sync wait.
    let wait_rates = pattern!(r"\bunmet_wait_rate\s*[:=]\s*([\d.]+)");
    for c in wait_rates.captures_iter(measured) {
        e.bypass |= c[1].parse::<f64>().is_ok_and(|v| v > 0.0);
    }
    let required = [e.waits, e.forced, e.presents];
    GateVerdict::decide(
        e.bypass || required.iter().flatten().any(|&n| n > 0),
        complete && frames >= 2 && required.iter().all(Option::is_some),
    )
}
