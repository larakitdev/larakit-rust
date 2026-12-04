mod app;

fn main() -> std::process::ExitCode {
    app::configure(|_| true).run()
}
