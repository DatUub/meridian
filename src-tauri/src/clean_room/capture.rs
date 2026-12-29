//! `frames.csv` anomaly checks from the PresentMon capture contract.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureAnomaly {
    MissingFile,
    MissingColumn(&'static str),
    TruncatedRow,
    NonFiniteValue,
    MultipleProcesses,
    OutOfOrder,
    NoFrames,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FramesReport {
    pub frames: usize,
    pub process_id: Option<u32>,
    pub anomalies: Vec<CaptureAnomaly>,
}

const REQUIRED_COLUMNS: [&str; 6] = [
    "ProcessID",
    "SwapChainAddress",
    "PresentRuntime",
    "CPUStartQPC",
    "MsBetweenPresents",
    "MsGPUBusy",
];

pub fn inspect_frames_csv(csv: Option<&str>, frames_were_shown: bool) -> FramesReport {
    let Some(csv) = csv else {
        return FramesReport {
            frames: 0,
            process_id: None,
            anomalies: if frames_were_shown {
                vec![CaptureAnomaly::MissingFile]
            } else {
                vec![CaptureAnomaly::NoFrames]
            },
        };
    };
    let mut lines = csv.lines().filter(|line| !line.trim().is_empty());
    let Some(header) = lines.next() else {
        return FramesReport {
            frames: 0,
            process_id: None,
            anomalies: vec![CaptureAnomaly::MissingColumn("ProcessID")],
        };
    };
    let columns: Vec<&str> = header.split(',').map(str::trim).collect();
    let mut anomalies = Vec::new();
    for required in REQUIRED_COLUMNS {
        if !columns.iter().any(|name| name.eq_ignore_ascii_case(required)) {
            anomalies.push(CaptureAnomaly::MissingColumn(required));
        }
    }
    let idx = |name: &str| {
        columns
            .iter()
            .position(|col| col.eq_ignore_ascii_case(name))
    };
    let pid_i = idx("ProcessID");
    let qpc_i = idx("CPUStartQPC");
    let dt_i = idx("MsBetweenPresents");
    let gpu_i = idx("MsGPUBusy");

    let mut frames = 0usize;
    let mut process_id = None;
    let mut last_qpc = None;
    for line in lines {
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        if cells.len() < columns.len() || line.ends_with(',') {
            anomalies.push(CaptureAnomaly::TruncatedRow);
            continue;
        }
        frames += 1;
        if let Some(i) = pid_i {
            match cells.get(i).and_then(|v| v.parse::<u32>().ok()) {
                Some(pid) => match process_id {
                    None => process_id = Some(pid),
                    Some(seen) if seen != pid => anomalies.push(CaptureAnomaly::MultipleProcesses),
                    _ => {}
                },
                None => anomalies.push(CaptureAnomaly::NonFiniteValue),
            }
        }
        if let Some(i) = qpc_i {
            match cells.get(i).and_then(|v| v.parse::<u64>().ok()) {
                Some(qpc) => {
                    if last_qpc.is_some_and(|prev| qpc < prev) {
                        anomalies.push(CaptureAnomaly::OutOfOrder);
                    }
                    last_qpc = Some(qpc);
                }
                None => anomalies.push(CaptureAnomaly::NonFiniteValue),
            }
        }
        for i in [dt_i, gpu_i].into_iter().flatten() {
            match cells.get(i).and_then(|v| v.parse::<f64>().ok()) {
                Some(value) if value.is_finite() => {}
                _ => anomalies.push(CaptureAnomaly::NonFiniteValue),
            }
        }
    }
    if frames == 0 && frames_were_shown {
        anomalies.push(CaptureAnomaly::NoFrames);
    }
    anomalies.dedup();
    FramesReport {
        frames,
        process_id,
        anomalies,
    }
}
