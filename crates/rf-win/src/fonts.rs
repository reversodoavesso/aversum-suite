//! The fonts of the PC and those inside a file. Installing one is `fileactions::install_font_for_user`.

use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt as _,
    path::{Path, PathBuf},
};

use windows::{
    Win32::Graphics::{
        DirectWrite::*,
        Gdi::RemoveFontResourceW,
    },
    core::{HSTRING, Interface as _, PCWSTR, w},
};

pub(crate) const KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub name: String,
    /// 400 is regular, 700 is bold.
    pub weight: u32,
    pub italic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub name: String,
    pub styles: Vec<Style>,
    pub files: Vec<PathBuf>,
}

/// Every family of the PC, by name.
pub fn installed() -> windows::core::Result<Vec<Family>> {
    // SAFETY: plain COM calls; the collection lives through the reading.
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut all = None;
        factory.GetSystemFontCollection(&mut all, true)?;
        let mut families = all.map(|c| read(&c)).transpose()?.unwrap_or_default();
        families.sort_by_key(|f| f.name.to_lowercase());
        Ok(families)
    }
}

/// The families in a font file, which need not be installed.
pub fn in_file(path: &Path) -> windows::core::Result<Vec<Family>> {
    // SAFETY: as above.
    unsafe {
        let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let set = factory.CreateFontSetBuilder()?;
        set.AddFontFile(&factory.CreateFontFileReference(&HSTRING::from(path), None)?)?;
        read(&factory.CreateFontCollectionFromFontSet(&set.CreateFontSet()?)?.cast()?)
    }
}

unsafe fn read(all: &IDWriteFontCollection) -> windows::core::Result<Vec<Family>> {
    unsafe {
        let mut families = Vec::new();
        for i in 0..all.GetFontFamilyCount() {
            let family = all.GetFontFamily(i)?;
            let (mut styles, mut files) = (Vec::new(), Vec::new());
            for j in 0..family.GetFontCount() {
                // A broken font does not hide the others.
                let Ok(font) = family.GetFont(j) else { continue };
                if font.GetSimulations() != DWRITE_FONT_SIMULATIONS_NONE {
                    continue;
                }
                styles.push(Style {
                    name: font.GetFaceNames().map(|n| text(&n)).unwrap_or_default(),
                    weight: font.GetWeight().0 as u32,
                    italic: font.GetStyle() != DWRITE_FONT_STYLE_NORMAL,
                });
                if let Ok(Some(file)) = font.CreateFontFace().map(|f| file_of(&f))
                    && !files.contains(&file)
                {
                    files.push(file);
                }
            }
            styles.sort_by_key(|s| (s.weight, s.italic));
            families.push(Family { name: text(&family.GetFamilyNames()?), styles, files });
        }
        Ok(families)
    }
}

unsafe fn file_of(face: &IDWriteFontFace) -> Option<PathBuf> {
    unsafe {
        let mut count = 1;
        let mut file = None;
        face.GetFiles(&mut count, Some(&mut file)).ok()?;
        let file: IDWriteFontFile = file?;
        let (mut key, mut size) = (std::ptr::null_mut(), 0);
        file.GetReferenceKey(&mut key, &mut size).ok()?;
        let loader: IDWriteLocalFontFileLoader = file.GetLoader().ok()?.cast().ok()?;
        let mut path = vec![0; loader.GetFilePathLengthFromKey(key, size).ok()? as usize + 1];
        loader.GetFilePathFromKey(key, size, &mut path).ok()?;
        path.pop();
        Some(OsString::from_wide(&path).into())
    }
}

/// In the user's language, or the first one there is: the name that programs show.
unsafe fn text(names: &IDWriteLocalizedStrings) -> String {
    unsafe {
        let mut language = [0u16; 85];
        windows::Win32::Globalization::GetUserDefaultLocaleName(&mut language);
        let find = |name: PCWSTR| {
            let (mut at, mut found) = (0, Default::default());
            names.FindLocaleName(name, &mut at, &mut found).ok().filter(|_| found.as_bool()).map(|_| at)
        };
        let at = find(PCWSTR(language.as_ptr())).or_else(|| find(w!("en-us"))).unwrap_or(0);
        let Ok(length) = names.GetStringLength(at) else { return String::new() };
        let mut out = vec![0; length as usize + 1];
        let _ = names.GetString(at, &mut out);
        String::from_utf16_lossy(&out[..length as usize])
    }
}

/// The files that this user installed, with the name that each was entered under.
pub fn mine() -> Vec<(String, PathBuf)> {
    let Ok(key) = windows_registry::CURRENT_USER.open(KEY) else { return Vec::new() };
    let Ok(values) = key.values() else { return Vec::new() };
    values.filter_map(|(name, value)| Some((name, PathBuf::from(String::try_from(value).ok()?)))).collect()
}

/// Removes files that this user installed. Those of Windows or of every user are left alone. Returns how many went.
pub fn remove(files: &[PathBuf]) -> anyhow::Result<usize> {
    let same = |a: &Path, b: &Path| a.as_os_str().eq_ignore_ascii_case(b.as_os_str());
    let gone: Vec<_> = mine().into_iter().filter(|(_, m)| files.iter().any(|f| same(f, m))).collect();
    if gone.is_empty() {
        return Ok(0);
    }
    let key = windows_registry::CURRENT_USER.options().read().write().open(KEY)?;
    let kept = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Fonts"));
    for (name, file) in &gone {
        key.remove_value(name)?;
        let path = HSTRING::from(file.as_path());
        // It is counted once for each time it was loaded, with a limit for one that never lets go.
        // SAFETY: the path ends in a zero and lives through the calls.
        for _ in 0..16 {
            if !unsafe { RemoveFontResourceW(&path) }.as_bool() {
                break;
            }
        }
        // To the recycle bin. A copy that a program still draws with stays behind, unused: it is not in the list any more.
        if kept.as_deref().is_some_and(|k| file.parent().is_some_and(|p| same(p, k))) {
            if let Err(e) = crate::fileops::shell_delete_quiet(std::slice::from_ref(file), true) {
                log::warn!("the file of the font stays: {e:#}");
            }
        }
    }
    crate::fileactions::tell_fonts_changed();
    Ok(gone.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_own_fonts_are_read() {
        let all = installed().unwrap();
        let arial = all.iter().find(|f| f.name == "Arial").expect("every Windows has Arial");
        assert!(arial.styles.iter().any(|s| s.weight == 400 && !s.italic) && arial.styles.iter().any(|s| s.weight == 700 && s.italic));
        let file = arial.files.iter().find(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case("arial.ttf"))).unwrap();
        let inside = in_file(file).unwrap();
        assert_eq!((inside[0].name.as_str(), inside[0].styles.len()), ("Arial", 1));
        // Not this user's, so nothing happens to it.
        assert!(!mine().iter().any(|(_, m)| m == file));
        assert_eq!(remove(&arial.files).unwrap(), 0);
        assert!(file.exists());
    }

    #[test]
    fn what_is_not_a_font_is_refused() {
        assert!(in_file(Path::new(r"C:\Windows\win.ini")).map_or(true, |f| f.is_empty()));
    }
}
