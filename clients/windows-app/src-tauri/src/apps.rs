//! The app picker: open apps with their icon and window titles, one of
//! them recommended. The choice logic is OS-neutral and tested; on Windows
//! the windows come from `freefall-windows` (the same list Private mode
//! binds to) and the icons from the shell.

use serde::Serialize;

/// One top-level window as listed, topmost first.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub pid: u32,
    /// Full image path (or file name).
    pub exe: String,
    pub title: String,
    /// The app's own name (its file description), when known.
    pub description: Option<String>,
}

/// One app the person can share.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppChoice {
    pub pid: u32,
    /// File name, e.g. `notepad.exe`.
    pub exe: String,
    pub name: String,
    /// Its window titles, topmost first (at most 3).
    pub titles: Vec<String>,
    /// A PNG data URL, made on this PC (never fetched).
    pub icon: Option<String>,
    pub recommended: bool,
    /// Why it cannot be shared, when it cannot.
    pub blocked: Option<String>,
}

/// Shell parts that are never an app someone means.
const HIDDEN: &[&str] = &[
    "textinputhost",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "searchhost",
    "searchapp",
    "lockapp",
    "applicationframehost",
    "systemsettingsbroker",
    "gamebar",
    "widgets",
];

pub fn file_name(exe: &str) -> String {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_string()
}

fn stem(exe: &str) -> String {
    let f = file_name(exe).to_ascii_lowercase();
    f.strip_suffix(".exe").unwrap_or(&f).to_string()
}

/// A readable name: the file description, else the file name without
/// `.exe`, first letter capitalised.
pub fn friendly(exe: &str, description: Option<&str>) -> String {
    if let Some(d) = description.map(str::trim).filter(|d| !d.is_empty() && d.len() <= 60) {
        return d.to_string();
    }
    let f = file_name(exe);
    let s = f.strip_suffix(".exe").or_else(|| f.strip_suffix(".EXE")).unwrap_or(&f);
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => "App".into(),
    }
}

/// Group windows by app instance, drop Winfall and shell parts, mark
/// Windows Terminal as blocked, and recommend one: the app shared last
/// time if it is open, else the topmost app.
pub fn choose(windows: &[Candidate], own_pid: u32, last_app: Option<&str>) -> Vec<AppChoice> {
    let mut out: Vec<AppChoice> = Vec::new();
    for w in windows {
        let s = stem(&w.exe);
        let title = w.title.trim();
        if w.pid == own_pid || s == "winfall" || HIDDEN.contains(&s.as_str()) {
            continue;
        }
        // The desktop itself.
        if s == "explorer" && (title.is_empty() || title == "Program Manager") {
            continue;
        }
        if let Some(existing) = out.iter_mut().find(|a| a.pid == w.pid) {
            if !title.is_empty() && existing.titles.len() < 3 && !existing.titles.iter().any(|t| t == title) {
                existing.titles.push(title.to_string());
            }
            continue;
        }
        if title.is_empty() {
            continue;
        }
        let name = friendly(&w.exe, w.description.as_deref());
        out.push(AppChoice {
            pid: w.pid,
            exe: file_name(&w.exe),
            blocked: (s == crate::platform::TERMINAL.to_ascii_lowercase()).then(|| {
                format!("{name} cannot be shared: its tabs can hold other programs. Use a program with its own window.")
            }),
            name,
            titles: vec![title.to_string()],
            icon: None,
            recommended: false,
        });
    }
    let pick = last_app
        .and_then(|last| {
            out.iter()
                .position(|a| a.blocked.is_none() && a.exe.eq_ignore_ascii_case(last))
        })
        .or_else(|| out.iter().position(|a| a.blocked.is_none()));
    if let Some(i) = pick {
        out[i].recommended = true;
        let a = out.remove(i);
        out.insert(0, a);
    }
    out
}

/// The open apps on this PC.
pub fn list(own_pid: u32, last_app: Option<&str>) -> Vec<AppChoice> {
    #[cfg(windows)]
    {
        let mut apps = choose(&win::candidates(), own_pid, last_app);
        for a in &mut apps {
            a.icon = win::icon(a.pid);
        }
        apps
    }
    #[cfg(not(windows))]
    {
        // A developer build: the fixture app the fakes pretend to share.
        let fake = [Candidate {
            pid: freefall_client_core::runner::FAKE_TARGET.pid,
            exe: "fixture.exe".into(),
            title: "Winfall test window".into(),
            description: Some("Test app (nothing real is shared)".into()),
        }];
        choose(&fake, own_pid, last_app)
    }
}

/// Base64 for the icon data URL.
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// BGRA pixels (top-down) to a PNG data URL.
pub fn png_data_url(width: u32, height: u32, bgra: &[u8]) -> Option<String> {
    if bgra.len() != (width * height * 4) as usize || width == 0 || height == 0 {
        return None;
    }
    let mut rgba = bgra.to_vec();
    for px in rgba.chunks_mut(4) {
        px.swap(0, 2);
    }
    let mut png = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().ok()?;
        w.write_image_data(&rgba).ok()?;
    }
    Some(format!("data:image/png;base64,{}", base64(&png)))
}

#[cfg(windows)]
mod win {
    use super::Candidate;
    use freefall_windows::win::probe;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits,
        HGDIOBJ,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAGS_AND_ATTRIBUTES, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, GetWindowTextW, ICONINFO};
    use windows::core::{HSTRING, PCWSTR};

    fn title(hwnd: isize) -> String {
        let mut buf = [0u16; 512];
        // SAFETY: valid buffer; a stale handle yields 0 characters.
        let n = unsafe { GetWindowTextW(HWND(hwnd as *mut _), &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    /// The executable's FileDescription ("Notepad"), from its version info.
    fn description(path: &str) -> Option<String> {
        let wide = HSTRING::from(path);
        // SAFETY: buffers sized from GetFileVersionInfoSizeW; pointers from
        // VerQueryValueW point into `data`, which outlives their use.
        unsafe {
            let size = GetFileVersionInfoSizeW(&wide, None);
            if size == 0 {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            GetFileVersionInfoW(&wide, None, size, data.as_mut_ptr().cast()).ok()?;
            let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut len = 0u32;
            if !VerQueryValueW(
                data.as_ptr().cast(),
                &HSTRING::from("\\VarFileInfo\\Translation"),
                &mut ptr,
                &mut len,
            )
            .as_bool()
                || len < 4
            {
                return None;
            }
            let lang = *(ptr as *const u16);
            let page = *(ptr as *const u16).add(1);
            let key = format!("\\StringFileInfo\\{lang:04x}{page:04x}\\FileDescription");
            if !VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(key), &mut ptr, &mut len).as_bool() || len == 0 {
                return None;
            }
            let s = std::slice::from_raw_parts(ptr as *const u16, len as usize);
            let s = String::from_utf16_lossy(s);
            Some(s.trim_end_matches('\0').trim().to_string())
        }
    }

    pub fn candidates() -> Vec<Candidate> {
        let mut paths = std::collections::HashMap::new();
        probe::windows()
            .into_iter()
            .filter(|(_, w)| w.on_screen)
            .filter_map(|(hwnd, w)| {
                let pid = w.owner.pid;
                let (exe, desc) = paths
                    .entry(pid)
                    .or_insert_with(|| {
                        let exe = probe::image_path(pid);
                        let desc = exe.as_deref().and_then(description);
                        (exe, desc)
                    })
                    .clone();
                Some(Candidate {
                    pid,
                    exe: exe?,
                    title: title(hwnd),
                    description: desc,
                })
            })
            .collect()
    }

    /// The app's large icon as a PNG data URL.
    pub fn icon(pid: u32) -> Option<String> {
        let path = probe::image_path(pid)?;
        let wide = HSTRING::from(path);
        let mut info = SHFILEINFOW::default();
        // SAFETY: valid in/out pointers; the icon handle is destroyed below.
        let ok = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut info),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        };
        if ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        // SAFETY: GDI objects from GetIconInfo are deleted once; the DIB read
        // fills a buffer of exactly width*height*4 bytes.
        unsafe {
            let mut ii = ICONINFO::default();
            let got = GetIconInfo(info.hIcon, &mut ii).is_ok();
            let _ = DestroyIcon(info.hIcon);
            if !got {
                return None;
            }
            let (w, h) = (32i32, 32i32);
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut px = vec![0u8; (w * h * 4) as usize];
            let dc = CreateCompatibleDC(None);
            let lines = GetDIBits(
                dc,
                ii.hbmColor,
                0,
                h as u32,
                Some(px.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(dc);
            let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
            if lines != h {
                return None;
            }
            // Icons without alpha: make every pixel opaque.
            if px.chunks(4).all(|p| p[3] == 0) {
                for p in px.chunks_mut(4) {
                    p[3] = 255;
                }
            }
            super::png_data_url(w as u32, h as u32, &px)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(pid: u32, exe: &str, title: &str) -> Candidate {
        Candidate {
            pid,
            exe: exe.into(),
            title: title.into(),
            description: None,
        }
    }

    #[test]
    fn apps_are_grouped_cleaned_and_one_is_recommended() {
        let list = [
            w(9, r"C:\Program Files\Winfall\winfall.exe", "Winfall"),
            w(4, r"C:\Windows\explorer.exe", "Program Manager"),
            w(
                5,
                r"C:\Windows\SystemApps\TextInputHost.exe",
                "Windows Input Experience",
            ),
            w(7, r"C:\Program Files\WindowsApps\WindowsTerminal.exe", "PowerShell"),
            w(2, r"C:\Windows\notepad.exe", "Untitled - Notepad"),
            w(3, r"C:\Program Files\Mozilla Firefox\firefox.exe", "Mozilla Firefox"),
            w(2, r"C:\Windows\notepad.exe", "notes.txt - Notepad"),
            w(6, r"C:\Windows\explorer.exe", "Documents"),
        ];
        let apps = choose(&list, 9, None);
        let names: Vec<_> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Notepad", "WindowsTerminal", "Firefox", "Explorer"]);
        assert!(apps[0].recommended);
        assert_eq!(apps[0].titles, ["Untitled - Notepad", "notes.txt - Notepad"]);
        assert_eq!(apps[0].exe, "notepad.exe");
        assert!(apps[1].blocked.is_some() && !apps[1].recommended);
        assert_eq!(apps.iter().filter(|a| a.recommended).count(), 1);

        let apps = choose(&list, 9, Some("FIREFOX.EXE"));
        assert_eq!(apps[0].name, "Firefox");
        assert!(apps[0].recommended);
        // Last time's app is closed: the topmost one instead, never Terminal.
        let apps = choose(&list[3..4], 9, Some("gone.exe"));
        assert!(apps.iter().all(|a| !a.recommended));
    }

    #[test]
    fn names_prefer_the_description() {
        assert_eq!(friendly(r"C:\x\notepad.exe", Some("Notepad")), "Notepad");
        assert_eq!(friendly(r"C:\x\calc.exe", None), "Calc");
        assert_eq!(friendly("WINWORD.EXE", Some("  ")), "WINWORD");
    }

    #[test]
    fn base64_and_png() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        let url = png_data_url(2, 1, &[0, 0, 255, 255, 255, 0, 0, 255]).unwrap();
        assert!(url.starts_with("data:image/png;base64,iVBORw0KGgo"));
        assert!(png_data_url(2, 2, &[0; 4]).is_none());
    }
}
