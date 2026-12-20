use crate::{profile::Profile, virtual_pad::VirtualPad};
use hidapi::{HidApi, HidDevice};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
        Arc, RwLock,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControllerModel {
    DualShock4,
    DualSense,
}

impl ControllerModel {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::DualShock4 => "DualShock 4",
            Self::DualSense => "DualSense",
        }
    }

    pub fn console_name(self) -> &'static str {
        match self {
            Self::DualShock4 => "PS4",
            Self::DualSense => "PS5",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControllerTransport {
    Usb,
    Bluetooth,
    Other,
}

impl ControllerTransport {
    pub fn label(self) -> &'static str {
        match self {
            Self::Usb => "USB",
            Self::Bluetooth => "Bluetooth",
            Self::Other => "HID",
        }
    }
}

pub fn identify_controller(vendor: u16, product: u16) -> Option<ControllerModel> {
    if vendor != 0x054c {
        return None;
    }
    match product {
        0x05c4 | 0x09cc | 0x0ba0 => Some(ControllerModel::DualShock4),
        0x0ce6 | 0x0df2 => Some(ControllerModel::DualSense),
        _ => None,
    }
}

#[derive(Clone, Debug, Default)]
pub struct PadState {
    pub name: String,
    pub connection: String,
    pub model: Option<ControllerModel>,
    pub transport: Option<ControllerTransport>,
    pub physical: bool,
    pub sticks: [f32; 4],
    pub triggers: [f32; 2],
    pub buttons: u32,
    pub gyro: [f32; 3],
    pub accel: [f32; 3],
    pub has_motion: bool,
    pub received_report: bool,
}

const HID_READ_TIMEOUT_MS: i32 = 1;
const MONITOR_LOOP_IDLE_MS: u64 = 1;
const DS4_USB_OUTPUT_REPORT_LEN: usize = 32;
const DS4_USB_REPORT_ID_OFFSET: usize = 0;
const DS4_USB_REPORT_ID: u8 = 0x05;
const DS4_USB_FEATURES_OFFSET: usize = 1;
const DS4_USB_OUTPUT_FEATURES: u8 = 0x07;
const DS4_USB_FIXED_OFFSET: usize = 2;
const DS4_USB_FIXED_VALUE: u8 = 0x04;
const DS4_USB_SMALL_MOTOR_OFFSET: usize = 4;
const DS4_USB_LARGE_MOTOR_OFFSET: usize = 5;
const DS4_USB_LIGHTBAR_OFFSET: usize = 6;

struct OpenPad {
    device: HidDevice,
    vendor: u16,
    product: u16,
    name: String,
    connection: String,
    state: PadState,
    output_transport: Option<ControllerTransport>,
    last_output_report: Option<Vec<u8>>,
    last_lightbar: [u8; 3],
}

#[derive(Clone, Debug, Default)]
pub struct MonitorSnapshot {
    pub pads: Vec<PadState>,
    pub status: String,
}

pub fn start_monitor(
    tx: Sender<MonitorSnapshot>,
    active_profile: Arc<RwLock<Profile>>,
    rumble_test_requested: Arc<AtomicBool>,
    demo_mode_enabled: Arc<AtomicBool>,
    shutdown_requested: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut open: HashMap<String, OpenPad> = HashMap::new();
        let mut last_scan = Instant::now() - Duration::from_secs(2);
        let mut last_virtual_retry = Instant::now() - Duration::from_secs(6);
        let mut virtual_pad = None;
        let mut output_error = String::new();
        let mut input_error = String::new();
        let mut rumble_test_timer = RumbleTestTimer::default();
        let mut demo_was_enabled = false;
        loop {
            if shutdown_requested.load(Ordering::Acquire) {
                break;
            }
            if virtual_pad.is_none() && last_virtual_retry.elapsed() >= Duration::from_secs(5) {
                match VirtualPad::open() {
                    Ok(device) => {
                        virtual_pad = Some(device);
                        output_error.clear();
                    }
                    Err(error) => output_error = format!("Saída virtual indisponível: {error}"),
                }
                last_virtual_retry = Instant::now();
            }
            if last_scan.elapsed() >= Duration::from_millis(1200) {
                match HidApi::new() {
                    Ok(api) => {
                        let mut present = HashSet::new();
                        let mut sony_seen = false;
                        for info in api.device_list() {
                            let vendor = info.vendor_id();
                            let product = info.product_id();
                            let Some(model) = identify_controller(vendor, product) else {
                                continue;
                            };
                            sony_seen = true;
                            let path = info.path().to_string_lossy().into_owned();
                            present.insert(path.clone());
                            if !open.contains_key(&path) {
                                match api.open_path(info.path()) {
                                    Ok(device) => {
                                        let name = info
                                            .product_string()
                                            .unwrap_or("Controle Sony")
                                            .to_string();
                                        let transport = match info.bus_type() {
                                            hidapi::BusType::Usb => ControllerTransport::Usb,
                                            hidapi::BusType::Bluetooth => {
                                                ControllerTransport::Bluetooth
                                            }
                                            _ => ControllerTransport::Other,
                                        };
                                        let connection = transport.label().to_string();
                                        let output_transport = if model
                                            == ControllerModel::DualShock4
                                            && matches!(
                                                transport,
                                                ControllerTransport::Usb
                                                    | ControllerTransport::Bluetooth
                                            ) {
                                            Some(transport)
                                        } else {
                                            None
                                        };
                                        let mut pad = OpenPad {
                                            device,
                                            vendor,
                                            product,
                                            name: name.clone(),
                                            connection: connection.clone(),
                                            state: PadState {
                                                name,
                                                connection,
                                                model: Some(model),
                                                transport: Some(transport),
                                                physical: true,
                                                ..Default::default()
                                            },
                                            output_transport,
                                            last_output_report: None,
                                            last_lightbar: [80, 190, 255],
                                        };
                                        if output_transport.is_some()
                                            && may_send_hid_output(&pad.state)
                                        {
                                            if let Err(error) =
                                                write_ds4_output(&mut pad, [80, 190, 255], None)
                                            {
                                                output_error = format!(
                                                    "Falha ao parar vibração ao conectar o controle: {error}"
                                                );
                                            }
                                        }
                                        open.insert(path, pad);
                                    }
                                    Err(error) => {
                                        input_error = format!(
                                            "Controle Sony detectado, mas não acessível: {error}"
                                        )
                                    }
                                }
                            }
                        }
                        let removed: Vec<String> = open
                            .keys()
                            .filter(|path| !present.contains(*path))
                            .cloned()
                            .collect();
                        for path in removed {
                            if let Some(pad) = open.get_mut(&path) {
                                if pad.output_transport.is_some() && may_send_hid_output(&pad.state)
                                {
                                    let lightbar = pad.last_lightbar;
                                    if let Err(error) = write_ds4_output(pad, lightbar, None) {
                                        output_error = format!(
                                            "Falha ao parar vibração ao desconectar o controle: {error}"
                                        );
                                    }
                                }
                            }
                            open.remove(&path);
                        }
                        if !sony_seen {
                            input_error.clear();
                        }
                    }
                    Err(error) => input_error = format!("Não foi possível iniciar hidapi: {error}"),
                }
                last_scan = Instant::now();
            }

            for pad in open.values_mut() {
                let mut report = [0u8; 128];
                match pad.device.read_timeout(&mut report, HID_READ_TIMEOUT_MS) {
                    Ok(size) if size > 0 => {
                        if let Some(state) = parse_report(
                            &report[..size],
                            pad.vendor,
                            pad.product,
                            &pad.name,
                            &pad.connection,
                        ) {
                            pad.state = state;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => input_error = format!("Falha ao ler o controle: {error}"),
                }
            }
            let states: Vec<PadState> = open.values().map(|pad| pad.state.clone()).collect();
            let profile_snapshot = active_profile.read().map(|profile| profile.clone());
            let output_failure = match (virtual_pad.as_mut(), profile_snapshot.as_ref()) {
                (Some(device), Ok(profile)) => device
                    .emit(states.first(), profile)
                    .err()
                    .map(|error| format!("Falha ao atualizar controle virtual: {error}")),
                (Some(_), Err(_)) => {
                    Some("O perfil ativo ficou indisponível para a saída virtual.".into())
                }
                (None, _) => None,
            };
            if let Some(error) = output_failure {
                output_error = error;
                virtual_pad = None;
            }
            let demo_enabled = demo_mode_enabled.load(Ordering::Acquire);
            let rumble_test_active = rumble_test_timer.update(
                rumble_test_requested.load(Ordering::Acquire) && !demo_enabled,
                Instant::now(),
            );
            if demo_enabled && !demo_was_enabled {
                for pad in open
                    .values_mut()
                    .filter(|pad| pad.output_transport.is_some() && may_send_hid_output(&pad.state))
                {
                    let lightbar = pad.last_lightbar;
                    if let Err(error) = write_ds4_output(pad, lightbar, None) {
                        output_error =
                            format!("Falha ao parar vibração antes do modo demonstração: {error}");
                    }
                }
            }
            demo_was_enabled = demo_enabled;
            if !demo_enabled {
                if let Ok(profile) = profile_snapshot.as_ref() {
                    let motors = if rumble_test_active {
                        let usb = ds4_usb_output_report(profile, true);
                        Some([
                            usb[DS4_USB_SMALL_MOTOR_OFFSET],
                            usb[DS4_USB_LARGE_MOTOR_OFFSET],
                        ])
                    } else {
                        None
                    };
                    for pad in open.values_mut().filter(|pad| {
                        pad.output_transport.is_some() && may_send_hid_output(&pad.state)
                    }) {
                        match write_ds4_output(pad, profile.lightbar, motors) {
                            Ok(true) => output_error.clear(),
                            Ok(false) => {}
                            Err(error) => {
                                output_error =
                                    format!("Falha ao enviar vibração/barra de luz: {error}");
                            }
                        }
                    }
                }
            }
            let mut messages = Vec::new();
            if !input_error.is_empty() {
                messages.push(input_error.clone());
            } else if states.is_empty() {
                messages.push("Aguardando controle Sony HID.".into());
            } else if states.iter().any(|state| state.received_report) {
                messages.push("Controle Sony HID recebendo relatórios.".into());
            } else {
                messages.push("Controle Sony HID aberto; aguardando relatórios.".into());
            }
            if !output_error.is_empty() {
                messages.push(output_error.clone());
            } else if virtual_pad.is_some() {
                messages.push(
                    "Gamepad virtual uinput criado; compatibilidade com jogos não validada.".into(),
                );
            }
            let status = messages.join(" · ");
            if tx
                .send(MonitorSnapshot {
                    pads: states,
                    status,
                })
                .is_err()
            {
                break;
            }
            thread::yield_now();
            thread::sleep(Duration::from_millis(MONITOR_LOOP_IDLE_MS));
        }
        let shutdown_lightbar = active_profile.read().ok().map(|profile| profile.lightbar);
        stop_all_ds4_outputs(&mut open, shutdown_lightbar);
    })
}

#[derive(Default)]
struct RumbleTestTimer {
    button_was_pressed: bool,
    started_at: Option<Instant>,
    expired_until_release: bool,
}

impl RumbleTestTimer {
    fn update(&mut self, pressed: bool, now: Instant) -> bool {
        if !pressed {
            self.button_was_pressed = false;
            self.started_at = None;
            self.expired_until_release = false;
            return false;
        }
        if !self.button_was_pressed {
            self.button_was_pressed = true;
            if !self.expired_until_release {
                self.started_at = Some(now);
            }
        }
        if self
            .started_at
            .is_some_and(|started| now.duration_since(started) >= Duration::from_secs(2))
        {
            self.started_at = None;
            self.expired_until_release = true;
        }
        self.started_at.is_some()
    }
}

fn may_send_hid_output(state: &PadState) -> bool {
    state.physical && state.model.is_some()
}

// Bluetooth output reports include a CRC32 over the HIDP output prefix and
// the report bytes. The prefix is included in the checksum only.
fn ds4_bluetooth_report(usb: &[u8; DS4_USB_OUTPUT_REPORT_LEN]) -> [u8; 78] {
    let mut report = [0u8; 78];
    report[0] = 0x11;
    report[1] = 0xC0;
    report[2] = 0;
    report[3..12].copy_from_slice(&usb[1..10]);
    let mut crc = !0u32;
    for byte in std::iter::once(0xA2).chain(report[..74].iter().copied()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    report[74..].copy_from_slice(&(!crc).to_le_bytes());
    report
}

fn write_ds4_output(
    pad: &mut OpenPad,
    lightbar: [u8; 3],
    motors: Option<[u8; 2]>,
) -> Result<bool, String> {
    let mut usb = ds4_stop_report(lightbar);
    if let Some(motors) = motors {
        usb[DS4_USB_SMALL_MOTOR_OFFSET..DS4_USB_SMALL_MOTOR_OFFSET + 2].copy_from_slice(&motors);
    }
    let report = match pad.output_transport {
        Some(ControllerTransport::Usb) => usb.to_vec(),
        Some(ControllerTransport::Bluetooth) => ds4_bluetooth_report(&usb).to_vec(),
        _ => return Err("transporte DS4 sem suporte de saída".into()),
    };
    if pad.last_output_report.as_ref() == Some(&report) {
        return Ok(false);
    }
    let written = pad
        .device
        .write(&report)
        .map_err(|error| error.to_string())?;
    if written != report.len() {
        return Err(format!(
            "relatório HID incompleto: {written}/{} bytes",
            report.len()
        ));
    }
    pad.last_lightbar = lightbar;
    pad.last_output_report = Some(report);
    Ok(true)
}

fn ds4_stop_report(lightbar: [u8; 3]) -> [u8; DS4_USB_OUTPUT_REPORT_LEN] {
    let mut report = [0; DS4_USB_OUTPUT_REPORT_LEN];
    report[DS4_USB_REPORT_ID_OFFSET] = DS4_USB_REPORT_ID;
    report[DS4_USB_FEATURES_OFFSET] = DS4_USB_OUTPUT_FEATURES;
    report[DS4_USB_FIXED_OFFSET] = DS4_USB_FIXED_VALUE;
    report[DS4_USB_LIGHTBAR_OFFSET..DS4_USB_LIGHTBAR_OFFSET + lightbar.len()]
        .copy_from_slice(&lightbar);
    report
}

fn stop_all_ds4_outputs(open: &mut HashMap<String, OpenPad>, final_lightbar: Option<[u8; 3]>) {
    for pad in open
        .values_mut()
        .filter(|pad| pad.output_transport.is_some() && may_send_hid_output(&pad.state))
    {
        let lightbar = final_lightbar.unwrap_or(pad.last_lightbar);
        if let Err(error) = write_ds4_output(pad, lightbar, None) {
            eprintln!("Falha ao enviar parada HID no encerramento: {error}");
        }
    }
}

fn ds4_usb_output_report(
    profile: &Profile,
    rumble_test_active: bool,
) -> [u8; DS4_USB_OUTPUT_REPORT_LEN] {
    fn intensity(master: f32, motor: f32) -> u8 {
        let master = if master.is_finite() {
            master.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let motor = if motor.is_finite() {
            motor.clamp(0.0, 1.0)
        } else {
            0.0
        };
        (master * motor * 255.0).round() as u8
    }

    let mut report = [0; DS4_USB_OUTPUT_REPORT_LEN];
    report[DS4_USB_REPORT_ID_OFFSET] = DS4_USB_REPORT_ID;
    report[DS4_USB_FEATURES_OFFSET] = DS4_USB_OUTPUT_FEATURES;
    report[DS4_USB_FIXED_OFFSET] = DS4_USB_FIXED_VALUE;
    if rumble_test_active {
        report[DS4_USB_SMALL_MOTOR_OFFSET] = intensity(profile.rumble, profile.rumble_small);
        report[DS4_USB_LARGE_MOTOR_OFFSET] = intensity(profile.rumble, profile.rumble_large);
    }
    report[DS4_USB_LIGHTBAR_OFFSET..DS4_USB_LIGHTBAR_OFFSET + profile.lightbar.len()]
        .copy_from_slice(&profile.lightbar);
    report
}

fn axis(value: u8) -> f32 {
    (value as f32 - 127.5) / 127.5
}

fn parse_report(
    data: &[u8],
    vendor: u16,
    product: u16,
    name: &str,
    connection: &str,
) -> Option<PadState> {
    let bt_ds4 = matches!(product, 0x05c4 | 0x09cc) && data.first() == Some(&0x11);
    let offset = if bt_ds4 { 3 } else { 1 };
    if data.len() < offset + 9 {
        return None;
    }
    let model = identify_controller(vendor, product)?;
    let transport = match connection {
        "USB" => ControllerTransport::Usb,
        "Bluetooth" => ControllerTransport::Bluetooth,
        _ => ControllerTransport::Other,
    };
    let mut state = PadState {
        name: name.into(),
        connection: connection.into(),
        model: Some(model),
        transport: Some(transport),
        physical: true,
        sticks: [
            axis(data[offset]),
            -axis(data[offset + 1]),
            axis(data[offset + 2]),
            -axis(data[offset + 3]),
        ],
        triggers: [
            data[offset + 7] as f32 / 255.0,
            data[offset + 8] as f32 / 255.0,
        ],
        received_report: true,
        ..Default::default()
    };
    if data.len() > offset + 7 {
        state.buttons = (data[offset + 4] as u32)
            | ((data[offset + 5] as u32) << 8)
            | ((data[offset + 6] as u32) << 16);
    }

    let motion_offset = if matches!(product, 0x0ce6 | 0x0df2) {
        16
    } else {
        offset + 12
    };
    if data.len() >= motion_offset + 12 {
        let mut values = [0f32; 6];
        for i in 0..6 {
            let raw =
                i16::from_le_bytes([data[motion_offset + i * 2], data[motion_offset + i * 2 + 1]]);
            values[i] = raw as f32 / 1024.0;
        }
        state.gyro.copy_from_slice(&values[..3]);
        state.accel.copy_from_slice(&values[3..]);
        state.has_motion = true;
    }
    let _ = vendor;
    Some(state)
}

#[cfg(test)]
mod tests {
    use super::{
        ds4_bluetooth_report, ds4_stop_report, ds4_usb_output_report, identify_controller,
        may_send_hid_output, parse_report, ControllerModel, ControllerTransport, PadState,
        RumbleTestTimer, HID_READ_TIMEOUT_MS, MONITOR_LOOP_IDLE_MS,
    };
    use crate::profile::Profile;
    use std::time::{Duration, Instant};

    #[test]
    fn identifies_supported_sony_hardware_ids_and_rejects_others() {
        for product in [0x05c4, 0x09cc, 0x0ba0] {
            assert_eq!(
                identify_controller(0x054c, product),
                Some(ControllerModel::DualShock4)
            );
        }
        for product in [0x0ce6, 0x0df2] {
            assert_eq!(
                identify_controller(0x054c, product),
                Some(ControllerModel::DualSense)
            );
        }
        assert_eq!(identify_controller(0x1234, 0x05c4), None);
        assert_eq!(identify_controller(0x054c, 0xffff), None);
    }

    #[test]
    fn identifies_usb_and_bluetooth_report_paths() {
        let report = [0x01, 127, 127, 127, 127, 0, 0, 0, 127, 127, 0, 0];
        let usb = parse_report(&report, 0x054c, 0x05c4, "DS4", "USB").unwrap();
        let bluetooth = parse_report(&report, 0x054c, 0x05c4, "DS4", "Bluetooth").unwrap();
        assert_eq!(usb.transport, Some(ControllerTransport::Usb));
        assert_eq!(bluetooth.transport, Some(ControllerTransport::Bluetooth));
    }

    #[test]
    fn simulated_or_unidentified_states_never_receive_output() {
        assert!(!may_send_hid_output(&PadState::default()));
        assert!(!may_send_hid_output(&PadState {
            physical: true,
            ..Default::default()
        }));
        assert!(may_send_hid_output(&PadState {
            physical: true,
            model: Some(ControllerModel::DualShock4),
            ..Default::default()
        }));
    }

    #[test]
    fn parses_ds4_usb_sticks_triggers_and_buttons() {
        let report = [
            0x01, 128, 255, 64, 127, 0x20, 0x40, 0x01, 128, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0,
        ];
        let state = parse_report(&report, 0x054c, 0x05c4, "DualShock 4", "USB").unwrap();
        assert!((state.sticks[0] - 0.0039).abs() < 0.001);
        assert_eq!(state.sticks[1], -1.0);
        assert!((state.triggers[0] - 128.0 / 255.0).abs() < 0.001);
        assert_eq!(state.triggers[1], 1.0);
        assert_eq!(state.buttons, 0x014020);
        assert!(state.received_report);
    }

    #[test]
    fn button_press_and_release_update_immediately() {
        let mut pressed = [0u8; 24];
        pressed[0] = 0x01;
        pressed[5] = 0x20;
        let mut released = pressed;
        released[5] = 0;

        let down = parse_report(&pressed, 0x054c, 0x05c4, "DualShock 4", "USB").unwrap();
        let up = parse_report(&released, 0x054c, 0x05c4, "DualShock 4", "USB").unwrap();

        assert_ne!(down.buttons, up.buttons);
        assert_eq!(down.buttons & 0x20, 0x20);
        assert_eq!(up.buttons & 0x20, 0);
    }

    #[test]
    fn polling_budget_is_below_visual_frame_budget() {
        const UI_REPAINT_BUDGET_MS: i32 = 8;
        let hid_plus_loop = HID_READ_TIMEOUT_MS as i32 + MONITOR_LOOP_IDLE_MS as i32;
        assert!(hid_plus_loop < UI_REPAINT_BUDGET_MS);
        assert!(HID_READ_TIMEOUT_MS <= 1);
        assert!(MONITOR_LOOP_IDLE_MS <= 1);
    }

    #[test]
    fn ds4_usb_output_sets_independent_motors_and_rgb() {
        let profile = Profile {
            rumble: 0.5,
            rumble_large: 1.0,
            rumble_small: 0.25,
            lightbar: [12, 34, 56],
            ..Profile::default()
        };
        let report = ds4_usb_output_report(&profile, true);

        assert_eq!(&report[..9], &[0x05, 0x07, 0x04, 0x00, 32, 128, 12, 34, 56]);
        assert!(report[9..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn ds4_bluetooth_report_contains_motors_rgb_and_crc() {
        let profile = Profile {
            rumble: 0.5,
            rumble_large: 1.0,
            rumble_small: 0.25,
            lightbar: [12, 34, 56],
            ..Profile::default()
        };
        let report = ds4_bluetooth_report(&ds4_usb_output_report(&profile, true));
        assert_eq!(
            &report[..12],
            &[0x11, 0xc0, 0, 7, 4, 0, 32, 128, 12, 34, 56, 0]
        );
        assert!(report[12..74].iter().all(|byte| *byte == 0));
        // Independently calculated with the standard CRC32 implementation.
        assert_eq!(&report[74..], &0x2ff5_a16eu32.to_le_bytes());
        let stop = ds4_bluetooth_report(&ds4_stop_report(profile.lightbar));
        assert_eq!(&stop[6..11], &[0, 0, 12, 34, 56]);
        assert_ne!(&stop[74..], &report[74..]);
    }

    #[test]
    fn zero_intensity_produces_the_exact_usb_stop_report() {
        let expected = [
            0x05, 0x07, 0x04, 0x00, 0x00, 0x00, 0x0b, 0x16, 0x21, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
        ];
        assert_eq!(ds4_stop_report([11, 22, 33]), expected);

        let disabled_profile = Profile {
            rumble: 0.0,
            lightbar: [11, 22, 33],
            ..Profile::default()
        };
        let disabled = ds4_usb_output_report(&disabled_profile, true);
        assert_eq!(disabled, expected);

        let startup = ds4_usb_output_report(&Profile::default(), false);
        assert_eq!(
            &startup[..9],
            &[0x05, 0x07, 0x04, 0x00, 0x00, 0x00, 80, 190, 255]
        );
    }

    #[test]
    fn startup_never_activates_motors_even_for_saved_rumble_values() {
        let saved_profile = Profile {
            rumble: 1.0,
            rumble_large: 1.0,
            rumble_small: 1.0,
            ..Profile::default()
        };
        let report = ds4_usb_output_report(&saved_profile, false);
        assert_eq!(&report[4..6], &[0, 0]);
    }

    #[test]
    fn motor_intensities_are_proportional_and_maximum_is_full_scale() {
        let intermediate = Profile {
            rumble: 0.5,
            rumble_large: 0.75,
            rumble_small: 0.5,
            ..Profile::default()
        };
        let report = ds4_usb_output_report(&intermediate, true);
        assert_eq!(&report[4..6], &[64, 96]);

        let maximum = Profile {
            rumble: 1.0,
            rumble_large: 1.0,
            rumble_small: 1.0,
            ..Profile::default()
        };
        assert_eq!(&ds4_usb_output_report(&maximum, true)[4..6], &[255, 255]);
    }

    #[test]
    fn ds4_usb_output_clamps_non_finite_and_out_of_range_intensity() {
        let profile = Profile {
            rumble: 1.5,
            rumble_large: f32::NAN,
            rumble_small: -1.0,
            ..Profile::default()
        };
        let report = ds4_usb_output_report(&profile, true);

        assert_eq!(report[4], 0);
        assert_eq!(report[5], 0);
    }

    #[test]
    fn test_vibration_starts_on_press_stops_on_release_and_times_out() {
        let now = Instant::now();
        let mut timer = RumbleTestTimer::default();
        assert!(timer.update(true, now));
        assert!(!timer.update(false, now + Duration::from_millis(50)));
        assert!(!timer.update(false, now + Duration::from_millis(60)));

        assert!(timer.update(true, now + Duration::from_millis(100)));
        assert!(!timer.update(true, now + Duration::from_secs(3)));
        assert!(!timer.update(true, now + Duration::from_secs(4)));
        assert!(!timer.update(false, now + Duration::from_secs(4)));
        assert!(timer.update(true, now + Duration::from_secs(5)));
    }

    #[test]
    fn tab_changes_do_not_enable_rumble_without_a_test_press() {
        let mut timer = RumbleTestTimer::default();
        let now = Instant::now();
        for _page in ["Controller", "Profiles", "Mapping", "Settings", "Info"] {
            assert!(!timer.update(false, now));
        }
        assert_eq!(
            &ds4_usb_output_report(&Profile::default(), false)[4..6],
            &[0, 0]
        );
    }

    #[test]
    fn rejects_incomplete_reports() {
        assert!(parse_report(&[0x01, 127, 127], 0x054c, 0x05c4, "DualShock 4", "USB").is_none());
    }
}
