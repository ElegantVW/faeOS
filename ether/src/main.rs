mod ap;
mod cli;
mod heos;
mod lan;
mod link;
mod status;
mod system;
mod ui;
mod wireless;

fn main() {
    let result = cli::run();
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("ether: {error}");
            std::process::exit(1);
        }
    }
}
