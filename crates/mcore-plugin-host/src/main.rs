//! Isolated CLAP loader used by MCORE's safe realtime process bridge.
//!
//! This binary is intentionally the only workspace component that crosses the
//! native plugin ABI. A malformed plugin can terminate this process without
//! taking the editor, project loader, or audio engine with it.

#![allow(unsafe_code)]

use libloading::{Library, Symbol};
use mcore_plugin::{
    WireHeader, read_wire_header, read_wire_samples, wire_kind_process, wire_kind_reset,
    wire_kind_stop, wire_status_failed, wire_status_ok, write_wire_header, write_wire_samples,
};
use std::error::Error;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fmt;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::ptr;

const CLAP_PLUGIN_FACTORY_ID: &[u8] = b"clap.plugin-factory\0";
const HOST_NAME: &[u8] = b"MCORE isolated plugin host\0";
const HOST_VENDOR: &[u8] = b"MCORE\0";
const HOST_URL: &[u8] = b"https://github.com/Pacifica123/MCORE\0";
const HOST_VERSION: &[u8] = b"0.1.0-mvp\0";
const CLAP_PROCESS_ERROR: i32 = 0;
const CLAP_PROCESS_SLEEP: i32 = 4;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), HostError> {
    let options = Options::parse(std::env::args().skip(1))?;
    if options.format != "clap" {
        return Err(HostError::Arguments(format!(
            "adapter {:?} is declared but not implemented; U12 executes CLAP first",
            options.format
        )));
    }

    let mut plugin = match ClapInstance::load(
        &options.plugin,
        &options.plugin_id,
        options.sample_rate,
        options.block_size,
    ) {
        Ok(plugin) => plugin,
        Err(error) => {
            println!("ERROR\t{error}");
            io::stdout().flush().map_err(HostError::Io)?;
            return Ok(());
        }
    };

    println!("READY");
    io::stdout().flush().map_err(HostError::Io)?;
    serve(&mut plugin, options.block_size)
}

fn serve(plugin: &mut ClapInstance, block_size: usize) -> Result<(), HostError> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = BufReader::new(stdin.lock());
    let mut output = BufWriter::new(stdout.lock());
    let mut left = vec![0.0f32; block_size];
    let mut right = vec![0.0f32; block_size];

    loop {
        let header = match read_wire_header(&mut input) {
            Ok(header) => header,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(HostError::Io(error)),
        };
        if header.kind == wire_kind_stop() {
            return Ok(());
        }
        if header.kind == wire_kind_reset() {
            plugin.reset();
            write_wire_header(
                &mut output,
                WireHeader {
                    kind: wire_kind_reset(),
                    generation: header.generation,
                    sequence: 0,
                    frames: 0,
                    status: wire_status_ok(),
                },
            )
            .map_err(HostError::Io)?;
            output.flush().map_err(HostError::Io)?;
            continue;
        }
        if header.kind != wire_kind_process() {
            return Err(HostError::Protocol(format!(
                "unknown protocol message kind {}",
                header.kind
            )));
        }
        let frames = usize::try_from(header.frames)
            .map_err(|_| HostError::Protocol("frame count exceeds usize".to_owned()))?;
        if frames > block_size {
            return Err(HostError::Protocol(format!(
                "block has {frames} frames, host capacity is {block_size}"
            )));
        }
        read_wire_samples(&mut input, &mut left[..frames]).map_err(HostError::Io)?;
        read_wire_samples(&mut input, &mut right[..frames]).map_err(HostError::Io)?;
        let status = match plugin.process(&mut left[..frames], &mut right[..frames]) {
            Ok(()) => wire_status_ok(),
            Err(_) => wire_status_failed(),
        };
        write_wire_header(
            &mut output,
            WireHeader {
                kind: wire_kind_process(),
                generation: header.generation,
                sequence: header.sequence,
                frames: header.frames,
                status,
            },
        )
        .map_err(HostError::Io)?;
        write_wire_samples(&mut output, &left[..frames]).map_err(HostError::Io)?;
        write_wire_samples(&mut output, &right[..frames]).map_err(HostError::Io)?;
        output.flush().map_err(HostError::Io)?;
    }
}

struct Options {
    format: String,
    plugin: PathBuf,
    plugin_id: String,
    sample_rate: u32,
    block_size: usize,
}

impl Options {
    fn parse(arguments: impl Iterator<Item = String>) -> Result<Self, HostError> {
        let mut arguments = arguments.peekable();
        match arguments.next().as_deref() {
            Some("serve") => {}
            _ => {
                return Err(HostError::Arguments(
                    "usage: mcore-plugin-host serve --format clap --plugin PATH --id ID --sample-rate HZ --block-size FRAMES"
                        .to_owned(),
                ));
            }
        }
        let mut format = None;
        let mut plugin = None;
        let mut plugin_id = None;
        let mut sample_rate = None;
        let mut block_size = None;
        while let Some(option) = arguments.next() {
            let value = arguments
                .next()
                .ok_or_else(|| HostError::Arguments(format!("missing value after {option:?}")))?;
            match option.as_str() {
                "--format" => format = Some(value),
                "--plugin" => plugin = Some(PathBuf::from(value)),
                "--id" => plugin_id = Some(value),
                "--sample-rate" => {
                    sample_rate = Some(value.parse::<u32>().map_err(|_| {
                        HostError::Arguments(format!("invalid sample rate {value:?}"))
                    })?)
                }
                "--block-size" => {
                    block_size = Some(value.parse::<usize>().map_err(|_| {
                        HostError::Arguments(format!("invalid block size {value:?}"))
                    })?)
                }
                other => {
                    return Err(HostError::Arguments(format!("unknown option {other:?}")));
                }
            }
        }
        let sample_rate = sample_rate
            .filter(|value| *value > 0)
            .ok_or_else(|| HostError::Arguments("sample rate must be positive".to_owned()))?;
        let block_size = block_size
            .filter(|value| *value > 0)
            .ok_or_else(|| HostError::Arguments("block size must be positive".to_owned()))?;
        Ok(Self {
            format: format.ok_or_else(|| HostError::Arguments("missing --format".to_owned()))?,
            plugin: plugin.ok_or_else(|| HostError::Arguments("missing --plugin".to_owned()))?,
            plugin_id: plugin_id.ok_or_else(|| HostError::Arguments("missing --id".to_owned()))?,
            sample_rate,
            block_size,
        })
    }
}

#[derive(Debug)]
enum HostError {
    Arguments(String),
    Load(String),
    Protocol(String),
    Io(io::Error),
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Arguments(message) | Self::Load(message) | Self::Protocol(message) => {
                formatter.write_str(message)
            }
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl Error for HostError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Arguments(_) | Self::Load(_) | Self::Protocol(_) => None,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClapVersion {
    major: u32,
    minor: u32,
    revision: u32,
}

#[repr(C)]
struct ClapPluginEntry {
    clap_version: ClapVersion,
    init: Option<unsafe extern "C" fn(plugin_path: *const c_char) -> bool>,
    deinit: Option<unsafe extern "C" fn()>,
    get_factory: Option<unsafe extern "C" fn(factory_id: *const c_char) -> *const c_void>,
}

#[repr(C)]
struct ClapPluginDescriptor {
    clap_version: ClapVersion,
    id: *const c_char,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    manual_url: *const c_char,
    support_url: *const c_char,
    version: *const c_char,
    description: *const c_char,
    features: *const *const c_char,
}

#[repr(C)]
struct ClapPluginFactory {
    get_plugin_count: Option<unsafe extern "C" fn(factory: *const ClapPluginFactory) -> u32>,
    get_plugin_descriptor: Option<
        unsafe extern "C" fn(
            factory: *const ClapPluginFactory,
            index: u32,
        ) -> *const ClapPluginDescriptor,
    >,
    create_plugin: Option<
        unsafe extern "C" fn(
            factory: *const ClapPluginFactory,
            host: *const ClapHost,
            plugin_id: *const c_char,
        ) -> *const ClapPlugin,
    >,
}

#[repr(C)]
struct ClapHost {
    clap_version: ClapVersion,
    host_data: *mut c_void,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    version: *const c_char,
    get_extension: Option<
        unsafe extern "C" fn(host: *const ClapHost, extension_id: *const c_char) -> *const c_void,
    >,
    request_restart: Option<unsafe extern "C" fn(host: *const ClapHost)>,
    request_process: Option<unsafe extern "C" fn(host: *const ClapHost)>,
    request_callback: Option<unsafe extern "C" fn(host: *const ClapHost)>,
}

#[repr(C)]
struct ClapPlugin {
    desc: *const ClapPluginDescriptor,
    plugin_data: *mut c_void,
    init: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> bool>,
    destroy: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    activate: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            sample_rate: f64,
            min_frames_count: u32,
            max_frames_count: u32,
        ) -> bool,
    >,
    deactivate: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    start_processing: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> bool>,
    stop_processing: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    reset: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    process:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, process: *const ClapProcess) -> i32>,
    get_extension:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, id: *const c_char) -> *const c_void>,
    on_main_thread: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
}

#[repr(C)]
struct ClapAudioBuffer {
    data32: *mut *mut f32,
    data64: *mut *mut f64,
    channel_count: u32,
    latency: u32,
    constant_mask: u64,
}

#[repr(C)]
struct ClapEventHeader {
    size: u32,
    time: u32,
    space_id: u16,
    event_type: u16,
    flags: u32,
}

#[repr(C)]
struct ClapInputEvents {
    ctx: *mut c_void,
    size: Option<unsafe extern "C" fn(list: *const ClapInputEvents) -> u32>,
    get: Option<
        unsafe extern "C" fn(list: *const ClapInputEvents, index: u32) -> *const ClapEventHeader,
    >,
}

#[repr(C)]
struct ClapOutputEvents {
    ctx: *mut c_void,
    try_push: Option<
        unsafe extern "C" fn(list: *const ClapOutputEvents, event: *const ClapEventHeader) -> bool,
    >,
}

#[repr(C)]
struct ClapProcess {
    steady_time: i64,
    frames_count: u32,
    transport: *const c_void,
    audio_inputs: *const ClapAudioBuffer,
    audio_outputs: *mut ClapAudioBuffer,
    audio_inputs_count: u32,
    audio_outputs_count: u32,
    in_events: *const ClapInputEvents,
    out_events: *const ClapOutputEvents,
}

unsafe extern "C" fn host_get_extension(
    _host: *const ClapHost,
    _extension_id: *const c_char,
) -> *const c_void {
    ptr::null()
}

unsafe extern "C" fn host_request(_host: *const ClapHost) {}

unsafe extern "C" fn input_events_size(_list: *const ClapInputEvents) -> u32 {
    0
}

unsafe extern "C" fn input_events_get(
    _list: *const ClapInputEvents,
    _index: u32,
) -> *const ClapEventHeader {
    ptr::null()
}

unsafe extern "C" fn output_events_push(
    _list: *const ClapOutputEvents,
    _event: *const ClapEventHeader,
) -> bool {
    false
}

fn deinit_entry(entry: &ClapPluginEntry) {
    if let Some(deinit) = entry.deinit {
        unsafe { deinit() };
    }
}

struct ClapInstance {
    _library: Library,
    entry: *const ClapPluginEntry,
    _host: Box<ClapHost>,
    plugin: *const ClapPlugin,
    active: bool,
    processing: bool,
    block_size: usize,
    output_left: Vec<f32>,
    output_right: Vec<f32>,
    steady_time: i64,
}

impl ClapInstance {
    fn load(
        path: &Path,
        plugin_id: &str,
        sample_rate: u32,
        block_size: usize,
    ) -> Result<Self, HostError> {
        let path_string = path.to_string_lossy().into_owned();
        let path_c = CString::new(path_string.as_bytes())
            .map_err(|_| HostError::Load("plugin path contains NUL".to_owned()))?;
        let plugin_id_c = CString::new(plugin_id)
            .map_err(|_| HostError::Load("plugin id contains NUL".to_owned()))?;
        let library = unsafe { Library::new(path) }
            .map_err(|error| HostError::Load(format!("cannot load {}: {error}", path.display())))?;
        let entry_symbol: Symbol<'_, *const ClapPluginEntry> = unsafe {
            library
                .get(b"clap_entry\0")
                .map_err(|error| HostError::Load(format!("missing clap_entry: {error}")))?
        };
        // `clap_entry` is a static object symbol. libloading represents static
        // variables through a pointer-sized Symbol<T>, whose value is the
        // address returned by dlsym.
        let entry = *entry_symbol;
        drop(entry_symbol);
        if entry.is_null() {
            return Err(HostError::Load("clap_entry is null".to_owned()));
        }
        let entry_ref = unsafe { &*entry };
        if entry_ref.clap_version.major < 1 {
            return Err(HostError::Load(format!(
                "unsupported CLAP ABI {}.{}.{}",
                entry_ref.clap_version.major,
                entry_ref.clap_version.minor,
                entry_ref.clap_version.revision
            )));
        }
        let init = entry_ref
            .init
            .ok_or_else(|| HostError::Load("CLAP entry has no init function".to_owned()))?;
        if !unsafe { init(path_c.as_ptr()) } {
            return Err(HostError::Load(
                "CLAP entry initialization failed".to_owned(),
            ));
        }
        let Some(get_factory) = entry_ref.get_factory else {
            deinit_entry(entry_ref);
            return Err(HostError::Load(
                "CLAP entry has no factory lookup".to_owned(),
            ));
        };
        let factory_pointer = unsafe { get_factory(CLAP_PLUGIN_FACTORY_ID.as_ptr().cast()) };
        if factory_pointer.is_null() {
            deinit_entry(entry_ref);
            return Err(HostError::Load(
                "CLAP plugin factory is unavailable".to_owned(),
            ));
        }
        let factory = factory_pointer.cast::<ClapPluginFactory>();
        if let Err(error) = find_descriptor(factory, plugin_id) {
            deinit_entry(entry_ref);
            return Err(error);
        }
        let host = Box::new(host_descriptor());
        let Some(create_plugin) = (unsafe { (*factory).create_plugin }) else {
            deinit_entry(entry_ref);
            return Err(HostError::Load(
                "CLAP factory cannot create plugins".to_owned(),
            ));
        };
        let plugin = unsafe { create_plugin(factory, host.as_ref(), plugin_id_c.as_ptr()) };
        if plugin.is_null() {
            deinit_entry(entry_ref);
            return Err(HostError::Load(format!(
                "CLAP factory could not create {plugin_id:?}"
            )));
        }
        let plugin_ref = unsafe { &*plugin };
        if plugin_ref.desc.is_null() || unsafe { (*plugin_ref.desc).id.is_null() } {
            destroy_plugin(plugin_ref, plugin);
            deinit_entry(entry_ref);
            return Err(HostError::Load(
                "CLAP plugin returned no descriptor id".to_owned(),
            ));
        }
        let created_id = unsafe { CStr::from_ptr((*plugin_ref.desc).id) }
            .to_string_lossy()
            .into_owned();
        if created_id != plugin_id {
            unsafe {
                if let Some(destroy) = plugin_ref.destroy {
                    destroy(plugin);
                }
                if let Some(deinit) = entry_ref.deinit {
                    deinit();
                }
            }
            return Err(HostError::Load("CLAP descriptor id changed".to_owned()));
        }
        let Some(plugin_init) = plugin_ref.init else {
            destroy_plugin(plugin_ref, plugin);
            deinit_entry(entry_ref);
            return Err(HostError::Load(
                "CLAP plugin has no init function".to_owned(),
            ));
        };
        if !unsafe { plugin_init(plugin) } {
            unsafe {
                if let Some(destroy) = plugin_ref.destroy {
                    destroy(plugin);
                }
                if let Some(deinit) = entry_ref.deinit {
                    deinit();
                }
            }
            return Err(HostError::Load(
                "CLAP plugin initialization failed".to_owned(),
            ));
        }
        let maximum = match u32::try_from(block_size) {
            Ok(maximum) => maximum,
            Err(_) => {
                destroy_plugin(plugin_ref, plugin);
                deinit_entry(entry_ref);
                return Err(HostError::Load("block size exceeds CLAP u32".to_owned()));
            }
        };
        let Some(activate) = plugin_ref.activate else {
            destroy_plugin(plugin_ref, plugin);
            deinit_entry(entry_ref);
            return Err(HostError::Load(
                "CLAP plugin has no activate function".to_owned(),
            ));
        };
        if !unsafe { activate(plugin, f64::from(sample_rate), 1, maximum) } {
            unsafe {
                if let Some(destroy) = plugin_ref.destroy {
                    destroy(plugin);
                }
                if let Some(deinit) = entry_ref.deinit {
                    deinit();
                }
            }
            return Err(HostError::Load("CLAP activation failed".to_owned()));
        }
        let Some(start_processing) = plugin_ref.start_processing else {
            unsafe {
                if let Some(deactivate) = plugin_ref.deactivate {
                    deactivate(plugin);
                }
            }
            destroy_plugin(plugin_ref, plugin);
            deinit_entry(entry_ref);
            return Err(HostError::Load(
                "CLAP plugin has no start_processing function".to_owned(),
            ));
        };
        if !unsafe { start_processing(plugin) } {
            unsafe {
                if let Some(deactivate) = plugin_ref.deactivate {
                    deactivate(plugin);
                }
                if let Some(destroy) = plugin_ref.destroy {
                    destroy(plugin);
                }
                if let Some(deinit) = entry_ref.deinit {
                    deinit();
                }
            }
            return Err(HostError::Load("CLAP start_processing failed".to_owned()));
        }
        Ok(Self {
            _library: library,
            entry,
            _host: host,
            plugin,
            active: true,
            processing: true,
            block_size,
            output_left: vec![0.0; block_size],
            output_right: vec![0.0; block_size],
            steady_time: 0,
        })
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) -> Result<(), HostError> {
        if left.len() != right.len() || left.len() > self.block_size {
            return Err(HostError::Protocol("invalid stereo block".to_owned()));
        }
        let frames = left.len();
        self.output_left[..frames].fill(0.0);
        self.output_right[..frames].fill(0.0);
        let mut input_channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output_channels = [
            self.output_left.as_mut_ptr(),
            self.output_right.as_mut_ptr(),
        ];
        let input_buffer = ClapAudioBuffer {
            data32: input_channels.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let mut output_buffer = ClapAudioBuffer {
            data32: output_channels.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let input_events = ClapInputEvents {
            ctx: ptr::null_mut(),
            size: Some(input_events_size),
            get: Some(input_events_get),
        };
        let output_events = ClapOutputEvents {
            ctx: ptr::null_mut(),
            try_push: Some(output_events_push),
        };
        let process = ClapProcess {
            steady_time: self.steady_time,
            frames_count: u32::try_from(frames)
                .map_err(|_| HostError::Protocol("frame count exceeds u32".to_owned()))?,
            transport: ptr::null(),
            audio_inputs: &input_buffer,
            audio_outputs: &mut output_buffer,
            audio_inputs_count: 1,
            audio_outputs_count: 1,
            in_events: &input_events,
            out_events: &output_events,
        };
        let process_fn = unsafe { (*self.plugin).process }
            .ok_or_else(|| HostError::Load("CLAP plugin has no process function".to_owned()))?;
        let status = unsafe { process_fn(self.plugin, &process) };
        if !(CLAP_PROCESS_ERROR + 1..=CLAP_PROCESS_SLEEP).contains(&status) {
            return Err(HostError::Load(format!(
                "CLAP process returned invalid status {status}"
            )));
        }
        left.copy_from_slice(&self.output_left[..frames]);
        right.copy_from_slice(&self.output_right[..frames]);
        self.steady_time = self
            .steady_time
            .saturating_add(i64::try_from(frames).unwrap_or(i64::MAX));
        Ok(())
    }

    fn reset(&mut self) {
        self.steady_time = 0;
        if let Some(reset) = unsafe { (*self.plugin).reset } {
            unsafe { reset(self.plugin) };
        }
    }
}

fn destroy_plugin(plugin: &ClapPlugin, pointer: *const ClapPlugin) {
    if let Some(destroy) = plugin.destroy {
        unsafe { destroy(pointer) };
    }
}

impl Drop for ClapInstance {
    fn drop(&mut self) {
        if self.plugin.is_null() || self.entry.is_null() {
            return;
        }
        unsafe {
            let plugin = &*self.plugin;
            if self.processing {
                if let Some(stop) = plugin.stop_processing {
                    stop(self.plugin);
                }
                self.processing = false;
            }
            if self.active {
                if let Some(deactivate) = plugin.deactivate {
                    deactivate(self.plugin);
                }
                self.active = false;
            }
            if let Some(destroy) = plugin.destroy {
                destroy(self.plugin);
            }
            if let Some(deinit) = (*self.entry).deinit {
                deinit();
            }
        }
    }
}

fn find_descriptor(
    factory: *const ClapPluginFactory,
    plugin_id: &str,
) -> Result<*const ClapPluginDescriptor, HostError> {
    let get_plugin_count = unsafe { (*factory).get_plugin_count }
        .ok_or_else(|| HostError::Load("CLAP factory has no count function".to_owned()))?;
    let get_plugin_descriptor = unsafe { (*factory).get_plugin_descriptor }
        .ok_or_else(|| HostError::Load("CLAP factory has no descriptor function".to_owned()))?;
    let count = unsafe { get_plugin_count(factory) };
    for index in 0..count {
        let descriptor = unsafe { get_plugin_descriptor(factory, index) };
        if descriptor.is_null() || unsafe { (*descriptor).id.is_null() } {
            continue;
        }
        let id = unsafe { CStr::from_ptr((*descriptor).id) }.to_string_lossy();
        if id == plugin_id {
            return Ok(descriptor);
        }
    }
    Err(HostError::Load(format!(
        "CLAP binary does not contain plugin id {plugin_id:?}"
    )))
}

fn host_descriptor() -> ClapHost {
    ClapHost {
        clap_version: ClapVersion {
            major: 1,
            minor: 2,
            revision: 10,
        },
        host_data: ptr::null_mut(),
        name: HOST_NAME.as_ptr().cast(),
        vendor: HOST_VENDOR.as_ptr().cast(),
        url: HOST_URL.as_ptr().cast(),
        version: HOST_VERSION.as_ptr().cast(),
        get_extension: Some(host_get_extension),
        request_restart: Some(host_request),
        request_process: Some(host_request),
        request_callback: Some(host_request),
    }
}
