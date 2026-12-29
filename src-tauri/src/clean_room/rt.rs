use super::gates::{pattern, peak, GateVerdict, RtEvidence};

pub(super) fn evaluate(warm: &str, measured: &str) -> GateVerdict {
    let mut e = RtEvidence::default();
    let counters = pattern!(
        r"\b(instance_misses|skipped[ _]total|why_sum|geom|(?:remap_)?active_miss(?:es)?|lru_evicted|dispatches_dropped_not_ready|title_failed_allocations|updates_without_source|copies_without_source)\s*[:=]\s*([\d./]+)"
    );
    let memory = pattern!(
        r"\b(?:structures_mb|slab_mb)\s*=\s*([\d.]+)|\barena\s*=\s*\d+\s*\(([\d.]+)\s*MB\)|\brt mem(?:ory)?[^:\n]*:\s*([\d.]+)\s*MiB"
    );
    for log in [warm, measured] {
        let mut phase_memory = None;
        e.interval |= pattern!(r"\bRT:\s*10\s*s\b").is_match(log);
        for c in memory.captures_iter(log) {
            if let Some(n) = c
                .iter()
                .skip(1)
                .flatten()
                .find_map(|m| m.as_str().parse().ok())
            {
                peak(&mut phase_memory, n);
            }
        }
        // A measured zero must supersede positive warmup memory.
        e.memory = phase_memory.or(e.memory);
        for line in log.lines() {
            let refusals = pattern!(r"\brefused(?:\s+builds)?\s*=\s*([\d.]+|none\b)");
            for c in refusals.captures_iter(line) {
                let prefix = &line[..c.get(0).unwrap().start()];
                if pattern!(r"\bdetile_vram=on=\w+\s+n=\d+\s+mb=\d+\s+$").is_match(prefix) {
                    continue;
                }
                if c[1].eq_ignore_ascii_case("none") {
                    peak(&mut e.refused, 0.0);
                } else if let Ok(n) = c[1].parse() {
                    peak(&mut e.refused, n);
                }
            }
            for c in counters.captures_iter(line) {
                if c[1].eq_ignore_ascii_case("geom") {
                    for n in c[2].split('/').filter_map(|v| v.parse().ok()) {
                        peak(&mut e.geometry, n);
                    }
                    continue;
                }
                let Ok(n) = c[2].parse::<f64>() else { continue };
                match c[1].to_ascii_lowercase().as_str() {
                    "instance_misses" => peak(&mut e.instances, n),
                    "skipped_total" | "skipped total" => peak(&mut e.skipped, n),
                    "why_sum" => {
                        let rest = &line[c.get(0).unwrap().end()..];
                        let empty = pattern!(r"^\s*(?:blas=[0-9/]+\s+)?tlas=(\d+)/")
                            .captures(rest)
                            .and_then(|m| m[1].parse().ok())
                            .unwrap_or(0.0);
                        peak(&mut e.reasons, (n - empty).max(0.0));
                    }
                    "lru_evicted" => peak(&mut e.evictions, n),
                    key if key.contains("active_miss") => peak(&mut e.misses, n),
                    _ => e.other_fault |= n > 0.0,
                }
            }
        }
    }
    let required = [
        e.refused,
        e.instances,
        e.skipped,
        e.reasons,
        e.geometry,
        e.misses,
        e.evictions,
    ];
    GateVerdict::decide(
        e.other_fault || required.iter().flatten().any(|&n| n > 0.0),
        (e.interval || e.skipped.is_some())
            && required.iter().all(Option::is_some)
            && e.memory.is_some_and(|n| n > 0.0),
    )
}
