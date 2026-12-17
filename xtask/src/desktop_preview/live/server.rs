//! Loopback transport. The browser displays frames and relays input only.

use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

use bnix_render::{
    Layout, PixelFormat, SurfaceMut,
    desktop_art::{CursorStyle, paint_cursor},
};
use bnix_ui_theme::Mode;

use super::{App, Event, HEIGHT, Session, WIDTH, failure, paint::Renderer};
use crate::desktop_preview::png;

const HEADER_MAX: usize = 4096;
const BODY_MAX: usize = 192;
const PAGE: &[u8] = include_bytes!("viewer.html");
const SCRIPT: &[u8] = include_bytes!("viewer.js");
const STYLE: &[u8] = include_bytes!("viewer.css");

pub(crate) fn serve(port: u16) -> crate::Result {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let host = listener.local_addr()?.to_string();
    let origin = format!("http://{host}");
    let mut session = Session::new(Mode::Light, true)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    session.launch(App::Terminal)?;
    println!("B-nix Desktop host session at {origin}");
    for stream in listener.incoming() {
        let mut stream = stream?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        if let Err(error) = handle(&mut stream, &host, &origin, &mut session, &mut renderer) {
            if !matches!(
                error.kind(),
                io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
            ) {
                eprintln!("desktop-live: {error}");
            }
        }
    }
    Ok(())
}

fn handle(
    stream: &mut TcpStream,
    host: &str,
    origin: &str,
    session: &mut Session,
    renderer: &mut Renderer,
) -> io::Result<()> {
    let message = match read_message(stream) {
        Ok(message) => message,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::UnexpectedEof | io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            return Ok(());
        }
        Err(_) => {
            return reply(
                stream,
                "400 Bad Request",
                "text/plain",
                b"Invalid preview request",
            );
        }
    };
    let Some(request) = Request::parse(&message) else {
        return reply(
            stream,
            "400 Bad Request",
            "text/plain",
            b"Invalid preview request",
        );
    };
    if request.host != host {
        return reply(
            stream,
            "403 Forbidden",
            "text/plain",
            b"Loopback host required",
        );
    }
    match (request.method, request.path) {
        ("GET", "/") => reply(stream, "200 OK", "text/html; charset=utf-8", PAGE),
        ("GET", "/viewer.js") => reply(stream, "200 OK", "text/javascript; charset=utf-8", SCRIPT),
        ("GET", "/viewer.css") => reply(stream, "200 OK", "text/css; charset=utf-8", STYLE),
        ("GET", "/frame.png") => {
            let result = renderer
                .frame(session)
                .and_then(|pixels| png::encode(WIDTH, HEIGHT, pixels));
            image(stream, result)
        }
        ("GET", "/cursor-light.png") => image(stream, cursor(CursorStyle::Light)),
        ("GET", "/cursor-dark.png") => image(stream, cursor(CursorStyle::Dark)),
        ("POST", "/event") if request.origin == Some(origin) => {
            let Some(event) = parse_event(request.body) else {
                return reply(
                    stream,
                    "400 Bad Request",
                    "text/plain",
                    b"Invalid preview input",
                );
            };
            match session.event(event) {
                Ok(()) => reply(stream, "204 No Content", "text/plain", b""),
                Err(error) => {
                    eprintln!("desktop-live input: {error}");
                    reply(
                        stream,
                        "500 Internal Server Error",
                        "text/plain",
                        b"Preview update failed",
                    )
                }
            }
        }
        ("POST", "/event") => reply(
            stream,
            "403 Forbidden",
            "text/plain",
            b"Same-origin input required",
        ),
        _ => reply(
            stream,
            "404 Not Found",
            "text/plain",
            b"Unknown preview resource",
        ),
    }
}

fn image(stream: &mut TcpStream, result: crate::Result<Vec<u8>>) -> io::Result<()> {
    match result {
        Ok(bytes) => reply(stream, "200 OK", "image/png", &bytes),
        Err(error) => {
            eprintln!("desktop-live paint: {error}");
            reply(
                stream,
                "500 Internal Server Error",
                "text/plain",
                b"Preview render failed",
            )
        }
    }
}

fn cursor(style: CursorStyle) -> crate::Result<Vec<u8>> {
    let mut bytes = [0; 32 * 32 * 4];
    let layout = Layout::new(32, 32, 128, PixelFormat::Rgba8888).map_err(failure)?;
    let mut surface = SurfaceMut::new(layout, &mut bytes).map_err(failure)?;
    paint_cursor(&mut surface, style, (0, 0), 32).map_err(failure)?;
    for [r, g, b, alpha] in bytes.as_chunks_mut::<4>().0 {
        let Some(divisor) = std::num::NonZeroU16::new(u16::from(*alpha)) else {
            continue;
        };
        for channel in [r, g, b] {
            *channel = (u16::from(*channel) * 255 / divisor.get()).min(255) as u8;
        }
    }
    png::encode_alpha(32, 32, &bytes)
}

fn read_message(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let start = Instant::now();
    let mut message = Vec::new();
    let mut buffer = [0; 1024];
    let mut finish = None;
    loop {
        if start.elapsed() >= Duration::from_secs(3) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "preview request deadline",
            ));
        }
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "incomplete preview request",
            ));
        }
        message.extend_from_slice(&buffer[..read]);
        if finish.is_none() {
            match header_end(&message) {
                Some(end) if end <= HEADER_MAX => {
                    let (_, length) =
                        Request::head(&message[..end]).ok_or(io::ErrorKind::InvalidData)?;
                    finish = Some(end + length);
                }
                _ if message.len() >= HEADER_MAX => return Err(io::ErrorKind::InvalidData.into()),
                _ => {}
            }
        }
        if let Some(finish) = finish {
            if message.len() >= finish {
                message.truncate(finish);
                return Ok(message);
            }
        }
    }
}

fn header_end(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(4)
        .position(|bytes| bytes == b"\r\n\r\n")
        .map(|end| end + 4)
}

struct Request<'a> {
    method: &'a str,
    path: &'a str,
    host: &'a str,
    origin: Option<&'a str>,
    body: &'a str,
}

impl<'a> Request<'a> {
    fn head(bytes: &'a [u8]) -> Option<(Self, usize)> {
        let mut lines = std::str::from_utf8(bytes)
            .ok()?
            .strip_suffix("\r\n\r\n")?
            .split("\r\n");
        let mut line = lines.next()?.split(' ');
        let method = line.next()?;
        let path = line.next()?;
        if !matches!(method, "GET" | "POST")
            || line.next() != Some("HTTP/1.1")
            || line.next().is_some()
        {
            return None;
        }
        let (mut host, mut origin, mut length) = (None, None, None);
        for line in lines {
            let (name, value) = line.split_once(':')?;
            let value = value.trim();
            if name.eq_ignore_ascii_case("host") {
                if host.replace(value).is_some() {
                    return None;
                }
            } else if name.eq_ignore_ascii_case("origin") {
                if origin.replace(value).is_some() {
                    return None;
                }
            } else if name.eq_ignore_ascii_case("content-length") {
                let size = value.parse::<usize>().ok()?;
                if size > BODY_MAX || length.replace(size).is_some() {
                    return None;
                }
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                return None;
            }
        }
        let length = match (method, length) {
            ("POST", Some(size)) => size,
            ("GET", None | Some(0)) => 0,
            _ => return None,
        };
        Some((
            Self {
                method,
                path,
                host: host?,
                origin,
                body: "",
            },
            length,
        ))
    }

    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let end = header_end(bytes)?;
        let (mut request, length) = Self::head(&bytes[..end])?;
        if end + length != bytes.len() {
            return None;
        }
        request.body = std::str::from_utf8(&bytes[end..]).ok()?;
        Some(request)
    }
}

fn parse_event(body: &str) -> Option<Event<'_>> {
    let (kind, rest) = body.split_once(' ').unwrap_or((body, ""));
    match (kind, rest) {
        ("down" | "move", xy) => {
            let (x, y) = xy.split_once(' ')?;
            let (x, y) = (x.parse::<u32>().ok()?, y.parse::<u32>().ok()?);
            if x >= WIDTH || y >= HEIGHT {
                return None;
            }
            Some(if kind == "down" {
                Event::Down(x, y)
            } else {
                Event::Move(x, y)
            })
        }
        ("text", text)
            if !text.is_empty() && text.len() <= 64 && !text.chars().any(char::is_control) =>
        {
            Some(Event::Text(text))
        }
        ("up", "") => Some(Event::Up),
        ("enter", "") => Some(Event::Enter),
        ("backspace", "") => Some(Event::Backspace),
        ("escape", "") => Some(Event::Escape),
        ("previous", "") => Some(Event::UpKey),
        ("next", "") => Some(Event::DownKey),
        ("launcher", "") => Some(Event::Launcher),
        ("controls", "") => Some(Event::Controls),
        _ => None,
    }
}

fn reply(stream: &mut TcpStream, status: &str, media: &str, body: &[u8]) -> io::Result<()> {
    write!(
        stream,
        concat!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
            "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n",
            "Content-Security-Policy: default-src 'none'; style-src 'self'; script-src 'self'; ",
            "img-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'\r\n\r\n"
        ),
        status,
        media,
        body.len()
    )?;
    stream.write_all(body)
}
