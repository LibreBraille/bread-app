//! What the firmware reports about the device, and its encodings (bread-app-runtime 0.4-3).
use crate::app::check;
use crate::{App, Result};
use bread_sys as sys;
use std::ffi::{c_char, CStr};

/// The device, as the firmware knows it ([`App::device`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// The EEPROM model id: 1 Chameleon 20, 2 Mantis Q40, 3 and 4 HumanWare's 20 and 40 cell
    /// models, 5 the NLS eReader, 6 and 7 the BI 40 and 20, 0x80 to 0x82 the DTBM, Stream V3 and
    /// Stratus 2; 0 for one not in this list.
    pub model: i32,
    /// The firmware's internal model name ("_NLSBR20"), "" if it reports none.
    pub name: String,
    /// The system language ("en_US"), "" if it reports none.
    pub language: String,
    /// The product and version from `/etc/sw-versions` ("Braille_Reader", "2.6.0_build5120").
    pub product: String,
    pub version: String,
}
impl Device {
    pub const NLS_EREADER: i32 = 5;
}

/// An encoding the firmware offers for a file ([`App::encodings`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoding {
    /// The firmware's name for it ("UTF-8", "Windows-1252"), as the file picker reports a choice.
    pub value: String,
    /// Its label in the device's language.
    pub label: String,
}

#[allow(clippy::unnecessary_cast)] // c_char is i8 on some hosts
fn field(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

impl App {
    pub fn device(&self) -> Result<Device> {
        let mut d = sys::BreadDevice { size: std::mem::size_of::<sys::BreadDevice>(), model: 0, name: [0; 16], language: [0; 16], product: [0; 32], version: [0; 32] };
        check(unsafe { sys::bread_app_device(self.raw(), &mut d) })?;
        Ok(Device { model: d.model, name: field(&d.name), language: field(&d.language), product: field(&d.product), version: field(&d.version) })
    }
    /// The encodings the firmware offers for a text file (`brf` false) or a BRF file, in its
    /// order, as the file picker's "select encoding" lists them; empty where it has no list.
    pub fn encodings(&self, brf: bool) -> Result<Vec<Encoding>> {
        let mut capacity = 16;
        loop {
            let mut raw = vec![sys::BreadEncoding { value: std::ptr::null(), label: std::ptr::null() }; capacity];
            let count = check(unsafe { sys::bread_app_encodings(self.raw(), brf as _, raw.as_mut_ptr(), raw.len()) })? as usize;
            if count > raw.len() { capacity = count; continue; }
            let text = |p: *const c_char| if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() };
            return Ok(raw[..count].iter().map(|e| Encoding { value: text(e.value), label: text(e.label) }).collect());
        }
    }
}
