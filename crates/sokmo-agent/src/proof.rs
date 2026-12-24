//! One word for one caller.

use std::io::{ErrorKind, Write};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

/// Waits on this address for a caller from `source`, and gives it the word. Returns whether one came.
/// Nobody else gets an answer.
pub fn hand_over(address: IpAddr, port: u16, source: IpAddr, word: &str, limit: Duration) -> Result<bool> {
    let listener = TcpListener::bind(SocketAddr::new(address, port)).context("Could not wait for the app server")?;
    listener.set_nonblocking(true)?;
    let end = Instant::now() + limit;
    while Instant::now() < end {
        match listener.accept() {
            Ok((mut caller, from)) if from.ip() == source => {
                caller.set_nonblocking(false)?;
                caller.set_write_timeout(Some(Duration::from_secs(2)))?;
                if caller.write_all(format!("{word}\n").as_bytes()).is_ok() {
                    return Ok(true);
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => sleep(Duration::from_millis(50)),
            // The caller hung up before it was heard.
            Err(error) if error.kind() == ErrorKind::ConnectionAborted => {}
            Err(error) => return Err(error).context("Could not wait for the app server"),
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::TcpStream;

    use super::*;

    fn free_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    fn call(port: u16) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            for _ in 0..100 {
                if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                    let mut heard = String::new();
                    let _ = stream.read_to_string(&mut heard);
                    return heard;
                }
                sleep(Duration::from_millis(20));
            }
            "nobody".into()
        })
    }

    #[test]
    fn only_the_app_server_hears_the_word() {
        let here: IpAddr = "127.0.0.1".parse().unwrap();
        let port = free_port();
        let caller = call(port);
        assert!(hand_over(here, port, here, "word", Duration::from_secs(5)).unwrap());
        assert_eq!(caller.join().unwrap(), "word\n");

        let port = free_port();
        let caller = call(port);
        let other = "127.0.0.9".parse().unwrap();
        assert!(!hand_over(here, port, other, "word", Duration::from_millis(600)).unwrap());
        assert_eq!(caller.join().unwrap(), "");
    }
}
