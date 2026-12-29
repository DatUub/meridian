use super::gates::{pattern, record, GateVerdict, MeshEvidence};

pub(super) fn evaluate(warm: &str, measured: &str) -> GateVerdict {
    let mut e = MeshEvidence::default();
    let fields = pattern!(
        r"\b(loops_stopped|loop_abort|loop_limit_hit|(?:default_)?loop_limit|mesh_yz_ignored|indirect_dropped|internal_caps?|non_hardware_caps?|hardware_(?:limit_)?clamps?|clamped_at_hardware_limit)\s*[:=]\s*([0-9]+)\b(?:[^.]|$)"
    );
    for log in [warm, measured] {
        for c in fields.captures_iter(log) {
            let Ok(n) = c[2].parse() else { continue };
            match c[1].to_ascii_lowercase().as_str() {
                "loops_stopped" => record(&mut e.stopped, n),
                "loop_limit" | "default_loop_limit" => record(&mut e.limit, n),
                "mesh_yz_ignored" => record(&mut e.ignored, n),
                "indirect_dropped" => record(&mut e.dropped, n),
                key if key.starts_with("hardware_") || key == "clamped_at_hardware_limit" => {
                    e.clamp |= n > 0
                }
                _ => e.fault |= n > 0,
            }
        }
        e.fault |= pattern!(r"\b(record_clamp_at|parts_for)\b").is_match(log);
        // The number must immediately follow the drop label.
        for c in pattern!(r"dropped per frame:\s*([\d.]+)\s+indirect executions").captures_iter(log)
        {
            e.fault |= c[1].parse::<f64>().is_ok_and(|n| n > 0.0);
        }
        for c in
            pattern!(r"\b(DispatchMesh|ExecuteIndirect)[^:=\n]*[:=]\s*([0-9]+)").captures_iter(log)
        {
            let Ok(n) = c[2].parse() else { continue };
            let sum = if c[1].eq_ignore_ascii_case("DispatchMesh") {
                &mut e.dispatch
            } else {
                &mut e.indirect
            };
            *sum = Some(sum.unwrap_or_default().saturating_add(n));
        }
    }
    let required = [e.stopped, e.limit, e.ignored, e.dropped];
    GateVerdict::decide(
        e.fault || required.iter().flatten().any(|&n| n > 0),
        !e.clamp
            && required.iter().all(Option::is_some)
            && e.dispatch.unwrap_or_default() > 0
            && e.indirect.unwrap_or_default() > 0,
    )
}
