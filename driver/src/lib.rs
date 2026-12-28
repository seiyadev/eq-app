//! Driver de audio virtual: macOS le entrega el audio y la app lo lee.

mod device;
mod ffi;
mod properties;
mod ring;

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering};

use objc2_core_audio::*;
use objc2_core_foundation::{CFUUID, CFUUIDBytes};

use device::{DEVICE, SAMPLE_RATES};
use ffi::*;
use properties::{Change, DEVICE_ID, INPUT_STREAM, OUTPUT_STREAM, PLUGIN, VOLUME};
use ring::CHANNELS;

const OK: OSStatus = 0;
const E_NOINTERFACE: i32 = 0x80000004u32 as i32;

const fn uuid(b: [u8; 16]) -> CFUUIDBytes {
    // Mismo tamaño y representación en C
    unsafe { std::mem::transmute(b) }
}
const PLUGIN_TYPE: CFUUIDBytes = uuid([
    0x44, 0x3A, 0xBA, 0xB8, 0xE7, 0xB3, 0x49, 0x1A, 0xB9, 0x85, 0xBE, 0xB9, 0x18, 0x70, 0x30, 0xDB,
]);
const DRIVER_INTERFACE: CFUUIDBytes = uuid([
    0xEE, 0xA5, 0x77, 0x3D, 0xCC, 0x43, 0x49, 0xF1, 0x8E, 0x00, 0x8F, 0x96, 0xE7, 0xD2, 0x3B, 0x17,
]);
const IUNKNOWN: CFUUIDBytes = uuid([0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

static HOST: AtomicPtr<HostInterface> = AtomicPtr::new(null_mut());

static INTERFACE: DriverInterface = DriverInterface {
    _reserved: null_mut(),
    QueryInterface: query_interface,
    AddRef: add_ref,
    Release: release,
    Initialize: initialize,
    CreateDevice: create_device,
    DestroyDevice: destroy_device,
    AddDeviceClient: device_client,
    RemoveDeviceClient: device_client,
    PerformDeviceConfigurationChange: perform_change,
    AbortDeviceConfigurationChange: abort_change,
    HasProperty: has_property,
    IsPropertySettable: is_property_settable,
    GetPropertyDataSize: get_property_data_size,
    GetPropertyData: get_property_data,
    SetPropertyData: set_property_data,
    StartIO: start_io,
    StopIO: stop_io,
    GetZeroTimeStamp: get_zero_timestamp,
    WillDoIOOperation: will_do_io,
    BeginIOOperation: io_boundary,
    DoIOOperation: do_io,
    EndIOOperation: io_boundary,
};

// El host recibe un puntero a este puntero (estilo COM)
struct DriverHandle(*const DriverInterface);
unsafe impl Sync for DriverHandle {}
static DRIVER: DriverHandle = DriverHandle(&INTERFACE);

fn driver_ref() -> *mut c_void {
    (&raw const DRIVER.0).cast_mut().cast()
}

/// Punto de entrada declarado en `CFPlugInFactories` del Info.plist.
///
/// # Safety
/// La llama CFPlugIn con un UUID válido.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eq_app_driver_create(
    _allocator: *const c_void,
    requested_type: *const CFUUID,
) -> *mut c_void {
    match unsafe { requested_type.as_ref() } {
        Some(uuid) if uuid.uuid_bytes() == PLUGIN_TYPE => driver_ref(),
        _ => null_mut(),
    }
}

unsafe extern "C" fn query_interface(
    _driver: *mut c_void,
    interface: CFUUIDBytes,
    out: *mut *mut c_void,
) -> i32 {
    let known = interface == DRIVER_INTERFACE || interface == IUNKNOWN;
    unsafe { *out = if known { driver_ref() } else { null_mut() } };
    if known { OK } else { E_NOINTERFACE }
}

// El driver es estático: vive tanto como el proceso
unsafe extern "C" fn add_ref(_driver: *mut c_void) -> u32 {
    1
}

unsafe extern "C" fn release(_driver: *mut c_void) -> u32 {
    1
}

unsafe extern "C" fn initialize(_driver: DriverRef, host: HostRef) -> OSStatus {
    HOST.store(host.cast_mut(), Ordering::Release);
    OK
}

unsafe extern "C" fn create_device(
    _driver: DriverRef,
    _description: *const c_void,
    _client: *const AudioServerPlugInClientInfo,
    _out: *mut AudioObjectID,
) -> OSStatus {
    kAudioHardwareUnsupportedOperationError
}

unsafe extern "C" fn destroy_device(_driver: DriverRef, _device: AudioObjectID) -> OSStatus {
    kAudioHardwareUnsupportedOperationError
}

unsafe extern "C" fn device_client(
    _driver: DriverRef,
    device: AudioObjectID,
    _client: *const AudioServerPlugInClientInfo,
) -> OSStatus {
    check_device(device)
}

/// `action` lleva la frecuencia de muestreo en Hz.
unsafe extern "C" fn perform_change(
    _driver: DriverRef,
    device: AudioObjectID,
    action: u64,
    _info: *mut c_void,
) -> OSStatus {
    let rate = action as f64;
    if device != DEVICE_ID || !SAMPLE_RATES.contains(&rate) {
        return kAudioHardwareBadDeviceError;
    }
    DEVICE.set_sample_rate(rate);
    OK
}

unsafe extern "C" fn abort_change(
    _driver: DriverRef,
    device: AudioObjectID,
    _action: u64,
    _info: *mut c_void,
) -> OSStatus {
    check_device(device)
}

unsafe extern "C" fn has_property(
    _driver: DriverRef,
    object: AudioObjectID,
    _pid: i32,
    address: *const AudioObjectPropertyAddress,
) -> Boolean {
    properties::get(object, unsafe { &*address }).is_some() as Boolean
}

unsafe extern "C" fn is_property_settable(
    _driver: DriverRef,
    object: AudioObjectID,
    _pid: i32,
    address: *const AudioObjectPropertyAddress,
    out: *mut Boolean,
) -> OSStatus {
    let address = unsafe { &*address };
    if properties::get(object, address).is_none() {
        return kAudioHardwareUnknownPropertyError;
    }
    unsafe { *out = properties::is_settable(object, address.mSelector) as Boolean };
    OK
}

unsafe extern "C" fn get_property_data_size(
    _driver: DriverRef,
    object: AudioObjectID,
    _pid: i32,
    address: *const AudioObjectPropertyAddress,
    _qualifier_size: u32,
    _qualifier: *const c_void,
    out_size: *mut u32,
) -> OSStatus {
    match properties::get(object, unsafe { &*address }) {
        Some(value) => {
            unsafe { *out_size = value.size() as u32 };
            OK
        }
        None => kAudioHardwareUnknownPropertyError,
    }
}

unsafe extern "C" fn get_property_data(
    _driver: DriverRef,
    object: AudioObjectID,
    _pid: i32,
    address: *const AudioObjectPropertyAddress,
    qualifier_size: u32,
    qualifier: *const c_void,
    size: u32,
    out_size: *mut u32,
    out: *mut c_void,
) -> OSStatus {
    let address = unsafe { &*address };
    let Some(value) = properties::get(object, address) else {
        return kAudioHardwareUnknownPropertyError;
    };
    // La conversión lee su entrada del mismo buffer donde escribe
    let level = (object == VOLUME && size as usize >= size_of::<f32>())
        .then(|| {
            properties::convert_level(address.mSelector, unsafe {
                out.cast::<f32>().read_unaligned()
            })
        })
        .flatten();
    let Some(written) = (unsafe { value.copy_to(out, size as usize) }) else {
        return kAudioHardwareBadPropertySizeError;
    };
    unsafe {
        if let Some(level) = level {
            out.cast::<f32>().write_unaligned(level);
        }
        if object == PLUGIN && address.mSelector == kAudioPlugInPropertyTranslateUIDToDevice {
            out.cast::<AudioObjectID>()
                .write_unaligned(properties::translate_uid(qualifier, qualifier_size));
        }
        *out_size = written as u32;
    }
    OK
}

unsafe extern "C" fn set_property_data(
    _driver: DriverRef,
    object: AudioObjectID,
    _pid: i32,
    address: *const AudioObjectPropertyAddress,
    _qualifier_size: u32,
    _qualifier: *const c_void,
    size: u32,
    data: *const c_void,
) -> OSStatus {
    let selector = unsafe { (*address).mSelector };
    match unsafe { properties::set(object, selector, data, size as usize) } {
        Ok(Change::SampleRate(rate)) => {
            if rate != DEVICE.sample_rate() {
                // El host no admite esta petición desde dentro de su propia llamada
                std::thread::spawn(move || {
                    let host = HOST.load(Ordering::Acquire).cast_const();
                    if let Some(interface) = unsafe { host.as_ref() } {
                        unsafe {
                            (interface.RequestDeviceConfigurationChange)(
                                host,
                                DEVICE_ID,
                                rate as u64,
                                null_mut(),
                            )
                        };
                    }
                });
            }
            OK
        }
        Ok(Change::Applied(selectors)) => {
            let addresses: Vec<_> = selectors
                .iter()
                .map(|&selector| AudioObjectPropertyAddress {
                    mSelector: selector,
                    mScope: kAudioObjectPropertyScopeGlobal,
                    mElement: kAudioObjectPropertyElementMain,
                })
                .collect();
            let host = HOST.load(Ordering::Acquire).cast_const();
            if let Some(interface) = unsafe { host.as_ref() } {
                unsafe {
                    (interface.PropertiesChanged)(
                        host,
                        object,
                        addresses.len() as u32,
                        addresses.as_ptr(),
                    )
                };
            }
            OK
        }
        Err(status) => status,
    }
}

unsafe extern "C" fn start_io(_driver: DriverRef, device: AudioObjectID, _client: u32) -> OSStatus {
    if device == DEVICE_ID {
        DEVICE.start();
    }
    check_device(device)
}

unsafe extern "C" fn stop_io(_driver: DriverRef, device: AudioObjectID, _client: u32) -> OSStatus {
    if device == DEVICE_ID {
        DEVICE.stop();
    }
    check_device(device)
}

unsafe extern "C" fn get_zero_timestamp(
    _driver: DriverRef,
    device: AudioObjectID,
    _client: u32,
    out_sample: *mut f64,
    out_host: *mut u64,
    out_seed: *mut u64,
) -> OSStatus {
    let (sample, host, seed) = DEVICE.zero_timestamp();
    unsafe {
        *out_sample = sample;
        *out_host = host;
        *out_seed = seed;
    }
    check_device(device)
}

unsafe extern "C" fn will_do_io(
    _driver: DriverRef,
    device: AudioObjectID,
    _client: u32,
    operation: u32,
    will_do: *mut Boolean,
    in_place: *mut Boolean,
) -> OSStatus {
    unsafe {
        *will_do = (operation == AudioServerPlugInIOOperation::ReadInput.0
            || operation == AudioServerPlugInIOOperation::WriteMix.0) as Boolean;
        *in_place = 1;
    }
    check_device(device)
}

unsafe extern "C" fn io_boundary(
    _driver: DriverRef,
    device: AudioObjectID,
    _client: u32,
    _operation: u32,
    _frames: u32,
    _cycle: *const IOCycleInfo,
) -> OSStatus {
    check_device(device)
}

unsafe extern "C" fn do_io(
    _driver: DriverRef,
    device: AudioObjectID,
    stream: AudioObjectID,
    _client: u32,
    operation: u32,
    frames: u32,
    cycle: *const IOCycleInfo,
    buffer: *mut c_void,
    _secondary: *mut c_void,
) -> OSStatus {
    if buffer.is_null() {
        return check_device(device);
    }
    let cycle = unsafe { &*cycle };
    let samples =
        unsafe { std::slice::from_raw_parts_mut(buffer.cast::<f32>(), frames as usize * CHANNELS) };
    match (stream, AudioServerPlugInIOOperation(operation)) {
        (INPUT_STREAM, AudioServerPlugInIOOperation::ReadInput) => {
            DEVICE.read(cycle.mInputTime.mSampleTime as i64, samples);
        }
        (OUTPUT_STREAM, AudioServerPlugInIOOperation::WriteMix) => {
            DEVICE.write(cycle.mOutputTime.mSampleTime as i64, samples);
        }
        _ => {}
    }
    check_device(device)
}

fn check_device(device: AudioObjectID) -> OSStatus {
    if device == DEVICE_ID {
        OK
    } else {
        kAudioHardwareBadDeviceError
    }
}
