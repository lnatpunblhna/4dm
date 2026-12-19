use std::{env, io, net::TcpListener, path::PathBuf};

fn main() -> io::Result<()> {
    let mut addr = None;
    let mut db = PathBuf::from("echo.sqlite3");
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!(
                    "echo-server [IP:PORT] [--db FILE]  (default 127.0.0.1:47830, echo.sqlite3)"
                );
                return Ok(());
            }
            "--db" => {
                db = PathBuf::from(args.next().ok_or(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--db requires a database path",
                ))?)
            }
            _ if !arg.starts_with('-') && addr.is_none() => addr = Some(arg),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Unknown option: {arg}"),
                ));
            }
        }
    }
    let listener = TcpListener::bind(addr.as_deref().unwrap_or("127.0.0.1:47830"))?;
    let server = echo_server::Server::open(&db)?;
    println!(
        "Echo Server listening on {}. Database {}. Plain TCP, trusted networks only. Ctrl+C to stop.",
        listener.local_addr()?,
        db.display()
    );
    server.run(listener)
}
