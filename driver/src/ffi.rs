//! Tablas de funciones de AudioServerPlugIn.h; `objc2-core-audio` no las genera.
#![allow(non_snake_case)]

use std::ffi::c_void;

use objc2_core_audio::{AudioObjectID, AudioObjectPropertyAddress, AudioServerPlugInClientInfo};
use objc2_core_audio_types::AudioTimeStamp;
use objc2_core_foundation::CFUUIDBytes;

pub type OSStatus = i32;
pub type Boolean = u8;
pub type DriverRef = *mut *const DriverInterface;
pub type HostRef = *const HostInterface;
type Address = *const AudioObjectPropertyAddress;
type ClientInfo = *const AudioServerPlugInClientInfo;

#[repr(C)]
pub struct IOCycleInfo {
    pub mIOCycleCounter: u64,
    pub mNominalIOBufferFrameSize: u32,
    pub mCurrentTime: AudioTimeStamp,
    pub mInputTime: AudioTimeStamp,
    pub mOutputTime: AudioTimeStamp,
    pub mMainHostTicksPerFrame: f64,
    pub mDeviceHostTicksPerFrame: f64,
}

#[repr(C)]
pub struct HostInterface {
    pub PropertiesChanged: unsafe extern "C" fn(HostRef, AudioObjectID, u32, Address) -> OSStatus,
    pub CopyFromStorage:
        unsafe extern "C" fn(HostRef, *const c_void, *mut *const c_void) -> OSStatus,
    pub WriteToStorage: unsafe extern "C" fn(HostRef, *const c_void, *const c_void) -> OSStatus,
    pub DeleteFromStorage: unsafe extern "C" fn(HostRef, *const c_void) -> OSStatus,
    pub RequestDeviceConfigurationChange:
        unsafe extern "C" fn(HostRef, AudioObjectID, u64, *mut c_void) -> OSStatus,
}

type ConfigChange = unsafe extern "C" fn(DriverRef, AudioObjectID, u64, *mut c_void) -> OSStatus;
type ClientChange = unsafe extern "C" fn(DriverRef, AudioObjectID, ClientInfo) -> OSStatus;
type IOChange = unsafe extern "C" fn(DriverRef, AudioObjectID, u32) -> OSStatus;
type IOBoundary =
    unsafe extern "C" fn(DriverRef, AudioObjectID, u32, u32, u32, *const IOCycleInfo) -> OSStatus;

#[repr(C)]
pub struct DriverInterface {
    pub _reserved: *mut c_void,
    pub QueryInterface: unsafe extern "C" fn(*mut c_void, CFUUIDBytes, *mut *mut c_void) -> i32,
    pub AddRef: unsafe extern "C" fn(*mut c_void) -> u32,
    pub Release: unsafe extern "C" fn(*mut c_void) -> u32,
    pub Initialize: unsafe extern "C" fn(DriverRef, HostRef) -> OSStatus,
    pub CreateDevice:
        unsafe extern "C" fn(DriverRef, *const c_void, ClientInfo, *mut AudioObjectID) -> OSStatus,
    pub DestroyDevice: unsafe extern "C" fn(DriverRef, AudioObjectID) -> OSStatus,
    pub AddDeviceClient: ClientChange,
    pub RemoveDeviceClient: ClientChange,
    pub PerformDeviceConfigurationChange: ConfigChange,
    pub AbortDeviceConfigurationChange: ConfigChange,
    pub HasProperty: unsafe extern "C" fn(DriverRef, AudioObjectID, i32, Address) -> Boolean,
    pub IsPropertySettable:
        unsafe extern "C" fn(DriverRef, AudioObjectID, i32, Address, *mut Boolean) -> OSStatus,
    pub GetPropertyDataSize: unsafe extern "C" fn(
        DriverRef,
        AudioObjectID,
        i32,
        Address,
        u32,
        *const c_void,
        *mut u32,
    ) -> OSStatus,
    pub GetPropertyData: unsafe extern "C" fn(
        DriverRef,
        AudioObjectID,
        i32,
        Address,
        u32,
        *const c_void,
        u32,
        *mut u32,
        *mut c_void,
    ) -> OSStatus,
    pub SetPropertyData: unsafe extern "C" fn(
        DriverRef,
        AudioObjectID,
        i32,
        Address,
        u32,
        *const c_void,
        u32,
        *const c_void,
    ) -> OSStatus,
    pub StartIO: IOChange,
    pub StopIO: IOChange,
    pub GetZeroTimeStamp: unsafe extern "C" fn(
        DriverRef,
        AudioObjectID,
        u32,
        *mut f64,
        *mut u64,
        *mut u64,
    ) -> OSStatus,
    pub WillDoIOOperation: unsafe extern "C" fn(
        DriverRef,
        AudioObjectID,
        u32,
        u32,
        *mut Boolean,
        *mut Boolean,
    ) -> OSStatus,
    pub BeginIOOperation: IOBoundary,
    pub DoIOOperation: unsafe extern "C" fn(
        DriverRef,
        AudioObjectID,
        AudioObjectID,
        u32,
        u32,
        u32,
        *const IOCycleInfo,
        *mut c_void,
        *mut c_void,
    ) -> OSStatus,
    pub EndIOOperation: IOBoundary,
}

// La tabla es inmutable; `_reserved` siempre es nulo
unsafe impl Sync for DriverInterface {}
