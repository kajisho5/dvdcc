//! `dvdcc`: the command line (see `dvdcc --help`).

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let mut err = stderr.lock();
    let code = dvdcc::cli::run(&args, &mut out, &mut err);
    let _ = out.flush();
    drop(out);
    std::process::exit(code);
}
