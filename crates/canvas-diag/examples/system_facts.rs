//! Prints what a report would say on this PC (#1079). Read-only: the registry and a process
//! snapshot, nothing written, nothing started. `cargo run -p canvas-diag --example system_facts`.

fn main() {
    let facts = canvas_diag::system::collect_real(true);
    let scrubber = canvas_diag::scrub::Scrubber::from_env();
    println!("Windows: {}", facts.windows.clone().unwrap_or_else(|| "could not be read".into()));
    println!("## Hardware\n{}\n- Lights and devices: not collected (this report was made without the background service)", facts.hardware_lines(&scrubber));
    println!("## Other RGB apps\n{}", facts.other_rgb_text(&scrubber, false));
    println!("## Log line\n{}", facts.log_line(&scrubber, false));
}
