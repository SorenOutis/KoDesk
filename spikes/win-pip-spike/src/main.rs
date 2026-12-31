mod enumerator;
mod filter;
mod pip_dwm;
mod probes;

use std::env;

fn print_windows(windows: &[enumerator::WindowInfo]) {
    println!("Capturable windows ({}):", windows.len());
    for (i, w) in windows.iter().enumerate() {
        let mut flags = Vec::new();
        if w.is_minimized {
            flags.push("MINIMIZED");
        }
        if w.is_elevated {
            flags.push("ELEVATED/UIPI");
        }
        let flag_str = if flags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", flags.join(", "))
        };
        println!(
            "  [{:2}] {} (PID {}, {}x{}){}: {}",
            i, w.process_name, w.pid, w.width, w.height, flag_str, w.title
        );
    }
}

fn run_check() {
    println!("=== KoDesk Phase 0 Technical Spike Report ===");
    println!();

    // 1. Window Enumeration & Filtering
    let windows = enumerator::enumerate_capturable_windows();
    print_windows(&windows);
    println!();

    // 2. WGC Capability Probe
    let wgc = probes::probe_wgc();
    println!("WGC Probe:");
    println!("  GraphicsCaptureSession::IsSupported   = {}", wgc.is_supported);
    println!(
        "  IsBorderRequired property (Win11 21H2+)= {}",
        wgc.has_is_border_required
    );
    println!();

    // 3. Global Shortcut Probe
    print!("Global Shortcut Probe (Ctrl+Shift+Space): ");
    match probes::probe_global_shortcut() {
        Ok(()) => println!("OK (registered and unregistered cleanly)"),
        Err(code) => println!("CONFLICT (Win32 error code {})", code),
    }
    println!();

    // 4. Pre-warmed Transparent Window Latency Probe
    match probes::probe_prewarmed_window_latency() {
        Ok(stats) => {
            println!(
                "Pre-warmed Window Show Latency (5 runs): min={:.3}ms, avg={:.3}ms, max={:.3}ms",
                stats.min_ms, stats.avg_ms, stats.max_ms
            );
        }
        Err(err) => {
            println!("Pre-warmed Window Latency Probe FAILED: {}", err);
        }
    }
    println!();

    // 5. DWM Thumbnail Self-Test on first non-minimized window
    if let Some(target) = windows.iter().find(|w| !w.is_minimized) {
        println!(
            "DWM Thumbnail Self-Test targeting: [{}] {}",
            target.process_name, target.title
        );
        match pip_dwm::run_dwm_selftest(target.hwnd) {
            Ok(res) => {
                println!(
                    "  OK: source={}x{}, pip={}x{}, minimized={}",
                    res.src_width, res.src_height, res.pip_width, res.pip_height, res.source_minimized
                );
            }
            Err(err) => {
                println!("  FAILED: {}", err);
            }
        }
    } else {
        println!("DWM Thumbnail Self-Test: SKIPPED (no non-minimized window available)");
    }

    println!();
    println!("Process RSS (Working Set): {:.2} MB", probes::current_rss_mb());
}

fn main() {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("--list") => {
            let windows = enumerator::enumerate_capturable_windows();
            print_windows(&windows);
        }
        Some("--pip") => {
            let windows = enumerator::enumerate_capturable_windows();
            let idx: usize = match args.get(2).and_then(|s| s.parse().ok()) {
                Some(i) => i,
                None => {
                    eprintln!("Usage: win-pip-spike --pip <index>");
                    print_windows(&windows);
                    std::process::exit(1);
                }
            };
            let target = match windows.get(idx) {
                Some(w) => w,
                None => {
                    eprintln!("Invalid index {}. Valid range: 0..{}", idx, windows.len().saturating_sub(1));
                    std::process::exit(1);
                }
            };
            println!("Targeting: [{}] {}", target.process_name, target.title);
            if let Err(err) = pip_dwm::run_pip_interactive(target.hwnd) {
                eprintln!("DWM Thumbnail PiP failed: {}", err);
                std::process::exit(1);
            }
        }
        Some("--check") | None => run_check(),
        Some(other) => {
            eprintln!("Unknown argument: {}", other);
            eprintln!("Usage: win-pip-spike [--check | --list | --pip <index>]");
            std::process::exit(1);
        }
    }
}
