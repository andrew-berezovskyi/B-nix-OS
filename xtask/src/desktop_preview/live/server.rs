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

use super::{
    App, EditorMotion, Event, HEIGHT, KeyboardOwner, Session, WIDTH, failure, paint::Renderer,
};
use crate::desktop_preview::png;

const HEADER_MAX: usize = 4096;
const TEXT_SCALAR_MAX: usize = 256;
const TEXT_BYTES_MAX: usize = TEXT_SCALAR_MAX * 4;
const BODY_MAX: usize = "text ".len() + TEXT_BYTES_MAX;
const PAGE: &[u8] = include_bytes!("viewer.html");
const SCRIPT: &[u8] = include_bytes!("viewer.js");
const STYLE: &[u8] = include_bytes!("viewer.css");

pub(crate) fn serve(port: u16, size: &str, language: &str) -> crate::Result {
    let scale = match size {
        "720p" => 2,
        "1080p" => 3,
        _ => return Err("desktop-live size must be 720p or 1080p".into()),
    };
    let uk = match language {
        "en" => false,
        "uk" => true,
        _ => return Err("desktop-live language must be en or uk".into()),
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let address = listener.local_addr()?;
    let host = address.to_string();
    let alias = format!("localhost:{}", address.port());
    let origin = format!("http://{host}");
    let mut session = Session::new(Mode::Light, true)?;
    if uk {
        session.command(super::Command::Locale)?;
    }
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    session.launch(App::Terminal)?;
    println!("B-nix Desktop host session at {origin}");
    for stream in listener.incoming() {
        let mut stream = stream?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        if let Err(error) = handle(
            &mut stream,
            [&host, &alias],
            scale,
            &mut session,
            &mut renderer,
        ) {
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
    hosts: [&str; 2],
    scale: u32,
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
    if !hosts.contains(&request.host) {
        return reply(
            stream,
            "403 Forbidden",
            "text/plain",
            b"Loopback host required",
        );
    }
    match (request.method, request.path) {
        ("GET", "/health") => reply(stream, "200 OK", "text/plain", b"bnix-desktop-live\n"),
        ("GET", "/") => reply(stream, "200 OK", "text/html; charset=utf-8", PAGE),
        ("GET", "/viewer.js") => reply(stream, "200 OK", "text/javascript; charset=utf-8", SCRIPT),
        ("GET", "/viewer.css") => reply(stream, "200 OK", "text/css; charset=utf-8", STYLE),
        ("GET", "/frame.png") => {
            let result = renderer
                .frame(session)
                .and_then(|pixels| desktop_image(scale, pixels));
            image(stream, result, session.keyboard_owner())
        }
        ("GET", "/cursor-light.png") => {
            image(stream, cursor(CursorStyle::Light), KeyboardOwner::Unclaimed)
        }
        ("GET", "/cursor-dark.png") => {
            image(stream, cursor(CursorStyle::Dark), KeyboardOwner::Unclaimed)
        }
        ("POST", "/event")
            if request
                .origin
                .and_then(|origin| origin.strip_prefix("http://"))
                == Some(request.host) =>
        {
            let Some(event) = parse_event(request.body) else {
                return reply(
                    stream,
                    "400 Bad Request",
                    "text/plain",
                    b"Invalid preview input",
                );
            };
            match session.event(event) {
                Ok(()) => reply_with_keyboard_owner(
                    stream,
                    "204 No Content",
                    "text/plain",
                    b"",
                    session.keyboard_owner(),
                ),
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

fn desktop_image(scale: u32, pixels: &[u8]) -> crate::Result<Vec<u8>> {
    if scale == 2 {
        return png::encode(WIDTH, HEIGHT, pixels);
    }
    let (width, height) = (WIDTH * 3 / 2, HEIGHT * 3 / 2);
    let mut scaled = vec![255; width as usize * height as usize * 4];
    for (y, row) in scaled.chunks_exact_mut(width as usize * 4).enumerate() {
        let (top, fy) = (y * 2 / 3, (y * 2 % 3) as u16);
        let bottom = (top + 1).min(HEIGHT as usize - 1);
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (left, fx) = (x * 2 / 3, (x * 2 % 3) as u16);
            let right = (left + 1).min(WIDTH as usize - 1);
            for (index, channel) in pixel[..3].iter_mut().enumerate() {
                let at = |x, y| u16::from(pixels[(y * WIDTH as usize + x) * 4 + index]);
                let first = at(left, top) * (3 - fx) + at(right, top) * fx;
                let second = at(left, bottom) * (3 - fx) + at(right, bottom) * fx;
                *channel = ((first * (3 - fy) + second * fy + 4) / 9) as u8;
            }
        }
    }
    png::encode(width, height, &scaled)
}

fn image(
    stream: &mut TcpStream,
    result: crate::Result<Vec<u8>>,
    keyboard_owner: KeyboardOwner,
) -> io::Result<()> {
    match result {
        Ok(bytes) => {
            reply_with_keyboard_owner(stream, "200 OK", "image/png", &bytes, keyboard_owner)
        }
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
            if !text.is_empty()
                && text.len() <= TEXT_BYTES_MAX
                && text.chars().count() <= TEXT_SCALAR_MAX
                && !text.chars().any(char::is_control) =>
        {
            Some(Event::Text(text))
        }
        ("up", "") => Some(Event::Up),
        ("enter", "") => Some(Event::Enter),
        ("backspace", "") => Some(Event::Backspace),
        ("tab", "") => Some(Event::FocusTab { backward: false }),
        ("shift-tab", "") => Some(Event::FocusTab { backward: true }),
        (
            "editor-left" | "editor-right" | "editor-home" | "editor-end" | "editor-word-left"
            | "editor-word-right" | "editor-up" | "editor-down",
            "" | "extend",
        ) => {
            let motion = match kind {
                "editor-left" => EditorMotion::GraphemeLeft,
                "editor-right" => EditorMotion::GraphemeRight,
                "editor-home" => EditorMotion::LineStart,
                "editor-up" => EditorMotion::LineUp,
                "editor-down" => EditorMotion::LineDown,
                "editor-end" => EditorMotion::LineEnd,
                "editor-word-left" => EditorMotion::WordLeft,
                _ => EditorMotion::WordRight,
            };
            Some(Event::EditorMotion {
                motion,
                extend: rest == "extend",
            })
        }
        ("editor-undo", "") => Some(Event::EditorHistory { redo: false }),
        ("editor-redo", "") => Some(Event::EditorHistory { redo: true }),
        ("escape", "") => Some(Event::Escape),
        ("previous", "") => Some(Event::UpKey),
        ("next", "") => Some(Event::DownKey),
        ("launcher", "") => Some(Event::Launcher),
        ("controls", "") => Some(Event::Controls),
        ("snap-left", "") => Some(Event::SnapLeft),
        ("snap-right", "") => Some(Event::SnapRight),
        ("restore-window", "") => Some(Event::RestoreWindow),
        ("terminal-page-up", "") => Some(Event::TerminalPage { earlier: true }),
        ("terminal-page-down", "") => Some(Event::TerminalPage { earlier: false }),
        ("workspace-previous", "") => Some(Event::WorkspacePrevious),
        ("workspace-next", "") => Some(Event::WorkspaceNext),
        ("workspace-move-next", "") => Some(Event::WorkspaceMoveNext),
        _ => None,
    }
}

fn reply(stream: &mut TcpStream, status: &str, media: &str, body: &[u8]) -> io::Result<()> {
    reply_with_keyboard_owner(stream, status, media, body, KeyboardOwner::Unclaimed)
}

fn reply_with_keyboard_owner(
    stream: &mut TcpStream,
    status: &str,
    media: &str,
    body: &[u8],
    keyboard_owner: KeyboardOwner,
) -> io::Result<()> {
    let keyboard_header = match keyboard_owner {
        KeyboardOwner::Unclaimed => "",
        KeyboardOwner::FindTab => "X-Bnix-Find-Tab: 1\r\n",
        KeyboardOwner::DocumentMotion => "X-Bnix-Editor-Navigation: 1\r\n",
        KeyboardOwner::TerminalPaging => "X-Bnix-Terminal-Paging: 1\r\n",
        KeyboardOwner::FilesPaneTab => "X-Bnix-Files-Pane-Tab: 1\r\n",
    };
    write!(
        stream,
        concat!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
            "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{}",
            "Content-Security-Policy: default-src 'none'; style-src 'self'; script-src 'self'; ",
            "img-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'\r\n\r\n"
        ),
        status,
        media,
        body.len(),
        keyboard_header
    )?;
    stream.write_all(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bounded_paste_reaches_rust_as_one_event() {
        let text = "\u{1f342}".repeat(TEXT_SCALAR_MAX);
        let body = format!("text {text}");
        assert_eq!(body.len(), BODY_MAX);
        assert!(matches!(parse_event(&body), Some(Event::Text(payload)) if payload == text));
        let too_many_scalars = format!("text {}", "a".repeat(TEXT_SCALAR_MAX + 1));
        assert!(parse_event(&too_many_scalars).is_none());
        assert!(parse_event("text command\nmore").is_none());
    }
}
