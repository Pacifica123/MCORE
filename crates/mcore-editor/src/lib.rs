//! Local HTTP shell for MCORE's first graphical editor.
//!
//! The browser is only a view. Every mutation crosses the structured
//! `mcore-application` API and is validated against the same document accepted
//! by the CLI.

#![forbid(unsafe_code)]

use mcore_application::{
    Application, ApplicationCommand, ApplicationError, ApplicationSnapshot, ArrangementSectionView,
    ArrangementTransitionView, ArrangementView, BusView, CommandResult, NoteView, TrackView,
};
use mcore_domain::{BusKind, Rational};
use mcore_view3d::{
    MusicParameter, View3dConfig, View3dError, load as load_view3d, save as save_view3d,
};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::process::Command;
use std::time::Duration;

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_CSS: &str = include_str!("../web/app.css");
const APP_JS: &str = include_str!("../web/app.js");
const MAX_REQUEST_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditorOptions {
    pub port: u16,
    pub open_browser: bool,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            port: 3210,
            open_browser: true,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditorReport {
    pub address: String,
    pub requests: u64,
    pub saved: bool,
}

pub fn serve(
    mut application: Application,
    options: EditorOptions,
) -> Result<EditorReport, EditorError> {
    let mut view3d = load_view3d(application.root()).map_err(EditorError::View3d)?;
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, options.port);
    let listener = TcpListener::bind(address).map_err(EditorError::Bind)?;
    let local = listener.local_addr().map_err(EditorError::LocalAddress)?;
    let url = format!("http://{local}/");
    if options.open_browser {
        let _ = Command::new("xdg-open").arg(&url).spawn();
    }

    let mut requests = 0u64;
    let mut running = true;
    while running {
        let (mut stream, _) = listener.accept().map_err(EditorError::Accept)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(EditorError::Connection)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(EditorError::Connection)?;
        requests = requests.saturating_add(1);
        match handle_connection(&mut stream, &mut application, &mut view3d) {
            Ok(keep_running) => running = keep_running,
            Err(EditorError::Protocol(message)) => {
                let _ = write_response(
                    &mut stream,
                    400,
                    "application/json",
                    &error_message_json(&message),
                );
            }
            Err(EditorError::Connection(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(EditorReport {
        address: url,
        requests,
        saved: !application.is_dirty(),
    })
}

fn handle_connection(
    stream: &mut TcpStream,
    app: &mut Application,
    view3d: &mut View3dConfig,
) -> Result<bool, EditorError> {
    let request = read_request(stream)?;
    let local = stream.local_addr().map_err(EditorError::LocalAddress)?;
    if !allowed_host(&request.host, local) {
        write_response(
            stream,
            403,
            "application/json",
            "{\"ok\":false,\"error\":\"local Host header required\"}",
        )?;
        return Ok(true);
    }
    if request.method == "POST" && !is_json_content_type(request.content_type.as_deref()) {
        write_response(
            stream,
            415,
            "application/json",
            "{\"ok\":false,\"error\":\"POST requires application/json\"}",
        )?;
        return Ok(true);
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => write_response(stream, 200, "text/html; charset=utf-8", INDEX_HTML),
        ("GET", "/app.css") => write_response(stream, 200, "text/css; charset=utf-8", APP_CSS),
        ("GET", "/app.js") => write_response(stream, 200, "text/javascript; charset=utf-8", APP_JS),
        ("GET", "/api/project") => write_response(
            stream,
            200,
            "application/json",
            &success_json(None, app.snapshot()),
        ),
        ("GET", "/api/view3d") => write_response(
            stream,
            200,
            "application/json",
            &view3d_success_json(view3d),
        ),
        ("POST", "/api/view3d") => match view3d_mapping_from_json(&request.body) {
            Ok((property, parameter)) => match view3d.with_mapping(&property, parameter) {
                Ok(next) => {
                    save_view3d(app.root(), &next).map_err(EditorError::View3d)?;
                    *view3d = next;
                    write_response(
                        stream,
                        200,
                        "application/json",
                        &view3d_success_json(view3d),
                    )
                }
                Err(error) => write_response(
                    stream,
                    422,
                    "application/json",
                    &error_message_json(&error.to_string()),
                ),
            },
            Err(error) => {
                write_response(stream, 400, "application/json", &error_message_json(&error))
            }
        },
        ("POST", "/api/command") => match command_from_json(&request.body) {
            Ok((revision, command)) => match app.execute(revision, command) {
                Ok(result) => write_response(
                    stream,
                    200,
                    "application/json",
                    &success_json(Some(&result), app.snapshot()),
                ),
                Err(error) => write_response(
                    stream,
                    error_status(&error),
                    "application/json",
                    &error_json(&error),
                ),
            },
            Err(error) => {
                write_response(stream, 400, "application/json", &error_message_json(&error))
            }
        },
        ("POST", "/api/shutdown") => {
            write_response(stream, 200, "application/json", "{\"ok\":true}")?;
            return Ok(false);
        }
        _ => write_response(
            stream,
            404,
            "application/json",
            "{\"ok\":false,\"error\":\"route not found\"}",
        ),
    }?;
    Ok(true)
}

struct HttpRequest {
    method: String,
    path: String,
    host: String,
    content_type: Option<String>,
    body: String,
}

fn read_request(stream: &mut TcpStream) -> Result<HttpRequest, EditorError> {
    let mut bytes = Vec::with_capacity(4096);
    let mut buffer = [0u8; 4096];
    let header_end = loop {
        let count = stream.read(&mut buffer).map_err(EditorError::Connection)?;
        if count == 0 {
            return Err(EditorError::Protocol(
                "connection ended before HTTP headers".to_owned(),
            ));
        }
        bytes.extend_from_slice(&buffer[..count]);
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err(EditorError::Protocol("request exceeds 64 KiB".to_owned()));
        }
        if let Some(index) = find_bytes(&bytes, b"\r\n\r\n") {
            break index + 4;
        }
    };
    let header = String::from_utf8(bytes[..header_end].to_vec())
        .map_err(|_| EditorError::Protocol("HTTP headers are not UTF-8".to_owned()))?;
    let mut lines = header.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| EditorError::Protocol("missing request line".to_owned()))?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    let version = parts.next().unwrap_or_default();
    if !matches!(method, "GET" | "POST" | "OPTIONS")
        || !version.starts_with("HTTP/1.")
        || parts.next().is_some()
    {
        return Err(EditorError::Protocol(
            "unsupported HTTP request line".to_owned(),
        ));
    }
    let mut content_length = None;
    let mut host = None;
    let mut content_type = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                if content_length.is_some() {
                    return Err(EditorError::Protocol("duplicate Content-Length".to_owned()));
                }
                content_length = Some(
                    value
                        .trim()
                        .parse()
                        .map_err(|_| EditorError::Protocol("invalid Content-Length".to_owned()))?,
                );
            } else if name.eq_ignore_ascii_case("host") {
                if host.is_some() {
                    return Err(EditorError::Protocol("duplicate Host header".to_owned()));
                }
                host = Some(value.trim().to_owned());
            } else if name.eq_ignore_ascii_case("content-type") {
                if content_type.is_some() {
                    return Err(EditorError::Protocol("duplicate Content-Type".to_owned()));
                }
                content_type = Some(value.trim().to_owned());
            }
        }
    }
    let host = host.ok_or_else(|| EditorError::Protocol("missing Host header".to_owned()))?;
    let content_length = content_length.unwrap_or(0);
    if header_end.saturating_add(content_length) > MAX_REQUEST_BYTES {
        return Err(EditorError::Protocol("request exceeds 64 KiB".to_owned()));
    }
    while bytes.len() < header_end + content_length {
        let count = stream.read(&mut buffer).map_err(EditorError::Connection)?;
        if count == 0 {
            return Err(EditorError::Protocol("request body ended early".to_owned()));
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    let body = String::from_utf8(bytes[header_end..header_end + content_length].to_vec())
        .map_err(|_| EditorError::Protocol("request body is not UTF-8".to_owned()))?;
    Ok(HttpRequest {
        method: method.to_owned(),
        path: path.split('?').next().unwrap_or(path).to_owned(),
        host,
        content_type,
        body,
    })
}

fn allowed_host(host: &str, local: SocketAddr) -> bool {
    let port = local.port();
    host.eq_ignore_ascii_case(&local.to_string())
        || host.eq_ignore_ascii_case(&format!("localhost:{port}"))
        || (port == 80
            && (host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost")))
}

fn is_json_content_type(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> Result<(), EditorError> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        _ => "Internal Server Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:\r\n\r\n{body}",
        body.len()
    )
    .map_err(EditorError::Connection)
}

fn error_status(error: &ApplicationError) -> u16 {
    match error {
        ApplicationError::RevisionConflict { .. } | ApplicationError::ExternalChange(_) => 409,
        ApplicationError::MissingEntity(_)
        | ApplicationError::NotEditable(_)
        | ApplicationError::EmptyTrack(_)
        | ApplicationError::UnsupportedPitch(_)
        | ApplicationError::InvalidValue(_)
        | ApplicationError::Diagnostics(_) => 422,
        _ => 500,
    }
}

fn success_json(result: Option<&CommandResult>, snapshot: ApplicationSnapshot) -> String {
    let result = result.map_or_else(|| "null".to_owned(), command_result_json);
    format!(
        "{{\"ok\":true,\"result\":{result},\"project\":{}}}",
        snapshot_json(&snapshot)
    )
}

fn command_result_json(result: &CommandResult) -> String {
    format!(
        "{{\"revision\":{},\"changed\":{},\"saved\":{},\"created_track_id\":{}}}",
        result.revision,
        result.changed,
        result.saved,
        result
            .created_track_id
            .as_deref()
            .map_or_else(|| "null".to_owned(), json_string)
    )
}

fn snapshot_json(snapshot: &ApplicationSnapshot) -> String {
    format!(
        "{{\"revision\":{},\"dirty\":{},\"can_undo\":{},\"can_redo\":{},\"project_id\":{},\"title\":{},\"buses\":[{}],\"tracks\":[{}],\"arrangement\":{}}}",
        snapshot.revision,
        snapshot.dirty,
        snapshot.can_undo,
        snapshot.can_redo,
        json_string(&snapshot.project_id),
        json_string(&snapshot.title),
        snapshot
            .buses
            .iter()
            .map(bus_json)
            .collect::<Vec<_>>()
            .join(","),
        snapshot
            .tracks
            .iter()
            .map(track_json)
            .collect::<Vec<_>>()
            .join(","),
        snapshot
            .arrangement
            .as_ref()
            .map_or_else(|| "null".to_owned(), arrangement_json),
    )
}

fn arrangement_json(arrangement: &ArrangementView) -> String {
    format!(
        "{{\"id\":{},\"clock_id\":{},\"start_section_id\":{},\"default_route\":{},\"sections\":[{}],\"transitions\":[{}]}}",
        json_string(&arrangement.id),
        json_string(&arrangement.clock_id),
        json_string(&arrangement.start_section_id),
        json_string(&arrangement.default_route),
        arrangement
            .sections
            .iter()
            .map(arrangement_section_json)
            .collect::<Vec<_>>()
            .join(","),
        arrangement
            .transitions
            .iter()
            .map(arrangement_transition_json)
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn arrangement_section_json(section: &ArrangementSectionView) -> String {
    format!(
        "{{\"id\":{},\"duration\":{},\"track_ids\":[{}]}}",
        json_string(&section.id),
        rational_json(section.duration),
        section
            .track_ids
            .iter()
            .map(|track| json_string(track))
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn arrangement_transition_json(transition: &ArrangementTransitionView) -> String {
    format!(
        "{{\"source_section_id\":{},\"destination_section_id\":{},\"route\":{},\"repeat\":{}}}",
        json_string(&transition.source_section_id),
        json_string(&transition.destination_section_id),
        transition
            .route
            .as_deref()
            .map_or_else(|| "null".to_owned(), json_string),
        transition
            .repeat
            .map_or_else(|| "null".to_owned(), |repeat| repeat.to_string()),
    )
}

fn bus_json(bus: &BusView) -> String {
    let kind = match bus.kind {
        BusKind::Master => "master",
        BusKind::Channel => "channel",
        BusKind::Group => "group",
        BusKind::Aux => "aux",
    };
    format!(
        "{{\"id\":{},\"name\":{},\"kind\":{},\"gain\":{},\"pan\":{}}}",
        json_string(&bus.id),
        json_string(&bus.name),
        json_string(kind),
        rational_json(bus.gain),
        rational_json(bus.pan),
    )
}

fn track_json(track: &TrackView) -> String {
    format!(
        "{{\"id\":{},\"name\":{},\"instrument_id\":{},\"output_bus_id\":{},\"notes\":[{}]}}",
        json_string(&track.id),
        json_string(&track.name),
        json_string(&track.instrument_id),
        json_string(&track.output_bus_id),
        track
            .notes
            .iter()
            .map(note_json)
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn note_json(note: &NoteView) -> String {
    format!(
        "{{\"id\":{},\"position\":{},\"duration\":{},\"degree\":{},\"velocity\":{},\"pan\":{},\"editable\":{},\"source_event_id\":{}}}",
        json_string(&note.id),
        rational_json(note.position),
        rational_json(note.duration),
        note.degree
            .map_or_else(|| "null".to_owned(), |value| value.to_string()),
        rational_json(note.velocity),
        rational_json(note.pan),
        note.editable,
        note.source_event_id
            .as_deref()
            .map_or_else(|| "null".to_owned(), json_string),
    )
}

fn rational_json(value: Rational) -> String {
    format!(
        "{{\"numerator\":{},\"denominator\":{},\"decimal\":{}}}",
        value.numerator(),
        value.denominator(),
        value.to_f64()
    )
}

fn error_json(error: &ApplicationError) -> String {
    error_message_json(&error.to_string())
}

fn error_message_json(message: &str) -> String {
    format!("{{\"ok\":false,\"error\":{}}}", json_string(message))
}

fn json_string(value: &str) -> String {
    let mut result = String::with_capacity(value.len() + 2);
    result.push('"');
    for character in value.chars() {
        match character {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            character if character.is_control() => {
                result.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => result.push(character),
        }
    }
    result.push('"');
    result
}

fn view3d_success_json(config: &View3dConfig) -> String {
    format!(
        "{{\"ok\":true,\"view3d\":{{\"x\":{},\"y\":{},\"z\":{},\"size\":{},\"color\":{}}}}}",
        json_string(config.x().as_str()),
        json_string(config.y().as_str()),
        json_string(config.z().as_str()),
        json_string(config.size().as_str()),
        json_string(config.color().as_str()),
    )
}

fn view3d_mapping_from_json(source: &str) -> Result<(String, MusicParameter), String> {
    let values = JsonParser::new(source).parse_object()?;
    let property = string(&values, "property")?.to_owned();
    let parameter = string(&values, "parameter")?.parse::<MusicParameter>()?;
    Ok((property, parameter))
}

fn command_from_json(source: &str) -> Result<(u64, ApplicationCommand), String> {
    let values = JsonParser::new(source).parse_object()?;
    let revision = unsigned(&values, "revision")?;
    let command = string(&values, "type")?;
    let command = match command {
        "set_bus_gain" => ApplicationCommand::SetBusGain {
            bus_id: string(&values, "bus_id")?.to_owned(),
            gain: rational(&values)?,
        },
        "set_event_position" => ApplicationCommand::SetEventPosition {
            event_id: string(&values, "event_id")?.to_owned(),
            position: rational(&values)?,
        },
        "set_event_degree" => ApplicationCommand::SetEventDegree {
            event_id: string(&values, "event_id")?.to_owned(),
            degree: signed(&values, "degree")?,
        },
        "set_event_duration" => ApplicationCommand::SetEventDuration {
            event_id: string(&values, "event_id")?.to_owned(),
            duration: rational(&values)?,
        },
        "set_event_velocity" => ApplicationCommand::SetEventVelocity {
            event_id: string(&values, "event_id")?.to_owned(),
            velocity: rational(&values)?,
        },
        "set_event_pan" => ApplicationCommand::SetEventPan {
            event_id: string(&values, "event_id")?.to_owned(),
            pan: rational(&values)?,
        },
        "delete_event" => ApplicationCommand::DeleteEvent {
            event_id: string(&values, "event_id")?.to_owned(),
        },
        "materialize_track" => ApplicationCommand::MaterializeTrack {
            track_id: string(&values, "track_id")?.to_owned(),
        },
        "undo" => ApplicationCommand::Undo,
        "redo" => ApplicationCommand::Redo,
        "save" => ApplicationCommand::Save,
        other => return Err(format!("unknown command type {other:?}")),
    };
    Ok((revision, command))
}

fn rational(values: &BTreeMap<String, JsonValue>) -> Result<Rational, String> {
    let numerator = signed(values, "numerator")?;
    let denominator = unsigned(values, "denominator")?;
    Rational::new(numerator, denominator).map_err(|error| error.to_string())
}

fn string<'a>(values: &'a BTreeMap<String, JsonValue>, key: &str) -> Result<&'a str, String> {
    match values.get(key) {
        Some(JsonValue::String(value)) => Ok(value),
        _ => Err(format!("JSON field {key:?} must be a string")),
    }
}

fn signed(values: &BTreeMap<String, JsonValue>, key: &str) -> Result<i64, String> {
    match values.get(key) {
        Some(JsonValue::Integer(value)) => Ok(*value),
        _ => Err(format!("JSON field {key:?} must be an integer")),
    }
}

fn unsigned(values: &BTreeMap<String, JsonValue>, key: &str) -> Result<u64, String> {
    u64::try_from(signed(values, key)?)
        .map_err(|_| format!("JSON field {key:?} must be non-negative"))
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum JsonValue {
    String(String),
    Integer(i64),
    Boolean,
    Null,
}

struct JsonParser<'a> {
    source: &'a [u8],
    offset: usize,
}

impl<'a> JsonParser<'a> {
    const fn new(source: &'a str) -> Self {
        Self {
            source: source.as_bytes(),
            offset: 0,
        }
    }

    fn parse_object(mut self) -> Result<BTreeMap<String, JsonValue>, String> {
        self.whitespace();
        self.expect(b'{')?;
        let mut result = BTreeMap::new();
        loop {
            self.whitespace();
            if self.take(b'}') {
                break;
            }
            let key = self.parse_string()?;
            self.whitespace();
            self.expect(b':')?;
            self.whitespace();
            let value = self.parse_value()?;
            if result.insert(key, value).is_some() {
                return Err("duplicate JSON field".to_owned());
            }
            self.whitespace();
            if self.take(b'}') {
                break;
            }
            self.expect(b',')?;
        }
        self.whitespace();
        if self.offset != self.source.len() {
            return Err("trailing data after JSON object".to_owned());
        }
        Ok(result)
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        match self.current() {
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b'-' | b'0'..=b'9') => self.parse_integer().map(JsonValue::Integer),
            Some(_) if self.remaining().starts_with(b"true") => {
                self.offset += 4;
                Ok(JsonValue::Boolean)
            }
            Some(_) if self.remaining().starts_with(b"false") => {
                self.offset += 5;
                Ok(JsonValue::Boolean)
            }
            Some(_) if self.remaining().starts_with(b"null") => {
                self.offset += 4;
                Ok(JsonValue::Null)
            }
            _ => Err("unsupported JSON value".to_owned()),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut result = String::new();
        while let Some(byte) = self.current() {
            self.offset += 1;
            match byte {
                b'"' => return Ok(result),
                b'\\' => {
                    let escaped = self
                        .current()
                        .ok_or_else(|| "unfinished JSON escape".to_owned())?;
                    self.offset += 1;
                    match escaped {
                        b'"' => result.push('"'),
                        b'\\' => result.push('\\'),
                        b'n' => result.push('\n'),
                        b'r' => result.push('\r'),
                        b't' => result.push('\t'),
                        _ => return Err("unsupported JSON string escape".to_owned()),
                    }
                }
                byte if byte < 0x20 => return Err("control byte in JSON string".to_owned()),
                byte if byte.is_ascii() => result.push(char::from(byte)),
                _ => return Err("command JSON strings must use ASCII identifiers".to_owned()),
            }
        }
        Err("unterminated JSON string".to_owned())
    }

    fn parse_integer(&mut self) -> Result<i64, String> {
        let start = self.offset;
        if self.current() == Some(b'-') {
            self.offset += 1;
        }
        let digits = self.offset;
        while self.current().is_some_and(|byte| byte.is_ascii_digit()) {
            self.offset += 1;
        }
        if self.offset == digits {
            return Err("expected JSON integer".to_owned());
        }
        std::str::from_utf8(&self.source[start..self.offset])
            .map_err(|_| "invalid JSON integer".to_owned())?
            .parse()
            .map_err(|_| "JSON integer is outside i64".to_owned())
    }

    fn whitespace(&mut self) {
        while self
            .current()
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            self.offset += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.take(byte) {
            Ok(())
        } else {
            Err(format!("expected JSON byte {:?}", char::from(byte)))
        }
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.current() == Some(byte) {
            self.offset += 1;
            true
        } else {
            false
        }
    }

    fn current(&self) -> Option<u8> {
        self.source.get(self.offset).copied()
    }

    fn remaining(&self) -> &[u8] {
        &self.source[self.offset..]
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[derive(Debug)]
pub enum EditorError {
    Bind(io::Error),
    LocalAddress(io::Error),
    Accept(io::Error),
    Connection(io::Error),
    Protocol(String),
    View3d(View3dError),
}

impl fmt::Display for EditorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bind(error) => write!(formatter, "cannot bind local editor: {error}"),
            Self::LocalAddress(error) => write!(formatter, "cannot read editor address: {error}"),
            Self::Accept(error) => write!(formatter, "cannot accept editor connection: {error}"),
            Self::Connection(error) => write!(formatter, "editor connection failed: {error}"),
            Self::Protocol(message) => write!(formatter, "invalid local HTTP request: {message}"),
            Self::View3d(error) => write!(formatter, "3D view configuration failed: {error}"),
        }
    }
}

impl Error for EditorError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Bind(error)
            | Self::LocalAddress(error)
            | Self::Accept(error)
            | Self::Connection(error) => Some(error),
            Self::View3d(error) => Some(error),
            Self::Protocol(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Application, ApplicationCommand, allowed_host, command_from_json, is_json_content_type,
        json_string, snapshot_json, view3d_mapping_from_json, view3d_success_json,
    };
    use mcore_domain::Rational;
    use mcore_view3d::{MusicParameter, View3dConfig};
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
    use std::path::PathBuf;

    #[test]
    fn structured_command_parser_rejects_floats_and_builds_exact_gain() {
        let (revision, command) = command_from_json(
            r#"{"revision":4,"type":"set_bus_gain","bus_id":"bus:music","numerator":3,"denominator":4}"#,
        )
        .expect("command");
        assert_eq!(revision, 4);
        assert_eq!(
            command,
            ApplicationCommand::SetBusGain {
                bus_id: "bus:music".to_owned(),
                gain: Rational::new(3, 4).expect("fraction"),
            }
        );
        assert!(command_from_json(r#"{"revision":0,"type":"set_bus_gain","bus_id":"bus:x","numerator":0.5,"denominator":1}"#).is_err());
    }

    #[test]
    fn three_dimensional_edit_commands_keep_exact_rationals() {
        let (_, command) = command_from_json(
            r#"{"revision":9,"type":"set_event_position","event_id":"event:t.e","numerator":1,"denominator":3}"#,
        )
        .expect("position command");
        assert_eq!(
            command,
            ApplicationCommand::SetEventPosition {
                event_id: "event:t.e".to_owned(),
                position: Rational::new(1, 3).expect("fraction"),
            }
        );

        let (property, parameter) =
            view3d_mapping_from_json(r#"{"property":"z","parameter":"pan"}"#).expect("mapping");
        assert_eq!(property, "z");
        assert_eq!(parameter, MusicParameter::Pan);
        let json = view3d_success_json(&View3dConfig::default());
        assert!(json.contains("\"x\":\"time\""));
        assert!(json.contains("\"color\":\"duration\""));
    }

    #[test]
    fn response_strings_are_escaped() {
        assert_eq!(json_string("a\n\"b"), "\"a\\n\\\"b\"");
    }

    #[test]
    fn project_json_carries_the_read_only_arrangement_graph() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/nonlinear-pulse");
        let application = Application::open(root).expect("open nonlinear example");
        let json = snapshot_json(&application.snapshot());

        assert!(json.contains("\"arrangement\":{\"id\":\"arrangement:form\""));
        assert!(json.contains("\"default_route\":\"full\""));
        assert!(json.contains("\"repeat\":1"));
    }

    #[test]
    fn mutations_require_json_and_a_loopback_host() {
        let local = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 3210));
        assert!(allowed_host("127.0.0.1:3210", local));
        assert!(allowed_host("localhost:3210", local));
        assert!(!allowed_host("example.test:3210", local));
        assert!(is_json_content_type(Some(
            "application/json; charset=utf-8"
        )));
        assert!(!is_json_content_type(Some("text/plain")));
        assert!(!is_json_content_type(None));
    }
}
