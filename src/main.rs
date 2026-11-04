use std::process::ExitCode;

struct Demo {
    frames: u64,
}

impl ttycnc::ui::gl::App for Demo {
    fn update(&mut self, ui: &mut egui::Ui) {
        self.frames += 1;
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(format!("ttycnc {}", env!("CARGO_PKG_VERSION")));
            ui.label(format!("frames drawn: {}", self.frames));
            if ui.button("Press").clicked() {
                log::info!("pressed");
            }
        });
    }
}

fn main() -> ExitCode {
    let mut options = ttycnc::ui::gl::Options::default();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" => {
                println!("ttycnc {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--windowed" => options.fullscreen = false,
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }
    ttycnc::log::init();
    match ttycnc::ui::gl::run(options, |_waker| Demo { frames: 0 }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            log::error!("{err}");
            ExitCode::FAILURE
        }
    }
}
