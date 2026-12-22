//! Which icons files show: Arke's drawn ones, Windows' shell icons, or a custom picture per
//! extension. The Settings page writes the choice; views and the icon loader read it.
//!
//! The map is kept here rather than read from [`crate::settings::Settings`] on every item: a
//! folder of thousands of files asks once per item per frame, and the settings store is a GPUI
//! entity. [`apply`] copies the two settings in when they change and bumps [`generation`], which
//! [`crate::media::MediaKey`] puts in the key so a cached icon is not reused after a change.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use parking_lot::Mutex;

use crate::settings::Settings;

/// Path prefix of a custom extension icon's media key. `*` can't be in a file name.
pub(crate) const CUSTOM_PREFIX: &str = "*custom.";

struct Policy {
    windows: bool,
    custom: BTreeMap<String, PathBuf>,
    generation: u32,
}

static POLICY: LazyLock<Mutex<Policy>> = LazyLock::new(|| {
    Mutex::new(Policy {
        windows: Settings::default().use_windows_file_icons,
        custom: BTreeMap::new(),
        generation: 0,
    })
});

/// Copies the icon settings in. A change bumps [`generation`] so views ask for the new icons.
pub(crate) fn apply(settings: &Settings) {
    let custom = normalize_map(&settings.custom_extension_icons);
    let mut policy = POLICY.lock();
    if policy.windows == settings.use_windows_file_icons && policy.custom == custom {
        return;
    }
    policy.windows = settings.use_windows_file_icons;
    policy.custom = custom;
    policy.generation = policy.generation.wrapping_add(1);
}

/// Whether files of types Arke draws itself should use Windows' shell icon instead.
pub(crate) fn windows_file_icons() -> bool {
    POLICY.lock().windows
}

/// The custom icon file for `ext` (lowercase, no dot), if the user set one.
pub(crate) fn custom_path(ext: &str) -> Option<PathBuf> {
    if ext.is_empty() {
        return None;
    }
    POLICY.lock().custom.get(ext).cloned()
}

/// Whether `ext` has a custom icon.
pub(crate) fn has_custom(ext: &str) -> bool {
    !ext.is_empty() && POLICY.lock().custom.contains_key(ext)
}

/// Bumped when the icon settings change, so a media key of the old icons is another key.
pub(crate) fn generation() -> u32 {
    POLICY.lock().generation
}

/// `lua`, `.LUA` and `Lua` all name the same extension.
pub(crate) fn normalize_ext(ext: &str) -> String {
    ext.trim()
        .trim_start_matches('.')
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn normalize_map(map: &BTreeMap<String, PathBuf>) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    for (ext, path) in map {
        let ext = normalize_ext(ext);
        if ext.is_empty() || path.as_os_str().is_empty() {
            continue;
        }
        out.insert(ext, path.clone());
    }
    out
}

/// Largest icon file a custom extension icon is read from.
const MAX_ICON_FILE: u64 = 8 * 1024 * 1024;

/// The picture in the icon file at `path`, fitted to `px` (0: a large frame). Background thread.
pub(crate) fn load_icon_file(path: &Path, px: u32) -> Option<arke_core::thumbs::Thumbnail> {
    debug_assert!(!arke_core::fs::is_ui_thread());
    if std::fs::metadata(path).ok()?.len() > MAX_ICON_FILE {
        return None;
    }
    let px = if px == 0 { 256 } else { px };
    #[cfg(windows)]
    {
        crate::platform::windows::icons::icon_file(path, px)
    }
    #[cfg(target_os = "linux")]
    {
        crate::media::fit_icon(arke_platform::linux::icons::render(path, px)?, px)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let bytes = std::fs::read(path).ok()?;
        let icon = arke_core::thumbs::decode_thumbnail(&bytes, px).ok()?;
        crate::media::fit_icon(icon, px)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use std::path::PathBuf;

    #[test]
    fn extensions_are_normalized() {
        assert_eq!(normalize_ext(".LUA"), "lua");
        assert_eq!(normalize_ext(" Xml "), "xml");
        assert_eq!(normalize_ext("."), "");
    }

    #[test]
    fn apply_normalizes_custom_keys_and_bumps_generation() {
        let before = generation();
        let mut settings = Settings {
            use_windows_file_icons: true,
            ..Settings::default()
        };
        settings
            .custom_extension_icons
            .insert(".LUA".into(), PathBuf::from(r"C:\icons\lua.ico"));
        apply(&settings);
        assert!(windows_file_icons());
        assert_eq!(
            custom_path("lua").as_deref(),
            Some(Path::new(r"C:\icons\lua.ico"))
        );
        assert!(generation() > before);
        apply(&settings);
        let same = generation();
        apply(&settings);
        assert_eq!(
            generation(),
            same,
            "an unchanged policy keeps its generation"
        );
        settings.use_windows_file_icons = Settings::default().use_windows_file_icons;
        settings.custom_extension_icons.clear();
        apply(&settings);
    }

    #[test]
    fn a_png_icon_file_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mark.png");
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&path, png.into_inner()).unwrap();
        let loaded = std::thread::spawn(move || load_icon_file(&path, 16))
            .join()
            .unwrap()
            .expect("the png");
        assert!(loaded.width > 0 && loaded.height > 0);
        assert_eq!(
            loaded.rgba.len(),
            (loaded.width * loaded.height * 4) as usize
        );
    }
}
