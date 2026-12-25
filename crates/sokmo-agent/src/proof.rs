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
    hand_over_on(&listener, source, word, limit)
}

fn hand_over_on(listener: &TcpListener, source: IpAddr, word: &str, limit: Duration) -> Result<bool> {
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

    fn call(address: SocketAddr) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut heard = String::new();
            let _ = TcpStream::connect(address).unwrap().read_to_string(&mut heard);
            heard
        })
    }

    #[test]
    fn only_the_app_server_hears_the_word() {
        let here: IpAddr = "127.0.0.1".parse().unwrap();
        // It stays open from here on, or another test could take its port.
        let listener = TcpListener::bind((here, 0)).unwrap();
        let caller = call(listener.local_addr().unwrap());
        assert!(hand_over_on(&listener, here, "word", Duration::from_secs(5)).unwrap());
        assert_eq!(caller.join().unwrap(), "word\n");

        let caller = call(listener.local_addr().unwrap());
        let other = "127.0.0.9".parse().unwrap();
        assert!(!hand_over_on(&listener, other, "word", Duration::from_millis(600)).unwrap());
        assert_eq!(caller.join().unwrap(), "");
    }
}
