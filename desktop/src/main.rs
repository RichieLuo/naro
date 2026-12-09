#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod browser_bridge;
mod desktop;
mod engine;
mod file_citation;
mod file_preview;
mod fs_browse;
mod git;
mod orchestration;
mod orchestration_bridge;
mod routing;
mod scheduler;
mod service;
mod settings;
mod syntax;
mod update;
mod visualization;
mod web;

fn main() {
    // Tool transport must never start updates, the UI, or the ordinary HTTP host.
    if matches!(
        std::env::args().nth(1).as_deref(),
        Some("--orchestration-mcp" | "--collaboration-mcp")
    ) {
        if let Err(problem) = orchestration_bridge::run_stdio() {
            eprintln!("Naro orchestration bridge: {problem}");
            std::process::exit(1);
        }
        return;
    }
    let startup = match update::startup() {
        Ok(Some(startup)) => startup,
        Ok(None) => return,
        Err(problem) => {
            show_error(&format!("{problem:#}"));
            return;
        }
    };
    let testing_launch = startup.testing_launch();
    if let Err(problem) = run(startup) {
        if testing_launch {
            eprintln!("Naro: {problem}");
            std::process::exit(1);
        }
        show_error(&problem);
    }
}

fn show_error(problem: &str) {
    eprintln!("Naro: {problem}");
    let _ = rfd::MessageDialog::new()
        .set_title("Naro")
        .set_description(problem)
        .set_level(rfd::MessageLevel::Error)
        .show();
}

fn run(startup: update::Startup) -> Result<(), String> {
    let options = web::Options::from_environment()?;
    let service = service::Service::default();
    let gateway = web::Gateway::start(service.clone(), options)?;
    if std::env::args().any(|arg| arg == "--web-only") {
        gateway.wait();
        return Ok(());
    }
    desktop::run(service, gateway, startup).map_err(|error| error.to_string())
}
