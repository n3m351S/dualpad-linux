use crate::{controller::PadState, profile::Profile};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io::{self, Write},
    mem::size_of,
    os::fd::AsRawFd,
    os::raw::{c_int, c_ulong},
    slice,
};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_Z: u16 = 2;
const ABS_RX: u16 = 3;
const ABS_RY: u16 = 4;
const ABS_RZ: u16 = 5;
const ABS_HAT0X: u16 = 16;
const ABS_HAT0Y: u16 = 17;
const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_WEST: u16 = 0x134;
const BTN_NORTH: u16 = 0x133;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_TL2: u16 = 0x138;
const BTN_TR2: u16 = 0x139;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_MODE: u16 = 0x13c;
const BTN_THUMBL: u16 = 0x13d;
const BTN_THUMBR: u16 = 0x13e;
const BTN_TOUCH: u16 = 0x14a;
const BTN_TRIGGER_HAPPY1: u16 = 0x2c0;

#[repr(C)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}
#[repr(C)]
struct UInputSetup {
    id: InputId,
    name: [i8; 80],
    ff_effects_max: u32,
}
#[repr(C)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}
#[repr(C)]
struct AbsSetup {
    code: u16,
    padding: u16,
    info: AbsInfo,
}
#[repr(C)]
struct InputEvent {
    time: libc::timeval,
    kind: u16,
    code: u16,
    value: i32,
}

pub struct VirtualPad {
    file: File,
    buttons: BTreeSet<u16>,
    axes: BTreeMap<u16, i32>,
}

impl VirtualPad {
    pub fn open() -> io::Result<Self> {
        let file = OpenOptions::new().write(true).open("/dev/uinput")?;
        let fd = file.as_raw_fd();
        ioctl_value(fd, iow(100, size_of::<c_int>()), EV_KEY as usize)?;
        ioctl_value(fd, iow(100, size_of::<c_int>()), EV_ABS as usize)?;
        ioctl_value(fd, iow(100, size_of::<c_int>()), EV_SYN as usize)?;
        for code in [
            BTN_SOUTH,
            BTN_EAST,
            BTN_WEST,
            BTN_NORTH,
            BTN_TL,
            BTN_TR,
            BTN_TL2,
            BTN_TR2,
            BTN_SELECT,
            BTN_START,
            BTN_MODE,
            BTN_THUMBL,
            BTN_THUMBR,
            BTN_TOUCH,
            BTN_TRIGGER_HAPPY1,
        ] {
            ioctl_value(fd, iow(101, size_of::<c_int>()), code as usize)?;
        }
        for code in [
            ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ, ABS_HAT0X, ABS_HAT0Y,
        ] {
            ioctl_value(fd, iow(103, size_of::<c_int>()), code as usize)?;
        }
        for (code, min, max) in [
            (ABS_X, -32768, 32767),
            (ABS_Y, -32768, 32767),
            (ABS_RX, -32768, 32767),
            (ABS_RY, -32768, 32767),
            (ABS_Z, 0, 255),
            (ABS_RZ, 0, 255),
            (ABS_HAT0X, -1, 1),
            (ABS_HAT0Y, -1, 1),
        ] {
            let setup = AbsSetup {
                code,
                padding: 0,
                info: AbsInfo {
                    value: 0,
                    minimum: min,
                    maximum: max,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            };
            ioctl_ptr(fd, iow(4, size_of::<AbsSetup>()), &setup)?;
        }
        let mut setup = UInputSetup {
            id: InputId {
                bustype: 0x03,
                vendor: 0x054c,
                product: 0x0ba0,
                version: 1,
            },
            name: [0; 80],
            ff_effects_max: 0,
        };
        for (to, from) in setup
            .name
            .iter_mut()
            .zip(b"DualPad Linux Virtual Controller\0".iter())
        {
            *to = *from as i8;
        }
        ioctl_ptr(fd, iow(3, size_of::<UInputSetup>()), &setup)?;
        ioctl_value(fd, io(b'U', 1), 0)?;
        Ok(Self {
            file,
            buttons: BTreeSet::new(),
            axes: BTreeMap::new(),
        })
    }

    pub fn emit(&mut self, state: Option<&PadState>, profile: &Profile) -> io::Result<()> {
        let mut desired_buttons = BTreeSet::new();
        let mut axes = BTreeMap::new();
        if let Some(state) = state {
            let left = crate::profile::apply_stick(
                state.sticks[0],
                state.sticks[1],
                profile.left_deadzone,
                profile.sensitivity,
                profile.curve,
            );
            let right = crate::profile::apply_stick(
                state.sticks[2],
                state.sticks[3],
                profile.right_deadzone,
                profile.sensitivity,
                profile.curve,
            );
            axes.insert(ABS_X, scale_axis(left.0));
            axes.insert(ABS_Y, scale_axis(-left.1));
            axes.insert(ABS_RX, scale_axis(right.0));
            axes.insert(ABS_RY, scale_axis(-right.1));
            axes.insert(
                ABS_Z,
                (state.triggers[0].clamp(0.0, 1.0) * 255.0).round() as i32,
            );
            axes.insert(
                ABS_RZ,
                (state.triggers[1].clamp(0.0, 1.0) * 255.0).round() as i32,
            );
            let hat = (state.buttons & 0x0f) as u8;
            let (hat_x, hat_y) = match hat {
                0 => (0, -1),
                1 => (1, -1),
                2 => (1, 0),
                3 => (1, 1),
                4 => (0, 1),
                5 => (-1, 1),
                6 => (-1, 0),
                7 => (-1, -1),
                _ => (0, 0),
            };
            axes.insert(ABS_HAT0X, hat_x);
            axes.insert(ABS_HAT0Y, hat_y);
            for mapping in &profile.mappings {
                if source_pressed(state, &mapping.control) {
                    if let Some(code) = target_button(&mapping.action, &mapping.control) {
                        desired_buttons.insert(code);
                    }
                }
            }
        } else {
            for code in [ABS_X, ABS_Y, ABS_RX, ABS_RY, ABS_HAT0X, ABS_HAT0Y] {
                axes.insert(code, 0);
            }
            axes.insert(ABS_Z, 0);
            axes.insert(ABS_RZ, 0);
        }
        for code in self
            .buttons
            .union(&desired_buttons)
            .copied()
            .collect::<Vec<_>>()
        {
            let was_down = self.buttons.contains(&code);
            let is_down = desired_buttons.contains(&code);
            if was_down != is_down {
                self.write_event(EV_KEY, code, i32::from(is_down))?;
            }
        }
        for (code, value) in axes {
            if self.axes.get(&code) != Some(&value) {
                self.write_event(EV_ABS, code, value)?;
                self.axes.insert(code, value);
            }
        }
        self.write_event(EV_SYN, SYN_REPORT, 0)?;
        self.buttons = desired_buttons;
        Ok(())
    }

    fn write_event(&mut self, kind: u16, code: u16, value: i32) -> io::Result<()> {
        let event = InputEvent {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            kind,
            code,
            value,
        };
        let bytes = unsafe {
            slice::from_raw_parts(
                &event as *const InputEvent as *const u8,
                size_of::<InputEvent>(),
            )
        };
        self.file.write_all(bytes)
    }
}

impl Drop for VirtualPad {
    fn drop(&mut self) {
        let _ = ioctl_value(self.file.as_raw_fd(), io(b'U', 2), 0);
    }
}

fn scale_axis(value: f32) -> i32 {
    (value.clamp(-1.0, 1.0) * 32767.0).round() as i32
}

fn source_pressed(state: &PadState, source: &str) -> bool {
    let first = state.buttons as u8;
    let second = (state.buttons >> 8) as u8;
    let third = (state.buttons >> 16) as u8;
    match source {
        "Square" => first & 0x10 != 0,
        "Cross" => first & 0x20 != 0,
        "Circle" => first & 0x40 != 0,
        "Triangle" => first & 0x80 != 0,
        "L1" => second & 0x01 != 0,
        "R1" => second & 0x02 != 0,
        "L2" => second & 0x04 != 0 || state.triggers[0] > 0.02,
        "R2" => second & 0x08 != 0 || state.triggers[1] > 0.02,
        "Share" => second & 0x10 != 0,
        "Options" => second & 0x20 != 0,
        "L3" => second & 0x40 != 0,
        "R3" => second & 0x80 != 0,
        "PS" => third & 0x01 != 0,
        "Touchpad" => third & 0x02 != 0,
        _ => false,
    }
}

fn target_button(action: &str, source: &str) -> Option<u16> {
    let action = if action == "Manter" { source } else { action };
    match action {
        "Cross" | "A" => Some(BTN_SOUTH),
        "Circle" | "B" => Some(BTN_EAST),
        "Square" | "X" => Some(BTN_WEST),
        "Triangle" | "Y" => Some(BTN_NORTH),
        "L1" | "LB" => Some(BTN_TL),
        "R1" | "RB" => Some(BTN_TR),
        "L2" | "LT" => Some(BTN_TL2),
        "R2" | "RT" => Some(BTN_TR2),
        "Share" | "Voltar" => Some(BTN_SELECT),
        "Options" | "Menu" => Some(BTN_START),
        "PS" => Some(BTN_MODE),
        "L3" => Some(BTN_THUMBL),
        "R3" => Some(BTN_THUMBR),
        "Touchpad" => Some(BTN_TOUCH),
        "Desativado" => None,
        _ => Some(BTN_TRIGGER_HAPPY1),
    }
}

fn iow(number: u8, size: usize) -> c_ulong {
    ioc(1, number, size)
}
fn io(kind: u8, number: u8) -> c_ulong {
    ((kind as c_ulong) << 8) | number as c_ulong
}
fn ioc(direction: c_ulong, number: u8, size: usize) -> c_ulong {
    (direction << 30) | ((size as c_ulong) << 16) | ((b'U' as c_ulong) << 8) | number as c_ulong
}

fn ioctl_value(fd: c_int, request: c_ulong, value: usize) -> io::Result<()> {
    let result = unsafe { libc::ioctl(fd, request, value as c_ulong) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn ioctl_ptr<T>(fd: c_int, request: c_ulong, value: &T) -> io::Result<()> {
    let result = unsafe { libc::ioctl(fd, request, value as *const T) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{source_pressed, target_button, PadState, BTN_EAST, BTN_SOUTH, BTN_WEST};

    #[test]
    fn sony_face_buttons_map_to_standard_gamepad_buttons() {
        assert_eq!(target_button("Cross", "Cross"), Some(BTN_SOUTH));
        assert_eq!(target_button("B", "Circle"), Some(BTN_EAST));
        assert_eq!(target_button("X", "Square"), Some(BTN_WEST));
        assert_eq!(target_button("Desativado", "Cross"), None);
    }

    #[test]
    fn physical_face_button_bits_are_recognized() {
        let state = PadState {
            buttons: 0x20,
            ..Default::default()
        };
        assert!(source_pressed(&state, "Cross"));
        assert!(!source_pressed(&state, "Circle"));
    }
}
