//! v3.8.2 (S3.1): consoles that no HD pack is ever drawn over.
//!
//! With the `hd-pack` feature a new [`Nes`] records which tile drew every pixel,
//! at about a tenth of the frame time. The console the player sees is switched
//! by `EmuCore`; every other one the frontend makes (a race's ghost, the stems
//! and NSF exports, the hazard and dump checks, the speedrun runner) comes
//! through [`console`], and a test here reads the sources to keep it so.

use rustynes_core::Nes;

#[cfg(test)]
thread_local! {
    static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many consoles this thread has built through [`console`].
#[cfg(test)]
pub(crate) fn built() -> usize {
    BUILT.get()
}

/// A console fresh from one of `Nes`'s constructors, with the HD-pack telemetry
/// off. An error passes through. Without the `hd-pack` feature there is no
/// telemetry, and this does nothing.
///
/// # Errors
///
/// The constructor's own.
#[cfg_attr(not(feature = "hd-pack"), allow(clippy::missing_const_for_fn))]
pub fn console<E>(made: Result<Nes, E>) -> Result<Nes, E> {
    #[cfg(test)]
    BUILT.set(BUILT.get() + 1);
    #[cfg(feature = "hd-pack")]
    let made = made.map(|mut nes| {
        nes.set_hd_tile_telemetry(false);
        nes
    });
    made
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::path::Path;

    /// Files, by path below `src/`, whose consoles are installed through `EmuCore::set_nes` or
    /// `set_dual`, which switch them, or that build for the browser only, where
    /// there is no HD pack.
    const INSTALLED: [&str; 4] = ["app.rs", "emu.rs", "wasm.rs", "canvas_dual.rs"];

    /// Every way to make a console, or the two of a cabinet.
    const CONSTRUCTORS: [&str; 3] = ["Nes::from_", "Emu::from_", "VsDualSystem::from_"];

    fn visit(src: &Path, dir: &Path, bare: &mut Vec<String>, wrapped: &mut usize) {
        for entry in std::fs::read_dir(dir).expect("the source directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                visit(src, &path, bare, wrapped);
                continue;
            }
            let below = path.strip_prefix(src).expect("a path below `src/`");
            if below.extension().is_none_or(|e| e != "rs")
                || INSTALLED.iter().any(|f| below == Path::new(f))
                || below == Path::new("hdpack_off.rs")
                // Test modules in files of their own.
                || below.to_string_lossy().ends_with("_tests.rs")
            {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("a source file");
            let code: String = text
                .lines()
                .take_while(|l| !l.contains("mod tests {"))
                .filter(|l| !l.trim_start().starts_with("//"))
                .flat_map(str::split_whitespace)
                .collect();
            for (at, _) in CONSTRUCTORS.iter().flat_map(|c| code.match_indices(c)) {
                if code[..at].ends_with("hdpack_off::console(") {
                    *wrapped += 1;
                } else {
                    bare.push(format!(
                        "{}: {}",
                        path.display(),
                        code[at..].chars().take(40).collect::<String>()
                    ));
                }
            }
        }
    }

    #[test]
    fn every_tool_console_goes_through_here() {
        let (mut bare, mut wrapped) = (Vec::new(), 0);
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        visit(&src, &src, &mut bare, &mut wrapped);
        assert_eq!(bare, [""; 0], "made without `hdpack_off::console`");
        assert!(wrapped >= 15, "the scan sees them: {wrapped}");
    }

    #[cfg(feature = "hd-pack")]
    #[test]
    fn a_tool_console_has_no_hd_telemetry() {
        let rom = include_bytes!("../../../tests/roms/ghost/ghost_demo.nes");
        let made = rustynes_core::Nes::from_rom(rom);
        assert!(
            made.as_ref()
                .is_ok_and(rustynes_core::Nes::hd_tile_telemetry)
        );
        let nes = super::console(made).expect("parses");
        assert!(!nes.hd_tile_telemetry());
        assert_eq!(nes.hd_tile_source(), []);
    }
}
