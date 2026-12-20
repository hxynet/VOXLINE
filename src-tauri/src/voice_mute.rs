//! Guard only VOXLINE's initially unmuted session on the selected virtual cable.

use windows::core::{Interface, Result, GUID};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree,
    StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
    CLSCTX_ALL, STGM_READ,
};

pub struct MuteGuard {
    session: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
}

impl MuteGuard {
    pub fn prepare(endpoint_name: &str) -> Result<Option<Self>> {
        unsafe {
            let Some(endpoint) = find_endpoint(endpoint_name)? else {
                return Ok(None);
            };
            let manager: IAudioSessionManager2 = endpoint.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            let mut matching = None;
            for index in 0..sessions.GetCount()? {
                let control = sessions.GetSession(index)?;
                let session: IAudioSessionControl2 = control.cast()?;
                if session.GetProcessId()? == std::process::id()
                    && session.GetState()? == AudioSessionStateActive
                {
                    if matching.is_some() {
                        return Ok(None);
                    }
                    matching = Some(session);
                }
            }
            let Some(session) = matching else {
                return Ok(None);
            };
            let volume: ISimpleAudioVolume = session.cast()?;
            if volume.GetMute()?.as_bool() {
                return Ok(None);
            }
            Ok(Some(Self { session, volume }))
        }
    }

    pub fn restore_if_muted(&self) -> Result<bool> {
        const CONTEXT: GUID = GUID::from_u128(0xad39d42d_6b86_4bf7_90b1_c18e25035170);
        unsafe {
            if self.session.GetState()? == AudioSessionStateActive
                && self.volume.GetMute()?.as_bool()
            {
                self.volume.SetMute(false, &CONTEXT)?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}

unsafe fn find_endpoint(name: &str) -> Result<Option<IMMDevice>> {
    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let endpoints = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
    let mut matching = None;
    for index in 0..endpoints.GetCount()? {
        let endpoint = endpoints.Item(index)?;
        let store = endpoint.OpenPropertyStore(STGM_READ)?;
        let mut property = store.GetValue(&PKEY_Device_FriendlyName)?;
        let value = PropVariantToStringAlloc(&property);
        let cleared = PropVariantClear(&mut property);
        let value = value?;
        let same_name = value
            .to_string()
            .is_ok_and(|description| description == name);
        CoTaskMemFree(Some(value.0.cast()));
        cleared?;
        if same_name {
            if matching.is_some() {
                return Ok(None);
            }
            matching = Some(endpoint);
        }
    }
    Ok(matching)
}
