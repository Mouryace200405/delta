//! The desktop binary: Linux process naming, then the shared app.

fn main() -> eframe::Result<()> {
    // The name `ps`, htop and KDE's System Monitor list this process under.
    // The binary is already `delta`; writing comm keeps that true when it is
    // started through a wrapper or a debug path.
    let _ = std::fs::write("/proc/self/comm", "delta");

    delta_app::run()
}
