//! C-ABI harness: drives the core through the exported `retro_*` functions,
//! the way a libretro frontend does (v2.8.0, libretro audit §1-§2).
//!
//! # Why a harness and not method calls
//!
//! Every defect this release fixes lives at the C boundary: which environment
//! commands a frontend answers, what it is handed back in `retro_serialize`'s
//! buffer, which memory maps it still holds after `retro_unload_game`, whether a
//! panic reaches it. A test that calls `RustyNesLibretro`'s methods directly
//! goes around exactly that boundary, and cannot construct the
//! `rust_libretro` contexts anyway. So these tests stand in for the frontend:
//! an environment callback that can refuse `GET_GAME_INFO_EXT` and records
//! every `SET_MEMORY_MAPS`, plus the video / audio / input callbacks.
//!
//! # The shared-instance constraint
//!
//! `rust_libretro` keeps the core in one process-global instance, created on
//! the first `retro_get_system_info` and never replaced. Every test in this
//! module therefore shares one core, so each takes [`LOCK`] for its whole body
//! and leaves the core unloaded when it finishes. Tests elsewhere in the crate
//! build their own `RustyNesLibretro` and never touch the global instance.

use super::*;
use crate::tests::DescView;
use std::os::raw::{c_uint, c_void};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU32, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

/// The CC0 nestest image: a plain NROM cartridge with 2 KiB of WRAM mapped.
const NESTEST: &[u8] = include_bytes!("../../../tests/roms/nestest/nestest.nes");

/// Serializes every test in this module around the one global core.
static LOCK: Mutex<()> = Mutex::new(());
/// Runs the frontend's one-time setup exactly once per process.
static INIT: Once = Once::new();

/// Whether the fake frontend answers `RETRO_ENVIRONMENT_GET_GAME_INFO_EXT`.
static SUPPORT_EXT: AtomicBool = AtomicBool::new(true);
/// The `retro_game_info_ext` the fake frontend hands out when asked.
static EXT_INFO: AtomicPtr<RetroGameInfoExt> = AtomicPtr::new(std::ptr::null_mut());
/// Descriptor count of the most recent `SET_MEMORY_MAPS`, or -1 before any.
static LAST_MAP_LEN: AtomicI64 = AtomicI64::new(-1);
/// How many times the core has called `SET_MEMORY_MAPS`.
static MAP_SETS: AtomicU32 = AtomicU32::new(0);
/// Whether the fake light gun on every port reports its trigger held.
static TRIGGER: AtomicBool = AtomicBool::new(false);
/// The port whose light gun has it; `u32::MAX` for every one.
static TRIGGER_PORT: AtomicU32 = AtomicU32::new(u32::MAX);
/// Every line the core wrote through the fake frontend's log interface.
static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What the core asked the frontend to put on the screen.
static MESSAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The lines the core logged during the one-time start-up in [`frontend`]
/// (`retro_set_environment` through `retro_init`), kept apart because later
/// tests clear [`LOGGED`].
static STARTUP_LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// `input_poll` calls since the counter was last cleared.
static POLLS: AtomicU32 = AtomicU32::new(0);
/// `input_state` calls for `RETRO_DEVICE_JOYPAD` since last cleared.
static JOYPAD_READS: AtomicU32 = AtomicU32::new(0);
/// The port of every descriptor in the most recent `SET_INPUT_DESCRIPTORS`.
static DESCRIBED_PORTS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// `(port, id, description)` of every descriptor in the most recent
/// `SET_INPUT_DESCRIPTORS`.
static DESCRIBED: Mutex<Vec<(u32, u32, String)>> = Mutex::new(Vec::new());
/// Keys the core declared in its most recent declaration, whichever form
/// (`SET_VARIABLES` or `SET_CORE_OPTIONS_V2`).
static DECLARED_VARS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// How many times the core has called `SET_VARIABLES`.
static SET_VARIABLES_CALLS: AtomicU32 = AtomicU32::new(0);
/// How many times the core has called `SET_CORE_OPTIONS_V2`.
static SET_OPTIONS_V2_CALLS: AtomicU32 = AtomicU32::new(0);
/// `(key, value string)` of the most recent `SET_VARIABLES`.
static DECLARED_V0: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// The definitions of the most recent `SET_CORE_OPTIONS_V2`.
static DECLARED_V2: Mutex<Vec<V2Def>> = Mutex::new(Vec::new());
/// `(key, label)` of the categories of the most recent `SET_CORE_OPTIONS_V2`.
static DECLARED_CATEGORIES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// The core-options version the fake frontend reports
/// (`GET_CORE_OPTIONS_VERSION`); 2, a current `RetroArch`, unless a test
/// says otherwise. 0 refuses the query, as a frontend predating it does.
static CORE_OPTIONS_VERSION: AtomicU32 = AtomicU32::new(2);
/// The value the fake frontend reports for each option key it has one for
/// (`GET_VARIABLE`); a key absent here is refused. Leaked C strings, so the
/// pointer handed out stays valid after the lock is released.
static OPTION_VALUES: Mutex<Vec<(String, &'static CStr)>> = Mutex::new(Vec::new());

/// One `retro_core_option_v2_definition`, copied out of the call.
#[derive(Clone, Debug)]
struct V2Def {
    key: String,
    desc: String,
    info: String,
    category: String,
    default: String,
    /// `(value, label)`.
    values: Vec<(String, String)>,
}

/// A C string the core handed over, or `""` for null.
///
/// # Safety
///
/// `p` is null or a NUL-terminated string valid for the call.
unsafe fn text(p: *const std::ffi::c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: the caller's contract.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// Make the fake frontend report `value` for option `key`, and report a
/// change at the next `GET_VARIABLE_UPDATE`.
fn set_option(key: &str, value: &str) {
    let value: &'static CStr = Box::leak(
        std::ffi::CString::new(value)
            .expect("no NUL")
            .into_boxed_c_str(),
    );
    {
        let mut values = held(&OPTION_VALUES);
        values.retain(|(k, _)| k != key);
        values.push((key.to_owned(), value));
    }
    VARS_CHANGED.store(true, SeqCst);
}
/// Whether the fake video callback copies each frame into `LAST_FRAME`
/// (off by default: most tests do not look at the picture).
static KEEP_FRAME: AtomicBool = AtomicBool::new(false);
/// The last frame presented, as tightly packed XRGB8888 rows.
static LAST_FRAME: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Whether the fake frontend offers float audio
/// (`GET_AUDIO_SAMPLE_BATCH_FLOAT`); off, as in every released frontend.
static OFFER_FLOAT_AUDIO: AtomicBool = AtomicBool::new(false);
/// A frontend that fills in the callback and then answers `false`: the core
/// must take the answer, not the pointer.
static REFUSE_FLOAT_AFTER_FILLING: AtomicBool = AtomicBool::new(false);
/// Whether the audio callbacks record what they are sent.
static KEEP_AUDIO: AtomicBool = AtomicBool::new(false);
/// Samples sent through the `int16_t` batch callback while recording.
static I16_AUDIO: Mutex<Vec<i16>> = Mutex::new(Vec::new());
/// Samples sent through the float batch callback while recording.
static F32_AUDIO: Mutex<Vec<f32>> = Mutex::new(Vec::new());

/// The fake frontend's float batch callback.
unsafe extern "C" fn audio_batch_float(data: *const f32, frames: usize) -> usize {
    if KEEP_AUDIO.load(SeqCst) && !data.is_null() {
        // SAFETY: libretro.h: `data` holds `frames` stereo frames for the call.
        let samples = unsafe { std::slice::from_raw_parts(data, frames * 2) };
        held(&F32_AUDIO).extend_from_slice(samples);
    }
    frames
}

/// The RetroPad buttons held on each port, as a `RETRO_DEVICE_ID_JOYPAD_MASK`
/// bitmask (bit n = `RETRO_DEVICE_ID_JOYPAD_*` n).
static PADS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

/// The disk-control interface version the fake frontend reports.
static DISK_VERSION: AtomicU32 = AtomicU32::new(1);
/// `SET_DISK_CONTROL_INTERFACE` (v0) calls since last cleared.
static DISK_V0_SETS: AtomicU32 = AtomicU32::new(0);
/// `SET_DISK_CONTROL_EXT_INTERFACE` calls since last cleared.
static DISK_EXT_SETS: AtomicU32 = AtomicU32::new(0);
/// The callbacks of the most recent `SET_DISK_CONTROL_EXT_INTERFACE`.
static DISK_EXT: Mutex<Option<DiskExt>> = Mutex::new(None);

/// The parts of a `retro_disk_control_ext_callback` the tests call or check.
#[derive(Clone, Copy)]
struct DiskExt {
    get_num_images: retro_get_num_images_t,
    get_image_label: retro_get_image_label_t,
    get_image_path: retro_get_image_path_t,
    set_initial_image: retro_set_initial_image_t,
}

/// What the synthetic BIOS writes over side A's disk-info block: the block
/// code and signature unchanged (so the image still parses), then this
/// marker, then zeros to the block's 56 bytes.
const DISK_MARKER: &[u8] = b"RUSTYNES-NL03-DISK-SAVE";

/// The synthetic 8 KiB FDS BIOS (the real `disksys.rom` is Nintendo's and is
/// never committed). At reset it saves to the disk the way a game does,
/// through the drive registers, and then idles:
///
/// ```text
/// $E000  LDA #$01 / STA $4023     disk I/O on
///        LDA #$65 / STA $4025     read mode, motor on, CRC unit on
/// first: BIT $4030 / BPL first    the disk-info block's first byte goes by
///        LDA #$61 / STA $4025     write mode, from where the head is
///        LDY #0
/// pay:   LDA $E101,Y / STA $4024
/// wait:  BIT $4030 / BPL wait     the byte is on the disk
///        INY / CPY #55 / BNE pay
///        STA $4024                acknowledges that byte, as the BIOS does
///        LDA #$71 / STA $4025     the controller sends the block's CRC
/// low:   BIT $4030 / BPL low / STA $4024
/// high:  BIT $4030 / BPL high
///        LDA #$26 / STA $4025     motor off
/// idle:  JMP idle
/// $E080  RTI                      NMI / IRQ
/// $E100  the 56-byte block: $01 "*NINTENDO-HVC*" DISK_MARKER, zeros
/// ```
///
/// Reading the block's first byte puts the head on its second, wherever the
/// first gap ends, and the CRC unit has counted it, so the CRC sent at the end is
/// the block's. After a 50,000-cycle spin-up and 58 bytes at 149 cycles each
/// the write is done within three frames; stopping the motor puts it in the
/// disk image.
fn synthetic_bios() -> Vec<u8> {
    let mut bios = vec![0u8; 0x2000];
    let program: [u8; 0x43] = [
        0xA9, 0x01, 0x8D, 0x23, 0x40, // LDA #$01, STA $4023
        0xA9, 0x65, 0x8D, 0x25, 0x40, // LDA #$65, STA $4025
        0x2C, 0x30, 0x40, 0x10, 0xFB, // $E00A BIT $4030, BPL $E00A
        0xA9, 0x61, 0x8D, 0x25, 0x40, // LDA #$61, STA $4025
        0xA0, 0x00, // LDY #0
        0xB9, 0x01, 0xE1, 0x8D, 0x24, 0x40, // $E016 LDA $E101,Y, STA $4024
        0x2C, 0x30, 0x40, 0x10, 0xFB, // $E01C BIT $4030, BPL $E01C
        0xC8, 0xC0, 0x37, 0xD0, 0xF0, // INY, CPY #55, BNE $E016
        0x8D, 0x24, 0x40, // STA $4024
        0xA9, 0x71, 0x8D, 0x25, 0x40, // LDA #$71, STA $4025
        0x2C, 0x30, 0x40, 0x10, 0xFB, // $E02E BIT $4030, BPL $E02E
        0x8D, 0x24, 0x40, // STA $4024
        0x2C, 0x30, 0x40, 0x10, 0xFB, // $E036 BIT $4030, BPL $E036
        0xA9, 0x26, 0x8D, 0x25, 0x40, // LDA #$26, STA $4025
        0x4C, 0x40, 0xE0, // $E040 JMP $E040
    ];
    bios[..program.len()].copy_from_slice(&program);
    bios[0x80] = 0x40; // $E080: RTI
    let block = &mut bios[0x100..0x100 + 56];
    block[0] = 0x01;
    block[1..15].copy_from_slice(b"*NINTENDO-HVC*");
    block[15..15 + DISK_MARKER.len()].copy_from_slice(DISK_MARKER);
    // NMI $E080, RESET $E000, IRQ $E080.
    bios[0x1FFA..].copy_from_slice(&[0x80, 0xE0, 0x00, 0xE0, 0x80, 0xE0]);
    bios
}

/// A fwNES disk image with `sides` sides, each opening with the disk-info
/// block signature (the only part the loader requires).
fn synthetic_disk(sides: u8) -> &'static [u8] {
    const SIDE: usize = 65_500;
    let mut disk = vec![0u8; 16 + usize::from(sides) * SIDE];
    disk[..4].copy_from_slice(b"FDS\x1A");
    disk[4] = sides;
    for s in 0..usize::from(sides) {
        let base = 16 + s * SIDE;
        disk[base] = 0x01;
        disk[base + 1..base + 15].copy_from_slice(b"*NINTENDO-HVC*");
    }
    Box::leak(disk.into_boxed_slice())
}

/// The fake frontend's directories, created once per test process under the
/// OS temporary directory, with the synthetic BIOS in the system one. The C
/// strings are what `GET_*_DIRECTORY` hand out; they live for the process.
struct Dirs {
    system: std::ffi::CString,
    save: std::ffi::CString,
    save_path: std::path::PathBuf,
}

fn dirs() -> &'static Dirs {
    static DIRS: std::sync::OnceLock<Dirs> = std::sync::OnceLock::new();
    DIRS.get_or_init(|| {
        let root = std::env::temp_dir()
            .join("RustyNES")
            .join(format!("libretro-abi-{}", std::process::id()));
        let system = root.join("system");
        let save = root.join("saves");
        std::fs::create_dir_all(&system).expect("create the system directory");
        std::fs::create_dir_all(&save).expect("create the save directory");
        std::fs::write(system.join("disksys.rom"), synthetic_bios()).expect("write the BIOS");
        let c = |p: &std::path::Path| {
            std::ffi::CString::new(p.to_str().expect("UTF-8 temp path")).expect("no NUL")
        };
        Dirs {
            system: c(&system),
            save: c(&save),
            save_path: save,
        }
    })
}
/// Whether the next `GET_VARIABLE_UPDATE` reports a change (then clears).
static VARS_CHANGED: AtomicBool = AtomicBool::new(false);
/// The descriptors of the most recent `SET_MEMORY_MAPS`, copied out.
static LAST_MAP: Mutex<Vec<Desc>> = Mutex::new(Vec::new());

/// One `retro_memory_descriptor`, copied out of a `SET_MEMORY_MAPS` call so
/// a test can inspect it after the call returns.
#[derive(Clone, Debug)]
struct Desc {
    flags: u64,
    ptr: usize,
    offset: usize,
    start: usize,
    select: usize,
    len: usize,
    addrspace: String,
}

/// Lock a harness `Mutex`, ignoring poison: every test resets what it reads.
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The fake frontend's `retro_log_printf_t`.
///
/// libretro declares it variadic, and stable Rust cannot DEFINE a variadic
/// function, so this is a fixed-arity stand-in for the one shape the core
/// calls: `(level, "[RustyNES] %s\n", text)`. It is handed out only on x86_64,
/// where both the System V and the Windows x64 conventions pass those three
/// arguments in the same registers whether or not the callee is variadic; on
/// other targets the fake frontend refuses the command instead.
#[cfg(target_arch = "x86_64")]
unsafe extern "C" fn log_printf(
    _level: retro_log_level,
    fmt: *const std::ffi::c_char,
    text: *const std::ffi::c_char,
) {
    // SAFETY: the core passes two NUL-terminated strings valid for the call.
    let (fmt, text) = unsafe { (CStr::from_ptr(fmt), CStr::from_ptr(text)) };
    assert_eq!(fmt, c"[RustyNES] %s\n", "the format must stay a fixed %s");
    LOGGED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(text.to_string_lossy().into_owned());
}

/// Copy the descriptors of a `SET_MEMORY_MAPS` call out of the core's
/// memory, which is only valid for the duration of the call.
fn copy_descriptors(map: &retro_memory_map) -> Vec<Desc> {
    let mut descs = Vec::new();
    for i in 0..map.num_descriptors as usize {
        // SAFETY: `descriptors` holds `num_descriptors` entries for the
        // duration of the call; a count of zero never reads it.
        let d = unsafe { &*map.descriptors.add(i) };
        let addrspace = if d.addrspace.is_null() {
            String::new()
        } else {
            // SAFETY: a non-null `addrspace` is a NUL-terminated name.
            unsafe { CStr::from_ptr(d.addrspace) }
                .to_string_lossy()
                .into_owned()
        };
        descs.push(Desc {
            flags: d.flags,
            ptr: d.ptr as usize,
            offset: d.offset,
            start: d.start,
            select: d.select,
            len: d.len,
            addrspace,
        });
    }
    descs
}

// One arm per environment command the fake frontend answers: the whole
// frontend's behaviour in one table reads better than split across helpers.
#[allow(clippy::too_many_lines)]
unsafe extern "C" fn environment(cmd: c_uint, data: *mut c_void) -> bool {
    match cmd {
        RETRO_ENVIRONMENT_GET_GAME_INFO_EXT => {
            let info = EXT_INFO.load(SeqCst);
            if !SUPPORT_EXT.load(SeqCst) || info.is_null() || data.is_null() {
                return false;
            }
            // SAFETY: the core passes a `*mut *const RetroGameInfoExt` for this
            // command, and `info` is a leaked `Box` that is never freed.
            unsafe { *data.cast::<*const RetroGameInfoExt>() = info };
            true
        }
        #[cfg(target_arch = "x86_64")]
        RETRO_ENVIRONMENT_GET_LOG_INTERFACE => {
            if data.is_null() {
                return false;
            }
            // SAFETY: the core passes a `*mut retro_log_callback`. The
            // transmute gives the fixed-arity `log_printf` the variadic type
            // libretro declares; see its doc for why that holds on x86_64.
            unsafe {
                (*data.cast::<retro_log_callback>()).log = Some(std::mem::transmute::<
                    unsafe extern "C" fn(
                        retro_log_level,
                        *const std::ffi::c_char,
                        *const std::ffi::c_char,
                    ),
                    unsafe extern "C" fn(retro_log_level, *const std::ffi::c_char, ...),
                >(log_printf));
            }
            true
        }
        // A current frontend: joypads can be read as one bitmask.
        RETRO_ENVIRONMENT_GET_INPUT_BITMASKS => true,
        RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY => {
            if data.is_null() {
                return false;
            }
            // SAFETY: the core passes a `*mut *const c_char`; the string is
            // a process-lifetime `CString`.
            unsafe { *data.cast::<*const std::ffi::c_char>() = dirs().system.as_ptr() };
            true
        }
        RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY => {
            if data.is_null() {
                return false;
            }
            // SAFETY: as for the system directory.
            unsafe { *data.cast::<*const std::ffi::c_char>() = dirs().save.as_ptr() };
            true
        }
        RETRO_ENVIRONMENT_GET_DISK_CONTROL_INTERFACE_VERSION => {
            if data.is_null() {
                return false;
            }
            // SAFETY: the core passes a `*mut c_uint`.
            unsafe { *data.cast::<c_uint>() = DISK_VERSION.load(SeqCst) };
            true
        }
        RETRO_ENVIRONMENT_SET_DISK_CONTROL_INTERFACE => {
            DISK_V0_SETS.fetch_add(1, SeqCst);
            true
        }
        RETRO_ENVIRONMENT_SET_DISK_CONTROL_EXT_INTERFACE => {
            if data.is_null() || DISK_VERSION.load(SeqCst) == 0 {
                return false;
            }
            // SAFETY: the core passes a `*const retro_disk_control_ext_callback`
            // valid for the call; the function pointers in it are the core's
            // own `extern "C"` functions and live for the process.
            let ext = unsafe { &*data.cast::<retro_disk_control_ext_callback>() };
            *held(&DISK_EXT) = Some(DiskExt {
                get_num_images: ext.get_num_images,
                get_image_label: ext.get_image_label,
                get_image_path: ext.get_image_path,
                set_initial_image: ext.set_initial_image,
            });
            DISK_EXT_SETS.fetch_add(1, SeqCst);
            true
        }
        RETRO_ENVIRONMENT_SET_MESSAGE => {
            // SAFETY: the core passes a `retro_message` with a C string, both valid for the
            // duration of the call.
            let text = unsafe { std::ffi::CStr::from_ptr((*data.cast::<retro_message>()).msg) };
            let mut shown = MESSAGES.lock().unwrap_or_else(PoisonError::into_inner);
            shown.push(text.to_string_lossy().into_owned());
            true
        }
        RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS => {
            let mut ports = Vec::new();
            let mut named = Vec::new();
            let mut d = data.cast::<retro_input_descriptor>().cast_const();
            // SAFETY: the core passes an array terminated by an entry whose
            // `description` is null, valid for the duration of the call.
            unsafe {
                while !d.is_null() && !(*d).description.is_null() {
                    ports.push((*d).port);
                    let text = CStr::from_ptr((*d).description).to_string_lossy();
                    named.push(((*d).port, (*d).id, text.into_owned()));
                    d = d.add(1);
                }
            }
            *held(&DESCRIBED_PORTS) = ports;
            *held(&DESCRIBED) = named;
            true
        }
        RETRO_ENVIRONMENT_SET_VARIABLES => {
            let mut keys = Vec::new();
            let mut pairs = Vec::new();
            let mut v = data.cast::<retro_variable>().cast_const();
            // SAFETY: an array terminated by a null `key`, valid for the call.
            unsafe {
                while !v.is_null() && !(*v).key.is_null() {
                    keys.push(text((*v).key));
                    pairs.push((text((*v).key), text((*v).value)));
                    v = v.add(1);
                }
            }
            *held(&DECLARED_VARS) = keys;
            *held(&DECLARED_V0) = pairs;
            SET_VARIABLES_CALLS.fetch_add(1, SeqCst);
            true
        }
        c if c == RETRO_ENVIRONMENT_GET_AUDIO_SAMPLE_BATCH_FLOAT => {
            let refuse = REFUSE_FLOAT_AFTER_FILLING.load(SeqCst);
            if data.is_null() || !(OFFER_FLOAT_AUDIO.load(SeqCst) || refuse) {
                return false;
            }
            // SAFETY: the core passes a `*mut retro_audio_sample_float_callback`.
            unsafe { (*data.cast::<AudioSampleFloatCallback>()).batch = Some(audio_batch_float) };
            !refuse
        }
        RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION => {
            let version = CORE_OPTIONS_VERSION.load(SeqCst);
            if data.is_null() || version == 0 {
                return false;
            }
            // SAFETY: the core passes a `*mut c_uint`.
            unsafe { *data.cast::<c_uint>() = version };
            true
        }
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2 => {
            if data.is_null() || CORE_OPTIONS_VERSION.load(SeqCst) < 2 {
                return false;
            }
            let mut categories = Vec::new();
            let mut defs = Vec::new();
            // SAFETY: the core passes a `*const retro_core_options_v2` whose
            // two arrays are terminated by an entry with a null `key`, and each
            // definition's values by an entry with a null `value`; all valid
            // for the call.
            unsafe {
                let options = &*data.cast::<retro_core_options_v2>();
                let mut c = options.categories.cast_const();
                while !c.is_null() && !(*c).key.is_null() {
                    categories.push((text((*c).key), text((*c).desc)));
                    c = c.add(1);
                }
                let mut d = options.definitions.cast_const();
                while !d.is_null() && !(*d).key.is_null() {
                    let def = &*d;
                    let values = def
                        .values
                        .iter()
                        .take_while(|v| !v.value.is_null())
                        .map(|v| (text(v.value), text(v.label)))
                        .collect();
                    defs.push(V2Def {
                        key: text(def.key),
                        desc: text(def.desc),
                        info: text(def.info),
                        category: text(def.category_key),
                        default: text(def.default_value),
                        values,
                    });
                    d = d.add(1);
                }
            }
            *held(&DECLARED_VARS) = defs.iter().map(|d| d.key.clone()).collect();
            *held(&DECLARED_V2) = defs;
            *held(&DECLARED_CATEGORIES) = categories;
            SET_OPTIONS_V2_CALLS.fetch_add(1, SeqCst);
            // libretro.h: the return value says whether categories are shown.
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            if data.is_null() {
                return false;
            }
            // SAFETY: the core passes a `*mut retro_variable` whose `key` is a
            // NUL-terminated string; `value` is set to a leaked C string.
            unsafe {
                let var = &mut *data.cast::<retro_variable>();
                if var.key.is_null() {
                    return false;
                }
                let key = text(var.key);
                let Some(value) = held(&OPTION_VALUES)
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| *v)
                else {
                    return false;
                };
                var.value = value.as_ptr();
            }
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
            if data.is_null() {
                return false;
            }
            // SAFETY: the core passes a `*mut bool`.
            unsafe { *data.cast::<bool>() = VARS_CHANGED.swap(false, SeqCst) };
            true
        }
        RETRO_ENVIRONMENT_SET_MEMORY_MAPS => {
            if data.is_null() {
                return false;
            }
            // SAFETY: the core passes a `*const retro_memory_map` for this
            // command, valid for the duration of the call.
            let map = unsafe { &*data.cast::<retro_memory_map>() };
            LAST_MAP_LEN.store(i64::from(map.num_descriptors), SeqCst);
            MAP_SETS.fetch_add(1, SeqCst);
            *held(&LAST_MAP) = copy_descriptors(map);
            true
        }
        // Every other command is refused, which is what a minimal frontend
        // does; the core has to cope with that anyway.
        _ => false,
    }
}

unsafe extern "C" fn video(data: *const c_void, width: c_uint, height: c_uint, pitch: usize) {
    if !KEEP_FRAME.load(SeqCst) || data.is_null() {
        return;
    }
    let len = pitch * height as usize;
    // SAFETY: libretro.h: `data` holds `height` rows of `pitch` bytes for
    // the duration of the call; only `width * 4` bytes of each row are
    // pixels (XRGB8888), and all of it is readable.
    let frame = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len) };
    let mut out = Vec::with_capacity(width as usize * 4 * height as usize);
    for row in frame.chunks(pitch) {
        out.extend_from_slice(&row[..width as usize * 4]);
    }
    *held(&LAST_FRAME) = out;
}
unsafe extern "C" fn audio_batch(data: *const i16, frames: usize) -> usize {
    if KEEP_AUDIO.load(SeqCst) && !data.is_null() {
        // SAFETY: libretro.h: `data` holds `frames` stereo frames for the call.
        let samples = unsafe { std::slice::from_raw_parts(data, frames * 2) };
        held(&I16_AUDIO).extend_from_slice(samples);
    }
    frames
}
unsafe extern "C" fn audio_sample(_: i16, _: i16) {}
unsafe extern "C" fn input_poll() {
    POLLS.fetch_add(1, SeqCst);
}
unsafe extern "C" fn input_state(port: c_uint, device: c_uint, _: c_uint, id: c_uint) -> i16 {
    if device == RETRO_DEVICE_JOYPAD {
        JOYPAD_READS.fetch_add(1, SeqCst);
        if id == RETRO_DEVICE_ID_JOYPAD_MASK {
            let mask = PADS.get(port as usize).map_or(0, |p| p.load(SeqCst));
            // The bitmask is 16 bits wide; libretro returns it as `int16_t`.
            return (mask as u16).cast_signed();
        }
    }
    i16::from(
        device == RETRO_DEVICE_LIGHTGUN
            && id == RETRO_DEVICE_ID_LIGHTGUN_TRIGGER
            && TRIGGER.load(SeqCst)
            && [port, u32::MAX].contains(&TRIGGER_PORT.load(SeqCst)),
    )
}

/// Take the lock and make sure the frontend's one-time setup has run.
fn frontend() -> MutexGuard<'static, ()> {
    // A test that panicked while holding the lock poisons it; the state it
    // protects is reset by each test, so the poison carries no information.
    let guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    INIT.call_once(|| {
        // SAFETY: the calls a libretro frontend makes before loading content,
        // in the order libretro.h documents. `retro_get_system_info` first:
        // it is what creates `rust_libretro`'s global instance.
        unsafe {
            let mut info = std::mem::zeroed::<retro_system_info>();
            rust_libretro::retro_get_system_info(&raw mut info);
            rust_libretro::retro_set_environment(Some(environment));
            rust_libretro::retro_set_video_refresh(Some(video));
            rust_libretro::retro_set_audio_sample(Some(audio_sample));
            rust_libretro::retro_set_audio_sample_batch(Some(audio_batch));
            rust_libretro::retro_set_input_poll(Some(input_poll));
            rust_libretro::retro_set_input_state(Some(input_state));
            rust_libretro::retro_init();
        }
        let startup = held(&LOGGED).clone();
        *held(&STARTUP_LOGGED) = startup;
    });
    SUPPORT_EXT.store(true, SeqCst);
    TRIGGER.store(false, SeqCst);
    DISK_VERSION.store(1, SeqCst);
    SERIALIZE_BUFFER_GROWTHS.store(0, SeqCst);
    for pad in &PADS {
        pad.store(0, SeqCst);
    }
    KEEP_FRAME.store(false, SeqCst);
    OFFER_FLOAT_AUDIO.store(false, SeqCst);
    REFUSE_FLOAT_AFTER_FILLING.store(false, SeqCst);
    KEEP_AUDIO.store(false, SeqCst);
    // No option set: the core reads every one as its default at the next
    // load, whatever an earlier test chose.
    held(&OPTION_VALUES).clear();
    VARS_CHANGED.store(false, SeqCst);
    guard
}

/// Load `rom` as a frontend would, answering `GET_GAME_INFO_EXT` or not.
fn load(rom: &'static [u8], answer_ext: bool) -> bool {
    let ext = Box::new(RetroGameInfoExt {
        full_path: std::ptr::null(),
        archive_path: std::ptr::null(),
        archive_file: std::ptr::null(),
        dir: std::ptr::null(),
        name: std::ptr::null(),
        ext: c"nes".as_ptr(),
        meta_data: std::ptr::null(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        file_in_archive: false,
        persistent_data: false,
    });
    // Leaked on purpose: the frontend owns this for the rest of the process.
    EXT_INFO.store(Box::into_raw(ext), SeqCst);
    SUPPORT_EXT.store(answer_ext, SeqCst);
    // The real struct, which the vendored `rust-libretro-sys` defines by hand:
    // the crates.io binding reduced it to one opaque byte (libretro audit L-1.2,
    // `vendor/rust-libretro-sys/VENDORED.md`).
    let game = retro_game_info {
        path: std::ptr::null(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    // SAFETY: `game` and the ROM bytes outlive the call.
    unsafe { rust_libretro::retro_load_game(&raw const game) }
}

/// The nestest image on disk, for loads that pass only a path.
const NESTEST_PATH: &CStr = match CStr::from_bytes_with_nul(
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/roms/nestest/nestest.nes\0"
    )
    .as_bytes(),
) {
    Ok(path) => path,
    Err(_) => panic!("the path literal carries its own NUL"),
};

/// Load as a frontend that answers `GET_GAME_INFO_EXT` with a path but no
/// data, and passes the standard `retro_game_info` the same way.
fn load_path_only(path: &'static CStr) -> bool {
    let ext = Box::new(RetroGameInfoExt {
        full_path: path.as_ptr(),
        archive_path: std::ptr::null(),
        archive_file: std::ptr::null(),
        dir: std::ptr::null(),
        name: std::ptr::null(),
        ext: c"nes".as_ptr(),
        meta_data: std::ptr::null(),
        data: std::ptr::null(),
        size: 0,
        file_in_archive: false,
        persistent_data: false,
    });
    // Leaked on purpose: the frontend owns this for the rest of the process.
    EXT_INFO.store(Box::into_raw(ext), SeqCst);
    SUPPORT_EXT.store(true, SeqCst);
    let game = retro_game_info {
        path: path.as_ptr(),
        data: std::ptr::null(),
        size: 0,
        meta: std::ptr::null(),
    };
    // SAFETY: `game` and the path outlive the call.
    unsafe { rust_libretro::retro_load_game(&raw const game) }
}

fn unload() {
    // SAFETY: a plain lifecycle call with no arguments.
    unsafe { rust_libretro::retro_unload_game() };
    for port in 0..4 {
        set_port(port, RETRO_DEVICE_JOYPAD);
    }
}

fn run_frame() {
    // SAFETY: a plain lifecycle call with no arguments.
    unsafe { rust_libretro::retro_run() };
}

fn serialize_size() -> usize {
    // SAFETY: a plain lifecycle call with no arguments.
    unsafe { rust_libretro::retro_serialize_size() }
}

fn serialize(buf: &mut [u8]) -> bool {
    // SAFETY: `buf` is valid for writes of `buf.len()` bytes for the call.
    unsafe { rust_libretro::retro_serialize(buf.as_mut_ptr().cast(), buf.len()) }
}

fn unserialize(buf: &[u8]) -> bool {
    // SAFETY: `buf` is valid for reads of `buf.len()` bytes for the call.
    unsafe { rust_libretro::retro_unserialize(buf.as_ptr().cast(), buf.len()) }
}

fn system_ram() -> *mut c_void {
    // SAFETY: a plain query; the pointer is only compared, never dereferenced.
    unsafe { rust_libretro::retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM) }
}

fn set_port(port: c_uint, device: c_uint) {
    // SAFETY: a plain lifecycle call; ports beyond the console's four are
    // ignored by the core.
    unsafe { rust_libretro::retro_set_controller_port_device(port, device) };
}

/// libretro audit §1.2 (L-1.2). A frontend that implements only the standard
/// `retro_load_game(const struct retro_game_info *)` refuses
/// `GET_GAME_INFO_EXT`, and the core must still load from the `game` it was
/// handed. Before v2.8.0 it returned "Frontend does not support
/// get_game_info_ext" and loaded nothing.
///
/// Two defects stood behind that, and this test needs both fixed: the core had
/// no fallback, and the `rust-libretro-sys` binding reduced `retro_game_info` to
/// an opaque byte, so there was nothing to fall back to. The binding is now a
/// vendored, patched copy.
#[test]
fn a_frontend_without_game_info_ext_still_loads_the_game() {
    let _frontend = frontend();
    assert!(
        load(NESTEST, false),
        "retro_load_game must fall back to the standard retro_game_info"
    );
    run_frame();
    unload();
}

/// Review on #556 (agy). A frontend that answers `GET_GAME_INFO_EXT` with a
/// path and no data got an error, although the standard `retro_game_info`
/// it also passes names a file the core can read. The unusable EXT answer is
/// now treated as no answer.
#[test]
fn an_ext_answer_without_data_falls_back_to_the_game_path() {
    let _frontend = frontend();
    assert!(
        load_path_only(NESTEST_PATH),
        "an EXT answer with no data must fall through to retro_game_info::path"
    );
    run_frame();
    unload();
}

/// Review on #556 (agy). Every message the core writes goes to the frontend's
/// log interface when it offers one; before, all of them went to stderr,
/// which `RetroArch` does not put in its own log.
#[cfg(target_arch = "x86_64")]
#[test]
fn messages_reach_the_frontends_log_interface() {
    let _frontend = frontend();
    LOGGED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    assert!(load(NESTEST, true));
    unload();
    let logged = LOGGED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        logged.iter().any(|line| line.starts_with("Loading ")),
        "the load message must reach the frontend's log, got {logged:?}"
    );
}

/// v3.7.4 (`T-LIBRETRO-NOTICES`): at start-up the core tells the frontend's
/// log, once, where the licence and the third-party notices are -- the core
/// archive the buildbot publishes carries nothing but the library, so this
/// line and the embedded texts (`notices`) are what a user can reach. A later
/// `retro_set_environment` (frontends call it again) must not repeat it.
#[cfg(target_arch = "x86_64")]
#[test]
fn startup_names_the_licence_and_the_notices_once() {
    let _frontend = frontend();
    let expected = crate::notices::startup_line();
    let startup = held(&STARTUP_LOGGED).clone();
    let hits = startup.iter().filter(|line| **line == expected).count();
    assert_eq!(
        hits, 1,
        "the start-up log must carry the notices line exactly once, got {startup:?}"
    );
    held(&LOGGED).clear();
    // SAFETY: a frontend may call `retro_set_environment` again at any time;
    // the callback is the harness's own, valid for the process.
    unsafe { rust_libretro::retro_set_environment(Some(environment)) };
    let again = held(&LOGGED).clone();
    assert!(
        !again.contains(&expected),
        "a second retro_set_environment repeated the notices line: {again:?}"
    );
}

/// libretro audit §2.5 (L-2.5). `rust-libretro`'s `retro_run` polls input
/// before calling `on_run`, and the core polled again; and it read each joypad
/// with 16 `input_state` calls where one bitmask read does. One frame of a
/// two-pad console must cost exactly one poll and two joypad reads.
#[test]
fn input_is_polled_once_and_read_as_one_bitmask_per_pad() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    POLLS.store(0, SeqCst);
    JOYPAD_READS.store(0, SeqCst);
    run_frame();
    assert_eq!(POLLS.load(SeqCst), 1, "input polled more than once a frame");
    assert_eq!(
        JOYPAD_READS.load(SeqCst),
        2,
        "one bitmask read per pad on a frontend that supports bitmasks"
    );
    unload();
}

/// Executive-summary claim (L-S1). Only port 0 had input descriptors, so
/// RetroArch's remap menu had no button names for player 2, for a Vs.
/// cabinet's second console, or for Four Score players 3 and 4.
#[test]
fn every_port_has_input_descriptors() {
    let _frontend = frontend();
    let ports = held(&DESCRIBED_PORTS).clone();
    // Exactly 32: the list must END at a null description. With the
    // `input_descriptors!` macro's `""` terminator (non-null) a frontend, and
    // this loop, ran past the array; a count above 32 is that overrun.
    assert_eq!(
        ports.len(),
        32,
        "4 ports x 8 buttons, then a null terminator"
    );
    for port in 0..4 {
        assert_eq!(
            ports.iter().filter(|&&p| p == port).count(),
            8,
            "port {port} should describe all 8 NES buttons: {ports:?}"
        );
    }
}

/// Executive-summary claim (L-S1). The core models the Four Score adapter
/// (`Nes::set_four_score`), but nothing in the libretro core could enable it,
/// so four-player games were two-player in RetroArch. A core option turns it
/// on, and then players 3 and 4 are read every frame.
#[test]
fn the_four_score_option_reads_players_three_and_four() {
    let _frontend = frontend();
    assert!(
        held(&DECLARED_VARS)
            .iter()
            .any(|k| k == "rustynes_four_score"),
        "the core must declare the Four Score option"
    );
    set_option("rustynes_four_score", "enabled");
    assert!(load(NESTEST, true));
    JOYPAD_READS.store(0, SeqCst);
    run_frame();
    let with_four_score = JOYPAD_READS.load(SeqCst);
    set_option("rustynes_four_score", "disabled");
    JOYPAD_READS.store(0, SeqCst);
    run_frame();
    let without = JOYPAD_READS.load(SeqCst);
    unload();
    assert_eq!(with_four_score, 4, "Four Score on: all four pads are read");
    assert_eq!(without, 2, "Four Score off again: two pads, as before");
}

/// A UNIF image of the committed CC0 nestest cartridge, built here rather than
/// read from a fixture.
///
/// v2.8.1's first version of the UNIF test included a `.unif` from
/// `tests/roms/nes-test-roms/`, which is gitignored: it existed on the machine
/// that wrote the test and nowhere else, so CI could not compile it (Copilot,
/// #557). Building the image from nestest needs no third-party file. Layout per
/// `rustynes_mappers::unif`: the 32-byte header (`UNIF`, revision, zeros),
/// then `MAPR` (the board name, NUL-terminated), `PRG0`, `CHR0` and `MIRR`.
fn nestest_as_unif() -> &'static [u8] {
    const PRG: usize = 16 * 1024;
    const CHR: usize = 8 * 1024;
    let prg = &NESTEST[16..16 + PRG];
    let chr = &NESTEST[16 + PRG..16 + PRG + CHR];
    let mut unif = Vec::new();
    unif.extend_from_slice(b"UNIF");
    unif.extend_from_slice(&7u32.to_le_bytes());
    unif.extend_from_slice(&[0; 24]);
    for (id, data) in [
        (b"MAPR", &b"NES-NROM-128\0"[..]),
        (b"PRG0", prg),
        (b"CHR0", chr),
        (b"MIRR", &[NESTEST[6] & 1][..]),
    ] {
        unif.extend_from_slice(id);
        unif.extend_from_slice(&u32::try_from(data.len()).expect("small").to_le_bytes());
        unif.extend_from_slice(data);
    }
    // Leaked once per test run: `load` hands the frontend a `'static` buffer.
    Box::leak(unif.into_boxed_slice())
}

/// libretro audit §3.4 (L-3.4b). The core declares `unf|unif` from v2.8.1;
/// this pins that it also LOADS one through the C ABI, so it does not declare
/// a format its load path refuses.
#[test]
fn a_unif_image_loads_through_the_c_abi() {
    let unif = nestest_as_unif();
    let _frontend = frontend();
    assert!(unif.starts_with(b"UNIF"), "the image is a UNIF container");
    assert!(load(unif, false), "a UNIF image must load");
    run_frame();
    unload();
}

/// libretro audit §2.1 and §2.2 (L-2.1, L-2.2). `retro_serialize_size` is read
/// once, but a Zapper plugged in mid-game grows the snapshot, so the frontend's
/// buffer was too small and every save state, rewind and run-ahead frame
/// failed. With headroom reserved, the state fits, the unused tail is zeroed
/// (the buffer is pre-filled with 0xAA to prove it), and the padded buffer
/// restores.
#[test]
fn save_states_fit_with_a_zapper_on_both_ports_and_restore_padded() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    for port in 0..2 {
        set_port(port, RETRO_DEVICE_LIGHTGUN);
    }
    TRIGGER.store(true, SeqCst);
    run_frame(); // attaches both Zappers to the bus
    let mut buf = vec![0xAA_u8; serialize_size()];
    let saved = serialize(&mut buf);
    assert!(
        saved,
        "a Zapper on both ports must fit in retro_serialize_size"
    );
    assert!(
        !buf.ends_with(&[0xAA]),
        "the unused tail must be zeroed, not left as the frontend's bytes"
    );
    run_frame();
    let restored = unserialize(&buf);
    assert!(
        restored,
        "a state padded out to retro_serialize_size must restore"
    );
    unload();
}

/// libretro audit §1.3 (L-1.3). The core hands the frontend raw pointers into
/// its WRAM, SRAM and CIRAM. RetroArch keeps those descriptors until the whole
/// core is torn down (`runloop_system_info_free`, reached from
/// `uninit_libretro_symbols`), not when content is closed, so after
/// `retro_unload_game` they pointed at freed memory. The core now replaces
/// them with an empty map first; RetroArch's handler frees the old
/// descriptors before reading the new count, so the empty map clears them.
#[test]
fn unloading_withdraws_the_memory_maps() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    assert!(
        LAST_MAP_LEN.load(SeqCst) >= 2,
        "loading registers at least WRAM and CIRAM"
    );
    unload();
    assert_eq!(
        LAST_MAP_LEN.load(SeqCst),
        0,
        "retro_unload_game must leave the frontend holding no descriptors"
    );
}

/// The memory-map pointers must stay valid across a restore: a restore that
/// reallocated WRAM would leave every registered descriptor dangling while
/// the game kept running. Pinned so a future snapshot change cannot do that
/// silently.
#[test]
fn registered_memory_stays_put_across_a_restore() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    run_frame();
    let before = system_ram();
    let mut buf = vec![0_u8; serialize_size()];
    assert!(serialize(&mut buf));
    run_frame();
    assert!(unserialize(&buf));
    let after = system_ram();
    assert!(!before.is_null());
    assert_eq!(before, after, "WRAM moved during a restore");
    unload();
}

/// Set the version byte of the LAST `CPU ` section in a serialized state. In
/// a single-console state that is the console's CPU section; in a dual
/// cabinet's container it is the SUB console's, which is decoded after the
/// main console has been applied.
fn reject_last_cpu_section(state: &mut [u8]) {
    let at = state
        .windows(4)
        .rposition(|w| w == b"CPU ")
        .expect("a CPU section");
    state[at + 4] = state[at + 4].wrapping_add(1);
}

/// Serialize, run on, try to unserialize the EARLY state with its last CPU
/// section rejected, and report (the call's result, whether a fresh serialize
/// equals the one taken just before the call).
fn a_rejected_unserialize(rom: &'static [u8]) -> (bool, bool) {
    assert!(load(rom, true));
    for _ in 0..10 {
        run_frame();
    }
    let size = serialize_size();
    let mut early = vec![0_u8; size];
    assert!(serialize(&mut early));
    for _ in 0..50 {
        run_frame();
    }
    let mut reference = vec![0_u8; size];
    assert!(serialize(&mut reference));
    reject_last_cpu_section(&mut early);
    let accepted = unserialize(&early);
    let mut after = vec![0_u8; size];
    assert!(serialize(&mut after));
    unload();
    (accepted, after == reference)
}

/// v2.9.0 re-audit NL-01 (core NC-03 / NC-05). `retro_unserialize` receives
/// every state a user loads — a slot file, a state from an older core, a
/// corrupt one — and routed it through `Nes::restore_quiet`, which had no
/// rollback: a state rejected at its CPU section returned `false` and left
/// the bus, PPU, APU and mapper from the file under the running game's CPU,
/// and RetroArch kept emulating that machine. For the Vs. `DualSystem`
/// cabinet a rejected SUB block left the main console restored. Both must
/// now return `false` AND leave the machine exactly as it was.
#[test]
fn a_rejected_unserialize_leaves_the_machine_as_it_was() {
    let _frontend = frontend();
    let (accepted, unchanged) = a_rejected_unserialize(NESTEST);
    assert!(
        !accepted,
        "a state with a rejected CPU section must not load"
    );
    assert!(unchanged, "a rejected unserialize changed the console");

    // nestest's PRG/CHR under a NES 2.0 Vs. DualSystem header (console type
    // Vs. System, byte-13 hardware type 5), as the re-audit's demonstration
    // built it. Leaked: `load` hands the bytes to the core as a frontend would.
    let mut dual = NESTEST.to_vec();
    dual[7] = 0x08 | 0x01;
    dual[13] = 0x50;
    let dual: &'static [u8] = Box::leak(dual.into_boxed_slice());
    let (accepted, unchanged) = a_rejected_unserialize(dual);
    assert!(
        !accepted,
        "a dual state with a rejected sub block must not load"
    );
    assert!(unchanged, "a rejected dual unserialize changed the cabinet");
}

/// v2.9.9 re-audit NL-11. v2.9.8 made every state from v2.9.7 and earlier
/// unloadable (`.rns` container epoch 3, ADR 0042), and the CHANGELOG promises
/// such a state is "refused with a clear error". `retro_unserialize` refused
/// it, but dropped the `SnapshotError` and returned a bare `false`, so the
/// frontend's log received nothing and the user saw only the frontend's own
/// generic failure. The refusal must now reach the log with the reason (the
/// format, and that older states have to be re-recorded), and a refusal for
/// any other reason must say why too. The machine stays as it was in both
/// cases (`a_rejected_unserialize_leaves_the_machine_as_it_was`).
/// NL-12 (v2.9.9 libretro re-audit): a serialize/unserialize round trip in
/// the middle of a run leaves the machine exactly where a run that never
/// restored is, so the next state serializes to the same bytes. Until the
/// APU section carried the resampler's synthesis state (APU v5) the two
/// differed in 24 bytes of filter state, which RetroArch's netplay CRC check
/// would report as a desync.
#[test]
fn a_mid_run_round_trip_serializes_like_a_straight_run() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    let size = serialize_size();
    for _ in 0..10 {
        run_frame();
    }
    let mut mid = vec![0_u8; size];
    assert!(serialize(&mut mid));
    assert!(unserialize(&mid));
    for _ in 0..10 {
        run_frame();
    }
    let mut restored = vec![0_u8; size];
    assert!(serialize(&mut restored));
    unload();

    assert!(load(NESTEST, true));
    for _ in 0..20 {
        run_frame();
    }
    let mut straight = vec![0_u8; size];
    assert!(serialize(&mut straight));
    unload();
    assert!(
        restored == straight,
        "a round trip at frame 10 changed the state at frame 20"
    );
}

/// v3.2.0: states are SLIM (`Nes::snapshot_core_into_slim`): no 240 KiB
/// framebuffer, which the next `retro_run` repaints. Restored into a FRESH
/// instance -- the run-ahead "second instance" shape, and a framebuffer that
/// starts blank -- the next frame's picture and state must equal a straight
/// run's. A pixel the frame did not repaint would stay blank and differ.
#[test]
fn a_slim_state_restored_into_a_fresh_instance_draws_the_same_next_frame() {
    let _frontend = frontend();
    KEEP_FRAME.store(true, SeqCst);
    assert!(load(NESTEST, true));
    let size = serialize_size();
    for _ in 0..10 {
        run_frame();
    }
    let mut mid = vec![0_u8; size];
    assert!(serialize(&mut mid));
    run_frame();
    let straight_frame = held(&LAST_FRAME).clone();
    let mut straight = vec![0_u8; size];
    assert!(serialize(&mut straight));
    unload();

    assert!(load(NESTEST, true));
    assert!(
        unserialize(&mid),
        "a slim state loads into a fresh instance"
    );
    run_frame();
    let restored_frame = held(&LAST_FRAME).clone();
    let mut restored = vec![0_u8; size];
    assert!(serialize(&mut restored));
    unload();
    KEEP_FRAME.store(false, SeqCst);

    assert!(!straight_frame.is_empty(), "fixture: a frame was captured");
    assert!(
        restored_frame == straight_frame,
        "the frame after a slim restore differs from a straight run's"
    );
    assert!(restored == straight, "and so does the state");
    assert!(
        size < 100_000,
        "states are slim (no framebuffer): {size} bytes"
    );
}

/// v3.2.0: a FULL state -- with the framebuffer, as v3.1.0's core wrote --
/// still loads: the PPU section's version byte marks which encoding it is.
/// Built here with `Nes::snapshot_core_into` on the same ROM, restored
/// through `retro_unserialize`, then read back: the state the core holds is
/// the one the full blob described.
#[test]
fn a_full_size_state_still_loads() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    let size = serialize_size();

    let mut nes = rustynes_core::Nes::from_rom(NESTEST).expect("nestest parses");
    for _ in 0..10 {
        nes.run_frame();
    }
    let mut full = Vec::new();
    nes.snapshot_core_into(&mut full);
    let mut slim = Vec::new();
    nes.snapshot_core_into_slim(&mut slim);
    assert!(
        full.len() > slim.len() + 200_000,
        "fixture: the full blob carries the framebuffer"
    );

    assert!(unserialize(&full), "a full-size state is accepted");
    let mut back = vec![0_u8; size];
    assert!(serialize(&mut back));
    unload();
    assert_eq!(
        &back[..slim.len()],
        &slim[..],
        "the restored machine is the one the full state described"
    );
}

#[cfg(target_arch = "x86_64")]
#[test]
fn a_refused_unserialize_logs_the_reason() {
    use rustynes_core::save_state::MIN_FORMAT_VERSION;
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    for _ in 0..10 {
        run_frame();
    }
    let size = serialize_size();
    let mut state = vec![0_u8; size];
    assert!(serialize(&mut state));
    // The container header: 8-byte magic, then the little-endian format.
    let mut old = state.clone();
    old[8..10].copy_from_slice(&(MIN_FORMAT_VERSION - 1).to_le_bytes());
    held(&LOGGED).clear();
    let old_accepted = unserialize(&old);
    let old_logged = held(&LOGGED).clone();

    let mut damaged = state;
    reject_last_cpu_section(&mut damaged);
    held(&LOGGED).clear();
    let damaged_accepted = unserialize(&damaged);
    let damaged_logged = held(&LOGGED).clone();
    unload();

    assert!(!old_accepted, "a pre-v2.9.8 state must not load");
    let old_line = old_logged.join("\n");
    assert!(
        old_line.contains("older RustyNES")
            && old_line.contains(&format!("format {}", MIN_FORMAT_VERSION - 1))
            && old_line.contains("re-record"),
        "an old state's refusal must name the format and the remedy, got {old_logged:?}"
    );
    assert!(!damaged_accepted, "a damaged state must not load");
    assert!(
        damaged_logged
            .iter()
            .any(|line| line.contains("save state refused") && line.contains("CPU ")),
        "any other refusal must carry the core's reason, got {damaged_logged:?}"
    );
}

/// v2.9.1 (NL-09): a Vs. `DualSystem` state now leaves `retro_serialize`
/// through `VsDualSystem::snapshot_into`. The test above only shows a state
/// being REFUSED; this one shows the frontend's own state coming back. Save
/// at frame 10, run 50 more, load the save, and a fresh save must equal it
/// byte for byte. Both consoles run the same program here, so this proves the
/// container's framing and lengths, not the order of the two blocks -- the
/// core's `snapshot_into_round_trips_into_a_fresh_cabinet` owns that.
#[test]
fn a_dual_cabinet_state_round_trips_through_the_abi() {
    let _frontend = frontend();
    let mut dual = NESTEST.to_vec();
    dual[7] = 0x08 | 0x01;
    dual[13] = 0x50;
    let dual: &'static [u8] = Box::leak(dual.into_boxed_slice());
    assert!(load(dual, true));
    for _ in 0..10 {
        run_frame();
    }
    let size = serialize_size();
    let mut saved = vec![0_u8; size];
    assert!(serialize(&mut saved));
    for _ in 0..50 {
        run_frame();
    }
    assert!(unserialize(&saved), "the cabinet's own state must load");
    let mut again = vec![0_u8; size];
    assert!(serialize(&mut again));
    unload();
    assert!(
        saved == again,
        "a loaded dual state must serialize back to itself"
    );
}

/// libretro audit §1.1 (L-1.1). A panic inside a frame used to cross the
/// `extern "C"` boundary and abort the frontend: in this test process it would
/// abort the test binary, which is what the mutation that removes
/// `contained` shows. Contained, `retro_run` returns, the core refuses further
/// emulation (poisoned), and the console is kept rather than dropped, so the
/// WRAM pointer the frontend holds still points at live memory. Reloading the
/// game clears the poison.
#[test]
fn a_panic_inside_a_frame_is_contained_and_the_memory_stays_valid() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    run_frame();
    let ram = system_ram();
    INJECT_PANIC_IN_RUN.store(true, SeqCst);
    run_frame();
    let mut buf = vec![0_u8; serialize_size()];
    assert!(
        !serialize(&mut buf),
        "a poisoned core must refuse to serialize"
    );
    // The report reaches the frontend's log and names the fault itself, not
    // only the callback it happened in (review on #556).
    #[cfg(target_arch = "x86_64")]
    {
        let logged = LOGGED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert!(
            logged
                .iter()
                .any(|line| line.contains("internal error in retro_run")
                    && line.contains("injected by the C-ABI harness")),
            "the contained panic and its message must be logged, got {logged:?}"
        );
    }
    assert_eq!(
        system_ram(),
        ram,
        "the console must be kept after a panic, not dropped under the frontend"
    );
    unload();
    assert!(
        load(NESTEST, true),
        "a reload must work after a contained panic"
    );
    run_frame();
    let mut buf = vec![0_u8; serialize_size()];
    assert!(serialize(&mut buf), "reloading must clear the poison");
    unload();
}

/// `retro_deinit` releases the core's buffers (libretro audit §1.4: the
/// instance itself is never freed by `rust-libretro`), and the core still
/// works after a fresh `retro_init`, which a frontend reusing a loaded library
/// does.
#[test]
fn the_core_works_again_after_deinit_and_init() {
    let _frontend = frontend();
    // SAFETY: plain lifecycle calls, in the order a frontend makes them.
    unsafe {
        rust_libretro::retro_deinit();
        // libretro.h: `retro_set_environment` comes before `retro_init`, and
        // a frontend re-initialising a loaded library repeats it. It is also
        // where the core re-fetches the log interface `retro_deinit` cleared,
        // so leaving it out would make the log test depend on test order.
        rust_libretro::retro_set_environment(Some(environment));
        rust_libretro::retro_init();
    }
    assert!(load(NESTEST, true));
    run_frame();
    let mut buf = vec![0_u8; serialize_size()];
    assert!(serialize(&mut buf));
    unload();
}

/// `retro_deinit` then the calls a frontend reusing the library makes before
/// its next load, so the shared core is usable by the next test.
fn deinit_and_reinit() {
    // SAFETY: plain lifecycle calls, in the order libretro.h documents
    // (`retro_set_environment` before `retro_init`).
    unsafe {
        rust_libretro::retro_deinit();
        rust_libretro::retro_set_environment(Some(environment));
        rust_libretro::retro_init();
    }
    for port in 0..4 {
        set_port(port, RETRO_DEVICE_JOYPAD);
    }
}

/// v2.9.2 audit AUD-16. libretro.h says `retro_unload_game` is "Called
/// before retro_deinit", but `on_deinit` already caters for a frontend that
/// skips it (it writes the FDS disk and drops the consoles). That path freed
/// WRAM / SRAM / CIRAM while the frontend still held the memory-map
/// descriptors pointing into them, the use-after-free `on_unload_game`
/// withdraws the maps to prevent (L-1.3). A conforming frontend, which
/// unloads first, must see no extra `SET_MEMORY_MAPS` at deinit.
#[test]
fn deinit_without_unload_withdraws_the_memory_maps() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    assert!(
        LAST_MAP_LEN.load(SeqCst) >= 2,
        "loading registers at least WRAM and CIRAM"
    );
    deinit_and_reinit();
    let left = LAST_MAP_LEN.load(SeqCst);

    // The conforming order: unload withdraws, deinit sends nothing more.
    assert!(load(NESTEST, true));
    unload();
    let sets = MAP_SETS.load(SeqCst);
    deinit_and_reinit();
    let sets_at_deinit = MAP_SETS.load(SeqCst) - sets;

    assert_eq!(
        left, 0,
        "retro_deinit without retro_unload_game must leave the frontend holding no descriptors"
    );
    assert_eq!(
        sets_at_deinit, 0,
        "after retro_unload_game, retro_deinit has nothing left to withdraw"
    );
}

/// v3.8.4: the same frontend asks for the save RAM of a game that is gone, one with two RAM
/// chips. The pointer was still that game's buffer, beside a size of 0.
#[test]
fn deinit_without_unload_leaves_no_save_ram_behind() {
    let _frontend = frontend();
    assert!(load(two_chip_rom(0), true));
    let save_ram = || {
        // SAFETY: plain queries of the ABI; the pointer is not read.
        unsafe {
            (
                rust_libretro::retro_get_memory_data(RETRO_MEMORY_SAVE_RAM).is_null(),
                rust_libretro::retro_get_memory_size(RETRO_MEMORY_SAVE_RAM),
            )
        }
    };
    assert_eq!(save_ram(), (false, 0x4000), "fixture");
    deinit_and_reinit();
    assert_eq!(save_ram(), (true, 0));
}

/// v2.9.2 audit AUD-17. `retro_serialize_size` is answered from a snapshot
/// taken at load, and that snapshot used to go into a throwaway `Vec`, so the
/// first `retro_serialize` -- the first run-ahead or rollback frame -- grew
/// `serialize_buffer` from nothing (about 260 KB, 645 KB for a cabinet)
/// during gameplay. Sized into `serialize_buffer` itself, with the
/// expansion-device headroom reserved, no serialize reallocates it: not the
/// first, and not after a Zapper grows the state on both ports.
#[test]
fn no_serialize_reallocates_the_buffer_sized_at_load() {
    let _frontend = frontend();
    let growths = || SERIALIZE_BUFFER_GROWTHS.load(SeqCst);

    assert!(load(NESTEST, true));
    let before = growths();
    let _ = state();
    let first = growths() - before;
    for port in 0..2 {
        set_port(port, RETRO_DEVICE_LIGHTGUN);
    }
    run_frame(); // attaches both Zappers: the largest single-console state
    let _ = state();
    let with_zappers = growths() - before - first;
    unload();

    let mut dual = NESTEST.to_vec();
    dual[7] = 0x08 | 0x01;
    dual[13] = 0x50;
    assert!(load(Box::leak(dual.into_boxed_slice()), true));
    let before = growths();
    let _ = state();
    let dual_first = growths() - before;
    unload();

    assert_eq!(first, 0, "the first serialize reallocated serialize_buffer");
    assert_eq!(
        with_zappers, 0,
        "a Zapper on both ports outgrew the reserved headroom"
    );
    assert_eq!(
        dual_first, 0,
        "a cabinet's first serialize reallocated serialize_buffer"
    );
}

/// An NES 2.0 image with a battery, of `prg` x 16 KiB of PRG-ROM and `chr` x 8 KiB of CHR-ROM.
/// Each 8 KiB bank is the same program, which counts in work RAM and through `$6000-$60FF`.
fn battery_image(mapper: u16, submapper: u8, prg: u8, chr: u8, ram: u8) -> &'static [u8] {
    let [lo, hi] = mapper.to_le_bytes();
    let mut rom = b"NES\x1A".to_vec();
    rom.extend_from_slice(&[prg, chr, lo << 4 | 0x02, lo & 0xF0 | 0x08]);
    rom.extend_from_slice(&[submapper << 4 | hi, 0, ram, if chr == 0 { 7 } else { 0 }]);
    rom.resize(16, 0);
    let mut bank = vec![0xEAu8; 0x2000];
    // INC $10 / LDX $10 / TXA / STA $6000,X / JMP $E000
    bank[..11].copy_from_slice(&[
        0xE6, 0x10, 0xA6, 0x10, 0x8A, 0x9D, 0x00, 0x60, 0x4C, 0x00, 0xE0,
    ]);
    bank[0x1F00] = 0x40;
    bank[0x1FFA..].copy_from_slice(&[0x00, 0xFF, 0x00, 0xE0, 0x00, 0xFF]);
    for _ in 0..usize::from(prg) * 2 {
        rom.extend_from_slice(&bank);
    }
    rom.resize(rom.len() + usize::from(chr) * 0x2000, 0);
    Box::leak(rom.into_boxed_slice())
}

/// Change every byte of the save RAM, as a game or a `.srm` may.
fn change_all_of_the_save() {
    let len = memory_size(RETRO_MEMORY_SAVE_RAM);
    let at = memory_data(RETRO_MEMORY_SAVE_RAM).cast::<u8>();
    if len > 0 {
        // SAFETY: the core keeps the save-RAM buffer alive and in place while the game is
        // loaded, its size was just asked, every caller holds `frontend()`, and the slice ends
        // with this block.
        let save = unsafe { std::slice::from_raw_parts_mut(at, len) };
        for byte in save {
            *byte ^= 0xFF;
        }
    }
}

/// v3.8.4. A frontend asks once how large a state is. Whatever a game has written since, its
/// state fits, and comes back: on every board, with all of its save changed.
#[test]
fn the_state_of_every_board_fits_whatever_was_written() {
    let _frontend = frontend();
    let mut boards = Vec::new();
    for mapper in 0..1024u16 {
        // The first shape that the board takes.
        for (submapper, prg, chr, ram) in [
            (0, 8, 16, 0x70),
            (0, 8, 0, 0x70),
            (0, 2, 1, 0x70),
            (0, 2, 2, 0x70),
            (0, 2, 4, 0x70),
            (0, 16, 0, 0x70),
            (0, 32, 0, 0),
            (1, 32, 0, 0),
        ] {
            if !load(battery_image(mapper, submapper, prg, chr, ram), true) {
                continue;
            }
            let size = serialize_size();
            run_frame();
            assert!(
                serialize(&mut vec![0; size]),
                "mapper {mapper}: at the start"
            );
            change_all_of_the_save();
            for _ in 0..3 {
                run_frame();
            }
            assert_eq!(serialize_size(), size, "mapper {mapper}: one size");
            let mut state = vec![0; size];
            assert!(
                serialize(&mut state),
                "mapper {mapper}, {prg}/{chr}: no room"
            );
            assert!(unserialize(&state), "mapper {mapper}");
            unload();
            boards.push(mapper);
        }
    }
    boards.dedup();
    assert!(boards.len() > 250, "{} boards", boards.len());
    assert!([30, 111, 595].iter().all(|flash| boards.contains(flash)));
}

/// The same of a disk, at each frame while the game writes to it and after.
#[test]
fn the_state_of_a_disk_game_fits_while_it_writes() {
    let _frontend = frontend();
    let disk = synthetic_disk(2);
    let file = synthetic_disk_save(disk);
    let _ = std::fs::remove_file(&file);
    assert!(load(disk, true));
    let size = serialize_size();
    let fits = (0..20).all(|_| {
        run_frame();
        serialize(&mut vec![0; size]) && serialize_size() == size
    });
    let wrote = contains(&state(), DISK_MARKER);
    unload();
    let _ = std::fs::remove_file(&file);
    assert!(fits);
    assert!(wrote, "fixture: the disk was written");
}

/// States from before v3.8.4 have no room for the flash chip behind them. One loads at its own
/// length, and also if a frontend fills it up with zeros to the size it was told.
#[test]
fn a_shorter_flash_state_loads() {
    let _frontend = frontend();
    for (mapper, submapper, prg) in [(111, 0, 2), (30, 1, 32)] {
        assert!(load(battery_image(mapper, submapper, prg, 0, 0), true));
        run_frame();
        let mut state = vec![0; serialize_size()];
        assert!(serialize(&mut state));
        // The state, the zeros of the room for devices, and the record, as they were.
        let chip = usize::from(prg) * 0x4000;
        let record = state.split_off(state.len() - crate::options::STATE_TRAILER_LEN);
        assert!(state[state.len() - chip..].iter().all(|&byte| byte == 0));
        state.truncate(state.len() - chip);
        state.extend_from_slice(&record);
        let now = system_ram_copy();
        run_frame();
        assert_ne!(system_ram_copy(), now, "fixture: the program counts");
        assert!(unserialize(&state), "mapper {mapper}");
        assert_eq!(system_ram_copy(), now, "mapper {mapper}");
        run_frame();
        state.resize(serialize_size(), 0);
        assert!(unserialize(&state), "mapper {mapper}: filled up");
        assert_eq!(system_ram_copy(), now, "mapper {mapper}: filled up");
        unload();
    }
}

/// The 2 KiB of work RAM as they are now.
fn system_ram_copy() -> Vec<u8> {
    // SAFETY: the pointer is the core's work RAM, 2 KiB long, alive while the game is loaded.
    unsafe { std::slice::from_raw_parts(system_ram().cast::<u8>(), 0x800).to_vec() }
}

/// A copy of nestest with its header edited by `edit`, leaked so `load` can
/// hand the frontend a `'static` buffer (one small leak per test).
fn nestest_with(edit: impl FnOnce(&mut Vec<u8>)) -> &'static [u8] {
    let mut rom = NESTEST.to_vec();
    edit(&mut rom);
    Box::leak(rom.into_boxed_slice())
}

/// nestest's PRG and CHR under an MMC1 NES 2.0 header whose byte 10 is
/// `prg_ram_byte` (low nibble volatile, high nibble battery-backed PRG-RAM,
/// each `64 << n` bytes), with the battery bit when `battery`. `0x7A` gives
/// 64 KiB + 8 KiB = 73,728 bytes, the size three commercial MMC1 dumps
/// expose (libretro re-audit NL-06); `0x0A` gives 64 KiB; `0x09` 32 KiB.
fn mmc1_with_prg_ram(prg_ram_byte: u8, battery: bool) -> &'static [u8] {
    let prg = &NESTEST[16..16 + 16 * 1024];
    let chr = &NESTEST[16 + 16 * 1024..16 + 24 * 1024];
    let mut rom = vec![0u8; 16];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 8; // 128 KiB PRG: nestest's 16 KiB, eight times
    rom[5] = 1; // 8 KiB CHR
    rom[6] = 0x10 | if battery { 0x02 } else { 0 }; // mapper 1
    rom[7] = 0x08; // NES 2.0
    rom[10] = prg_ram_byte;
    for _ in 0..8 {
        rom.extend_from_slice(prg);
    }
    rom.extend_from_slice(chr);
    Box::leak(rom.into_boxed_slice())
}

/// The CPU-space (blank `addrspace`) descriptor that starts at `$6000`.
fn cpu_window(descs: &[Desc]) -> Option<Desc> {
    descs
        .iter()
        .find(|d| d.addrspace.is_empty() && d.start == 0x6000)
        .cloned()
}

fn memory_size(id: c_uint) -> usize {
    // SAFETY: a plain query.
    unsafe { rust_libretro::retro_get_memory_size(id) }
}

fn memory_data(id: c_uint) -> *mut c_void {
    // SAFETY: a plain query; the pointer is only compared, never dereferenced.
    unsafe { rust_libretro::retro_get_memory_data(id) }
}

/// libretro re-audit NL-02. RetroArch writes `RETRO_MEMORY_SAVE_RAM` to a
/// `.srm` and loads it back after `retro_load_game`, so exposing work RAM
/// without a battery gave 581 images of the local corpus a save file the
/// hardware never had, and restored stale RAM on the next boot. nestest's
/// header has no battery bit: it must expose no save RAM, and no descriptor
/// may carry the `SAVE_RAM` flag. With the bit set, the same 8 KiB is save RAM.
#[test]
fn save_ram_is_exposed_only_for_a_battery_backed_cartridge() {
    let _frontend = frontend();

    assert!(load(NESTEST, true));
    let descs = held(&LAST_MAP).clone();
    let (size, data) = (
        memory_size(RETRO_MEMORY_SAVE_RAM),
        memory_data(RETRO_MEMORY_SAVE_RAM),
    );
    unload();
    assert_eq!(size, 0, "a cartridge without a battery has no save RAM");
    assert!(data.is_null(), "and no save-RAM pointer");
    assert!(
        descs
            .iter()
            .all(|d| d.flags & u64::from(RETRO_MEMDESC_SAVE_RAM) == 0),
        "no descriptor may be flagged SAVE_RAM: {descs:?}"
    );
    // The work RAM stays visible to cheats and RetroAchievements, as plain
    // memory at $6000.
    let window = cpu_window(&descs).expect("volatile PRG-RAM is still described at $6000");
    assert_eq!(window.len, 0x2000);

    let battery = nestest_with(|rom| rom[6] |= 0x02);
    assert!(load(battery, true));
    let descs = held(&LAST_MAP).clone();
    let size = memory_size(RETRO_MEMORY_SAVE_RAM);
    let data = memory_data(RETRO_MEMORY_SAVE_RAM);
    unload();
    assert_eq!(size, 0x2000, "a battery-backed cartridge exposes its 8 KiB");
    assert!(!data.is_null());
    let window = cpu_window(&descs).expect("save RAM is described at $6000");
    assert_ne!(
        window.flags & u64::from(RETRO_MEMDESC_SAVE_RAM),
        0,
        "and flagged as save RAM"
    );
}

/// v3.4.0 (`T-DATACH-EXT-EEPROM-BATTERY`). *Battle Rush* (mapper 157 with
/// the cartridge's own X24C01, NES 2.0 byte 10 `$10`) exposes BOTH EEPROMs as
/// save RAM: 384 bytes, the main unit's 24C02 then the cartridge chip, a size
/// fixed by the header so RetroArch sees one stable length for the ROM. A
/// v3.3.0 `.srm` is the 24C02's 256 bytes; RetroArch copies a shorter file
/// into the start of the buffer and leaves the rest as the core had it
/// (`content_load_ram_file` in RetroArch's `save.c`, read at `master`
/// `087c08fb`: it copies the file's bytes and truncates only a LARGER file;
/// RetroArch itself is not run here), which is the
/// 24C02, with the cartridge chip at its erased power-on `$FF`. Simulated by
/// copying 256 bytes through the pointer, as RetroArch does.
#[test]
fn a_datach_cartridge_exposes_both_eeproms_as_save_ram() {
    let _frontend = frontend();
    let mut rom = b"NES\x1A".to_vec();
    // 2 x 16 KiB PRG, CHR-RAM; mapper 157 ($9D), battery, NES 2.0; 128-byte
    // PRG-NVRAM (the cartridge X24C01); 8 KiB CHR-RAM.
    rom.extend_from_slice(&[2, 0, 0xD2, 0x98, 0, 0, 0x10, 0x07]);
    rom.resize(16, 0);
    let mut prg = vec![0xEAu8; 0x8000];
    for at in [0x7FFA, 0x7FFC, 0x7FFE] {
        prg[at] = 0x00;
        prg[at + 1] = 0xC0;
    }
    rom.extend_from_slice(&prg);
    assert!(load(Box::leak(rom.into_boxed_slice()), true));
    let descs: Vec<DescView> = held(&LAST_MAP).iter().map(DescView::from).collect();
    let size = memory_size(RETRO_MEMORY_SAVE_RAM);
    let data = memory_data(RETRO_MEMORY_SAVE_RAM);
    assert_eq!(size, 384, "the 24C02 and the cartridge X24C01");
    assert!(!data.is_null());
    // SAFETY: the core keeps the save-RAM buffer alive and in place while the
    // game is loaded (libretro.h's contract for `retro_get_memory_data`),
    // `size` is its length, and `_frontend` serialises every test that drives
    // the core, so nothing else touches it until `unload` below.
    let srm = unsafe { std::slice::from_raw_parts_mut(data.cast::<u8>(), size) };
    assert!(
        srm.iter().all(|&b| b == 0xFF),
        "both chips erased at power-on"
    );
    let mut v330 = [0xFFu8; 256];
    v330[0x37] = 0xC4;
    srm[..256].copy_from_slice(&v330);
    let image = srm.to_vec();
    unload();
    assert_eq!(
        &image[..256],
        v330.as_slice(),
        "the v3.3.0 save, in the 24C02"
    );
    assert!(
        image[256..].iter().all(|&b| b == 0xFF),
        "the cartridge chip erased"
    );
    crate::tests::assert_descriptor_shape(&descs, 384, false);
}

/// An MMC1 image of 32 KiB with two 8 KiB RAM chips: a SOROM, or an SZROM with `chr` units
/// of CHR-ROM. The program writes $77 into the first chip and stops.
fn two_chip_rom(chr: u8) -> &'static [u8] {
    let mut rom = b"NES\x1A".to_vec();
    rom.extend_from_slice(&[2, chr, 0x12, 0x08, 0, 0, 0x77]);
    rom.resize(16, 0);
    rom[11] = if chr == 0 { 0x07 } else { 0 };
    let mut prg = vec![0xEAu8; 0x8000];
    // LDA #$77 / STA $6000 / JMP *
    prg[0x7FF0..0x7FF8].copy_from_slice(&[0xA9, 0x77, 0x8D, 0x00, 0x60, 0x4C, 0xF5, 0xFF]);
    for at in [0x7FFA, 0x7FFC, 0x7FFE] {
        prg[at..at + 2].copy_from_slice(&[0xF0, 0xFF]);
    }
    rom.extend_from_slice(&prg);
    rom.resize(rom.len() + usize::from(chr) * 0x2000, 0);
    Box::leak(rom.into_boxed_slice())
}

/// The core's save-RAM buffer, of 16 KiB.
fn two_chip_buffer() -> &'static mut [u8] {
    assert_eq!(memory_size(RETRO_MEMORY_SAVE_RAM), 0x4000);
    // SAFETY: the core keeps the save-RAM buffer alive and in place while the game is
    // loaded (libretro.h's contract for `retro_get_memory_data`), its size was just asked,
    // and each caller holds `frontend()`, which serialises every test that drives the core.
    // No caller keeps the slice across a call into the core.
    unsafe { std::slice::from_raw_parts_mut(memory_data(RETRO_MEMORY_SAVE_RAM).cast(), 0x4000) }
}

/// v3.8.3 (`T-MMC1-SOROM-NVRAM-BANK`). An MMC1 SOROM has two RAM chips and saves the
/// second. The buffer stays the 16 KiB of up to v3.8.2, since a frontend copies a longer
/// `.srm` only as far as the buffer goes: a file of 16 KiB gives its second half and one of 8
/// is that chip's. The first half is empty at all times, whatever the first chip holds.
#[test]
fn an_mmc1_with_two_ram_chips_saves_the_second() {
    const CHIP: usize = 0x2000;
    let _frontend = frontend();
    let rom = two_chip_rom(0);
    let v382 = [[0x11u8; CHIP], [0x22; CHIP]].concat();
    let unsaved = [[0x11u8; CHIP], [0x00; CHIP]].concat();
    for (srm, want) in [
        (&v382[..], 0x22u8),
        (&v382[..CHIP], 0x11),
        (&unsaved[..], 0x00),
        (&[][..], 0x00),
    ] {
        assert!(load(rom, true));
        two_chip_buffer()[..srm.len()].copy_from_slice(srm);
        for _ in 0..3 {
            run_frame();
            let now = two_chip_buffer().to_vec();
            assert_eq!(now[..CHIP], [0u8; CHIP], "{} bytes: chip 1", srm.len());
            assert_eq!(now[CHIP..], [want; CHIP], "{} bytes: chip 2", srm.len());
        }
        // A frontend that writes later, as in netplay, reaches the save too.
        two_chip_buffer()[CHIP + 5] = 0x99;
        run_frame();
        run_frame();
        let later = two_chip_buffer()[CHIP + 5];
        unload();
        assert_eq!(later, 0x99);
    }
}

/// A frontend may write the `.srm` before the console has run at all. What it finds then is
/// bytes a chip could hold, and no text of the core's.
#[test]
fn a_two_chip_buffer_read_before_the_first_frame_is_no_text() {
    let _frontend = frontend();
    let rom = two_chip_rom(0);
    for srm in [&[][..], &[0x11; 0x2000]] {
        assert!(load(rom, true));
        two_chip_buffer()[..srm.len()].copy_from_slice(srm);
        let left = two_chip_buffer().to_vec();
        unload();
        assert_eq!(&left[..srm.len()], srm);
        assert!(left[srm.len()..].iter().all(|b| matches!(b, 0 | 0xFF)));
        // And that file is what it was before: no save, or the one of 8 KiB.
        assert!(load(rom, true));
        two_chip_buffer().copy_from_slice(&left);
        run_frame();
        let save = two_chip_buffer()[0x2000..].to_vec();
        unload();
        assert_eq!(save, vec![srm.first().copied().unwrap_or(0); 0x2000]);
    }
}

/// Every save comes back, the one that is what an erased chip holds included, which is also
/// how the core marks a half that the frontend has not filled (review on #864).
#[test]
fn a_two_chip_save_of_any_bytes_comes_back() {
    let _frontend = frontend();
    for rom in [two_chip_rom(0), two_chip_rom(4)] {
        for save in [0x00u8, 0x5A, 0xFE, 0xFF] {
            assert!(load(rom, true));
            run_frame();
            two_chip_buffer()[0x2000..].fill(save);
            run_frame();
            for start in 0..3 {
                let srm = two_chip_buffer().to_vec();
                unload();
                assert!(load(rom, true));
                two_chip_buffer().copy_from_slice(&srm);
                run_frame();
                let now = &two_chip_buffer()[0x2000..];
                assert_eq!(now, [save; 0x2000], "start {start}");
            }
            unload();
        }
    }
}

/// An SZROM's `.srm` from before v3.8.3 has the save in its first half and zeros behind it.
/// One of today's looked the same while the game had saved nothing, with the first chip's
/// scratch bytes, which the next start then took for the save (review on #863).
#[test]
fn the_volatile_chip_of_an_szrom_never_becomes_its_save() {
    const CHIP: usize = 0x2000;
    let _frontend = frontend();
    let rom = two_chip_rom(2);
    assert!(load(rom, true));
    (0..3).for_each(|_| run_frame());
    let srm = two_chip_buffer().to_vec();
    unload();
    assert_eq!(srm, [0u8; 2 * CHIP], "nothing was saved");
    assert!(load(rom, true));
    two_chip_buffer().copy_from_slice(&srm);
    run_frame();
    let again = two_chip_buffer().to_vec();
    unload();
    assert_eq!(again, srm);
    // And one from before.
    let v382 = [[0x11u8; CHIP], [0; CHIP]].concat();
    assert!(load(rom, true));
    two_chip_buffer().copy_from_slice(&v382);
    run_frame();
    let old = two_chip_buffer().to_vec();
    unload();
    assert_eq!(old, [[0u8; CHIP], [0x11; CHIP]].concat());
}

/// An MMC5 image with a battery: iNES 1.0, or NES 2.0 with 8 KiB of save RAM stated. The
/// program unlocks the RAM, writes $C5 to `$6010` of bank 5 if told to, and stops.
fn mmc5_rom(nes2: bool, writes: bool) -> &'static [u8] {
    let mut rom = b"NES\x1A".to_vec();
    rom.extend_from_slice(&[2, 1, 0x52, if nes2 { 8 } else { 0 }, 0, 0]);
    rom.push(if nes2 { 0x70 } else { 0 });
    rom.resize(16, 0);
    let mut prg = vec![0xEAu8; 0x8000];
    let mut code: Vec<u8> = Vec::new();
    for (value, at) in [(2u8, 0x5102u16), (1, 0x5103), (5, 0x5113), (0xC5, 0x6010)] {
        if writes {
            let [lo, hi] = at.to_le_bytes();
            code.extend_from_slice(&[0xA9, value, 0x8D, lo, hi]);
        }
    }
    let [lo, hi] = (0xE000 + u16::try_from(code.len()).unwrap()).to_le_bytes();
    code.extend_from_slice(&[0x4C, lo, hi]);
    prg[0x6000..0x6000 + code.len()].copy_from_slice(&code);
    for at in [0x7FFA, 0x7FFC, 0x7FFE] {
        prg[at..at + 2].copy_from_slice(&[0x00, 0xE0]);
    }
    rom.extend_from_slice(&prg);
    rom.resize(rom.len() + 0x2000, 0);
    Box::leak(rom.into_boxed_slice())
}

/// The save RAM as a frontend sees it now: as much as the core says, from where it says.
fn save_ram() -> &'static mut [u8] {
    let len = memory_size(RETRO_MEMORY_SAVE_RAM);
    // SAFETY: as in `two_chip_buffer`: the buffer stays in place while the game is loaded and
    // has the size that was just asked, `frontend()` is held, and no caller keeps the slice
    // across a call into the core.
    unsafe { std::slice::from_raw_parts_mut(memory_data(RETRO_MEMORY_SAVE_RAM).cast(), len) }
}

/// What a frontend does with the file `srm`: it copies as much of it as there is room for.
fn give(srm: &[u8]) {
    let room = save_ram();
    let len = srm.len().min(room.len());
    room[..len].copy_from_slice(&srm[..len]);
}

/// v3.8.4. Under an iNES 1.0 header the room is all of an MMC5's RAM, from the load to the end,
/// so a `.srm` of any length arrives whole, and what is written back is that file and zeros.
/// Nothing else is ever in it: not for a frontend that keeps the first size it was told, nor for
/// one that writes the file before the first frame.
#[test]
fn an_mmc5_srm_of_any_length_arrives_whole() {
    const ALL: usize = 0x1_0000;
    let _frontend = frontend();
    let bytes: Vec<u8> = (0..ALL)
        .map(|at| (at ^ (at >> 8)).to_le_bytes()[0] | 1)
        .collect();
    // None, 8 KiB of v3.8.3, other programs' 16 and 32, MiSTer's 64, and odd ones.
    for len in [0, 0x2000, 0x4000, 0x8000, ALL, 1, 0x2001, 0xFFFF] {
        assert!(load(mmc5_rom(false, true), true));
        let (place, room) = (
            memory_data(RETRO_MEMORY_SAVE_RAM),
            memory_size(RETRO_MEMORY_SAVE_RAM),
        );
        assert_eq!(room, ALL);
        give(&bytes[..len]);
        let mut want = bytes[..len].to_vec();
        want.resize(ALL, 0);
        assert!(save_ram() == want, "{len}: before the first frame");
        want[5 * 0x2000 + 0x10] = 0xC5;
        for _ in 0..3 {
            run_frame();
            run_frame();
            assert!(save_ram() == want, "{len}: in play");
            assert_eq!(memory_data(RETRO_MEMORY_SAVE_RAM), place, "in its place");
            let now = state();
            assert!(unserialize(&now) && save_ram() == want, "{len}: a state");
        }
        // A frontend that writes later, as in netplay, reaches the game.
        want[ALL - 1] = 0x3C;
        save_ram()[ALL - 1] = 0x3C;
        run_frame();
        let stored = save_ram().to_vec();
        unload();
        assert!(stored == want, "{len}: what is written");
        assert!(load(mmc5_rom(false, false), true));
        give(&stored);
        run_frame();
        let again = save_ram().to_vec();
        unload();
        assert!(again == stored, "{len}: the next session");
    }
}

/// A state has all of the RAM and nothing about the room: one of a console that saves 8 KiB, as
/// every state of v3.8.3 and every other host's is, loads, and the room stays.
#[test]
fn an_mmc5_state_of_the_shorter_save_loads() {
    let _frontend = frontend();
    let rom = mmc5_rom(false, true);
    let mut nes = Nes::from_rom(rom).expect("an MMC5");
    nes.save_data_mut().fill(0x64);
    nes.run_frame();
    nes.run_frame();
    assert_eq!(nes.save_data().len(), 0x2000);
    let of_host = nes.snapshot();
    assert!(load(rom, true));
    give(&[0x11; 0x4000]);
    run_frame();
    assert!(unserialize(&of_host));
    let now = save_ram().to_vec();
    unload();
    let mut want = vec![0x64u8; 0x2000];
    want.resize(0x1_0000, 0);
    want[5 * 0x2000 + 0x10] = 0xC5;
    assert!(now == want);
}

/// Where the header says 8 KiB, that is the room there is, and so for a board without a battery
/// there is none. The memory map is the same under both headers.
#[test]
fn an_mmc5_that_states_its_ram_has_room_for_that() {
    let _frontend = frontend();
    let mut maps = Vec::new();
    for (nes2, room) in [(true, 0x2000), (false, 0x1_0000)] {
        assert!(load(mmc5_rom(nes2, false), true));
        maps.push(
            held(&LAST_MAP)
                .iter()
                .map(|d| (d.offset, d.start, d.select, d.len))
                .collect::<Vec<_>>(),
        );
        let first = memory_size(RETRO_MEMORY_SAVE_RAM);
        run_frame();
        let later = memory_size(RETRO_MEMORY_SAVE_RAM);
        unload();
        assert_eq!((first, later), (room, room));
    }
    assert_eq!(maps[0], maps[1]);
    let mut rom = mmc5_rom(false, false).to_vec();
    rom[6] &= !0x02;
    assert!(load(Box::leak(rom.into_boxed_slice()), true));
    let none = memory_size(RETRO_MEMORY_SAVE_RAM);
    unload();
    assert_eq!(none, 0);
}

/// libretro re-audit NL-06. The save-RAM descriptor was
/// `{start: $6000, select: 0, len: sram_len}` whatever the size: 64 KiB
/// claimed `$6000-$15FFF`, past the 16-bit bus; 32 KiB claimed PRG-ROM at
/// `$8000-$DFFF`; and 73,728 bytes broke libretro.h's power-of-two rule.
/// Driven through the C ABI at all three sizes.
#[test]
fn save_ram_descriptors_have_the_shape_libretro_h_requires() {
    let _frontend = frontend();
    for (byte10, expect) in [(0x7A_u8, 73_728_usize), (0x0A, 65_536), (0x09, 32_768)] {
        let rom = mmc1_with_prg_ram(byte10, true);
        assert!(load(rom, true), "the synthetic MMC1 image loads");
        let descs: Vec<DescView> = held(&LAST_MAP).iter().map(DescView::from).collect();
        let size = memory_size(RETRO_MEMORY_SAVE_RAM);
        unload();
        assert_eq!(size, expect, "the whole buffer stays save RAM for the .srm");
        crate::tests::assert_descriptor_shape(&descs, expect, false);
    }
}

impl From<&Desc> for DescView {
    fn from(d: &Desc) -> Self {
        Self {
            ptr: d.ptr,
            offset: d.offset,
            start: d.start,
            select: d.select,
            len: d.len,
            addrspace: d.addrspace.clone(),
        }
    }
}

/// libretro re-audit NL-10. libretro.h, `retro_serialize`: "If failed, or
/// size is lower than retro_serialize_size(), it should return false". The
/// core succeeded whenever the state itself fitted, and the state is usually
/// 26 bytes smaller than the reported size (the expansion-device headroom),
/// so a buffer one byte short still returned true.
#[test]
fn serialize_refuses_a_buffer_smaller_than_it_asked_for() {
    let _frontend = frontend();
    assert!(load(NESTEST, true));
    run_frame();
    let size = serialize_size();
    let mut short = vec![0_u8; size - 1];
    let refused = !serialize(&mut short);
    let mut exact = vec![0_u8; size];
    let accepted = serialize(&mut exact);
    unload();
    assert!(
        refused,
        "a buffer below retro_serialize_size must be refused"
    );
    assert!(
        accepted,
        "a buffer of exactly retro_serialize_size must work"
    );
}

/// libretro re-audit NL-05. `rust-libretro` declares core options only on the
/// first `retro_set_environment` the process ever sees, and its instance is
/// never reset (L-1.4). A frontend that keeps the library loaded, calls
/// `retro_deinit`, and starts again with `retro_set_environment` +
/// `retro_init` got no `SET_VARIABLES`, so a frontend that drops its option
/// set at deinit had no Four Score option in the second session. Each
/// init cycle must declare the options once; a repeated
/// `retro_set_environment` inside one cycle does not need to.
#[test]
fn core_options_are_declared_again_after_deinit_and_init() {
    let _frontend = frontend();
    // Either form counts: since v3.6.0 a version-2 frontend (this one, by
    // default) gets `SET_CORE_OPTIONS_V2` instead of `SET_VARIABLES`.
    let declarations = || SET_VARIABLES_CALLS.load(SeqCst) + SET_OPTIONS_V2_CALLS.load(SeqCst);
    let before = declarations();
    // SAFETY: plain lifecycle calls, in the order a frontend that reuses a
    // loaded library makes them (libretro.h: set_environment before init).
    unsafe {
        rust_libretro::retro_deinit();
        rust_libretro::retro_set_environment(Some(environment));
        rust_libretro::retro_init();
    }
    let after_cycle = declarations();
    // SAFETY: as above; a second environment inside the same cycle.
    unsafe { rust_libretro::retro_set_environment(Some(environment)) };
    let after_repeat = declarations();
    assert_eq!(
        after_cycle,
        before + 1,
        "a new init cycle must declare the core options"
    );
    assert!(
        held(&DECLARED_VARS)
            .iter()
            .any(|k| k == "rustynes_four_score"),
        "and the declaration must carry the Four Score option"
    );
    assert_eq!(
        after_repeat, after_cycle,
        "a repeated set_environment within one cycle declares nothing new"
    );
}

/// The option keys v3.5.0 declared, and its `SET_VARIABLES` string for each.
/// A frontend stores the user's choice under the key, so every one must
/// still be declared, by both forms, with the same values.
const V3_5_0_OPTIONS: [(&str, &str); 1] = [(
    "rustynes_four_score",
    "Four Score (players 3 and 4); disabled|enabled",
)];

/// Run one init cycle against a frontend reporting core-options `version`
/// and return (`SET_VARIABLES` calls, `SET_CORE_OPTIONS_V2` calls) it made.
fn declare_at(version: u32) -> (u32, u32) {
    CORE_OPTIONS_VERSION.store(version, SeqCst);
    let (v0, v2) = (
        SET_VARIABLES_CALLS.load(SeqCst),
        SET_OPTIONS_V2_CALLS.load(SeqCst),
    );
    deinit_and_reinit();
    (
        SET_VARIABLES_CALLS.load(SeqCst) - v0,
        SET_OPTIONS_V2_CALLS.load(SeqCst) - v2,
    )
}

/// v3.6.0 `T-LIBRETRO-OPTIONS-V2`. A frontend that reports core-options
/// version 2 or more gets `SET_CORE_OPTIONS_V2` (categories, a sublabel per
/// option, a label per value) and nothing else; a version-1 frontend, and
/// one that does not answer the query, get `SET_VARIABLES` as every frontend
/// did before v3.6.0. Both forms declare the same keys, every v3.5.0 key
/// among them, with the same values and defaults, and the v0 string of a
/// v3.5.0 option is unchanged byte for byte.
#[test]
fn core_options_v2_with_a_v0_fallback_keep_every_key() {
    let _frontend = frontend();

    assert_eq!(declare_at(2), (0, 1), "version 2: v2 only");
    let v2 = held(&DECLARED_V2).clone();
    let categories = held(&DECLARED_CATEGORIES).clone();
    let v2_keys = held(&DECLARED_VARS).clone();

    assert_eq!(declare_at(1), (1, 0), "version 1: SET_VARIABLES");
    let v1_keys = held(&DECLARED_VARS).clone();
    assert_eq!(declare_at(0), (1, 0), "no version answer: SET_VARIABLES");
    let v0 = held(&DECLARED_V0).clone();
    let v0_keys = held(&DECLARED_VARS).clone();

    // Leave the shared core as the other tests expect it: a v2 frontend.
    assert_eq!(declare_at(2), (0, 1));

    assert_eq!(v2_keys, v0_keys, "both forms declare the same keys");
    assert_eq!(v1_keys, v0_keys);
    for (key, string) in V3_5_0_OPTIONS {
        assert!(v2_keys.iter().any(|k| k == key), "v2 lost {key}");
        assert!(
            v0.iter().any(|(k, v)| k == key && v == string),
            "v0 must declare {key} as v3.5.0 did ({string:?}): {v0:?}"
        );
    }
    assert!(!categories.is_empty(), "v2 names its categories");
    for def in &v2 {
        assert!(
            categories.iter().any(|(k, _)| *k == def.category),
            "{} names an undeclared category {:?}",
            def.key,
            def.category
        );
        assert!(
            !def.desc.is_empty() && !def.info.is_empty(),
            "{} needs a label and a sublabel",
            def.key
        );
        assert!(
            def.values.iter().all(|(_, label)| !label.is_empty()),
            "{}: every value is labelled",
            def.key
        );
        // The same values and default as the v0 string, which takes the
        // first value as the default.
        let (_, string) = v0.iter().find(|(k, _)| *k == def.key).expect("in v0");
        let list = string.split_once("; ").expect("v0 shape").1;
        let v0_values: Vec<&str> = list.split('|').collect();
        let v2_values: Vec<&str> = def.values.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(v0_values, v2_values, "{}: the same values", def.key);
        assert_eq!(def.default, v0_values[0], "{}: the same default", def.key);
    }
}

/// Re-send the environment, as a frontend does, with the disk-control
/// counters cleared first.
fn resend_environment() {
    DISK_V0_SETS.store(0, SeqCst);
    DISK_EXT_SETS.store(0, SeqCst);
    *held(&DISK_EXT) = None;
    // SAFETY: a plain lifecycle call; repeating it is permitted.
    unsafe { rust_libretro::retro_set_environment(Some(environment)) };
}

/// Ask the registered `get_image_label` for side `index` into a `len`-byte
/// buffer pre-filled with `0xFF`, and return what it reported and wrote.
fn label(ext: DiskExt, index: c_uint, len: usize) -> (bool, Vec<u8>) {
    let get = ext.get_image_label.expect("get_image_label is registered");
    let mut buf = vec![0xFF_u8; len.max(1)];
    // SAFETY: `buf` is valid for `len` bytes of writes for the call.
    let ok = unsafe { get(index, buf.as_mut_ptr().cast(), len) };
    (ok, buf)
}

/// libretro re-audit NL-07. The core registered only the v0 disk-control
/// interface, which has no `get_image_label`, so the "Side A" / "Side B"
/// labels it computes never reached a frontend even when that frontend
/// reported the extended interface. With the extended interface, the labels
/// must arrive NUL-terminated (the `rust-libretro` label copy wrote no
/// terminator: libretro audit L-1.5), a short buffer must be truncated
/// rather than overrun, and an index past the last side must be refused.
/// `set_initial_image` and `get_image_path` stay NULL, so the frontend does
/// not try to boot a remembered side (an FDS game boots from side A).
#[test]
fn disk_labels_reach_a_frontend_with_the_extended_interface() {
    let _frontend = frontend();
    resend_environment();
    assert_eq!(
        DISK_EXT_SETS.load(SeqCst),
        1,
        "version 1: the extended interface"
    );
    assert_eq!(DISK_V0_SETS.load(SeqCst), 0, "and not the v0 one as well");
    let ext = held(&DISK_EXT).expect("the extended callbacks were handed over");
    assert!(ext.set_initial_image.is_none() && ext.get_image_path.is_none());

    assert!(load(synthetic_disk(2), true), "a two-sided disk loads");
    let sides = ext.get_num_images.expect("get_num_images is registered");
    // SAFETY: a plain query through the registered callback.
    assert_eq!(unsafe { sides() }, 2);
    let (ok, buf) = label(ext, 0, 32);
    assert!(ok);
    assert_eq!(CStr::from_bytes_until_nul(&buf).ok(), Some(c"Side A"));
    let (ok, buf) = label(ext, 1, 32);
    assert!(ok);
    assert_eq!(CStr::from_bytes_until_nul(&buf).ok(), Some(c"Side B"));
    let (ok, buf) = label(ext, 0, 4);
    assert!(ok, "a short buffer gets a truncated label");
    assert_eq!(&buf[..4], b"Sid\0", "truncated, and still terminated");
    assert!(
        !label(ext, 2, 32).0,
        "index 2 of a two-sided disk is invalid"
    );
    assert!(
        !label(ext, 0, 0).0,
        "a zero-length buffer cannot hold a label"
    );
    let get = ext.get_image_label.expect("registered");
    // SAFETY: a null buffer, which the callback must refuse without writing.
    assert!(!unsafe { get(0, std::ptr::null_mut(), 32) });
    unload();

    // A frontend without the extended interface still gets the v0 one.
    DISK_VERSION.store(0, SeqCst);
    resend_environment();
    assert_eq!(DISK_V0_SETS.load(SeqCst), 1, "version 0: the v0 interface");
    assert_eq!(DISK_EXT_SETS.load(SeqCst), 0);
}

/// Serialize the loaded game into a fresh buffer of the reported size.
fn state() -> Vec<u8> {
    let mut buf = vec![0_u8; serialize_size()];
    assert!(serialize(&mut buf), "serialize");
    buf
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// libretro re-audit NL-03. An FDS game saves by writing to its disk, and
/// nothing in the libretro core ever read the written disk back out, so
/// every in-game save was lost when the game closed. The synthetic BIOS
/// writes a marker into side A through the drive registers, exactly as a
/// game's save routine does. The written disk must reach
/// `<save dir>/RustyNES/<hash of the original image>.fds.sav` when the game
/// is unloaded, and again a second after a write while it runs; and the next
/// load of the same (original) image must boot the saved disk. The FDS
/// snapshot carries the disk contents, so a save state shows which disk is
/// in the drive.
#[test]
fn fds_disk_writes_survive_closing_the_game() {
    let _frontend = frontend();
    let disk = synthetic_disk(1);
    let file = synthetic_disk_save(disk);
    let _ = std::fs::remove_file(&file);
    let written = |file: &std::path::Path| {
        std::fs::read(file).is_ok_and(|b| b.get(15..15 + DISK_MARKER.len()) == Some(DISK_MARKER))
    };

    // A clean boot: nothing written yet.
    assert!(load(disk, true));
    assert!(
        !contains(&state(), DISK_MARKER),
        "the original disk is clean"
    );
    // Unloading after the write: the disk is saved.
    for _ in 0..5 {
        run_frame();
    }
    assert!(contains(&state(), DISK_MARKER), "the BIOS wrote the disk");
    assert!(!file.exists(), "not yet: the write is under a second old");
    unload();
    assert!(
        written(&file),
        "unloading must save the written disk to {}",
        file.display()
    );

    // While running: a second after the write, without unloading.
    std::fs::remove_file(&file).expect("remove the save");
    assert!(load(disk, true));
    for _ in 0..70 {
        run_frame();
    }
    assert!(
        written(&file),
        "a written disk must be saved within a second"
    );
    unload();

    // The next boot of the original image boots the saved disk. No frame
    // runs, so the BIOS has not written anything this time.
    assert!(load(disk, true));
    let restored = contains(&state(), DISK_MARKER);
    unload();
    assert!(restored, "the saved disk must be the one in the drive");

    // v3.8.2: a save that is there and cannot be read is not written over, by the
    // flush in play or by the one at the end.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&file, b"the player's disk").expect("write");
        let mode = |m| {
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m));
        };
        mode(0o000);
        // Root may read anything, and then this has nothing to show.
        if std::fs::read(&file).is_err() {
            assert!(load(disk, true));
            for _ in 0..70 {
                run_frame();
            }
            assert!(contains(&state(), DISK_MARKER), "fixture: it wrote");
            unload();
            mode(0o600);
            let kept = std::fs::read(&file).expect("readable again");
            assert_eq!(kept, b"the player's disk");
        }
        mode(0o600);
    }
    let _ = std::fs::remove_file(&file);
}

/// v3.8.3: frames that the frontend takes back (rewind, run-ahead, netplay) leave no
/// trace in the disk's save file, and loading some other state does not touch it.
#[test]
fn a_disk_write_that_was_taken_back_is_not_kept() {
    let _frontend = frontend();
    let disk = synthetic_disk(1);
    let file = synthetic_disk_save(disk);
    let _ = std::fs::remove_file(&file);
    let written = || {
        std::fs::read(&file).is_ok_and(|b| b.get(15..15 + DISK_MARKER.len()) == Some(DISK_MARKER))
    };

    // The write reaches the file, and is then rewound.
    assert!(load(disk, true));
    let clean = state();
    for _ in 0..70 {
        run_frame();
    }
    assert!(written(), "fixture: the write is in the file");
    assert!(unserialize(&clean));
    unload();
    assert!(!written(), "the game never wrote it");

    // The same while it plays on, as with run-ahead: every shown frame is followed by
    // some that are taken back. What the game did write is there in the end.
    assert!(load(disk, true));
    for _ in 0..200 {
        run_frame();
        let shown = state();
        run_frame();
        run_frame();
        assert!(unserialize(&shown));
    }
    assert!(written(), "within seconds, and not only at the end");
    unload();
    assert!(written());

    // Another session: a state from before the save is loaded. Its disk is none that
    // the file has held here, so the save is not thrown away for it.
    assert!(load(disk, true));
    assert!(contains(&state(), DISK_MARKER), "the saved disk");
    assert!(unserialize(&clean));
    unload();
    assert!(written(), "the save on file");
    let _ = std::fs::remove_file(&file);
}

/// Nor does the file wait for the game to write again, or to be closed: a second after
/// the state was loaded it is what the game goes on from.
#[test]
fn a_disk_write_that_was_taken_back_leaves_the_file_soon() {
    let nes = Nes::from_disk(synthetic_disk(1), &synthetic_bios()).expect("a disk");
    let (now, taken_back) = (nes.disk_image_bytes(), vec![1, 2, 3]);
    let file = std::env::temp_dir().join(format!("rustynes-taken-back-{}", std::process::id()));
    std::fs::write(&file, &taken_back).expect("write");
    let mut core = RustyNesLibretro {
        nes: Some(nes),
        fds_save_path: Some(file.clone()),
        fds_filed: vec![disk_digest(&now), disk_digest(&taken_back)],
        fds_restored: true,
        ..RustyNesLibretro::default()
    };
    for _ in 0..=FDS_FLUSH_FRAMES {
        core.tick_fds_flush();
    }
    assert!(std::fs::read(&file).is_ok_and(|kept| kept == now));
    // The later one stays known, for a state of its time may be loaded next.
    assert_eq!(
        core.fds_filed,
        [&now, &taken_back, &now].map(|disk| disk_digest(disk))
    );
    // It is in the file now, though it stands first in the list too: with run-ahead a state
    // is loaded every frame, and the file was written anew each second for good.
    std::fs::remove_file(&file).expect("the file");
    for _ in 0..3 {
        core.take_restored_disk();
        assert!(core.fds_restored, "fixture: it looks at the disk");
        core.persist_fds_disk();
        assert!(!file.exists(), "nothing has changed");
    }
    let _ = std::fs::remove_file(&file);
}

/// v3.8.4: the state says that its disk has a write that is not in the file. Of the session
/// that made it that is true. In another one the file has a later save, which the state knows
/// nothing of: it stays, until the game writes to the disk again.
#[test]
fn a_waiting_write_of_another_session_does_not_replace_the_save() {
    let _frontend = frontend();
    let disk = synthetic_disk(1);
    let file = synthetic_disk_save(disk);
    let _ = std::fs::remove_file(&file);
    let on_file = || std::fs::read(&file).ok();
    let marked = |b: &[u8]| b.get(15..15 + DISK_MARKER.len()) == Some(DISK_MARKER);

    assert!(load(disk, true));
    for _ in 0..50 {
        run_frame();
    }
    let waiting = state();
    assert!(on_file().is_none(), "fixture: not in the file yet");
    // In its own session the write is kept, also when the state is loaded again at once.
    assert!(unserialize(&waiting));
    unload();
    let mut later = on_file().expect("written");
    assert!(marked(&later));

    // Another save, as of a day later.
    later[15..15 + DISK_MARKER.len()].fill(0x77);
    std::fs::write(&file, &later).expect("write");
    for frames in [0, 200] {
        assert!(load(disk, true));
        assert!(unserialize(&waiting));
        for _ in 0..frames {
            run_frame();
        }
        unload();
        assert!(on_file().as_ref() == Some(&later), "after {frames} frames");
    }
    // The game writes again.
    assert!(load(disk, true));
    assert!(unserialize(&waiting));
    // SAFETY: the ABI's reset, with a game loaded.
    unsafe { rust_libretro::retro_reset() };
    for _ in 0..200 {
        run_frame();
    }
    unload();
    assert!(marked(&on_file().expect("a file")), "what it wrote is kept");
    let _ = std::fs::remove_file(&file);
}

/// v3.8.4: a long write fills no list so far that the start of the session is forgotten.
#[test]
fn the_disk_that_was_booted_stays_known() {
    let mut filed = vec![7];
    for digest in 100..100 + 2 * FDS_FILED as u64 {
        remember_filed(&mut filed, digest);
    }
    assert_eq!((filed.len(), filed[0]), (FDS_FILED, 7));
    remember_filed(&mut filed, 7);
    assert_eq!((filed.len(), filed.last()), (FDS_FILED, Some(&7)));
    // Also when the file has gone back to it in between.
    for digest in 100_000..100_000 + 2 * FDS_FILED as u64 {
        remember_filed(&mut filed, digest);
        remember_filed(&mut filed, digest);
    }
    assert_eq!((filed.len(), filed[0]), (FDS_FILED, 7));
    let newest: std::collections::HashSet<_> = filed[1..].iter().collect();
    assert_eq!(newest.len(), FDS_FILED - 1, "each once");
}

/// v3.8.4: the file cannot be written for a long time, and the game goes on writing. The first
/// state is loaded again when it can: its write is this session's, however many came after.
#[test]
fn a_write_that_never_reached_the_file_is_not_forgotten() {
    let mut nes = Nes::from_disk(synthetic_disk(1), &synthetic_bios()).expect("a disk");
    while !nes.disk_is_dirty() {
        nes.run_frame();
    }
    let waiting = nes.snapshot();
    let mut core = RustyNesLibretro {
        nes: Some(nes),
        fds_save_path: Some("no/such/folder/disk".into()),
        ..RustyNesLibretro::default()
    };
    core.note_unfiled_disk();
    for later in [FDS_FILED - 1, FDS_FILED, 3 * FDS_FILED] {
        for n in 0..later as u64 {
            let nes = core.nes.as_mut().expect("a game");
            let mut image = nes.disk_image_bytes();
            image[60_000..60_008].copy_from_slice(&n.to_le_bytes());
            core.fds_unfiled.insert(disk_digest(&image));
        }
        core.nes
            .as_mut()
            .expect("a game")
            .restore(&waiting)
            .expect("a state");
        core.take_restored_disk();
        assert!(core.dirty_disk().is_some(), "after {later} others");
    }
}

/// v3.8.4: a save that lost its end is a disk without its last side to the parser, and the
/// next write would have made it so for good.
#[test]
fn a_disk_save_that_lost_its_end_is_no_smaller_disk() {
    let _frontend = frontend();
    let disk = synthetic_disk(2);
    let file = synthetic_disk_save(disk);
    let whole = Nes::from_disk(disk, &synthetic_bios())
        .expect("a disk")
        .disk_image_bytes();
    let copies = || {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let dir = std::fs::read_dir(file.parent().unwrap()).expect("the folder");
        let beside = dir.map(|e| e.unwrap().path()).filter(|p| {
            let other = p.file_name().unwrap().to_string_lossy();
            other.starts_with(&name) && *other != *name
        });
        beside.collect::<Vec<_>>()
    };
    for length in [whole.len() / 2, whole.len() - 1] {
        std::fs::create_dir_all(file.parent().unwrap()).expect("mkdir");
        std::fs::write(&file, &whole[..length]).expect("write");
        assert!(load(disk, true));
        let sides = held(&DISK_EXT).expect("the extended callbacks were handed over");
        let sides = sides.get_num_images.expect("get_num_images is registered");
        // SAFETY: a plain query through the registered callback.
        assert_eq!(unsafe { sides() }, 2, "the whole disk is there");
        unload();
        let kept = copies();
        assert!(
            kept.iter()
                .any(|c| std::fs::read(c).is_ok_and(|b| b == whole[..length]))
        );
        for copy in kept {
            let _ = std::fs::remove_file(copy);
        }
    }
    let _ = std::fs::remove_file(&file);
}

/// Where the core keeps the synthetic disk's saves.
fn synthetic_disk_save(disk: &[u8]) -> std::path::PathBuf {
    let sha = Nes::from_disk(disk, &synthetic_bios())
        .expect("synthetic disk")
        .rom_sha256()
        .iter()
        .fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        });
    dirs()
        .save_path
        .join("RustyNES")
        .join(format!("{sha}.fds.sav"))
}

/// The save a game makes when it is played from the start.
fn play_and_read(play: &impl Fn(u32), file: &std::path::Path) -> Vec<u8> {
    play(70);
    std::fs::read(file).expect("the game's own save")
}

/// v3.8.2: a disk save that no longer parses is the player's only save, and
/// the game's next write goes to the same file. So it is copied first, an
/// earlier copy is not written over, and with nowhere to put a copy the file
/// itself is left alone.
#[test]
fn a_damaged_disk_save_is_copied_before_it_is_replaced() {
    let _frontend = frontend();
    let disk = synthetic_disk(1);
    let file = synthetic_disk_save(disk);
    let copies: Vec<_> = (1..=9)
        .map(|n| {
            let mut name = file.clone().into_os_string();
            name.push(match n {
                1 => ".corrupt.bak".to_owned(),
                n => format!(".corrupt.{n}.bak"),
            });
            std::path::PathBuf::from(name)
        })
        .collect();
    let clean = || {
        let _ = std::fs::remove_file(&file);
        for copy in &copies {
            let _ = std::fs::remove_file(copy);
            let _ = std::fs::remove_dir(copy);
        }
    };
    let play = |frames| {
        assert!(load(disk, true));
        for _ in 0..frames {
            run_frame();
        }
        unload();
    };
    let holds = |path: &std::path::Path, want: &[u8]| std::fs::read(path).is_ok_and(|b| b == want);
    clean();
    std::fs::create_dir_all(file.parent().expect("a directory")).expect("create");

    // Loaded, and nothing written: one copy, however often it is loaded.
    std::fs::write(&file, b"damaged").expect("write");
    play(0);
    play(0);
    assert!(holds(&file, b"damaged"), "nothing to write, nothing lost");
    assert!(holds(&copies[0], b"damaged"), "the copy");
    assert!(!copies[1].exists(), "the same bytes are kept once");

    // The game writes: the save is replaced, and the copy stays.
    play(70);
    assert!(
        std::fs::read(&file).is_ok_and(|b| b.len() > 65_000),
        "the game's own save"
    );
    assert!(holds(&copies[0], b"damaged"));

    // Another damaged save does not cost the first copy.
    std::fs::write(&file, b"damaged again").expect("write");
    play(70);
    assert!(holds(&copies[0], b"damaged"));
    assert!(holds(&copies[1], b"damaged again"));

    // Kept under a later name already: the first being free makes no second copy.
    std::fs::remove_file(&copies[0]).expect("remove");
    std::fs::write(&file, b"damaged again").expect("write");
    play(0);
    assert!(!copies[0].exists(), "one copy is enough");

    // A link to the save under a copy's name is no copy: it would go with it.
    #[cfg(unix)]
    {
        std::fs::remove_file(&copies[1]).expect("remove");
        std::os::unix::fs::symlink(&file, &copies[0]).expect("link");
        play(70);
        assert!(holds(&copies[1], b"damaged again"));
    }

    // v3.8.4: it parses, with another number of sides than the disk: not this disk's.
    clean();
    let whole = play_and_read(&play, &file);
    let twice = whole.repeat(2);
    std::fs::write(&file, &twice).expect("write");
    play(0);
    assert!(holds(&copies[0], &twice), "copied, not booted");

    // Nowhere to put a copy: the file is not written, in play or at the end.
    clean();
    for copy in &copies {
        std::fs::create_dir(copy).expect("occupy the name");
    }
    std::fs::write(&file, b"the only one").expect("write");
    play(70);
    let left = holds(&file, b"the only one");
    clean();
    assert!(left, "no copy, so no write");
}

/// v3.8.2: a file too large for a disk is not read whole, and is a save that
/// cannot be read: neither copied nor written over.
#[test]
fn an_oversized_disk_save_is_left_alone() {
    let _frontend = frontend();
    let disk = synthetic_disk(1);
    let file = synthetic_disk_save(disk);
    std::fs::create_dir_all(file.parent().expect("a directory")).expect("create");
    let size = crate::MAX_DISK_SAVE + 1;
    std::fs::File::create(&file)
        .and_then(|f| f.set_len(size))
        .expect("a sparse file");
    assert!(load(disk, true));
    for _ in 0..70 {
        run_frame();
    }
    assert!(contains(&state(), DISK_MARKER), "fixture: it wrote");
    unload();
    let len = std::fs::metadata(&file).map(|m| m.len()).ok();
    let mut copy = file.clone().into_os_string();
    copy.push(".corrupt.bak");
    let copied = std::path::Path::new(&copy).exists();
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_file(&copy);
    assert_eq!(len, Some(size), "left as it was");
    assert!(!copied, "too large to copy, and nothing threatens it");
}

/// v3.8.2 (review on #838): `rustynes_mirroring = four_screens` is for a cartridge.
/// A disk game keeps the mirroring its adapter sets, and a state of its size.
#[test]
fn a_disk_game_takes_no_four_screens() {
    let mut nes = Nes::from_disk(synthetic_disk(1), &synthetic_bios()).expect("a disk");
    let four = crate::options::OptionValues {
        four_screens: true,
        ..crate::options::OptionValues::STOCK
    };
    crate::apply_console_options(&mut nes, four, 0, false, None);
    assert_eq!(nes.mirroring_override(), None);
    let (mut plain, mut with) = (Vec::new(), Vec::new());
    nes.snapshot_core_into_slim(&mut plain);
    nes.set_mirroring_override(Some(rustynes_core::rustynes_mappers::Mirroring::FourScreen));
    nes.snapshot_core_into_slim(&mut with);
    assert!(with.len() > plain.len(), "fixture: four screens cost room");

    let _frontend = frontend();
    assert!(load(synthetic_disk(1), true));
    let size = serialize_size();
    unload();
    assert!(size < with.len() + rustynes_core::SAVE_STATE_DEVICE_HEADROOM);
}

/// v3.8.2: opening a FIFO waits for a writer, for ever. One where a disk save
/// should be is refused before it is opened, so the game still loads.
#[cfg(unix)]
#[test]
fn a_disk_save_that_is_no_regular_file_is_refused_unopened() {
    use std::os::unix::ffi::OsStrExt as _;
    let fifo = std::env::temp_dir().join(format!("rustynes-{}.fds.sav", std::process::id()));
    let _ = std::fs::remove_file(&fifo);
    let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    let path = fifo.clone();
    let reader = std::thread::spawn(move || {
        let _ = tx.send(crate::read_disk_save(&path).is_err());
    });
    let refused = rx.recv_timeout(std::time::Duration::from_secs(10));
    if refused.is_err() {
        // It is stuck in `open`: a writer lets it go.
        drop(std::fs::OpenOptions::new().write(true).open(&fifo));
    }
    let _ = reader.join();
    let _ = std::fs::remove_file(&fifo);
    assert_eq!(refused, Ok(true), "refused, and at once");
}

/// A 16 KiB NROM Vs. System cartridge (NES 2.0, console type 1) whose
/// program copies `$4016` to `$0000` and `$4017` to `$0001` forever, so the
/// coin, service and DIP bits the Vs. panel drives are visible in WRAM.
/// `dual` marks it a Vs. `DualSystem` board (byte 13 hardware type 5).
///
/// ```text
/// $C000  LDA #$01 / STA $4016 / LDA #$00 / STA $4016   strobe the pads
///        LDA $4016 / STA $00 / LDA $4017 / STA $01
///        JMP $C000
/// ```
fn vs_probe_rom(dual: bool) -> &'static [u8] {
    let mut rom = vec![0u8; 16 + 16 * 1024 + 8 * 1024];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 1; // 16 KiB PRG
    rom[5] = 1; // 8 KiB CHR
    rom[7] = 0x08 | 0x01; // NES 2.0, Vs. System
    rom[13] = if dual { 0x50 } else { 0x00 };
    let program = [
        0xA9, 0x01, 0x8D, 0x16, 0x40, 0xA9, 0x00, 0x8D, 0x16, 0x40, // strobe
        0xAD, 0x16, 0x40, 0x85, 0x00, // LDA $4016, STA $00
        0xAD, 0x17, 0x40, 0x85, 0x01, // LDA $4017, STA $01
        0x4C, 0x00, 0xC0, // JMP $C000
    ];
    rom[16..16 + program.len()].copy_from_slice(&program);
    // NMI, RESET, IRQ -> $C000 (the PRG is mirrored at $8000 and $C000).
    rom[16 + 0x3FFA..16 + 0x4000].copy_from_slice(&[0x00, 0xC0, 0x00, 0xC0, 0x00, 0xC0]);
    Box::leak(rom.into_boxed_slice())
}

/// The first two bytes of the loaded game's (main console's) WRAM.
fn wram_head() -> (u8, u8) {
    let ram = system_ram().cast::<u8>();
    assert!(!ram.is_null());
    // SAFETY: WRAM is 2 KiB and stays allocated while the game is loaded.
    unsafe { (*ram, *ram.add(1)) }
}

const L: u32 = 1 << RETRO_DEVICE_ID_JOYPAD_L;
const R: u32 = 1 << RETRO_DEVICE_ID_JOYPAD_R;

/// libretro re-audit NL-08. The core modelled the Vs. System coin acceptors
/// and service button (`Nes::insert_coin`, `set_vs_service`), and the
/// desktop bound them to keys, but no libretro input reached them: a Vs.
/// game waiting for a credit could not be given one. RetroPad L now drops a
/// coin (port 1: acceptor 1, port 2: acceptor 2) as a pulse of a few frames,
/// however long it is held, and R holds the service button; both are named
/// in the input descriptors while a Vs. cartridge is loaded.
#[test]
fn vs_system_coins_and_service_reach_the_game() {
    let _frontend = frontend();
    assert!(load(vs_probe_rom(false), true));
    let named = held(&DESCRIBED).clone();
    run_frame();
    let (idle, _) = wram_head();
    assert_eq!(
        idle & 0x64,
        0,
        "no coin and no service at rest: {idle:#04x}"
    );

    PADS[0].store(L, SeqCst);
    run_frame();
    let (coin, _) = wram_head();
    for _ in 0..6 {
        run_frame();
    }
    let (held_long, _) = wram_head();
    PADS[0].store(0, SeqCst);
    PADS[1].store(L, SeqCst);
    run_frame();
    let (coin2, _) = wram_head();
    PADS[1].store(0, SeqCst);
    for _ in 0..6 {
        run_frame();
    }
    PADS[0].store(R, SeqCst);
    run_frame();
    let (service, _) = wram_head();
    PADS[0].store(0, SeqCst);
    run_frame();
    let (released, _) = wram_head();
    unload();
    let described_after_unload = held(&DESCRIBED).clone();

    assert_ne!(
        coin & 0x20,
        0,
        "port 1 L drops a coin in acceptor 1: {coin:#04x}"
    );
    assert_eq!(
        held_long & 0x20,
        0,
        "a coin is a pulse, not a level: {held_long:#04x}"
    );
    assert_ne!(
        coin2 & 0x40,
        0,
        "port 2 L drops a coin in acceptor 2: {coin2:#04x}"
    );
    assert_ne!(service & 0x04, 0, "port 1 R holds service: {service:#04x}");
    assert_eq!(released & 0x04, 0, "and releases it: {released:#04x}");
    for (port, id) in [
        (0, RETRO_DEVICE_ID_JOYPAD_L),
        (1, RETRO_DEVICE_ID_JOYPAD_L),
        (0, RETRO_DEVICE_ID_JOYPAD_R),
    ] {
        assert!(
            named.iter().any(|(p, i, _)| *p == port && *i == id),
            "port {port} id {id} must be described for a Vs. cartridge: {named:?}"
        );
    }
    assert!(
        described_after_unload
            .iter()
            .all(|(_, id, _)| *id != RETRO_DEVICE_ID_JOYPAD_L),
        "the Vs. names go away with the cartridge"
    );
}

/// The same inputs on a Vs. `DualSystem` cabinet: ports 1-2 are the main
/// console's panel (acceptors 1-2, service), ports 3-4 the sub console's.
/// The main console's WRAM is the one the frontend sees.
#[test]
fn vs_dual_system_coins_reach_the_main_console() {
    let _frontend = frontend();
    assert!(load(vs_probe_rom(true), true));
    run_frame();
    PADS[0].store(L, SeqCst);
    run_frame();
    let (coin, _) = wram_head();
    PADS[0].store(0, SeqCst);
    // A coin on the SUB console's panel does not reach the main one.
    for _ in 0..6 {
        run_frame();
    }
    PADS[2].store(L, SeqCst);
    run_frame();
    let (sub_coin, _) = wram_head();
    unload();
    assert_ne!(coin & 0x20, 0, "port 1 L: main acceptor 1: {coin:#04x}");
    assert_eq!(
        sub_coin & 0x60,
        0,
        "port 3 L is the sub console's: {sub_coin:#04x}"
    );
}

/// Load the Vs. probe cartridge, run two frames, and return what the game
/// read from `$4016` / `$4017` (main console for a cabinet).
fn vs_probe_reads(dual: bool) -> (u8, u8) {
    assert!(load(vs_probe_rom(dual), true));
    run_frame();
    run_frame();
    let head = wram_head();
    unload();
    head
}

/// The same two frames of the probe cartridge on a bare console with DIP
/// bank `dip`: the oracle the options are checked against.
fn vs_probe_oracle(dip: u8) -> (u8, u8) {
    let mut nes = Nes::from_rom(vs_probe_rom(false)).expect("the probe parses");
    nes.set_vs_dip(dip);
    nes.run_frame();
    nes.run_frame();
    (nes.wram()[0], nes.wram()[1])
}

/// v3.6.0 LR-03. The core applied the Vs. database's factory DIP switches
/// and nothing could change them: the desktop has a config override, the
/// libretro core had no option. `rustynes_vs_dip_<n>` now forces switch `n`
/// off or on (default: the database's setting), on a cartridge and on both
/// consoles of a cabinet, and the game reads it: switches 1-2 at `$4016`
/// bits 3-4, switches 3-8 at `$4017` bits 2-7. The probe cartridge is in no
/// database, so its factory bank is 0.
#[test]
fn a_vs_dip_option_reaches_the_cabinet() {
    let _frontend = frontend();
    let stock = vs_probe_reads(false);
    let stock_dual = vs_probe_reads(true);
    set_option("rustynes_vs_dip_1", "on");
    set_option("rustynes_vs_dip_2", "off");
    set_option("rustynes_vs_dip_3", "on");
    set_option("rustynes_vs_dip_8", "on");
    let forced = vs_probe_reads(false);
    let forced_dual = vs_probe_reads(true);
    for n in 1..=8 {
        set_option(&format!("rustynes_vs_dip_{n}"), "database");
    }
    let database = vs_probe_reads(false);

    assert_eq!(stock, vs_probe_oracle(0), "no option: the factory bank");
    assert_eq!(database, stock, "every switch at \"database\": unchanged");
    assert_eq!(
        forced,
        vs_probe_oracle(0x85),
        "switches 1, 3 and 8 on, 2 off: the bank the game reads"
    );
    assert_eq!(
        forced.0 & 0x18,
        0x08,
        "switch 1 on, 2 off at $4016: {forced:02x?}"
    );
    assert_eq!(
        forced.1 & 0x84,
        0x84,
        "switches 3 and 8 at $4017: {forced:02x?}"
    );
    assert_eq!(
        (forced_dual.0 & 0x18, forced_dual.1 & 0xFC),
        (0x08, 0x84),
        "a cabinet's main console reads the same switches: {forced_dual:02x?}"
    );
    assert_eq!(
        (stock_dual.0 & 0x18, stock_dual.1 & 0xFC),
        (0, 0),
        "and none without the option: {stock_dual:02x?}"
    );
}

/// Drive the Vs. probe cartridge for `real` presented frames with L held on
/// port 1 for frames 5 and 6, the way `RetroArch` run-ahead of `ahead` frames
/// drives a core: each presented frame is one `retro_run`, a
/// `retro_serialize`, `ahead` speculative `retro_run`s and a
/// `retro_unserialize` back. Returns the coin bit (`$00 & $20`) the game read
/// in each presented frame, as `1` / `.`.
fn vs_coin_under_run_ahead(ahead: usize, real: usize) -> String {
    assert!(load(vs_probe_rom(false), true));
    let mut buf = vec![0_u8; serialize_size()];
    let mut seen = String::new();
    for frame in 0..real {
        PADS[0].store(if (5..=6).contains(&frame) { L } else { 0 }, SeqCst);
        run_frame();
        let (b0, _) = wram_head();
        seen.push(if b0 & 0x20 == 0 { '.' } else { '1' });
        if ahead > 0 {
            assert!(serialize(&mut buf));
            for _ in 0..ahead {
                run_frame();
            }
            assert!(unserialize(&buf));
        }
    }
    PADS[0].store(0, SeqCst);
    unload();
    seen
}

/// v2.9.9 re-audit NL-13. The Vs. coin pulse was counted in `retro_run`
/// calls, not emulated frames, and the latch it drives is host input that a
/// save state does not carry. Run-ahead (and preemptive frames, rewind,
/// netplay rollback) call `retro_run` more than once per presented frame, so
/// the 3-frame (50 ms) pulse shrank to 2 frames at run-ahead 1 and to 1
/// frame (17 ms) at run-ahead 2 -- under the 40-70 ms the real coin switch
/// closes for. The pulse is now timed against the console's own frame
/// counter, which a restore rewinds, so it is the same three frames whatever
/// the run-ahead setting.
#[test]
fn the_vs_coin_pulse_is_three_emulated_frames_under_run_ahead() {
    let _frontend = frontend();
    let expected = ".....111............";
    for ahead in 0..=2 {
        assert_eq!(
            vs_coin_under_run_ahead(ahead, expected.len()),
            expected,
            "coin bit per presented frame at run-ahead {ahead}"
        );
    }
}

/// NL-13's rollback half. A frontend that restores a state from before the
/// coin went in and replays (netplay rollback, rewind) must see the coin
/// where the REPLAYED input puts it. Counting calls, the latch kept whatever
/// the last call before the restore left in it -- host input is not in the
/// state -- so the replay began with a coin nobody had inserted yet; and a
/// panel that remembered the press across the restore would latch it on the
/// original frame even when the replayed input presses L later (a netplay
/// peer's corrected input).
#[test]
fn a_rollback_across_the_vs_coin_follows_the_replayed_input() {
    let _frontend = frontend();
    assert!(load(vs_probe_rom(false), true));
    let mut before = vec![0_u8; serialize_size()];
    let play = |from: usize, to: usize, press: std::ops::RangeInclusive<usize>| {
        let mut seen = String::new();
        for frame in from..to {
            PADS[0].store(if press.contains(&frame) { L } else { 0 }, SeqCst);
            run_frame();
            seen.push(if wram_head().0 & 0x20 == 0 { '.' } else { '1' });
        }
        seen
    };
    let lead_in = play(0, 4, 5..=6);
    assert!(serialize(&mut before));
    // The first timeline presses L on frames 5 and 6. Roll back to the end
    // of frame 3 with L still held, and replay with L on frames 7 and 8.
    let first = play(4, 7, 5..=6);
    assert!(unserialize(&before));
    let replay = play(4, 12, 7..=8);
    PADS[0].store(0, SeqCst);
    unload();
    assert_eq!(lead_in, "....");
    assert_eq!(first, ".11", "the first timeline's coin goes in on frame 5");
    assert_eq!(
        replay, "...111..",
        "the replayed timeline's coin goes in on frame 7, and only there"
    );
}

/// #583 review (CodeRabbit). A restore to the very frame the press was made
/// on is still a restore: the frontend saved before frame N, the player
/// pressed L during frame N, and the replay of frame N has no press (a
/// netplay peer's corrected input, a rewind). The rollback test above only
/// covered restores to frames BEFORE the press, and a record whose start was
/// the restored frame survived, so the replay latched a coin nobody pressed.
#[test]
fn a_restore_to_the_press_frame_drops_a_coin_the_replay_does_not_press() {
    let _frontend = frontend();
    assert!(load(vs_probe_rom(false), true));
    let mut at_press = vec![0_u8; serialize_size()];
    let play = |from: usize, to: usize, press: Option<usize>| {
        let mut seen = String::new();
        for frame in from..to {
            PADS[0].store(if press == Some(frame) { L } else { 0 }, SeqCst);
            run_frame();
            seen.push(if wram_head().0 & 0x20 == 0 { '.' } else { '1' });
        }
        seen
    };
    let lead_in = play(0, 5, None);
    assert!(serialize(&mut at_press));
    let first = play(5, 6, Some(5));
    assert!(unserialize(&at_press));
    let replay = play(5, 10, None);
    PADS[0].store(0, SeqCst);
    unload();
    assert_eq!(lead_in, ".....");
    assert_eq!(first, "1", "the first timeline's coin goes in on frame 5");
    assert_eq!(replay, ".....", "the replay never presses L, so no coin");
}

/// A 16 KiB NROM cartridge whose program counts as fast as it can: a 24-bit
/// counter at `$00-$02`, eight CPU cycles per step of its low byte. What it
/// reaches in a frame measures how much CPU time the frame had. `dual` puts
/// it under a Vs. `DualSystem` header, so a cabinet runs it on both consoles.
///
/// ```text
/// $C000  SEI / CLD / LDA #0 / STA $00 / STA $01 / STA $02
/// $C00A  INC $00 / BNE $C00A / INC $01 / BNE $C00A / INC $02 / JMP $C00A
/// ```
fn counter_rom(dual: bool) -> &'static [u8] {
    let mut rom = vec![0u8; 16 + 16 * 1024 + 8 * 1024];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 1;
    rom[5] = 1;
    if dual {
        rom[7] = 0x08 | 0x01;
        rom[13] = 0x50;
    }
    let program = [
        0x78, 0xD8, 0xA9, 0x00, 0x85, 0x00, 0x85, 0x01, 0x85, 0x02, // init
        0xE6, 0x00, 0xD0, 0xFC, // $C00A INC $00, BNE $C00A
        0xE6, 0x01, 0xD0, 0xF8, // INC $01, BNE $C00A
        0xE6, 0x02, 0x4C, 0x0A, 0xC0, // INC $02, JMP $C00A
    ];
    rom[16..16 + program.len()].copy_from_slice(&program);
    rom[16 + 0x3FFA..16 + 0x4000].copy_from_slice(&[0x00, 0xC0, 0x00, 0xC0, 0x00, 0xC0]);
    Box::leak(rom.into_boxed_slice())
}

/// The counter [`counter_rom`] keeps in WRAM.
fn counter() -> u32 {
    let ram = system_ram().cast::<u8>();
    assert!(!ram.is_null());
    // SAFETY: WRAM is 2 KiB and stays allocated while the game is loaded.
    unsafe { u32::from_le_bytes([*ram, *ram.add(1), *ram.add(2), 0]) }
}

/// What the counter reaches in `frames` frames of a fresh load.
fn count_over(frames: u32) -> u32 {
    assert!(load(counter_rom(false), true));
    for _ in 0..frames {
        run_frame();
    }
    let n = counter();
    unload();
    n
}

/// v3.6.0 `T-LIBRETRO-EMU-OPTIONS`. The CPU overclock the desktop gained in
/// v3.1.0 (`Nes::set_cpu_overclock`) was not reachable from a libretro
/// frontend. `rustynes_cpu_overclock` = `k` must give the game `k` times the
/// CPU time per frame: the counting cartridge must count about `k` times as
/// far.
#[test]
fn the_cpu_overclock_option_gives_the_game_more_cpu_time() {
    let _frontend = frontend();
    let stock = count_over(10);
    set_option("rustynes_cpu_overclock", "2");
    let x2 = count_over(10);
    set_option("rustynes_cpu_overclock", "4");
    let x4 = count_over(10);
    set_option("rustynes_cpu_overclock", "1");
    let back = count_over(10);
    assert!(stock > 30_000, "fixture: the cartridge counts ({stock})");
    let ratio = |n: u32| f64::from(n) / f64::from(stock);
    assert!(
        (1.95..2.05).contains(&ratio(x2)),
        "x2 counted {x2} against {stock}"
    );
    assert!(
        (3.9..4.1).contains(&ratio(x4)),
        "x4 counted {x4} against {stock}"
    );
    assert_eq!(back, stock, "x1 is stock again");
}

/// A 16 KiB NROM cartridge that puts sixteen sprites on scanlines 101-108,
/// one every 16 pixels from x = 0, each a solid tile in white over a black
/// backdrop, with the background off. Stock hardware draws the first eight
/// on a line; the sprite-limit option draws all sixteen.
fn sprite_rom() -> &'static [u8] {
    let mut rom = vec![0u8; 16 + 16 * 1024 + 8 * 1024];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 1;
    rom[5] = 1;
    #[rustfmt::skip]
    let program = [
        0x78, 0xD8, 0xA9, 0x00, 0x8D, 0x00, 0x20, 0x8D, 0x01, 0x20, // rendering off
        0x2C, 0x02, 0x20, 0x10, 0xFB, // $C00A wait for vblank
        0x2C, 0x02, 0x20, 0x10, 0xFB, // $C00F and again
        0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20, // $3F00
        0xA9, 0x0F, 0x8D, 0x07, 0x20, // black backdrop
        0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x11, 0x8D, 0x06, 0x20, // $3F11
        0xA9, 0x30, 0x8D, 0x07, 0x20, // white
        0xA9, 0x00, 0x8D, 0x03, 0x20, 0xA2, 0x00, // OAMADDR 0, X = 0
        0xA9, 0x64, 0x8D, 0x04, 0x20, // $C039 Y = 100
        0xA9, 0x00, 0x8D, 0x04, 0x20, 0x8D, 0x04, 0x20, // tile 0, attributes 0
        0x8A, 0x0A, 0x0A, 0x0A, 0x0A, 0x8D, 0x04, 0x20, // X = 16 * index
        0xE8, 0xE0, 0x10, 0xD0, 0xE6, // INX, CPX #16, BNE $C039
        0xA9, 0xF0, 0xA0, 0xC0, // the other 48 sprites below the screen
        0x8D, 0x04, 0x20, 0x88, 0xD0, 0xFA, // $C057 STA $2004, DEY, BNE $C057
        0xA9, 0x00, 0x8D, 0x05, 0x20, 0x8D, 0x05, 0x20, // scroll 0
        0xA9, 0x14, 0x8D, 0x01, 0x20, // sprites on, including the left 8 pixels
        0x4C, 0x6A, 0xC0, // $C06A JMP $C06A
    ];
    rom[16..16 + program.len()].copy_from_slice(&program);
    rom[16 + 0x3FFA..16 + 0x4000].copy_from_slice(&[0x00, 0xC0, 0x00, 0xC0, 0x00, 0xC0]);
    // Tile 0: low plane solid, high plane clear, so every pixel is colour 1.
    rom[16 + 16 * 1024..16 + 16 * 1024 + 8].fill(0xFF);
    Box::leak(rom.into_boxed_slice())
}

/// The frame the sprite cartridge presents after five frames.
fn sprite_frame() -> Vec<u8> {
    KEEP_FRAME.store(true, SeqCst);
    assert!(load(sprite_rom(), true));
    for _ in 0..5 {
        run_frame();
    }
    let frame = held(&LAST_FRAME).clone();
    unload();
    KEEP_FRAME.store(false, SeqCst);
    frame
}

/// The lit pixels of scanline `y` of an XRGB8888 frame `NES_W` wide.
fn lit_on(frame: &[u8], y: usize) -> usize {
    let row = &frame[y * NES_W * 4..(y + 1) * NES_W * 4];
    let backdrop = &row[NES_W * 4 - 4..];
    row.chunks(4).filter(|px| px[..3] != backdrop[..3]).count()
}

/// v3.6.0 `T-LIBRETRO-EMU-OPTIONS`. The desktop's v3.1.0 sprite-limit
/// option (`Nes::set_sprite_limit_disabled`) as `rustynes_remove_sprite_limit`:
/// with sixteen sprites on a line, stock draws eight (64 pixels), the
/// option sixteen (128).
#[test]
fn the_sprite_limit_option_draws_every_sprite_on_a_line() {
    let _frontend = frontend();
    let stock = sprite_frame();
    set_option("rustynes_remove_sprite_limit", "enabled");
    let all = sprite_frame();
    assert_eq!(lit_on(&stock, 104), 64, "stock: eight 8-pixel sprites");
    assert_eq!(lit_on(&all, 104), 128, "the option: all sixteen");
    assert_eq!(lit_on(&all, 90), 0, "and nothing off their lines");
}

/// Every option at its default, whether the frontend reports the default or
/// reports nothing, leaves the core as it was before the options existed:
/// the frames are a bare console's, byte for byte.
#[test]
fn the_default_options_leave_the_output_byte_identical() {
    let _frontend = frontend();
    let unset = sprite_frame();
    let unset_count = count_over(10);
    for spec in &crate::options::OPTIONS {
        set_option(
            spec.key.to_str().expect("ASCII"),
            spec.default_value().to_str().expect("ASCII"),
        );
    }
    let explicit = sprite_frame();
    let explicit_count = count_over(10);
    let oracle = oracle_frame(Nes::from_rom(sprite_rom()).expect("parses"), 5);
    assert!(
        unset == oracle,
        "no option answered: a bare console's frame"
    );
    assert!(
        explicit == oracle,
        "every option at its default: the same frame"
    );
    let mut bare = Nes::from_rom(counter_rom(false)).expect("parses");
    for _ in 0..10 {
        bare.run_frame();
    }
    let w = bare.wram();
    let bare_count = u32::from_le_bytes([w[0], w[1], w[2], 0]);
    assert_eq!((unset_count, explicit_count), (bare_count, bare_count));
}

/// The options record at the end of a state, decoded.
fn recorded(state: &[u8]) -> crate::options::OptionValues {
    crate::options::split_state(state)
        .expect("a valid record")
        .1
        .expect("a record")
}

/// v3.6.0 `T-LIBRETRO-EMU-OPTIONS`, the half that makes the options
/// "recorded": they change what a movie replays and what a netplay peer
/// runs, and a libretro frontend carries both in save states, so every
/// state ends with the options it was made under and a restore applies
/// them. Restored into a core running stock, a state taken at x2 must go on
/// exactly as the x2 run did, cycle pattern included: ten frames later the
/// cartridge's state matches the straight run's byte for byte, and since
/// v3.7.0 so does a cabinet's (until then its decay ages were one cycle out
/// after the round trip, a core finding of its own:
/// `a_cabinet_state_round_trips_byte_for_byte_under_the_overclock`).
#[test]
fn a_state_carries_its_emulation_options() {
    let _frontend = frontend();
    for dual in [false, true] {
        set_option("rustynes_cpu_overclock", "2");
        set_option("rustynes_remove_sprite_limit", "enabled");
        assert!(load(counter_rom(dual), true));
        let size = serialize_size();
        for _ in 0..9 {
            run_frame();
        }
        let mut s10 = vec![0_u8; size];
        assert!(serialize(&mut s10));
        for _ in 0..10 {
            run_frame();
        }
        let mut straight = vec![0_u8; size];
        assert!(serialize(&mut straight));
        let straight_count = counter();

        // The user turns both off; the core runs stock again.
        set_option("rustynes_cpu_overclock", "1");
        set_option("rustynes_remove_sprite_limit", "disabled");
        run_frame();
        let mut stock = vec![0_u8; size];
        assert!(serialize(&mut stock));
        assert_eq!(recorded(&stock).cpu_overclock, 1);

        #[cfg(target_arch = "x86_64")]
        held(&LOGGED).clear();
        assert!(unserialize(&s10), "the x2 state loads into a stock core");
        #[cfg(target_arch = "x86_64")]
        assert!(
            held(&LOGGED)
                .iter()
                .any(|l| l.contains("CPU overclock x2") && l.contains("sprite limit removed")),
            "the log says the state brought its options: {:?}",
            held(&LOGGED)
        );
        for _ in 0..10 {
            run_frame();
        }
        let mut replayed = vec![0_u8; size];
        assert!(serialize(&mut replayed));
        let replayed_count = counter();
        unload();
        let r = recorded(&s10);
        assert_eq!(
            (r.cpu_overclock, r.sprite_limit_disabled),
            (2, true),
            "dual {dual}"
        );
        assert_eq!(
            replayed_count, straight_count,
            "dual {dual}: the restored x2 timeline computed something else"
        );
        // Both machines byte for byte since v3.7.0: the cabinet was exempt
        // here until its decay ages round-tripped
        // (`a_cabinet_state_round_trips_byte_for_byte_under_the_overclock`).
        assert!(
            replayed == straight,
            "dual {dual}: the restored x2 timeline differs from the straight x2 run"
        );
    }
}

/// FOUND by v3.6.0 `T-LIBRETRO-EMU-OPTIONS`, not caused by it: a Vs.
/// `DualSystem` cabinet's state, saved and restored at CPU overclock x2 with
/// no option change at all, runs on to a state ten frames later that differs
/// from the straight run's in 64 bytes, every one inside the two consoles'
/// PPU sections where the OAM-decay ages are encoded (`now - timestamp`,
/// `now` = `dot_counter / 3`; each age is one larger after the restore). At
/// x1 the same round trip is exact, and the cartridge path (slim states) is
/// exact at x2. The decay model is off, so the ages are inert and the game
/// computes the same thing (`a_state_carries_its_emulation_options`), but a
/// frontend comparing state CRCs (RetroArch netplay) would see a desync.
///
/// FIXED in v3.7.0 (`T-CABINET-OVERCLOCK-DECAY-STATE`, `PPU_SNAPSHOT_VERSION`
/// 14): the age was exact only when the restored counter shared the saved
/// one's phase modulo 3, and at x2 a frame is not a whole number of 3-dot
/// cycles. The snapshot now carries the decay clock's phase and a restore
/// aligns to it. No longer ignored.
#[test]
fn a_cabinet_state_round_trips_byte_for_byte_under_the_overclock() {
    let _frontend = frontend();
    set_option("rustynes_cpu_overclock", "2");
    assert!(load(counter_rom(true), true));
    let size = serialize_size();
    for _ in 0..9 {
        run_frame();
    }
    let mut saved = vec![0_u8; size];
    assert!(serialize(&mut saved));
    for _ in 0..10 {
        run_frame();
    }
    let mut straight = vec![0_u8; size];
    assert!(serialize(&mut straight));
    assert!(unserialize(&saved));
    for _ in 0..10 {
        run_frame();
    }
    let mut again = vec![0_u8; size];
    assert!(serialize(&mut again));
    unload();
    let differ = (0..size).filter(|&i| again[i] != straight[i]).count();
    assert_eq!(differ, 0, "{differ} bytes differ after a round trip at x2");
}

/// A state with no options record -- every state before v3.6.0 -- loads as
/// before and leaves the options as the menu has them; a record holding a
/// value no menu offers refuses the whole state; and a refused restore that
/// would have changed the multiplier puts the machine and the multiplier
/// back.
#[test]
fn states_without_a_record_load_and_bad_records_refuse() {
    let _frontend = frontend();
    set_option("rustynes_cpu_overclock", "3");
    assert!(load(counter_rom(false), true));
    let size = serialize_size();
    for _ in 0..10 {
        run_frame();
    }
    let mut x3 = vec![0_u8; size];
    assert!(serialize(&mut x3));
    set_option("rustynes_cpu_overclock", "1");
    run_frame();
    let mut before = vec![0_u8; size];
    assert!(serialize(&mut before));

    // No record: the last 16 bytes are zero, as an older core left them.
    let mut old = x3.clone();
    let at = old.len() - crate::options::STATE_TRAILER_LEN;
    old[at..].fill(0);
    assert!(unserialize(&old), "a state without a record still loads");
    let mut after_old = vec![0_u8; size];
    assert!(serialize(&mut after_old));
    assert_eq!(
        recorded(&after_old).cpu_overclock,
        1,
        "and keeps the menu's options"
    );

    assert!(unserialize(&before));
    let mut bad = x3.clone();
    bad[at + 10] = 9;
    assert!(!unserialize(&bad), "an overclock of 9 is refused");
    let mut damaged = x3;
    reject_last_cpu_section(&mut damaged);
    assert!(!unserialize(&damaged), "a damaged x3 state is refused");
    let mut after = vec![0_u8; size];
    assert!(serialize(&mut after));
    unload();
    assert!(
        after == before,
        "refusals leave the machine, and its x1 multiplier, as they were"
    );
}

/// A 16 KiB NROM cartridge that starts a square wave on pulse 1 and idles,
/// so the audio stream carries a tone rather than silence.
///
/// ```text
/// $C000  LDA #$01 / STA $4015       pulse 1 on
///        LDA #$BF / STA $4000       duty 50%, constant volume 15
///        LDA #$FD / STA $4002 / LDA #$00 / STA $4003   ~440 Hz
///        JMP *
/// ```
fn tone_rom() -> &'static [u8] {
    let mut rom = vec![0u8; 16 + 16 * 1024 + 8 * 1024];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 1;
    rom[5] = 1;
    let program = [
        0xA9, 0x01, 0x8D, 0x15, 0x40, 0xA9, 0xBF, 0x8D, 0x00, 0x40, 0xA9, 0xFD, 0x8D, 0x02, 0x40,
        0xA9, 0x00, 0x8D, 0x03, 0x40, 0x4C, 0x14, 0xC0,
    ];
    rom[16..16 + program.len()].copy_from_slice(&program);
    rom[16 + 0x3FFA..16 + 0x4000].copy_from_slice(&[0x00, 0xC0, 0x00, 0xC0, 0x00, 0xC0]);
    Box::leak(rom.into_boxed_slice())
}

/// The mono samples a bare console produces over `frames` frames of `rom`,
/// drained per frame as the core drains them.
fn oracle_audio(rom: &[u8], frames: u32) -> Vec<f32> {
    let mut nes = Nes::from_rom(rom).expect("parses");
    let mut out = Vec::new();
    let mut buf = vec![0.0_f32; 4096];
    for _ in 0..frames {
        nes.run_frame();
        let n = nes.drain_audio_into(&mut buf);
        out.extend_from_slice(&buf[..n]);
    }
    out
}

/// Load `rom`, run `frames` frames recording the audio, and return
/// (`int16_t` samples, float samples) as the frontend received them.
fn recorded_audio(rom: &'static [u8], frames: u32) -> (Vec<i16>, Vec<f32>) {
    held(&I16_AUDIO).clear();
    held(&F32_AUDIO).clear();
    KEEP_AUDIO.store(true, SeqCst);
    assert!(load(rom, true));
    for _ in 0..frames {
        run_frame();
    }
    unload();
    KEEP_AUDIO.store(false, SeqCst);
    (held(&I16_AUDIO).clone(), held(&F32_AUDIO).clone())
}

/// v3.6.0, plan row 2. `GET_AUDIO_SAMPLE_BATCH_FLOAT` (upstream libretro.h,
/// 2026-06-29) lets a frontend take float samples; the mixer is float, so
/// the core sends them as made. A frontend that does not offer it (every
/// released one) gets exactly the `int16_t` stream it got before: the
/// samples a bare console makes, at full scale `1.0`, duplicated to stereo.
/// One that offers it gets the same samples as floats and no `int16_t`
/// call, for the whole loaded game, as libretro.h's contract requires; the
/// next load negotiates again.
#[test]
fn float_audio_when_offered_and_the_int16_stream_unchanged_when_not() {
    const FRAMES: u32 = 20;
    let _frontend = frontend();
    let mono = oracle_audio(tone_rom(), FRAMES);
    assert!(
        mono.iter().any(|s| s.abs() > 0.05),
        "fixture: the cartridge makes a tone"
    );
    let stereo =
        |f: fn(f32) -> f32| -> Vec<f32> { mono.iter().flat_map(|&s| [f(s), f(s)]).collect() };

    let (i16s, floats) = recorded_audio(tone_rom(), FRAMES);
    let expected_i16: Vec<i16> = mono
        .iter()
        .flat_map(|&s| [sample_to_i16(s), sample_to_i16(s)])
        .collect();
    assert!(floats.is_empty(), "not offered: no float call");
    assert!(
        i16s == expected_i16,
        "not offered: the int16 stream is unchanged"
    );

    // libretro.h: "If this returns false the core must keep using the int16
    // callbacks", whatever the frontend left in the struct.
    REFUSE_FLOAT_AFTER_FILLING.store(true, SeqCst);
    let (i16s, floats) = recorded_audio(tone_rom(), FRAMES);
    REFUSE_FLOAT_AFTER_FILLING.store(false, SeqCst);
    assert!(floats.is_empty(), "refused: no float call");
    assert!(
        i16s == expected_i16,
        "refused: the int16 stream is unchanged"
    );

    OFFER_FLOAT_AUDIO.store(true, SeqCst);
    let (i16s, floats) = recorded_audio(tone_rom(), FRAMES);
    assert!(i16s.is_empty(), "offered: no int16 call");
    assert!(
        floats == stereo(|s| s),
        "offered: the mixer's samples, as made"
    );

    // Committed for the loaded game: withdrawing the offer mid-game changes
    // nothing until the next load, which negotiates again.
    held(&I16_AUDIO).clear();
    held(&F32_AUDIO).clear();
    KEEP_AUDIO.store(true, SeqCst);
    assert!(load(tone_rom(), true));
    run_frame();
    OFFER_FLOAT_AUDIO.store(false, SeqCst);
    run_frame();
    unload();
    let (mid_i16, mid_f32) = (held(&I16_AUDIO).clone(), held(&F32_AUDIO).clone());
    KEEP_AUDIO.store(false, SeqCst);
    assert!(
        mid_i16.is_empty() && !mid_f32.is_empty(),
        "one format per loaded game"
    );
    let (i16s, floats) = recorded_audio(tone_rom(), 2);
    assert!(
        !i16s.is_empty() && floats.is_empty(),
        "the next load is int16 again"
    );
}

/// The float path's scale and saturation: full scale `1.0`, as the `int16_t`
/// path's; out-of-range samples clamp to libretro's `[-1.0, 1.0]`; a NaN is
/// `0.0`, as the `int16_t` cast makes it.
#[test]
fn float_samples_keep_the_int16_scale_and_saturate_the_same_way() {
    for s in [0.0_f32, 0.5, -0.385, 0.87, 1.0, -1.0] {
        assert_eq!(sample_to_f32(s), s);
        assert_eq!(
            sample_to_i16(sample_to_f32(s)),
            sample_to_i16(s),
            "{s}: one scale for both paths"
        );
    }
    assert_eq!(sample_to_f32(1.5), 1.0);
    assert_eq!(sample_to_f32(-7.0), -1.0);
    assert_eq!(sample_to_f32(f32::NAN), 0.0);
    assert_eq!(sample_to_i16(f32::NAN), 0);
}

/// `frames` frames of `nes` with no input, as XRGB8888 (the core's R/B swap).
fn oracle_frame(mut nes: Nes, frames: u32) -> Vec<u8> {
    for _ in 0..frames {
        nes.run_frame();
    }
    let mut out = nes.framebuffer().to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    out
}

/// libretro re-audit NL-08, the palette through the load path. The core
/// loaded Vs. dumps through `Emu::from_rom` alone, so an iNES 1.0 dump
/// rendered with the parser's default 2C03 palette instead of the one the
/// Vs. database names. For the first single-console dump under `tests/roms`
/// that the database lists with a different PPU, the frame the core presents
/// after `FRAMES` frames must equal a console built with the database
/// applied, and differ from one without it. The committed corpus has no Vs.
/// dump, so in CI this finds none and checks nothing; locally it runs on the
/// gitignored `external/` dumps.
#[test]
fn a_vs_dump_in_the_database_renders_with_its_palette() {
    const FRAMES: u32 = 300;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms");
    let mut paths = Vec::new();
    crate::tests::walk_nes(&root, &mut paths);
    paths.sort();
    let pick = paths.iter().find_map(|path| {
        let bytes = std::fs::read(path).ok()?;
        let nes = Nes::from_rom(&bytes).ok()?;
        let entry = rustynes_core::vs_db::lookup(&nes)?;
        (!entry.dual_system && nes.is_vs_system()).then_some((path.clone(), bytes, entry))
    });
    let Some((path, bytes, entry)) = pick else {
        eprintln!("no Vs. database dump under tests/roms; skipped");
        return;
    };
    let with_db = {
        let mut nes = Nes::from_rom(&bytes).expect("loads");
        nes.set_vs_ppu_type(entry.vs_ppu_type);
        nes.set_vs_dip(entry.vs_dip);
        oracle_frame(nes, FRAMES)
    };
    let without = oracle_frame(Nes::from_rom(&bytes).expect("loads"), FRAMES);

    let _frontend = frontend();
    KEEP_FRAME.store(true, SeqCst);
    assert!(load(Box::leak(bytes.into_boxed_slice()), true));
    for _ in 0..FRAMES {
        run_frame();
    }
    let presented = held(&LAST_FRAME).clone();
    unload();
    KEEP_FRAME.store(false, SeqCst);

    assert_ne!(
        with_db,
        without,
        "{}: pick a dump whose palette differs",
        path.display()
    );
    assert!(
        presented == with_db,
        "{}: the core must present the database's palette",
        path.display()
    );
}

/// v2.9.8 — the core applies the game database's load-time corrections,
/// through the same two functions every platform calls
/// (`rustynes_gamedb::correct_rom` / `correct_console`).
///
/// Until v2.9.8 the core handed the frontend's bytes straight to
/// `Emu::from_rom`, so a RetroArch user got none of the database's mapper,
/// submapper or region fixes. The image is one the database matches as
/// Gradius (Europe) with every corrected field wrong: uncorrected it is NROM
/// with 32 KiB of CHR, which NROM refuses, so `retro_load_game` failed;
/// corrected it is CNROM at PAL timing, and the frontend must be told PAL.
/// (The mirroring half is pinned below the C ABI, by
/// `tests::a_cartridge_gets_the_game_database_mirroring`: no libretro call
/// reports a nametable arrangement.)
#[test]
fn a_cartridge_gets_the_game_database_corrections() {
    let rom = rustynes_gamedb::test_support::gradius_europe_with_a_wrong_header();
    let _frontend = frontend();
    assert!(
        load(Box::leak(rom.into_boxed_slice()), true),
        "the corrected image must load (uncorrected, NROM refuses it)"
    );
    // SAFETY: a plain query with no arguments, made while a game is loaded.
    let region = unsafe { rust_libretro::retro_get_region() };
    run_frame();
    unload();
    assert_eq!(
        region, RETRO_REGION_PAL,
        "the row's PAL region reaches the frontend"
    );
}

/// v3.8.2 (`T-MIRRORING-SETTING-HOSTS`). Four screens put 2 KiB more into a
/// state than the game had at load, when the frontend asked for the size, and
/// they are an option a replay or a netplay peer must share: a state made with
/// them fits, and a core running without them takes them from it.
#[test]
fn a_state_carries_the_four_screens() {
    let _frontend = frontend();
    set_option("rustynes_mirroring", "cartridge");
    assert!(load(NESTEST, true));
    let size = serialize_size();
    for port in 0..2 {
        set_port(port, RETRO_DEVICE_LIGHTGUN); // the largest state there is
    }
    run_frame();
    set_option("rustynes_mirroring", "four_screens");
    run_frame();
    let mut four = vec![0_u8; size];
    assert!(serialize(&mut four), "it fits the size given at load");
    assert!(recorded(&four).four_screens);
    run_frame();
    let mut straight = vec![0_u8; size];
    assert!(serialize(&mut straight));

    set_option("rustynes_mirroring", "cartridge");
    run_frame();
    let mut stock = vec![0_u8; size];
    assert!(serialize(&mut stock));
    assert!(!recorded(&stock).four_screens);
    assert!(unserialize(&four), "into a core without them");
    run_frame();
    let mut replayed = vec![0_u8; size];
    assert!(serialize(&mut replayed));
    assert!(
        replayed == straight,
        "the state's own run, not the option's"
    );
    unload();
}

/// v3.8.4: a Vs. System game played with the light gun. With no port set to one the player is
/// told where to choose it; set on port 2, it is the cabinet's gun, and its trigger is the
/// eighth bit the game reads on `$4016`.
#[test]
fn a_vs_gun_game_is_played_through_the_frontends_light_gun() {
    static GUN: &[u8] = include_bytes!("../../../tests/roms/vs/gun.nes");
    let _frontend = frontend();
    let shown = || held(&MESSAGES).clone();
    for port in 0..2 {
        set_port(port, RETRO_DEVICE_JOYPAD);
    }
    let before = shown().len();
    assert!(load(GUN, true));
    run_frame();
    let said = &shown()[before..];
    assert!(said.len() == 1 && said[0].contains("light gun"), "{said:?}");

    // The frontend gives the ports their saved devices after the game is loaded.
    unload();
    let before = shown().len();
    assert!(load(GUN, true));
    set_port(1, RETRO_DEVICE_LIGHTGUN);
    run_frame();
    assert_eq!(shown().len(), before, "a port is one by the first frame");

    KEEP_FRAME.store(true, SeqCst);
    // The ROM shows what it read as squares; the eighth is at row 3, column 15.
    let eighth = |pulled: bool| {
        TRIGGER.store(pulled, SeqCst);
        for _ in 0..12 {
            run_frame();
        }
        held(&LAST_FRAME)[(3 * 8 + 4) * 256 * 4 + (15 * 8 + 4) * 4]
    };
    for gun in 0..2 {
        set_port(gun, RETRO_DEVICE_LIGHTGUN);
        set_port(1 - gun, RETRO_DEVICE_JOYPAD);
        TRIGGER_PORT.store(gun, SeqCst);
        assert_eq!((eighth(false), eighth(true)), (0, 0xFF), "on port {gun}");
    }
    TRIGGER_PORT.store(u32::MAX, SeqCst);
    TRIGGER.store(false, SeqCst);
    KEEP_FRAME.store(false, SeqCst);

    // The cabinet's buttons are on $4017, whichever port has the gun and whichever a pad: a
    // player with one pad has it on port 1. `$600F` is the button A the ROM read there.
    let console = || {
        for _ in 0..12 {
            run_frame();
        }
        let mut state = vec![0_u8; serialize_size()];
        assert!(serialize(&mut state));
        let mut nes = Nes::from_rom(GUN).unwrap();
        let (state, _) = crate::options::split_state(&state).expect("a valid record");
        nes.restore(state).expect("the state");
        nes
    };
    let button = || console().cpu_bus_peek(0x600F);
    for gun in 0..2 {
        set_port(gun, RETRO_DEVICE_LIGHTGUN);
        set_port(1 - gun, RETRO_DEVICE_JOYPAD);
        assert_eq!(button(), 0, "gun on {gun}, nothing pressed");
        for (pad, held) in PADS.iter().enumerate().take(2) {
            held.store(1 << RETRO_DEVICE_ID_JOYPAD_A, SeqCst);
            assert_eq!(button(), 1, "gun on {gun}, pad on {pad}");
            held.store(0, SeqCst);
        }
    }
    // One stick cannot be held both ways, as two pads can be together.
    let p2 = || rustynes_core::FrameInput::held_on(&console()).p2;
    for (one, other) in [
        (RETRO_DEVICE_ID_JOYPAD_UP, RETRO_DEVICE_ID_JOYPAD_DOWN),
        (RETRO_DEVICE_ID_JOYPAD_RIGHT, RETRO_DEVICE_ID_JOYPAD_LEFT),
    ] {
        PADS[0].store(1 << one | 1 << RETRO_DEVICE_ID_JOYPAD_A, SeqCst);
        assert_eq!(p2().bits().count_ones(), 2, "{one} alone");
        PADS[1].store(1 << other, SeqCst);
        assert_eq!(p2(), rustynes_core::Buttons::A, "{one} against {other}");
        PADS[0].store(0, SeqCst);
        PADS[1].store(0, SeqCst);
    }
    // Without a gun each stick is its own again.
    set_port(0, RETRO_DEVICE_JOYPAD);
    set_port(1, RETRO_DEVICE_JOYPAD);
    PADS[0].store(1 << RETRO_DEVICE_ID_JOYPAD_A, SeqCst);
    assert_eq!(button(), 0, "the right stick is not the left one");
    PADS[0].store(0, SeqCst);
    unload();
}

/// v3.8.4 (sixth review on #871): a state that is loaded and taken again at once is the same
/// bytes, with the gun aimed and its trigger pulled: run-ahead and netplay compare them. In a
/// Vs. System and on a home console, with the gun on either port.
#[test]
fn a_state_taken_while_shooting_comes_back_as_it_was() {
    static GUN: &[u8] = include_bytes!("../../../tests/roms/vs/gun.nes");
    static HOME: &[u8] = include_bytes!("../../../tests/roms/nestest/nestest.nes");
    let _frontend = frontend();
    for rom in [GUN, HOME] {
        for gun in 0..2 {
            set_port(gun, RETRO_DEVICE_LIGHTGUN);
            set_port(1 - gun, RETRO_DEVICE_JOYPAD);
            assert!(load(rom, true));
            TRIGGER.store(true, SeqCst);
            for _ in 0..3 {
                run_frame();
            }
            let mut taken = vec![0_u8; serialize_size()];
            assert!(serialize(&mut taken));
            TRIGGER.store(false, SeqCst);
            run_frame();
            let mut other = vec![0_u8; serialize_size()];
            assert!(serialize(&mut other));
            assert!(other != taken);
            assert!(unserialize(&taken));
            let mut again = vec![0_u8; serialize_size()];
            assert!(serialize(&mut again));
            assert!(again == taken, "gun on port {gun}");
            // A port that has nothing to do with it does not touch it either.
            set_port(3, RETRO_DEVICE_JOYPAD);
            assert!(serialize(&mut again));
            assert!(again == taken, "gun on port {gun}, port 4 set");
            unload();
        }
        set_port(0, RETRO_DEVICE_JOYPAD);
        set_port(1, RETRO_DEVICE_JOYPAD);
    }
}

/// v3.8.4: a cabinet of two consoles says with its first frame that the game is played with a
/// gun it does not have, whatever the ports are, and a game unloaded before it ran leaves
/// nothing for the next one to say.
#[test]
fn a_cabinet_of_two_consoles_shows_its_message() {
    static TWO: [u8; include_bytes!("../../../tests/roms/vs/gun.nes").len()] = {
        let mut rom = *include_bytes!("../../../tests/roms/vs/gun.nes");
        rom[13] |= 5 << 4;
        rom
    };
    let _frontend = frontend();
    let shown = || held(&MESSAGES).clone();
    for device in [RETRO_DEVICE_JOYPAD, RETRO_DEVICE_LIGHTGUN] {
        set_port(0, device);
        let before = shown().len();
        assert!(load(&TWO, true));
        unload(); // and every port is a pad again
        assert!(load(&TWO, true));
        set_port(0, device);
        run_frame();
        run_frame();
        let said = &shown()[before..];
        assert!(
            said.len() == 1 && said[0].contains("two consoles"),
            "{said:?}"
        );
        unload();
    }
    set_port(0, RETRO_DEVICE_JOYPAD);
}

/// v3.8.3 (review on #859): a frontend that takes a state before the first frame, and gives
/// it back, must not have the game's own save go over the Datach's shared memory.
#[test]
fn a_state_before_the_first_frame_has_the_shared_memory() {
    static DATACH: [u8; 16 + 0x8000] = {
        let mut rom = [0xEA; 16 + 0x8000];
        let header = [
            b'N', b'E', b'S', 0x1A, 2, 0, 0xD2, 0x98, 0, 0, 0x10, 7, 0, 0, 0, 0,
        ];
        let mut i = 0;
        while i < 16 {
            rom[i] = header[i];
            i += 1;
        }
        (rom[16 + 0x7FFC], rom[16 + 0x7FFD]) = (0x00, 0xC0);
        rom
    };
    let _frontend = frontend();
    let dir = std::path::Path::new(dirs().save.to_str().unwrap()).join("RustyNES");
    std::fs::create_dir_all(&dir).unwrap();
    let unit = dir.join("datach-main-unit.sav");
    std::fs::write(&unit, [0x22; 256]).unwrap();
    assert!(load(&DATACH, false));
    let mut state = vec![0_u8; serialize_size()];
    assert!(serialize(&mut state));
    assert!(unserialize(&state));
    unload();
    assert_eq!(std::fs::read(&unit).unwrap(), [0x22; 256]);

    // One that is no use is said on the screen, once.
    std::fs::write(&unit, [0x22; 100]).unwrap();
    let shown = || {
        MESSAGES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    };
    let before = shown().len();
    assert!(load(&DATACH, false));
    run_frame();
    run_frame();
    unload();
    let said = &shown()[before..];
    assert!(said.len() == 1 && said[0].contains("not saved"), "{said:?}");
    assert_eq!(std::fs::read(&unit).unwrap(), [0x22; 100]);
    // Queued by a state, and the game goes before its first frame: the next one has nothing
    // to say.
    let before = shown().len();
    assert!(load(&DATACH, false));
    assert!(serialize(&mut state));
    unload();
    std::fs::remove_file(&unit).unwrap();
    assert!(load(&DATACH, false));
    run_frame();
    unload();
    assert_eq!(shown().len(), before);
    assert!(
        !unit.exists(),
        "nothing was written, and nothing left of it"
    );
}
