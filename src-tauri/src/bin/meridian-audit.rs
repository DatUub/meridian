//! Offline receipt verifier for the v3 integrity and parity gate rubric.
fn main() {
    std::process::exit(meridian_lib::audit_cli_main(std::env::args().skip(1).collect()));
}
