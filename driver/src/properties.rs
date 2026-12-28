//! Propiedades con las que macOS descubre y controla la salida virtual.

use std::ffi::c_void;
use std::sync::atomic::Ordering::Relaxed;

use objc2_core_audio::*;
use objc2_core_audio_types::*;
use objc2_core_foundation::{CFRetained, CFString};

use crate::device::{DEVICE, MIN_DB, SAMPLE_RATES, db_to_scalar, scalar_to_db};
use crate::ring::{CHANNELS, FRAMES};

pub const PLUGIN: AudioObjectID = kAudioObjectPlugInObject;
pub const DEVICE_ID: AudioObjectID = 2;
pub const INPUT_STREAM: AudioObjectID = 3;
pub const OUTPUT_STREAM: AudioObjectID = 4;
pub const VOLUME: AudioObjectID = 5;
pub const MUTE: AudioObjectID = 6;

pub const DEVICE_UID: &str = "dev.seiyadev.eq-app.device";
const NAME: &str = "eq-app";
const MANUFACTURER: &str = "seiyadev";

pub enum Value {
    Scalar(Vec<u8>),
    // Una lista puede entregarse incompleta si el cliente pide menos elementos
    List { bytes: Vec<u8>, item_size: usize },
    Text(&'static str),
}

impl Value {
    pub fn size(&self) -> usize {
        match self {
            Value::Scalar(bytes) | Value::List { bytes, .. } => bytes.len(),
            Value::Text(_) => size_of::<*const CFString>(),
        }
    }

    /// Copia el valor en `out` y devuelve los bytes escritos.
    ///
    /// # Safety
    /// `out` debe admitir `capacity` bytes.
    pub unsafe fn copy_to(self, out: *mut c_void, capacity: usize) -> Option<usize> {
        let (bytes, count) = match self {
            Value::Scalar(bytes) => {
                let count = bytes.len();
                (bytes, count)
            }
            Value::List { bytes, item_size } => {
                let count = bytes.len().min(capacity / item_size * item_size);
                (bytes, count)
            }
            Value::Text(text) => {
                if capacity < size_of::<*const CFString>() {
                    return None;
                }
                // El cliente se queda con la referencia y la libera
                let string = CFRetained::into_raw(CFString::from_static_str(text));
                unsafe {
                    out.cast::<*const CFString>()
                        .write_unaligned(string.as_ptr())
                };
                return Some(size_of::<*const CFString>());
            }
        };
        if count > capacity {
            return None;
        }
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), count) };
        Some(count)
    }
}

fn bytes_of<T: Copy>(items: &[T]) -> Vec<u8> {
    // Solo se usa con structs C sin relleno
    unsafe { std::slice::from_raw_parts(items.as_ptr().cast(), size_of_val(items)) }.to_vec()
}

fn scalar<T: Copy>(value: T) -> Option<Value> {
    Some(Value::Scalar(bytes_of(&[value])))
}

fn list<T: Copy>(items: &[T]) -> Option<Value> {
    Some(Value::List {
        bytes: bytes_of(items),
        item_size: size_of::<T>(),
    })
}

fn text(value: &'static str) -> Option<Value> {
    Some(Value::Text(value))
}

pub fn get(object: AudioObjectID, address: &AudioObjectPropertyAddress) -> Option<Value> {
    match object {
        PLUGIN => plugin(address),
        DEVICE_ID => device(address),
        INPUT_STREAM | OUTPUT_STREAM => stream(object, address),
        VOLUME => volume(address),
        MUTE => mute(address),
        _ => None,
    }
}

#[allow(non_upper_case_globals)]
fn plugin(address: &AudioObjectPropertyAddress) -> Option<Value> {
    match address.mSelector {
        kAudioObjectPropertyBaseClass => scalar(kAudioObjectClassID),
        kAudioObjectPropertyClass => scalar(kAudioPlugInClassID),
        kAudioObjectPropertyOwner => scalar(kAudioObjectUnknown),
        kAudioObjectPropertyManufacturer => text(MANUFACTURER),
        kAudioObjectPropertyOwnedObjects | kAudioPlugInPropertyDeviceList => list(&[DEVICE_ID]),
        // El identificador real depende del UID recibido; ver `translate_uid`
        kAudioPlugInPropertyTranslateUIDToDevice => scalar(kAudioObjectUnknown),
        kAudioPlugInPropertyResourceBundle => text(""),
        _ => None,
    }
}

/// # Safety
/// `qualifier` debe apuntar a un `CFStringRef` válido o ser nulo.
pub unsafe fn translate_uid(qualifier: *const c_void, size: u32) -> AudioObjectID {
    if qualifier.is_null() || size as usize != size_of::<*const CFString>() {
        return kAudioObjectUnknown;
    }
    let uid = unsafe {
        qualifier
            .cast::<*const CFString>()
            .read_unaligned()
            .as_ref()
    };
    match uid {
        Some(uid) if uid.to_string() == DEVICE_UID => DEVICE_ID,
        _ => kAudioObjectUnknown,
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ChannelDescription {
    label: u32,
    flags: u32,
    coordinates: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct StereoLayout {
    tag: u32,
    bitmap: u32,
    count: u32,
    channels: [ChannelDescription; CHANNELS],
}

#[allow(non_upper_case_globals)]
fn device(address: &AudioObjectPropertyAddress) -> Option<Value> {
    let input = address.mScope == kAudioObjectPropertyScopeInput;
    let output = address.mScope == kAudioObjectPropertyScopeOutput;
    match address.mSelector {
        kAudioObjectPropertyBaseClass => scalar(kAudioObjectClassID),
        kAudioObjectPropertyClass => scalar(kAudioDeviceClassID),
        kAudioObjectPropertyOwner => scalar(PLUGIN),
        kAudioObjectPropertyName => text(NAME),
        kAudioObjectPropertyManufacturer => text(MANUFACTURER),
        kAudioDevicePropertyDeviceUID => text(DEVICE_UID),
        kAudioDevicePropertyModelUID => text("dev.seiyadev.eq-app.model"),
        kAudioDevicePropertyTransportType => scalar(kAudioDeviceTransportTypeVirtual),
        kAudioDevicePropertyRelatedDevices => list(&[DEVICE_ID]),
        kAudioDevicePropertyClockDomain => scalar(0u32),
        kAudioDevicePropertyDeviceIsAlive => scalar(1u32),
        kAudioDevicePropertyDeviceIsRunning => scalar(DEVICE.is_running() as u32),
        kAudioDevicePropertyIsHidden => scalar(0u32),
        kAudioDevicePropertyWantsControlsRestored => scalar(1u32),
        kAudioDevicePropertyZeroTimeStampPeriod => scalar(FRAMES as u32),
        kAudioDevicePropertyNominalSampleRate => scalar(DEVICE.sample_rate()),
        kAudioDevicePropertyAvailableNominalSampleRates => {
            list(&SAMPLE_RATES.map(|rate| AudioValueRange {
                mMinimum: rate,
                mMaximum: rate,
            }))
        }
        // Como entrada no se ofrece: solo la lee la app
        kAudioDevicePropertyDeviceCanBeDefaultDevice
        | kAudioDevicePropertyDeviceCanBeDefaultSystemDevice
            if input || output =>
        {
            scalar(output as u32)
        }
        kAudioDevicePropertyLatency | kAudioDevicePropertySafetyOffset if input || output => {
            scalar(0u32)
        }
        kAudioDevicePropertyPreferredChannelsForStereo if input || output => scalar([1u32, 2]),
        kAudioDevicePropertyPreferredChannelLayout if input || output => {
            let channel = |label| ChannelDescription {
                label,
                flags: 0,
                coordinates: [0.0; 3],
            };
            scalar(StereoLayout {
                tag: kAudioChannelLayoutTag_UseChannelDescriptions,
                bitmap: 0,
                count: CHANNELS as u32,
                channels: [
                    channel(kAudioChannelLabel_Left),
                    channel(kAudioChannelLabel_Right),
                ],
            })
        }
        kAudioDevicePropertyStreams if input => list(&[INPUT_STREAM]),
        kAudioDevicePropertyStreams if output => list(&[OUTPUT_STREAM]),
        kAudioDevicePropertyStreams => list(&[INPUT_STREAM, OUTPUT_STREAM]),
        kAudioObjectPropertyControlList => list(&[VOLUME, MUTE]),
        kAudioObjectPropertyOwnedObjects if input => list(&[INPUT_STREAM]),
        kAudioObjectPropertyOwnedObjects if output => list(&[OUTPUT_STREAM, VOLUME, MUTE]),
        kAudioObjectPropertyOwnedObjects => list(&[INPUT_STREAM, OUTPUT_STREAM, VOLUME, MUTE]),
        _ => None,
    }
}

fn format(rate: f64) -> AudioStreamBasicDescription {
    let bytes_per_frame = (CHANNELS * size_of::<f32>()) as u32;
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: bytes_per_frame,
        mFramesPerPacket: 1,
        mBytesPerFrame: bytes_per_frame,
        mChannelsPerFrame: CHANNELS as u32,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

#[allow(non_upper_case_globals)]
fn stream(object: AudioObjectID, address: &AudioObjectPropertyAddress) -> Option<Value> {
    match address.mSelector {
        kAudioObjectPropertyBaseClass => scalar(kAudioObjectClassID),
        kAudioObjectPropertyClass => scalar(kAudioStreamClassID),
        kAudioObjectPropertyOwner => scalar(DEVICE_ID),
        kAudioObjectPropertyOwnedObjects => list::<AudioObjectID>(&[]),
        kAudioStreamPropertyIsActive => scalar(1u32),
        // 1 es entrada, 0 es salida
        kAudioStreamPropertyDirection => scalar((object == INPUT_STREAM) as u32),
        kAudioStreamPropertyTerminalType => scalar(kAudioStreamTerminalTypeLine),
        kAudioStreamPropertyStartingChannel => scalar(1u32),
        kAudioStreamPropertyLatency => scalar(0u32),
        kAudioStreamPropertyVirtualFormat | kAudioStreamPropertyPhysicalFormat => {
            scalar(format(DEVICE.sample_rate()))
        }
        kAudioStreamPropertyAvailableVirtualFormats
        | kAudioStreamPropertyAvailablePhysicalFormats => {
            list(&SAMPLE_RATES.map(|rate| AudioStreamRangedDescription {
                mFormat: format(rate),
                mSampleRateRange: AudioValueRange {
                    mMinimum: rate,
                    mMaximum: rate,
                },
            }))
        }
        _ => None,
    }
}

#[allow(non_upper_case_globals)]
fn volume(address: &AudioObjectPropertyAddress) -> Option<Value> {
    match address.mSelector {
        kAudioObjectPropertyBaseClass => scalar(kAudioLevelControlClassID),
        kAudioObjectPropertyClass => scalar(kAudioVolumeControlClassID),
        kAudioLevelControlPropertyScalarValue => scalar(DEVICE.volume()),
        kAudioLevelControlPropertyDecibelValue => scalar(scalar_to_db(DEVICE.volume())),
        kAudioLevelControlPropertyDecibelRange => scalar(AudioValueRange {
            mMinimum: MIN_DB as f64,
            mMaximum: 0.0,
        }),
        // El valor de entrada llega en el buffer de salida; ver `convert_level`
        kAudioLevelControlPropertyConvertScalarToDecibels
        | kAudioLevelControlPropertyConvertDecibelsToScalar => scalar(0f32),
        _ => control(address),
    }
}

#[allow(non_upper_case_globals)]
pub fn convert_level(selector: AudioObjectPropertySelector, value: f32) -> Option<f32> {
    match selector {
        kAudioLevelControlPropertyConvertScalarToDecibels => Some(scalar_to_db(value)),
        kAudioLevelControlPropertyConvertDecibelsToScalar => Some(db_to_scalar(value)),
        _ => None,
    }
}

#[allow(non_upper_case_globals)]
fn mute(address: &AudioObjectPropertyAddress) -> Option<Value> {
    match address.mSelector {
        kAudioObjectPropertyBaseClass => scalar(kAudioBooleanControlClassID),
        kAudioObjectPropertyClass => scalar(kAudioMuteControlClassID),
        kAudioBooleanControlPropertyValue => scalar(DEVICE.muted.load(Relaxed) as u32),
        _ => control(address),
    }
}

#[allow(non_upper_case_globals)]
fn control(address: &AudioObjectPropertyAddress) -> Option<Value> {
    match address.mSelector {
        kAudioObjectPropertyOwner => scalar(DEVICE_ID),
        kAudioObjectPropertyOwnedObjects => list::<AudioObjectID>(&[]),
        kAudioControlPropertyScope => scalar(kAudioObjectPropertyScopeOutput),
        kAudioControlPropertyElement => scalar(kAudioObjectPropertyElementMain),
        _ => None,
    }
}

pub enum Change {
    /// El host debe detener el audio antes de aplicarlo.
    SampleRate(f64),
    /// Ya aplicado; propiedades que hay que notificar.
    Applied(&'static [AudioObjectPropertySelector]),
}

#[allow(non_upper_case_globals)]
pub fn is_settable(object: AudioObjectID, selector: AudioObjectPropertySelector) -> bool {
    matches!(
        (object, selector),
        (DEVICE_ID, kAudioDevicePropertyNominalSampleRate)
            | (
                INPUT_STREAM | OUTPUT_STREAM,
                kAudioStreamPropertyVirtualFormat | kAudioStreamPropertyPhysicalFormat
            )
            | (
                VOLUME,
                kAudioLevelControlPropertyScalarValue | kAudioLevelControlPropertyDecibelValue
            )
            | (MUTE, kAudioBooleanControlPropertyValue)
    )
}

/// # Safety
/// `data` debe apuntar a `size` bytes legibles.
#[allow(non_upper_case_globals)]
pub unsafe fn set(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    data: *const c_void,
    size: usize,
) -> Result<Change, i32> {
    if !is_settable(object, selector) {
        return Err(kAudioHardwareUnknownPropertyError);
    }
    unsafe fn load<T: Copy>(data: *const c_void, size: usize) -> Result<T, i32> {
        if data.is_null() || size != size_of::<T>() {
            return Err(kAudioHardwareBadPropertySizeError);
        }
        Ok(unsafe { data.cast::<T>().read_unaligned() })
    }
    const VOLUME_CHANGED: Change = Change::Applied(&[
        kAudioLevelControlPropertyScalarValue,
        kAudioLevelControlPropertyDecibelValue,
    ]);
    unsafe {
        match (object, selector) {
            (DEVICE_ID, _) => supported_rate(load(data, size)?),
            (INPUT_STREAM | OUTPUT_STREAM, _) => {
                let requested: AudioStreamBasicDescription = load(data, size)?;
                if requested != format(requested.mSampleRate) {
                    return Err(kAudioDeviceUnsupportedFormatError);
                }
                supported_rate(requested.mSampleRate)
            }
            (VOLUME, kAudioLevelControlPropertyScalarValue) => {
                DEVICE.set_volume(load(data, size)?);
                Ok(VOLUME_CHANGED)
            }
            (VOLUME, _) => {
                DEVICE.set_volume(db_to_scalar(load(data, size)?));
                Ok(VOLUME_CHANGED)
            }
            _ => {
                DEVICE.muted.store(load::<u32>(data, size)? != 0, Relaxed);
                Ok(Change::Applied(&[kAudioBooleanControlPropertyValue]))
            }
        }
    }
}

fn supported_rate(rate: f64) -> Result<Change, i32> {
    if SAMPLE_RATES.contains(&rate) {
        Ok(Change::SampleRate(rate))
    } else {
        Err(kAudioDeviceUnsupportedFormatError)
    }
}
