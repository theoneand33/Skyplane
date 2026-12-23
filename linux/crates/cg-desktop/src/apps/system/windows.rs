#![allow(unsafe_code)]

use super::StartError;
use crate::apps::{AppIndex, Application};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::{PKEY_Link_Arguments, PKEY_Link_TargetParsingPath};
use windows::Win32::System::Com::{CoIncrementMTAUsage, CoTaskMemFree};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW, BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem,
    IShellItem2, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, Interface, PWSTR, Result, h, w};

/// What the shortcut in the Start menu calls Skyplane, which the setup program sets. Notifications need it.
const OWN_ID: &str = "io.github.theoneand33.Skyplane";
const FILE_EXPLORER: &str = "Microsoft.Windows.Explorer";
/// The window behind Win+R. It takes commands, and the user has to allow that shortcut.
const RUN: &str = "Microsoft.Windows.Shell.RunDialog";

/// Everything the Start menu has, from the Store or not.
pub fn installed() -> AppIndex {
    match in_start_menu() {
        Ok(apps) => AppIndex::new(apps.into_iter().filter(|app| ![OWN_ID, RUN].contains(&app.id.as_str()))),
        Err(error) => {
            eprintln!("The Start menu could not be read: {error}");
            AppIndex::default()
        }
    }
}

fn in_start_menu() -> Result<Vec<Application>> {
    let mut found = Vec::new();
    // SAFETY: threads that use the system's objects need the first call, and there is room for what the others return.
    unsafe {
        CoIncrementMTAUsage()?;
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut item = [None];
            items.Next(&mut item, None)?;
            let [Some(item)] = item else { return Ok(found) };
            found.extend(application(&item));
        }
    }
}

/// `None` for what is no application: the menu has web addresses, manuals and uninstallers as well.
fn application(item: &IShellItem) -> Option<Application> {
    // SAFETY: `text` frees what these return.
    let (name, id) = unsafe {
        (text(item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?)?, text(item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()?)?)
    };
    let target = property(item, &PKEY_Link_TargetParsingPath);
    let window_class = match &target {
        // Folders and parts of Windows open in the windows of the File Explorer, too.
        Some(target) => Some(program(target, &property(item, &PKEY_Link_Arguments).unwrap_or_default())?)
            .filter(|program| program != "explorer" || id == FILE_EXPLORER),
        // Applications from a package have no target. Their windows have the same id.
        None => None,
    };
    // There is a program in Windows that starts whatever the Start menu can.
    let command = ["explorer.exe".into(), format!(r"shell:AppsFolder\{id}")].into();
    Some(Application { id, names: [name].into(), command, window_class })
}

/// The name of the program that a shortcut starts: `notepad`.
fn program(target: &str, arguments: &str) -> Option<String> {
    let stem = |path: &str| {
        let file = path.trim_matches('"').rsplit(['\\', '/']).next()?.to_lowercase();
        let (stem, ending) = file.rsplit_once('.')?;
        match ending {
            "exe" => Some(stem.to_owned()),
            // The program that shows these.
            "msc" => Some("mmc".to_owned()),
            _ => None,
        }
    };
    // A part of Windows, not a file: `::{52205FD8-5DFB-447D-801A-D0B52F2E83E1}`
    if target.starts_with("::{") {
        return Some("explorer".to_owned());
    }
    // Squirrel, which many programs are installed with, starts them this way.
    let started = arguments.split_once("--processStart").map(|(_, rest)| rest.trim_start().trim_matches('"'));
    let program = started.and_then(|rest| stem(rest.split(['"', ' ']).next()?)).or_else(|| stem(target))?;
    (!program.starts_with("unins")).then_some(program)
}

fn property(item: &IShellItem, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: `text` frees what this returns.
    unsafe { text(item.cast::<IShellItem2>().ok()?.GetString(key).ok()?) }.filter(|text| !text.is_empty())
}

/// # Safety
///
/// `own` is a text that the system gave away.
unsafe fn text(own: PWSTR) -> Option<String> {
    // SAFETY: as promised above, and it is freed once.
    unsafe {
        let text = own.to_string().ok();
        CoTaskMemFree(Some(own.0.cast_const().cast()));
        text
    }
}

/// Opens an address with the application for it.
pub fn open(address: &str) -> std::result::Result<(), StartError> {
    // SAFETY: the texts last as long as the call.
    let result = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(address), None, None, SW_SHOWNORMAL) };
    // So the system documents it: a larger number means that it worked.
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(StartError(format!("Could not open {address}: {}", windows::core::Error::from_thread())))
    }
}

/// The program of the default browser, by which its windows are known: `msedge`.
pub async fn browser() -> Option<String> {
    let (mut path, mut length) = ([0; 1024], 1024);
    // SAFETY: the buffer says how long it is.
    let answer = unsafe {
        AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, w!("https"), w!("open"), Some(PWSTR(path.as_mut_ptr())), &mut length)
    };
    answer.ok().ok()?;
    // The end of the text counts here.
    program(&String::from_utf16(&path[..(length as usize).saturating_sub(1)]).ok()?, "")
}

/// Such as `Windows 11 (build 26100)`.
pub fn desktop() -> Option<String> {
    let mut version = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: the structure says how large it is.
    unsafe { RtlGetVersion(&mut version) }.ok().ok()?;
    let build = version.dwBuildNumber;
    // Windows 11 still says that it is 10.
    let name = if build >= 22_000 { 11 } else { version.dwMajorVersion };
    Some(format!("Windows {name} (build {build})"))
}

pub async fn notify(title: &str, message: &str) -> std::result::Result<(), StartError> {
    show(title, message).map_err(|error| StartError(format!("The notification was not shown: {error}")))
}

fn show(title: &str, message: &str) -> Result<()> {
    // The texts come from the model, so they are put in as texts and not as a part of the document.
    let document = XmlDocument::new()?;
    document.LoadXml(h!("<toast><visual><binding template='ToastGeneric'><text/><text/></binding></visual></toast>"))?;
    let places = document.GetElementsByTagName(h!("text"))?;
    for (place, text) in (0..).zip([title, message]) {
        places.Item(place)?.SetInnerText(&HSTRING::from(text))?;
    }
    let toast = ToastNotification::CreateToastNotification(&document)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(OWN_ID))?.Show(&toast)
}
