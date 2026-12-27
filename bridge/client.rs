//! Client side (asteroid-ctl on Ubuntu): find the phone or the
//! desktop session, send requests, read framed answers.

use crate::proto::{self, Request};
use crate::sys;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum Target {
    /// Galaxy M11 over USB (/dev/ttyACM*).
    Usb(PathBuf),
    /// Desktop apk-run --bridge (Unix socket, or TCP on Windows).
    Local(PathBuf),
}

impl Target {
    pub fn describe(&self) -> String {
        match self {
            Target::Usb(p) => format!("usb {}", p.display()),
            Target::Local(p) => format!("local {}", p.display()),
        }
    }
}

/// Reachable targets, phone first.
pub fn detect() -> Vec<Target> {
    let mut out: Vec<Target> = sys::find_usb_ports().into_iter().map(|p| Target::Usb(p.tty)).collect();
    let sock = sys::default_socket();
    let ok = {
        #[cfg(unix)]
        {
            std::os::unix::net::UnixStream::connect(&sock).is_ok()
        }
        #[cfg(windows)]
        {
            crate::sys::connect_local_tcp(&sock).is_ok()
        }
    };
    if ok {
        out.push(Target::Local(sock));
    }
    out
}

enum Conn {
    Tty(std::fs::File),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
    #[cfg(windows)]
    Tcp(std::net::TcpStream),
}

pub struct Client {
    conn: Conn,
    next_id: u64,
    pub target: Target,
}

impl Client {
    pub fn connect(target: &Target) -> io::Result<Client> {
        let conn = match target {
            Target::Usb(path) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    let file = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .custom_flags(libc::O_NOCTTY)
                        .open(path)
                        .map_err(|e| {
                            if e.kind() == io::ErrorKind::PermissionDenied {
                                io::Error::new(
                                    e.kind(),
                                    format!(
                                        "{}: sin permiso. Instala la regla udev una vez: asteroid-ctl udev",
                                        path.display()
                                    ),
                                )
                            } else {
                                e
                            }
                        })?;
                    // Reads return after 0.2 s without data: lets the
                    // client watch its deadline.
                    sys::tty_raw(file.as_raw_fd(), 2)?;
                    Conn::Tty(file)
                }
                #[cfg(windows)]
                {
                    let _ = path;
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "sin puerto USB en Windows",
                    ));
                }
            }
            Target::Local(path) => {
                #[cfg(unix)]
                {
                    let s = std::os::unix::net::UnixStream::connect(path)?;
                    s.set_read_timeout(Some(Duration::from_millis(200)))?;
                    Conn::Unix(s)
                }
                #[cfg(windows)]
                {
                    let s = crate::sys::connect_local_tcp(path)?;
                    Conn::Tcp(s)
                }
            }
        };
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64 % 1_000_000)
            .unwrap_or(1);
        Ok(Client { conn, next_id: seed * 1000, target: target.clone() })
    }

    /// Client on an already-open serial line (tests: pty master).
    pub fn from_tty(file: std::fs::File, target: Target) -> io::Result<Client> {
        #[cfg(unix)]
        sys::tty_raw(file.as_raw_fd(), 2)?;
        Ok(Client { conn: Conn::Tty(file), next_id: 1, target })
    }

    /// Read some bytes; Ok(None) = no data yet (keep waiting).
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        let r = match &mut self.conn {
            Conn::Tty(f) => match f.read(buf) {
                Ok(0) => return Ok(None),
                other => other,
            },
            #[cfg(unix)]
            Conn::Unix(s) => match s.read(buf) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "el servidor cerró la conexión")),
                other => other,
            },
            #[cfg(windows)]
            Conn::Tcp(s) => match s.read(buf) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "el servidor cerró la conexión")),
                other => other,
            },
        };
        match r {
            Ok(n) => Ok(Some(n)),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn writer(&mut self) -> &mut dyn Write {
        match &mut self.conn {
            Conn::Tty(f) => f,
            #[cfg(unix)]
            Conn::Unix(s) => s,
            #[cfg(windows)]
            Conn::Tcp(s) => s,
        }
    }

    /// Send a request; Ok(Ok(payload)) or Ok(Err(message)) from
    /// the device, Err on transport failure or timeout.
    pub fn call(&mut self, request: &Request, timeout: Duration) -> io::Result<Result<Vec<u8>, String>> {
        self.next_id += 1;
        let id = self.next_id;
        if let Conn::Tty(f) = &self.conn {
            #[cfg(unix)]
            {
                // Drop late answers of earlier timed-out requests.
                sys::tty_flush_input(f.as_raw_fd());
            }
        }
        let line = format!("@{id} {}\n", request.to_line());
        self.writer().write_all(line.as_bytes())?;
        self.writer().flush()?;
        let deadline = Instant::now() + timeout;
        let mut pending: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            // Look for a complete header for our id in what we have.
            while let Some(nl) = pending.iter().position(|&b| b == b'\n') {
                let head = String::from_utf8_lossy(&pending[..nl]).into_owned();
                let rest_start = nl + 1;
                // Headers can follow noise on the same line.
                let header = head.find(proto::MAGIC).and_then(|at| proto::parse_header(&head[at..]));
                match header {
                    Some(h) => {
                        pending.drain(..rest_start);
                        while pending.len() < h.len {
                            if Instant::now() > deadline {
                                return Err(io::Error::new(io::ErrorKind::TimedOut, "respuesta incompleta"));
                            }
                            if let Some(n) = self.read_some(&mut chunk)? {
                                pending.extend_from_slice(&chunk[..n]);
                            }
                        }
                        let payload: Vec<u8> = pending.drain(..h.len).collect();
                        if h.id != id {
                            continue; // stale answer: skip it
                        }
                        return Ok(if h.ok {
                            Ok(payload)
                        } else {
                            Err(String::from_utf8_lossy(&payload).into_owned())
                        });
                    }
                    None => {
                        pending.drain(..rest_start);
                    }
                }
            }
            if Instant::now() > deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("sin respuesta en {} s", timeout.as_secs()),
                ));
            }
            if let Some(n) = self.read_some(&mut chunk)? {
                pending.extend_from_slice(&chunk[..n]);
            }
        }
    }
}