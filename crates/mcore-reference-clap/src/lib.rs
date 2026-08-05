//! Minimal deterministic stereo gain CLAP used by MCORE's host integration test.

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_void};
use std::ptr;

const ID: &[u8] = b"org.mcore.reference-gain\0";
const NAME: &[u8] = b"MCORE Reference Gain\0";
const FACTORY_ID: &[u8] = b"clap.plugin-factory\0";
const PROCESS_CONTINUE: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClapVersion {
    major: u32,
    minor: u32,
    revision: u32,
}

#[repr(C)]
pub struct ClapPluginEntry {
    clap_version: ClapVersion,
    init: Option<unsafe extern "C" fn(plugin_path: *const c_char) -> bool>,
    deinit: Option<unsafe extern "C" fn()>,
    get_factory: Option<unsafe extern "C" fn(factory_id: *const c_char) -> *const c_void>,
}

unsafe impl Sync for ClapPluginEntry {}

#[repr(C)]
pub struct ClapPluginDescriptor {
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

unsafe impl Sync for ClapPluginDescriptor {}

#[repr(C)]
pub struct ClapHost {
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
pub struct ClapPluginFactory {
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

unsafe impl Sync for ClapPluginFactory {}

#[repr(C)]
pub struct ClapPlugin {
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
pub struct ClapAudioBuffer {
    data32: *mut *mut f32,
    data64: *mut *mut f64,
    channel_count: u32,
    latency: u32,
    constant_mask: u64,
}

#[repr(C)]
pub struct ClapProcess {
    steady_time: i64,
    frames_count: u32,
    transport: *const c_void,
    audio_inputs: *const ClapAudioBuffer,
    audio_outputs: *mut ClapAudioBuffer,
    audio_inputs_count: u32,
    audio_outputs_count: u32,
    in_events: *const c_void,
    out_events: *const c_void,
}

struct State {
    gain: f32,
}

#[repr(transparent)]
struct FeatureList([*const c_char; 1]);

unsafe impl Sync for FeatureList {}

static FEATURES: FeatureList = FeatureList([ptr::null()]);

static DESCRIPTOR: ClapPluginDescriptor = ClapPluginDescriptor {
    clap_version: ClapVersion {
        major: 1,
        minor: 2,
        revision: 10,
    },
    id: ID.as_ptr().cast(),
    name: NAME.as_ptr().cast(),
    vendor: ptr::null(),
    url: ptr::null(),
    manual_url: ptr::null(),
    support_url: ptr::null(),
    version: ptr::null(),
    description: ptr::null(),
    features: FEATURES.0.as_ptr(),
};

static FACTORY: ClapPluginFactory = ClapPluginFactory {
    get_plugin_count: Some(factory_count),
    get_plugin_descriptor: Some(factory_descriptor),
    create_plugin: Some(factory_create),
};

#[unsafe(no_mangle)]
pub static clap_entry: ClapPluginEntry = ClapPluginEntry {
    clap_version: ClapVersion {
        major: 1,
        minor: 2,
        revision: 10,
    },
    init: Some(entry_init),
    deinit: Some(entry_deinit),
    get_factory: Some(entry_get_factory),
};

unsafe extern "C" fn entry_init(_plugin_path: *const c_char) -> bool {
    true
}

unsafe extern "C" fn entry_deinit() {}

unsafe extern "C" fn entry_get_factory(factory_id: *const c_char) -> *const c_void {
    if factory_id.is_null() {
        return ptr::null();
    }
    let requested = unsafe { CStr::from_ptr(factory_id) }.to_bytes_with_nul();
    if requested == FACTORY_ID {
        (&raw const FACTORY).cast()
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn factory_count(_factory: *const ClapPluginFactory) -> u32 {
    1
}

unsafe extern "C" fn factory_descriptor(
    _factory: *const ClapPluginFactory,
    index: u32,
) -> *const ClapPluginDescriptor {
    if index == 0 {
        &raw const DESCRIPTOR
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn factory_create(
    _factory: *const ClapPluginFactory,
    _host: *const ClapHost,
    plugin_id: *const c_char,
) -> *const ClapPlugin {
    if plugin_id.is_null() || unsafe { CStr::from_ptr(plugin_id) }.to_bytes_with_nul() != ID {
        return ptr::null();
    }
    let state = Box::new(State { gain: 0.5 });
    let plugin = Box::new(ClapPlugin {
        desc: &raw const DESCRIPTOR,
        plugin_data: Box::into_raw(state).cast(),
        init: Some(plugin_init),
        destroy: Some(plugin_destroy),
        activate: Some(plugin_activate),
        deactivate: Some(plugin_deactivate),
        start_processing: Some(plugin_start),
        stop_processing: Some(plugin_stop),
        reset: Some(plugin_reset),
        process: Some(plugin_process),
        get_extension: Some(plugin_get_extension),
        on_main_thread: Some(plugin_on_main_thread),
    });
    Box::into_raw(plugin)
}

unsafe extern "C" fn plugin_init(_plugin: *const ClapPlugin) -> bool {
    true
}

unsafe extern "C" fn plugin_destroy(plugin: *const ClapPlugin) {
    if plugin.is_null() {
        return;
    }
    let plugin = unsafe { Box::from_raw(plugin.cast_mut()) };
    if !plugin.plugin_data.is_null() {
        drop(unsafe { Box::from_raw(plugin.plugin_data.cast::<State>()) });
    }
}

unsafe extern "C" fn plugin_activate(
    _plugin: *const ClapPlugin,
    sample_rate: f64,
    min_frames_count: u32,
    max_frames_count: u32,
) -> bool {
    sample_rate.is_finite()
        && sample_rate > 0.0
        && min_frames_count > 0
        && max_frames_count >= min_frames_count
}

unsafe extern "C" fn plugin_deactivate(_plugin: *const ClapPlugin) {}

unsafe extern "C" fn plugin_start(_plugin: *const ClapPlugin) -> bool {
    true
}

unsafe extern "C" fn plugin_stop(_plugin: *const ClapPlugin) {}

unsafe extern "C" fn plugin_reset(_plugin: *const ClapPlugin) {}

unsafe extern "C" fn plugin_get_extension(
    _plugin: *const ClapPlugin,
    _id: *const c_char,
) -> *const c_void {
    ptr::null()
}

unsafe extern "C" fn plugin_on_main_thread(_plugin: *const ClapPlugin) {}

unsafe extern "C" fn plugin_process(plugin: *const ClapPlugin, process: *const ClapProcess) -> i32 {
    if plugin.is_null() || process.is_null() {
        return 0;
    }
    let plugin = unsafe { &*plugin };
    let process = unsafe { &*process };
    if plugin.plugin_data.is_null()
        || process.audio_inputs_count == 0
        || process.audio_outputs_count == 0
        || process.audio_inputs.is_null()
        || process.audio_outputs.is_null()
    {
        return 0;
    }
    let input = unsafe { &*process.audio_inputs };
    let output = unsafe { &mut *process.audio_outputs };
    if input.channel_count < 2
        || output.channel_count < 2
        || input.data32.is_null()
        || output.data32.is_null()
    {
        return 0;
    }
    let state = unsafe { &*plugin.plugin_data.cast::<State>() };
    let frames = process.frames_count as usize;
    for channel in 0..2usize {
        let input_channel = unsafe { *input.data32.add(channel) };
        let output_channel = unsafe { *output.data32.add(channel) };
        if input_channel.is_null() || output_channel.is_null() {
            return 0;
        }
        for frame in 0..frames {
            unsafe {
                *output_channel.add(frame) = *input_channel.add(frame) * state.gain;
            }
        }
    }
    PROCESS_CONTINUE
}
