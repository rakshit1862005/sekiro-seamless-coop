use pelite::pe64::{Pe, PeView};
use std::path::Path;
use std::sync::LazyLock;
use windows::Win32::System::LibraryLoader::GetModuleHandleA;
use windows::core::PCSTR;

mod bundle;
mod rva_data;

pub use bundle::RvaBundle;

use fromsoftware_shared::game_version::{GameVersion, LANG_ID_EN, LANG_ID_JP};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SekiroGameVersion {
    Ww1600,
    Jp1600,
}

impl GameVersion for SekiroGameVersion {
    // Upstream bug: `normalize` strips ":" (and "™"), so the colon here never matched.
    const NAME: &'static str = "sekiro shadows die twice";

    fn from_lang_version(lang_id: u16, version: &str) -> Option<Self> {
        match (lang_id, version) {
            (LANG_ID_EN, "1.6.0.0") => Some(Self::Ww1600),
            (LANG_ID_JP, "1.6.0.0") => Some(Self::Jp1600),
            _ => None,
        }
    }
}

impl SekiroGameVersion {
    const fn rvas(self) -> RvaBundle {
        // For lack of a better option, we're assuming that (unlike Elden Ring)
        // the RVAs are the same between the worldwide and Japanese
        // versions, but we haven't actually tested that yet. It's possible
        // we'll need to generate separate Japanese RVAs from a memory dump of
        // the decrypted Japanese executable.
        match self {
            Self::Ww1600 | Self::Jp1600 => rva_data::RVAS,
        }
    }
}

/// Inspect the PE as data, without executing it. Packaging can change its length
/// while leaving the product resources and the compiled function layout intact.
pub fn verify_executable(path: &Path) -> Result<(), String> {
    let mapping = pelite::ImageMap::open(path).map_err(|e| format!("could not map the executable: {e}"))?;
    let image = PeView::from_bytes(&mapping).map_err(|e| format!("unreadable 64-bit PE image: {e}"))?;
    SekiroGameVersion::detect(&image).map_err(|e| e.to_string())?;
    let header = image.file_header();
    if header.Machine != 0x8664 || header.TimeDateStamp != 0x5fa3e066 {
        return Err(format!("unrecognized Sekiro 1.06 build (machine {:#x}, timestamp {:#x})",
            header.Machine, header.TimeDateStamp));
    }
    // These functions are called by the player, world and reward systems. The
    // x64 exception table records their entry points independently of file padding.
    let table = image.exception().map_err(|e| format!("unreadable function table: {e}"))?;
    for (name, start) in [
        ("player creation", 0xA49460), ("player initialization", 0x7F86F0),
        ("character lookup", 0x6C1A10), ("item award", 0x918810),
    ] {
        if table.image().binary_search_by_key(&start, |record| record.BeginAddress).is_err() {
            return Err(format!("Sekiro 1.06 has an unfamiliar function layout ({name})"));
        }
    }
    Ok(())
}

/// Returns the RVA bundle for the current executable region and version.
///
/// This will panic if the current executable isn't supported by this package.
pub fn get() -> &'static RvaBundle {
    static RVAS: LazyLock<RvaBundle> = LazyLock::new(|| {
        let module = unsafe {
            PeView::module(GetModuleHandleA(PCSTR(std::ptr::null())).unwrap().0 as *const u8)
        };
        SekiroGameVersion::detect(&module)
            .unwrap_or_else(|e| panic!("{e}"))
            .rvas()
    });

    &RVAS
}
