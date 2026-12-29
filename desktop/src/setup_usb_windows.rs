//! Present serial interface metadata only. This module never opens a COM port,
//! requests an install/reset, or publishes raw identifiers to a view or a log.
use serde::Serialize;
use std::{
    mem::{offset_of, size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::{GUID, w},
    Win32::{
        Devices::DeviceAndDriverInstallation::*,
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, GetLastError},
        System::Registry::{HKEY, KEY_QUERY_VALUE, REG_DWORD, REG_SZ, RegCloseKey, RegQueryValueExW},
    },
};

const COM_CLASS: GUID = GUID::from_u128(0x86e0d1e0_8089_11d0_9ce4_08003e301f73);
const MAX_ROWS: usize = 64;
const MAX_DEVICE_UNITS: usize = 201;
const MAX_PATH_UNITS: usize = 513;
const NATIVE_USB: &str = r"USB\VID_303A&PID_1001";
const REFUSED: &str = "Could not verify the present USB interface list.";

#[derive(Clone, Serialize)]
pub(crate) struct Row {
    port: String,
    vendor: u16,
    product: u16,
    serial: Option<String>,
    parent_instance: String,
    interface_instance: String,
    interface_path: String,
    #[serde(skip)]
    native_interface_path: Vec<u16>,
    present: bool,
    serial_backed: bool,
}

impl PartialEq for Row {
    fn eq(&self, other: &Self) -> bool {
        self.port == other.port && self.vendor == other.vendor && self.product == other.product
            && self.serial == other.serial && self.parent_instance == other.parent_instance
            && self.interface_instance == other.interface_instance && self.interface_path == other.interface_path
            && self.present == other.present && self.serial_backed == other.serial_backed
    }
}
impl Eq for Row {}

impl Row {
    // SetupAPI yielded strict printable ASCII UTF-16. Encoding the unmodified
    // decoded value is lossless; the normalized witness is never opened.
    pub(crate) fn native_interface_path(&self) -> &[u16] { &self.native_interface_path }
}

#[cfg(any(test, debug_assertions))]
impl Row {
    pub(crate) fn fixture_identity(port: &str, serial: &str) -> Self {
        let mut row = Self::fixture(port);
        row.serial = Some(serial.into());
        row.parent_instance = format!("fixture-usb-parent-{serial}");
        row.interface_instance = format!("fixture-interface-{serial}");
        row.native_interface_path = [92, 92, 63, 92].into_iter()
            .chain("synthetic#MiXeD".bytes().map(u16::from)).collect();
        row
    }

    pub(crate) fn fixture(port: &str) -> Self {
        Self { port: port.into(), vendor: 0x303A, product: 0x1001, serial: Some("fixture".into()),
            parent_instance: "fixture-usb-parent".into(), interface_instance: "fixture-interface".into(),
            interface_path: "fixture-path".into(), native_interface_path: "fixture-path".encode_utf16().collect(), present: true, serial_backed: true }
    }
}

pub(crate) struct Catalog(Vec<Row>);

impl Catalog {
    // Calls SetupAPI, Configuration Manager and a read-only registry property.
    // It must run explicitly in the owner worker, not at startup or on repaint.
    pub(crate) fn capture() -> Result<Self, &'static str> {
        let handle = unsafe { SetupDiGetClassDevsW(&COM_CLASS, null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) };
        if handle == -1 { return Err(REFUSED); }
        let devices = Devices(handle);
        collect_with(|index| devices.metadata(index))
    }

    // The raw schema is exclusively for an authenticated private helper input;
    // it is NOT a display model and is never returned over Settings/CLI/MCP.
    pub(crate) fn owner_rows(&self) -> &[Row] { &self.0 }

    pub(crate) fn selected(&self, port: &str) -> Option<&Row> {
        if port.len() > 16 || !port.is_ascii() { return None; }
        let normalized = port.to_ascii_uppercase();
        if !valid_com(&normalized) { return None; }
        let mut rows = self.0.iter().filter(|row| row.present && row.port == normalized);
        let selected = rows.next()?;
        if rows.next().is_some() || !selected.serial_backed { return None; }
        let serial = selected.serial.as_deref()?;
        if self.0.iter().any(|row|
            row.present && !std::ptr::eq(row, selected) &&
                (row.interface_instance == selected.interface_instance
                    || row.interface_path == selected.interface_path
                    || ((row.vendor, row.product) == (0x303a, 0x1001) && (!row.serial_backed || row.serial.as_deref().is_none_or(|other| other == serial)))))
        {
            return None;
        }
        Some(selected)
    }
}

struct Metadata {
    port: String,
    interface: String,
    path: String,
    parent: Option<(String, bool)>,
}

fn com_number(port: &str) -> Option<&str> {
    let digits = port.strip_prefix("COM")?;
    (digits.len() <= 4 && !digits.is_empty() && !digits.starts_with('0')
        && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

fn valid_com(port: &str) -> bool { com_number(port).is_some() }

fn usb_serial(parent: &str) -> Option<&str> {
    let suffix = parent.strip_prefix(NATIVE_USB)?.strip_prefix('\\')?;
    (matches!(suffix.as_bytes().first(), Some(b'A'..=b'Z' | b'0'..=b'9'))
        && (4..=96).contains(&suffix.len())
        && suffix.bytes().all(|b| b.is_ascii_alphanumeric() || b":_-".contains(&b))).then_some(suffix)
}

fn potentially_native_esp(interface: &str) -> bool {
    interface.strip_prefix(NATIVE_USB).is_some_and(|rest|
        rest.is_empty() || rest.starts_with(['\\', '&']))
}

fn esp_usb_interface(interface: &str) -> bool {
    let Some(rest) = interface.strip_prefix(NATIVE_USB) else { return false; };
    let instance = if let Some(identity) = rest.strip_prefix('\\') { identity } else {
        let Some((function, identity)) = rest.strip_prefix("&MI_").and_then(|value| value.split_once('\\')) else {
            return false;
        };
        if function.len() != 2 || !function.bytes().all(|b| b.is_ascii_hexdigit()) { return false; }
        identity
    };
    (1..=128).contains(&instance.len())
        && instance.bytes().all(|b| b.is_ascii_alphanumeric() || b"&:_.-".contains(&b))
}

fn printable_ascii(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|b| (33..=126).contains(&b))
}

fn normalize(metadata: Metadata) -> Result<Row, &'static str> {
    if metadata.port.len() > 16 || !metadata.port.is_ascii()
        || !printable_ascii(&metadata.interface, MAX_DEVICE_UNITS - 1)
        || !printable_ascii(&metadata.path, MAX_PATH_UNITS - 1)
    {
        return Err(REFUSED);
    }
    let port = metadata.port.to_ascii_uppercase();
    if !valid_com(&port) { return Err(REFUSED); }
    let interface_instance = metadata.interface.to_ascii_uppercase();
    let interface_path = metadata.path.to_ascii_uppercase();
    let native_interface_path = metadata.path.encode_utf16().collect();
    let esp = potentially_native_esp(&interface_instance);
    let (parent_instance, native_unique) = match metadata.parent {
        Some((value, unique)) if printable_ascii(&value, MAX_DEVICE_UNITS - 1) => (value.to_ascii_uppercase(), unique),
        Some(_) => return Err(REFUSED),
        None => (String::new(), false),
    };
    // Keep a syntactically matching serial even when the native capability
    // is absent, so an ambiguous second device is not dropped from the check.
    let serial = if esp { usb_serial(&parent_instance).map(str::to_owned) } else { None };
    let serial_backed = native_unique && serial.is_some() && esp_usb_interface(&interface_instance);
    let (vendor, product) = if esp { (0x303a, 0x1001) } else { (0, 0) };
    Ok(Row { port, vendor, product, serial, parent_instance, interface_instance,
        interface_path, native_interface_path, present: true, serial_backed })
}

fn collect_with(mut read: impl FnMut(u32) -> Result<Option<Metadata>, &'static str>) -> Result<Catalog, &'static str> {
    let mut rows = Vec::new();
    for index in 0..=MAX_ROWS as u32 {
        match read(index)? {
            None => return Ok(Catalog(rows)),
            Some(metadata) if rows.len() < MAX_ROWS => rows.push(normalize(metadata)?),
            Some(_) => return Err(REFUSED), // Never verify against a truncated catalog.
        }
    }
    Err(REFUSED)
}

fn active_interface(flags: u32) -> bool {
    flags & SPINT_ACTIVE != 0 && flags & SPINT_REMOVED == 0
}

struct Devices(HDEVINFO);

impl Drop for Devices {
    fn drop(&mut self) { unsafe { SetupDiDestroyDeviceInfoList(self.0); } }
}
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) { unsafe { RegCloseKey(self.0); } }
}

impl Devices {
    fn metadata(&self, index: u32) -> Result<Option<Metadata>, &'static str> {
        let mut item: SP_DEVICE_INTERFACE_DATA = unsafe { zeroed() };
        item.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
        if unsafe { SetupDiEnumDeviceInterfaces(self.0, null(), &COM_CLASS, index, &mut item) } == 0 {
            return if unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS { Ok(None) } else { Err(REFUSED) };
        }
        if !active_interface(item.Flags) { return Err(REFUSED); }
        type Detail = SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        let mut required = 0u32;
        let initial = unsafe { SetupDiGetDeviceInterfaceDetailW(self.0, &item, null_mut(), 0, &mut required, null_mut()) };
        let path_offset = offset_of!(Detail, DevicePath);
        // Aligned buffer. Interface detail has a trailing variable UTF-16 path.
        let mut detail = [0u32; (4 + MAX_PATH_UNITS * 2).div_ceil(4)];
        if initial != 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER
            || (required as usize) < path_offset + 2 || required as usize > size_of_val(&detail)
            || (required as usize - path_offset) % 2 != 0
        {
            return Err(REFUSED);
        }
        let raw = detail.as_mut_ptr().cast::<Detail>();
        unsafe { std::ptr::addr_of_mut!((*raw).cbSize).write_unaligned(size_of::<Detail>() as u32); }
        let mut dev: SP_DEVINFO_DATA = unsafe { zeroed() };
        dev.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        if unsafe { SetupDiGetDeviceInterfaceDetailW(self.0, &item, raw, required, null_mut(), &mut dev) } == 0 {
            return Err(REFUSED);
        }
        let path = utf16_z(unsafe { std::slice::from_raw_parts(
            raw.cast::<u8>().add(path_offset).cast::<u16>(), (required as usize - path_offset) / 2,
        ) })?;
        let key = unsafe { SetupDiOpenDevRegKey(self.0, &dev, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_QUERY_VALUE) };
        if key.is_null() || key as isize == -1 { return Err(REFUSED); }
        let key = Key(key);
        let mut port_buf = [0u16; 17];
        let mut reg_type = 0;
        let mut bytes = size_of_val(&port_buf) as u32;
        if unsafe { RegQueryValueExW(key.0, w!("PortName"), null(), &mut reg_type, port_buf.as_mut_ptr().cast(), &mut bytes) }
            != ERROR_SUCCESS || reg_type != REG_SZ || bytes < 2 || bytes as usize > size_of_val(&port_buf) || bytes % 2 != 0
        {
            return Err(REFUSED);
        }
        let port = utf16_z(&port_buf[..bytes as usize / 2])?;
        let interface = device_id(dev.DevInst)?;
        // Do not erase a potentially matching interface when parent evidence is lost.
        // Keep it as an unresolved ESP row so the present catalog denies selection.
        let parent = if potentially_native_esp(&interface.to_ascii_uppercase()) {
            parent_metadata(dev.DevInst).ok().flatten()
        } else { None };
        Ok(Some(Metadata { port, interface, path, parent }))
    }
}

fn utf16_z(buffer: &[u16]) -> Result<String, &'static str> {
    let end = buffer.iter().position(|&unit| unit == 0).ok_or(REFUSED)?;
    if end == 0 { return Err(REFUSED); }
    String::from_utf16(&buffer[..end]).map_err(|_| REFUSED)
}

fn device_id(node: u32) -> Result<String, &'static str> {
    let mut id = [0u16; MAX_DEVICE_UNITS];
    if unsafe { CM_Get_Device_IDW(node, id.as_mut_ptr(), id.len() as u32, 0) } != CR_SUCCESS { return Err(REFUSED); }
    utf16_z(&id)
}

fn parent_metadata(mut node: u32) -> Result<Option<(String, bool)>, &'static str> {
    // Walk only the known native ESP interface and up to three parents.
    // A single-function USB device is its own physical devnode here.
    for _ in 0..=3 {
        let id = device_id(node)?;
        if id.to_ascii_uppercase().strip_prefix(NATIVE_USB).is_some_and(|suffix| suffix.starts_with('\\')) {
            let mut capabilities = 0u32;
            let mut data_type = 0;
            let mut length = size_of::<u32>() as u32;
            let status = unsafe { CM_Get_DevNode_Registry_PropertyW(node, CM_DRP_CAPABILITIES, &mut data_type,
                (&mut capabilities as *mut u32).cast(), &mut length, 0) };
            let serial_flag = status == CR_SUCCESS && data_type == REG_DWORD && length == size_of::<u32>() as u32
                && capabilities & CM_DEVCAP_UNIQUEID != 0;
            return Ok(Some((id, serial_flag)));
        }
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS || node == parent { break; }
        node = parent;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(port: &str, serial: &str, iface: &str, unique: bool) -> Metadata {
        Metadata { port: port.into(), interface: format!(r"{NATIVE_USB}&MI_00\{iface}"),
            path: format!(r"\\?\fixture#{iface}"), parent: Some((format!(r"{NATIVE_USB}\{serial}"), unique)) }
    }
    fn simulated(input: Vec<Metadata>) -> Result<Catalog, &'static str> {
        let mut src = input.into_iter();
        collect_with(|_| Ok(src.next()))
    }

    #[test]
    fn trusted_metadata_yields_owner_only_schema_and_route_is_exact() {
        let old = simulated(vec![fixture("com7", "AA:BB:CC:DD:EE:01", "HERE", true)]).unwrap();
        let same = simulated(vec![fixture("COM7", "aa:bb:cc:dd:ee:01", "here", true)]).unwrap();
        let replaced = simulated(vec![fixture("COM7", "AA:BB:CC:DD:EE:01", "ELSEWHERE", true)]).unwrap();
        assert!(old.selected("com7") == same.selected("COM7"));
        let selected = same.selected("COM7").unwrap();
        assert_eq!(String::from_utf16(selected.native_interface_path()).unwrap(),
            fixture("COM7", "aa:bb:cc:dd:ee:01", "here", true).path);
        assert!(old.selected("com7") != replaced.selected("COM7"));
        let rows = serde_json::to_value(old.owner_rows()).unwrap();
        assert_eq!(rows[0]["port"], "COM7");
        assert!(rows[0].get("native_interface_path").is_none());
        assert_eq!(rows[0]["serial_backed"], true);
        assert_eq!(rows[0]["serial"], "AA:BB:CC:DD:EE:01");
    }
    #[test]
    fn nonunique_or_generated_and_duplicate_serials_cannot_authorize_selection() {
        for rows in [
            vec![fixture("COM7", "AA:BB:CC:DD:EE:01", "HERE", false)],
            vec![fixture("COM7", "5&GENERATED&0", "HERE", true)],
            vec![fixture("COM7", "SERIAL01", "HERE", true), fixture("COM8", "serial01", "THERE", false)],
            vec![fixture("COM7", "SERIAL01", "HERE", true), fixture("com7", "SERIAL02", "OTHER", true)],
        ] {
            assert!(simulated(rows).unwrap().selected("COM7").is_none());
        }
    }
    #[test]
    fn another_unresolved_esp_interface_denies_but_proven_distinct_or_unrelated_rows_do_not() {
        let target = || fixture("COM7", "SERIAL01", "HERE", true);
        let mut unresolved = fixture("COM9", "SERIAL02", "OTHER", true);
        unresolved.parent = None;
        let catalog = simulated(vec![target(), unresolved]).unwrap();
        assert_eq!((catalog.0[1].vendor, catalog.0[1].product), (0x303a, 0x1001));
        assert!(!catalog.0[1].serial_backed && catalog.0[1].serial.is_none());
        assert!(catalog.selected("COM7").is_none());

        let mut malformed = fixture("COM9", "SERIAL02", "OTHER", true);
        malformed.interface = format!(r"{NATIVE_USB}&MI_XX\OTHER");
        assert!(simulated(vec![target(), malformed]).unwrap().selected("COM7").is_none());
        let mut unrelated = fixture("COM11", "OTHER01", "UNRELATED", false);
        unrelated.interface = r"USB\VID_9999&PID_1001\UNRELATED".into();
        unrelated.parent = None;
        let proved_other = fixture("COM9", "SERIAL02", "OTHER", true);
        assert!(simulated(vec![target(), unrelated, proved_other]).unwrap().selected("COM7").is_some());
    }

    #[test]
    fn incomplete_excessive_or_invalid_native_catalogs_fail_closed() {
        assert!(collect_with(|_| Err(REFUSED)).is_err());
        assert!(simulated((0..65).map(|i| fixture("COM7", "SERIAL01", &i.to_string(), true)).collect()).is_err());
        assert!(simulated(vec![fixture("COM7 ", "SERIAL01", "HERE", true)]).is_err());
        assert!(active_interface(SPINT_ACTIVE));
        assert!(!active_interface(SPINT_DEFAULT));
        assert!(!active_interface(SPINT_ACTIVE | SPINT_REMOVED));
        assert!(utf16_z(&[65, 66]).is_err());
        assert!(utf16_z(&[0xd800, 0]).is_err());
    }
}

#[cfg(test)]
#[path = "setup_usb_handle_binding.rs"]
mod handle_binding;
