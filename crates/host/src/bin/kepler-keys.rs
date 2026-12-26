//! Started by `pkexec --user kepler-keys`, never by hand. See `kepler_host::keys`.

use std::process::ExitCode;

use kepler_host::keys::{Ask, Keys, STORE};
use kepler_host::Order;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(ask) = Ask::read(&args) else {
        eprintln!("list | status SERVER | restart SERVER SERVICE | backup SERVER | add SERVER ACCOUNT@HOST[:PORT]");
        return ExitCode::from(2);
    };
    let keys = Keys::at(STORE);
    let said = match &ask {
        Ask::List => keys.list().map(|names| (names.join("\n"), true)),
        Ask::Add { server, address } => keys.add(server, address).map(|text| (text, true)),
        Ask::Status { server } => keys.ask(server, &Order::Status),
        Ask::Backup { server } => keys.ask(server, &Order::Backup),
        Ask::Restart { server, service } => keys.ask(server, &Order::Restart(service.clone())),
    };
    match said {
        Ok((text, well)) => {
            println!("{text}");
            ExitCode::from(if well { 0 } else { 3 })
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
