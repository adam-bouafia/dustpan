//! DustPan: sweep your Linux system clean.

#[macro_use]
mod i18n;
mod cli;
mod core;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--helper") {
        let json = args.get(1).cloned().unwrap_or_default();
        std::process::exit(core::privilege::helper_main(&json));
    }
    if args.is_empty() {
        if let Err(e) = ui::run() {
            eprintln!("dustpan: could not open the window: {e}");
            eprintln!("Run `dustpan help` for the command line.");
            std::process::exit(1);
        }
        return;
    }
    // Like other command-line tools, stop quietly when the reader goes away (`dustpan targets | head`)
    // instead of panicking on the broken pipe. Only here: the window and the helper keep ignoring SIGPIPE.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    std::process::exit(cli::main(&args));
}
