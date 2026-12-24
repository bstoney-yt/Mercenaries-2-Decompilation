//! Finding a pad under `/dev/input` and reading it, on a thread of its
//! own: opening, closing and reading an event device can all take a while,
//! and none of it is the game frame's to wait for.
//!
//! The ioctls are `linux/input.h`'s reads. A pad the user may not open
//! (no `uaccess` from udev and not in the `input` group) is not seen.

use std::collections::HashSet;
use std::ffi::{c_int, c_ulong};
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, PoisonError};
use std::time::Duration;

use super::codes::{EV_ABS, EV_KEY};
use super::{AbsBits, Device, KeyBits, Layout, follow, ioctl_read};
use crate::xinput::PadState;

unsafe extern "C" {
    /// `ioctl(2)`, from the C library the standard library links.
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
}

/// How long between looks for a pad while there is none.
const SCAN_EVERY: Duration = Duration::from_secs(1);

/// The pad as last read, and what to call it.
static PAD: Mutex<Option<(PadState, String)>> = Mutex::new(None);
static START: Once = Once::new();

fn latest() -> Option<(PadState, String)> {
    // The first call starts the reader. Without a thread there is no pad.
    START.call_once(|| {
        if let Err(e) = std::thread::Builder::new()
            .name("pad".to_owned())
            .spawn(run)
        {
            eprintln!("pad: no reader thread: {e}");
        }
    });
    PAD.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

pub(crate) fn poll() -> Option<PadState> {
    latest().map(|(state, _)| state)
}

pub(crate) fn name() -> Option<String> {
    latest().map(|(_, name)| name)
}

fn set(pad: Option<(PadState, String)>) {
    *PAD.lock().unwrap_or_else(PoisonError::into_inner) = pad;
}

/// Looks for a pad, follows it until it goes, and looks again.
fn run() {
    // Devices already seen to be no pad, by path and inode (a new device
    // on the same path is a new inode).
    let mut others = HashSet::new();
    loop {
        match find(&mut others) {
            Some((path, mut file, mut device)) => {
                let name = format!("{} ({})", device_name(&file), path.display());
                follow(&mut file, &mut device, sync, |state| {
                    set(Some((state, name.clone())));
                });
                set(None);
            }
            None => std::thread::sleep(SCAN_EVERY),
        }
    }
}

/// The lowest-numbered event device that is a gamepad.
fn find(others: &mut HashSet<(PathBuf, u64)>) -> Option<(PathBuf, File, Device)> {
    let mut nodes: Vec<(u32, PathBuf)> = fs::read_dir("/dev/input")
        .ok()?
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let number = event_number(&path)?;
            Some((number, path))
        })
        .collect();
    nodes.sort();
    for (_, path) in nodes {
        let Ok(inode) = fs::metadata(&path).map(|m| m.ino()) else {
            continue;
        };
        let id = (path, inode);
        if others.contains(&id) {
            continue;
        }
        // Not remembered when it can't be opened: udev grants the access
        // just after the node appears.
        let Ok(file) = File::open(&id.0) else {
            continue;
        };
        match open_pad(&file) {
            Some(device) => return Some((id.0, file, device)),
            None => {
                others.insert(id);
            }
        }
    }
    None
}

/// The `N` of `.../eventN`.
fn event_number(path: &Path) -> Option<u32> {
    path.file_name()?
        .to_str()?
        .strip_prefix("event")?
        .parse()
        .ok()
}

/// One of the `EVIOCG*` reads into `out`; false when the kernel refuses.
fn read<const N: usize>(file: &File, nr: u8, out: &mut [u8; N]) -> bool {
    let request = c_ulong::from(ioctl_read(nr, N));
    // SAFETY: the request is a read ('_IOC_READ') that carries `N`, so the
    // kernel writes at most `N` bytes to `out`, which is valid and writable
    // for that many, and keeps no pointer. The descriptor is open for the
    // call.
    unsafe { ioctl(file.as_raw_fd(), request, out.as_mut_ptr()) >= 0 }
}

/// The device as a gamepad, with its ranges and state, if it is one.
fn open_pad(file: &File) -> Option<Device> {
    let mut keys: KeyBits = [0; size_of::<KeyBits>()];
    let mut abs: AbsBits = [0; size_of::<AbsBits>()];
    // EVIOCGBIT(EV_KEY) and EVIOCGBIT(EV_ABS): 0x20 + the event type.
    if !read(file, 0x20 + EV_KEY as u8, &mut keys) || !read(file, 0x20 + EV_ABS as u8, &mut abs) {
        return None;
    }
    let mut device = Device::new(Layout::of(&keys, &abs)?);
    sync(file, &mut device);
    Some(device)
}

/// Reads the keys down (`EVIOCGKEY`) and each axis's limits and value
/// (`EVIOCGABS`).
fn sync(file: &File, device: &mut Device) {
    let mut keys: KeyBits = [0; size_of::<KeyBits>()];
    if read(file, 0x18, &mut keys) {
        device.keys = keys;
    }
    for code in device.layout.axes() {
        // struct input_absinfo: value, minimum, maximum, fuzz, flat and
        // resolution, each 32 bits.
        let mut info = [0u8; 24];
        if read(file, 0x40 + code as u8, &mut info) {
            let at =
                |i: usize| i32::from_ne_bytes([info[i], info[i + 1], info[i + 2], info[i + 3]]);
            let axis = &mut device.axes[usize::from(code)];
            (axis.value, axis.min, axis.max) = (at(0), at(4), at(8));
        }
    }
}

/// `EVIOCGNAME`.
fn device_name(file: &File) -> String {
    let mut name = [0u8; 128];
    if !read(file, 0x06, &mut name) {
        return "gamepad".to_owned();
    }
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    String::from_utf8_lossy(&name[..end]).into_owned()
}
