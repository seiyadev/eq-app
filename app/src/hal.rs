//! Envoltura mínima sobre la API cliente de Core Audio.

use std::ffi::c_void;
use std::fmt;
use std::ptr::{NonNull, null, null_mut};
use std::sync::OnceLock;
use std::sync::mpsc::Sender;

use objc2_core_audio::*;
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioTimeStamp};
use objc2_core_foundation::{CFRetained, CFString};

pub type DeviceId = AudioObjectID;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Error(pub i32);

impl fmt::Display for Error {
    // Core Audio codifica sus errores como cuatro letras
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let bytes = self.0.to_be_bytes();
        match std::str::from_utf8(&bytes) {
            Ok(code) if bytes.iter().all(u8::is_ascii_graphic) => write!(f, "Core Audio: {code}"),
            _ => write!(f, "Core Audio: {}", self.0),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub fn check(status: i32) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(Error(status))
    }
}

fn address(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// # Safety
/// `T` debe ser el tipo C exacto de la propiedad.
unsafe fn get<T: Default>(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    qualifier: Option<&CFString>,
) -> Result<T> {
    unsafe { get_at(object, address(selector), qualifier) }
}

/// # Safety
/// `T` debe ser el tipo C exacto de la propiedad.
unsafe fn get_at<T: Default>(
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
    qualifier: Option<&CFString>,
) -> Result<T> {
    let mut value = T::default();
    let mut size = size_of::<T>() as u32;
    let qualifier = qualifier.map(|string| string as *const CFString);
    let (qualifier_size, qualifier_data) = match &qualifier {
        Some(pointer) => (size_of_val(pointer) as u32, (&raw const *pointer).cast()),
        None => (0, null()),
    };
    check(unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            qualifier_size,
            qualifier_data,
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    })?;
    Ok(value)
}

/// # Safety
/// `T` debe ser el tipo C exacto de la propiedad.
unsafe fn set<T>(object: AudioObjectID, selector: u32, value: T) -> Result<()> {
    unsafe { set_at(object, address(selector), value) }
}

/// # Safety
/// `T` debe ser el tipo C exacto de la propiedad.
unsafe fn set_at<T>(
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
    value: T,
) -> Result<()> {
    check(unsafe {
        AudioObjectSetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            size_of::<T>() as u32,
            NonNull::from(&value).cast(),
        )
    })
}

/// # Safety
/// `T` debe ser el tipo C exacto de cada elemento.
unsafe fn get_list<T: Default + Clone>(
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
) -> Result<Vec<T>> {
    let mut size = 0;
    check(unsafe {
        AudioObjectGetPropertyDataSize(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
        )
    })?;
    let mut items = vec![T::default(); size as usize / size_of::<T>()];
    if items.is_empty() {
        return Ok(items);
    }
    check(unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(items.as_mut_slice()).cast(),
        )
    })?;
    // La lista pudo encogerse entre ambas llamadas
    items.truncate(size as usize / size_of::<T>());
    Ok(items)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub id: DeviceId,
    pub uid: String,
    pub name: String,
    pub built_in: bool,
}

/// Dispositivos que pueden reproducir sonido.
pub fn outputs() -> Result<Vec<Output>> {
    let devices: Vec<DeviceId> = unsafe {
        get_list(
            kAudioObjectSystemObject as u32,
            address(kAudioHardwarePropertyDevices),
        )?
    };
    // Un dispositivo puede desaparecer mientras se consulta: se omite
    Ok(devices
        .into_iter()
        .filter_map(|id| output(id).ok().flatten())
        .collect())
}

fn output(id: DeviceId) -> Result<Option<Output>> {
    let streams = AudioObjectPropertyAddress {
        mScope: kAudioObjectPropertyScopeOutput,
        ..address(kAudioDevicePropertyStreams)
    };
    if unsafe { get_list::<AudioObjectID>(id, streams)? }.is_empty() {
        return Ok(None);
    }
    let transport: u32 = unsafe { get(id, kAudioDevicePropertyTransportType, None)? };
    Ok(Some(Output {
        id,
        uid: uid(id)?,
        name: name(id)?,
        built_in: transport == kAudioDeviceTransportTypeBuiltIn,
    }))
}

static CHANGES: OnceLock<Sender<()>> = OnceLock::new();

/// Canal que recibirá un aviso por cada cambio que observe un [`Listener`].
pub fn notify_changes_to(sender: Sender<()>) {
    // Solo hay un receptor durante toda la vida de la app
    let _ = CHANGES.set(sender);
}

/// Observa una propiedad hasta que se suelta.
pub struct Listener {
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
}

impl Listener {
    fn new(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Result<Self> {
        check(unsafe {
            AudioObjectAddPropertyListener(
                object,
                NonNull::from(&address(selector)),
                Some(property_changed),
                null_mut(),
            )
        })?;
        Ok(Self { object, selector })
    }

    pub fn devices() -> Result<Self> {
        Self::new(
            kAudioObjectSystemObject as u32,
            kAudioHardwarePropertyDevices,
        )
    }

    pub fn default_output() -> Result<Self> {
        Self::new(
            kAudioObjectSystemObject as u32,
            kAudioHardwarePropertyDefaultOutputDevice,
        )
    }

    pub fn sample_rate(device: DeviceId) -> Result<Self> {
        Self::new(device, kAudioDevicePropertyNominalSampleRate)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        unsafe {
            AudioObjectRemovePropertyListener(
                self.object,
                NonNull::from(&address(self.selector)),
                Some(property_changed),
                null_mut(),
            )
        };
    }
}

unsafe extern "C-unwind" fn property_changed(
    _object: AudioObjectID,
    _count: u32,
    _addresses: NonNull<AudioObjectPropertyAddress>,
    _data: *mut c_void,
) -> i32 {
    if let Some(sender) = CHANGES.get() {
        let _ = sender.send(());
    }
    0
}

fn volume_address() -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mScope: kAudioObjectPropertyScopeOutput,
        ..address(kAudioDevicePropertyVolumeScalar)
    }
}

pub fn volume(device: DeviceId) -> Result<f32> {
    unsafe { get_at(device, volume_address(), None) }
}

pub fn set_volume(device: DeviceId, volume: f32) -> Result<()> {
    unsafe { set_at(device, volume_address(), volume) }
}

pub fn default_output() -> Result<DeviceId> {
    unsafe {
        get(
            kAudioObjectSystemObject as u32,
            kAudioHardwarePropertyDefaultOutputDevice,
            None,
        )
    }
}

pub fn set_default_output(device: DeviceId) -> Result<()> {
    unsafe {
        set(
            kAudioObjectSystemObject as u32,
            kAudioHardwarePropertyDefaultOutputDevice,
            device,
        )
    }
}

pub fn device_with_uid(uid: &str) -> Result<Option<DeviceId>> {
    let device = unsafe {
        get(
            kAudioObjectSystemObject as u32,
            kAudioHardwarePropertyTranslateUIDToDevice,
            Some(&CFString::from_str(uid)),
        )?
    };
    Ok((device != kAudioObjectUnknown).then_some(device))
}

fn string(object: AudioObjectID, selector: u32) -> Result<String> {
    let pointer = unsafe { get::<usize>(object, selector, None)? } as *mut CFString;
    // Core Audio entrega la cadena ya retenida
    let string = NonNull::new(pointer).ok_or(Error(kAudioHardwareUnspecifiedError))?;
    Ok(unsafe { CFRetained::from_raw(string) }.to_string())
}

pub fn uid(device: DeviceId) -> Result<String> {
    string(device, kAudioDevicePropertyDeviceUID)
}

pub fn name(device: DeviceId) -> Result<String> {
    string(device, kAudioObjectPropertyName)
}

pub fn sample_rate(device: DeviceId) -> Result<f64> {
    unsafe { get(device, kAudioDevicePropertyNominalSampleRate, None) }
}

pub fn set_sample_rate(device: DeviceId, rate: f64) -> Result<()> {
    unsafe { set(device, kAudioDevicePropertyNominalSampleRate, rate) }
}

type Callback = Box<dyn FnMut(&[AudioBuffer], &mut [AudioBuffer]) + Send>;

/// Función que el hilo de audio llama en cada ciclo. Se detiene al soltarla.
pub struct IoProc {
    device: DeviceId,
    id: AudioDeviceIOProcID,
    callback: *mut Callback,
}

impl IoProc {
    pub fn start(
        device: DeviceId,
        callback: impl FnMut(&[AudioBuffer], &mut [AudioBuffer]) + Send + 'static,
    ) -> Result<Self> {
        let callback: *mut Callback = Box::into_raw(Box::new(Box::new(callback)));
        let mut proc = Self {
            device,
            id: None,
            callback,
        };
        // Si algo falla, `drop` libera lo ya creado
        check(unsafe {
            AudioDeviceCreateIOProcID(
                device,
                Some(io_proc),
                callback.cast(),
                NonNull::from(&mut proc.id),
            )
        })?;
        check(unsafe { AudioDeviceStart(device, proc.id) })?;
        Ok(proc)
    }
}

impl Drop for IoProc {
    fn drop(&mut self) {
        unsafe {
            if self.id.is_some() {
                AudioDeviceStop(self.device, self.id);
                AudioDeviceDestroyIOProcID(self.device, self.id);
            }
            drop(Box::from_raw(self.callback));
        }
    }
}

unsafe extern "C-unwind" fn io_proc(
    _device: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _input_time: NonNull<AudioTimeStamp>,
    output: NonNull<AudioBufferList>,
    _output_time: NonNull<AudioTimeStamp>,
    callback: *mut c_void,
) -> i32 {
    unsafe {
        let callback = &mut *callback.cast::<Callback>();
        let input = std::slice::from_raw_parts(
            (&raw const (*input.as_ptr()).mBuffers).cast(),
            (*input.as_ptr()).mNumberBuffers as usize,
        );
        let output = std::slice::from_raw_parts_mut(
            (&raw mut (*output.as_ptr()).mBuffers).cast(),
            (*output.as_ptr()).mNumberBuffers as usize,
        );
        callback(input, output);
    }
    0
}

/// # Safety
/// El buffer debe contener muestras `f32`, el formato que usa la HAL.
pub unsafe fn samples(buffer: &AudioBuffer) -> &[f32] {
    if buffer.mData.is_null() {
        return &[];
    }
    unsafe {
        std::slice::from_raw_parts(
            buffer.mData.cast_const().cast(),
            buffer.mDataByteSize as usize / size_of::<f32>(),
        )
    }
}

/// # Safety
/// Igual que [`samples`].
pub unsafe fn samples_mut(buffer: &mut AudioBuffer) -> &mut [f32] {
    if buffer.mData.is_null() {
        return &mut [];
    }
    unsafe {
        std::slice::from_raw_parts_mut(
            buffer.mData.cast(),
            buffer.mDataByteSize as usize / size_of::<f32>(),
        )
    }
}
