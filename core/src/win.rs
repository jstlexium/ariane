//! Tout ce qui parle à Windows : disques, corbeille, presse-papiers, miniatures, menu du système.

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rayon::prelude::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::RestartManager::*;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentThreadId, OpenProcess, OpenProcessToken, PROCESS_TERMINATE,
    TerminateProcess,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, MOD_WIN, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PCSTR, PCWSTR, PWSTR, Ref, implement, w};

/// Chemin pour les API Windows, avec le préfixe `\\?\` au-delà de la limite historique de 260.
fn wide(path: &Path) -> Vec<u16> {
    // Le shell refuse les barres obliques, que l'utilisateur peut avoir tapées.
    let slash = |c| if c == u16::from(b'/') { u16::from(b'\\') } else { c };
    let raw: Vec<u16> = path.as_os_str().encode_wide().map(slash).collect();
    let text = path.to_string_lossy();
    let prefix = if raw.len() < 240 || text.starts_with(r"\\?\") {
        ""
    } else if text.starts_with(r"\\") {
        r"\\?\UNC"
    } else {
        r"\\?\"
    };
    let body = if prefix.ends_with("UNC") { &raw[1..] } else { &raw[..] };
    prefix.encode_utf16().chain(body.iter().copied()).chain([0]).collect()
}

fn text(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn from_wide(buffer: &[u16]) -> String {
    String::from_utf16_lossy(&buffer[..buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len())])
}

fn io_error(error: windows::core::Error) -> io::Error {
    match WIN32_ERROR::from_error(&error) {
        Some(code) => io::Error::from_raw_os_error(code.0 as i32),
        None => io::Error::other(error.message()),
    }
}

/// Exécute `f` sur un fil COM « appartement », comme le shell l'exige.
fn on_shell_thread<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let ready = unsafe { OleInitialize(None) };
                let result = f();
                if ready.is_ok() {
                    unsafe { OleUninitialize() };
                }
                result
            })
            .join()
            .expect("fil du shell")
    })
}

// ---- Fenêtre ----

/// Fond acrylique de Windows 11 derrière une fenêtre translucide, dans la teinte du thème choisi.
/// Sans effet sur un Windows plus ancien, où la fenêtre garde le fond déjà posé.
pub fn backdrop(window: isize, dark: bool, blur: bool) {
    let kind = if blur { DWMSBT_TRANSIENTWINDOW } else { DWMSBT_NONE };
    let (window, dark) = (HWND(window as *mut c_void), BOOL::from(dark));
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<BOOL>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&raw const kind).cast(),
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        );
    }
}

// ---- Déplacer et copier ----

/// Renomme sans jamais écraser : échoue si `to` existe, ou si c'est un autre disque.
pub fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from), wide(to));
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(io_error)
}

pub fn is_other_volume(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE.0 as i32)
}

/// Copie un fichier avec ses dates et attributs. `progress` reçoit les octets écrits et rend faux pour arrêter.
pub fn copy_file(from: &Path, to: &Path, mut progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    unsafe extern "system" fn routine(
        _: i64,
        done: i64,
        _: i64,
        _: i64,
        _: u32,
        _: LPPROGRESS_ROUTINE_CALLBACK_REASON,
        _: HANDLE,
        _: HANDLE,
        data: *const c_void,
    ) -> COPYPROGRESSROUTINE_PROGRESS {
        let progress = unsafe { &mut *(data as *mut &mut dyn FnMut(u64) -> bool) };
        if progress(done as u64) { PROGRESS_CONTINUE } else { PROGRESS_CANCEL }
    }
    let (from, to) = (wide(from), wide(to));
    unsafe {
        CopyFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            Some(routine),
            Some(&raw mut progress as *const c_void),
            None,
            COPY_FILE_FAIL_IF_EXISTS,
        )
    }
    .map_err(io_error)
}

// ---- Corbeille ----

/// Corbeille disponible : disque interne local. Ailleurs, supprimer est définitif.
pub fn has_bin(path: &Path) -> bool {
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else { return false };
    let root = text(&format!("{}\\", prefix.as_os_str().to_string_lossy().trim_start_matches(r"\\?\")));
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == 3 }
}

#[implement(IFileOperationProgressSink)]
struct BinSink(Arc<Mutex<Option<windows::core::Result<Option<PathBuf>>>>>);

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for BinSink_Impl {
    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        result: windows::core::HRESULT,
        in_bin: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        *self.0.lock().unwrap() = Some(match result.ok() {
            Ok(()) => Ok(in_bin.as_ref().and_then(|item| unsafe { item_path(item) })),
            Err(error) => Err(error),
        });
        Ok(())
    }
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: windows::core::HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: windows::core::HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: windows::core::HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: windows::core::HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> windows::core::Result<()> {
        // Sans ce drapeau, Windows détruirait l'élément au lieu de le recycler : on refuse.
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 { Err(E_ABORT.into()) } else { Ok(()) }
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: windows::core::HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

unsafe fn item_path(item: &IShellItem) -> Option<PathBuf> {
    unsafe { take_path(item.GetDisplayName(SIGDN_FILESYSPATH).ok()?) }
}

unsafe fn take_path(raw: PWSTR) -> Option<PathBuf> {
    unsafe {
        let path = std::ffi::OsString::from_wide(raw.as_wide());
        CoTaskMemFree(Some(raw.0 as *const c_void));
        Some(path.into())
    }
}

/// Met à la corbeille et rend l'emplacement dans celle-ci, pour pouvoir restaurer.
pub fn trash(path: &Path) -> io::Result<PathBuf> {
    if !has_bin(path) {
        return Err(io::Error::other("Pas de corbeille sur ce disque"));
    }
    let name = wide(path);
    let binned = on_shell_thread(move || unsafe {
        let slot = Arc::new(Mutex::new(None));
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        operation.SetOperationFlags(
            FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)?;
        operation.DeleteItem(&item, &IFileOperationProgressSink::from(BinSink(slot.clone())))?;
        operation.PerformOperations()?;
        let result = slot.lock().unwrap().take();
        result.unwrap_or_else(|| Err(E_ABORT.into()))
    });
    binned.map_err(io_error)?.ok_or_else(|| io::Error::other("Windows l’a supprimé sans passer par la corbeille"))
}

/// Remet à sa place un élément mis à la corbeille par [`trash`].
pub fn restore(in_bin: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    move_file(in_bin, to)?;
    forget_sheet(in_bin);
    Ok(())
}

/// `$Rxxxx` contient les données, `$Ixxxx` la fiche de la corbeille.
fn sheet(in_bin: &Path) -> Option<PathBuf> {
    let name = in_bin.file_name()?.to_string_lossy();
    Some(in_bin.with_file_name(format!("$I{}", name.strip_prefix("$R")?)))
}

/// Retire la fiche d'un élément qui n'est plus dans la corbeille.
pub fn forget_sheet(in_bin: &Path) {
    if let Some(sheet) = sheet(in_bin) {
        let _ = std::fs::remove_file(sheet);
    }
}

/// Un élément de la corbeille, tel que sa fiche le décrit.
#[derive(Debug, PartialEq)]
pub struct Binned {
    pub in_bin: PathBuf,
    /// Où il était avant d'être supprimé.
    pub origin: PathBuf,
    pub size: u64,
    pub deleted: std::time::SystemTime,
}

/// Contenu de la corbeille de l'utilisateur, tous disques réunis. Les fiches sont lues directement :
/// passer par le shell prend plusieurs secondes pour quelques milliers d'éléments.
pub fn binned() -> io::Result<Vec<Binned>> {
    let user = user_sid()?;
    let bins = ('A'..='Z').map(|letter| PathBuf::from(format!("{letter}:\\"))).filter(|root| has_bin(root));
    let mut sheets = Vec::new();
    for bin in bins.map(|root| root.join("$Recycle.Bin").join(&user)) {
        match std::fs::read_dir(bin) {
            Ok(items) => sheets.extend(items.flatten().map(|item| item.path())),
            // Rien n'a encore été supprimé sur ce disque.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let read = |sheet: PathBuf| {
        let name = sheet.file_name()?.to_string_lossy().into_owned();
        let in_bin = sheet.with_file_name(format!("$R{}", name.strip_prefix("$I")?));
        let (origin, size, deleted) = read_sheet(&std::fs::read(&sheet).ok()?)?;
        Some(Binned { in_bin, origin, size, deleted })
    };
    Ok(sheets.into_par_iter().filter_map(read).collect())
}

/// Identifiant de l'utilisateur : le nom de son dossier dans la corbeille de chaque disque.
fn user_sid() -> io::Result<String> {
    // Des `u64` pour l'alignement ; un identifiant fait au plus 68 octets.
    let mut buffer = [0u64; 32];
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(io_error)?;
        let (size, mut used) = (size_of_val(&buffer) as u32, 0);
        let read = GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr().cast()), size, &mut used);
        let _ = CloseHandle(token);
        read.map_err(io_error)?;
        let mut raw = PWSTR::null();
        ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut raw).map_err(io_error)?;
        let sid = String::from_utf16_lossy(raw.as_wide());
        LocalFree(Some(HLOCAL(raw.0.cast())));
        Ok(sid)
    }
}

/// Fiche `$I` : version, taille, date, puis le chemin d'origine, précédé de sa longueur depuis Windows 10.
fn read_sheet(bytes: &[u8]) -> Option<(PathBuf, u64, std::time::SystemTime)> {
    let number = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    let path = bytes.get(if number(0)? >= 2 { 28 } else { 24 }..)?;
    let units: Vec<u16> = path.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
    let origin = PathBuf::from(std::ffi::OsString::from_wide(&units[..end]));
    origin.is_absolute().then_some((origin, number(8)?, from_filetime(number(16)?)))
}

/// Temps Windows : dixièmes de microseconde depuis 1601.
fn from_filetime(ticks: u64) -> std::time::SystemTime {
    let since = ticks.saturating_sub(116_444_736_000_000_000).saturating_mul(100);
    std::time::UNIX_EPOCH + std::time::Duration::from_nanos(since)
}

// ---- Énumérer ----

/// Ce que Windows dit d'un élément en énumérant son dossier, sans l'ouvrir.
pub struct Listed {
    pub name: std::ffi::OsString,
    pub dir: bool,
    /// Lien symbolique ou jonction.
    pub link: bool,
    pub hidden: bool,
    pub size: u64,
    /// Place prise sur le disque : 0 pour un fichier en ligne, moins que `size` s'il est compressé.
    pub used: u64,
    pub modified: std::time::SystemTime,
}

/// Énumère un dossier par gros blocs, avec la place réellement prise, que `std` ne donne pas.
pub fn list(dir: &Path, mut each: impl FnMut(Listed)) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    // Éléments dont le contenu n'est pas entièrement sur le disque.
    let partial = FILE_ATTRIBUTE_SPARSE_FILE
        | FILE_ATTRIBUTE_COMPRESSED
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    const NAME_SURROGATE: u32 = 0x2000_0000;
    let folder = std::fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(dir)?;
    // Des `u64` pour l'alignement que Windows exige.
    let mut buffer = vec![0u64; 8 << 10];
    let bytes = size_of_val(buffer.as_slice());
    loop {
        let read = unsafe {
            GetFileInformationByHandleEx(
                HANDLE(folder.as_raw_handle()),
                FileFullDirectoryInfo,
                buffer.as_mut_ptr().cast(),
                bytes as u32,
            )
        };
        if let Err(error) = read {
            return if error.code() == ERROR_NO_MORE_FILES.to_hresult() { Ok(()) } else { Err(io_error(error)) };
        }
        let mut at = 0;
        loop {
            // SAFETY : Windows a rempli le tampon d'entrées chaînées, chacune alignée sur 8 octets et entière.
            let (info, name) = unsafe {
                let info = buffer.as_ptr().byte_add(at).cast::<FILE_FULL_DIR_INFO>();
                let name = (&raw const (*info).FileName).cast::<u16>();
                (&*info, std::slice::from_raw_parts(name, (*info).FileNameLength as usize / 2))
            };
            if name != [46] && name != [46, 46] {
                let attributes = FILE_FLAGS_AND_ATTRIBUTES(info.FileAttributes);
                let size = info.EndOfFile as u64;
                each(Listed {
                    name: std::ffi::OsString::from_wide(name),
                    dir: attributes.contains(FILE_ATTRIBUTE_DIRECTORY),
                    // Pour un point de réanalyse, ce champ contient son étiquette.
                    link: attributes.contains(FILE_ATTRIBUTE_REPARSE_POINT) && info.EaSize & NAME_SURROGATE != 0,
                    hidden: attributes.contains(FILE_ATTRIBUTE_HIDDEN),
                    size,
                    used: if (attributes & partial).0 != 0 { size.min(info.AllocationSize as u64) } else { size },
                    modified: from_filetime(info.LastWriteTime as u64),
                });
            }
            match info.NextEntryOffset {
                0 => break,
                next => at += next as usize,
            }
        }
    }
}

/// Taille et nombre d'éléments de la corbeille, tous disques réunis.
pub fn bin_size() -> (u64, u64) {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    match unsafe { SHQueryRecycleBinW(None, &mut info) } {
        Ok(()) => (info.i64Size as u64, info.i64NumItems as u64),
        Err(_) => (0, 0),
    }
}

/// Vide la corbeille de tous les disques, sans retour possible : à demander avant.
pub fn empty_bin() -> io::Result<()> {
    on_shell_thread(|| unsafe {
        SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND)
    })
    .map_err(io_error)
}

// ---- Disques et dossiers connus ----

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub path: PathBuf,
    pub label: String,
    pub total: u64,
    pub free: u64,
    /// Clé USB, carte, disque réseau : pas de corbeille.
    pub external: bool,
}

/// Le nom que Windows affiche pour ce type de fichier, sans toucher au disque.
pub fn type_name(ext: &str) -> Option<String> {
    let name = wide(Path::new(&format!("x.{ext}")));
    let mut info = SHFILEINFOW::default();
    let size = size_of::<SHFILEINFOW>() as u32;
    let flags = SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES;
    unsafe { SHGetFileInfoW(PCWSTR(name.as_ptr()), FILE_ATTRIBUTE_NORMAL, Some(&mut info), size, flags) };
    let end = info.szTypeName.iter().position(|c| *c == 0).unwrap_or(info.szTypeName.len());
    Some(String::from_utf16_lossy(&info.szTypeName[..end])).filter(|name| !name.is_empty())
}

pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let letters = (0..26).filter(|i| mask & (1 << i) != 0).map(|i| (b'A' + i as u8) as char);
    letters
        .filter_map(|letter| {
            let root = format!("{letter}:\\");
            let raw = text(&root);
            let (mut free, mut total, mut name) = (0, 0, [0u16; 261]);
            let kind = unsafe { GetDriveTypeW(PCWSTR(raw.as_ptr())) };
            // Un lecteur sans disque n'a pas de taille : on ne l'affiche pas.
            unsafe { GetDiskFreeSpaceExW(PCWSTR(raw.as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
            let _ = unsafe { GetVolumeInformationW(PCWSTR(raw.as_ptr()), Some(&mut name), None, None, None, None) };
            let name = from_wide(&name);
            let label = match (name.is_empty(), kind) {
                (false, _) => name,
                (true, 2) => "Disque amovible".into(),
                (true, 4) => "Disque réseau".into(),
                _ => "Disque local".into(),
            };
            Some(Drive { path: root.into(), label, total, free, external: kind != 3 })
        })
        .collect()
}

pub fn free_space(dir: &Path) -> Option<u64> {
    let (raw, mut free) = (wide(dir), 0);
    unsafe { GetDiskFreeSpaceExW(PCWSTR(raw.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Dossiers personnels, avec leur vrai emplacement même déplacé (OneDrive, autre disque).
pub fn known_folders() -> Vec<(&'static str, PathBuf)> {
    [
        ("Bureau", FOLDERID_Desktop),
        ("Téléchargements", FOLDERID_Downloads),
        ("Documents", FOLDERID_Documents),
        ("Images", FOLDERID_Pictures),
        ("Vidéos", FOLDERID_Videos),
        ("Musique", FOLDERID_Music),
    ]
    .into_iter()
    .filter_map(|(name, id)| unsafe {
        let path = take_path(SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?)?;
        path.is_dir().then_some((name, path))
    })
    .collect()
}

/// Identité du fichier sur le disque : deux liens physiques ont la même.
pub fn file_id(path: &Path) -> Option<(u32, u64)> {
    let file = std::fs::File::open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    Some((info.dwVolumeSerialNumber, u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)))
}

// ---- Ouvrir ----

fn execute(path: &Path, verb: Option<&str>) -> io::Result<()> {
    let (file, verb) = (wide(path), verb.map(text));
    let folder = path.parent().map(wide);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: folder.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.map_err(io_error)
}

/// Ouvre avec l'application par défaut.
pub fn open(path: &Path) -> io::Result<()> {
    match execute(path, None) {
        // Aucune application associée : Windows propose d'en choisir une.
        Err(error) if error.raw_os_error() == Some(ERROR_NO_ASSOCIATION.0 as i32) => execute(path, Some("openas")),
        other => other,
    }
}

pub fn properties(path: &Path) -> io::Result<()> {
    execute(path, Some("properties"))
}

/// Terminal Windows dans ce dossier, sinon PowerShell. Le dossier n'est pas un argument : `wt` y lirait
/// un « ; » comme le début d'une autre commande.
pub fn terminal(dir: &Path) -> io::Result<()> {
    std::process::Command::new("wt.exe").args(["-d", "."]).current_dir(dir).spawn().or_else(|_| {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        std::process::Command::new("powershell.exe").current_dir(dir).creation_flags(CREATE_NEW_CONSOLE).spawn()
    })?;
    Ok(())
}

/// shortcut: seulement à sa place habituelle, lire `App Paths` si quelqu'un l'installe ailleurs.
pub fn winrar() -> Option<PathBuf> {
    let folder = std::env::var_os("ProgramFiles")?;
    Some(Path::new(&folder).join(r"WinRAR\WinRAR.exe")).filter(|program| program.is_file())
}

/// Windows 11 récent n'écoute plus la clé qui choisissait le programme de `Win+E`. L'Explorateur
/// lâche donc le raccourci (`DisabledHotkeys`), et un petit processus d'Ariane, lancé avec la
/// session, le réserve à sa place. Il n'écoute pas le clavier : Windows ne lui signale que `Win+E`.
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
/// La clé d'Ariane 0.2.0, à retirer.
const OLD_WIN_E: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow";
/// Titre de la fenêtre invisible du processus ; `installer\ariane.iss` s'en sert aussi pour le fermer.
const WIN_E_TITLE: PCWSTR = w!("Ariane Win+E");

fn user_value(key: &str, name: &str) -> Option<String> {
    let (key, name, mut found) = (text(key), text(name), [0u16; 1024]);
    let mut size = size_of_val(&found) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(found.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    read.is_ok().then(|| from_wide(&found))
}

/// Écrit la valeur, ou l'efface si elle est vide.
fn set_user_value(key: &str, name: &str, value: &str) -> io::Result<()> {
    let (key, name, data) = (text(key), text(name), text(value));
    let (key, name) = (PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()));
    let done = unsafe {
        if value.is_empty() {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name)
        } else {
            let bytes = size_of_val(data.as_slice()) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(data.as_ptr().cast()), bytes)
        }
    };
    if done == ERROR_FILE_NOT_FOUND { Ok(()) } else { done.ok().map_err(io_error) }
}

fn win_e_command() -> io::Result<String> {
    Ok(format!("\"{}\" --win-e", std::env::current_exe()?.display()))
}

/// Les raccourcis que l'Explorateur laisse, avec ou sans `E`. Ceux de l'utilisateur restent.
fn released_keys(before: &str, on: bool) -> String {
    let others = before.chars().filter(|c| !c.eq_ignore_ascii_case(&'E'));
    others.chain(on.then_some('E')).collect()
}

/// `Win+E` ouvre-t-il cet exécutable ?
pub fn has_win_e() -> bool {
    win_e_command().is_ok_and(|ours| user_value(RUN, "Ariane").as_ref() == Some(&ours))
}

/// Donne `Win+E` à cet exécutable, ou le rend à l'Explorateur.
/// Répond `true` si l'Explorateur doit être relancé pour que le changement prenne effet.
pub fn set_win_e(on: bool) -> io::Result<bool> {
    let command = win_e_command()?;
    if user_value(&format!(r"{OLD_WIN_E}\command"), "").is_some_and(|old| command == format!("{old} --win-e")) {
        let key = text(OLD_WIN_E);
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) }.ok().map_err(io_error)?;
    }
    let released = released_keys(&user_value(ADVANCED, "DisabledHotkeys").unwrap_or_default(), on);
    set_user_value(ADVANCED, "DisabledHotkeys", &released)?;
    set_user_value(RUN, "Ariane", if on { &command } else { "" })?;
    unsafe {
        if let Ok(window) = FindWindowW(w!("STATIC"), WIN_E_TITLE) {
            PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)).map_err(io_error)?;
        }
    }
    // L'ancien processus met un instant à partir ; après, seul l'Explorateur peut encore tenir la touche.
    let free = (0..10).any(|_| {
        let free = reserve_win_e(None);
        if free {
            _ = unsafe { UnregisterHotKey(None, 1) };
        } else {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        free
    });
    if on {
        std::process::Command::new(std::env::current_exe()?).arg("--win-e").spawn()?;
    }
    Ok(free != on)
}

fn reserve_win_e(window: Option<HWND>) -> bool {
    unsafe { RegisterHotKey(window, 1, MOD_WIN | MOD_NOREPEAT, u32::from(b'E')) }.is_ok()
}

/// Le processus de `Win+E` : attend la touche et ouvre Ariane, jusqu'à ce qu'on ferme sa fenêtre invisible.
pub fn serve_win_e() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    unsafe {
        if !has_win_e() || FindWindowW(w!("STATIC"), WIN_E_TITLE).is_ok() {
            return Ok(());
        }
        let style = WINDOW_EX_STYLE::default();
        let window = CreateWindowExW(style, w!("STATIC"), WIN_E_TITLE, WS_POPUP, 0, 0, 0, 0, None, None, None, None)
            .map_err(io_error)?;
        // Tant que l'Explorateur n'a pas été relancé, il garde la touche : on réessaie.
        if !reserve_win_e(Some(window)) {
            SetTimer(Some(window), 1, 2000, None);
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 && message.message != WM_CLOSE {
            match message.message {
                WM_HOTKEY => {
                    if let Ok(child) = std::process::Command::new(&exe).spawn() {
                        // Sans cela, la fenêtre s'ouvrirait derrière celle en cours.
                        _ = AllowSetForegroundWindow(child.id());
                    }
                }
                WM_TIMER if reserve_win_e(Some(window)) => _ = KillTimer(Some(window), 1),
                _ => _ = DispatchMessageW(&message),
            }
        }
    }
    Ok(())
}

/// Relance le Bureau et la barre des tâches ; les dossiers ouverts dans l'Explorateur se ferment.
pub fn restart_explorer() -> io::Result<()> {
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut id));
        let process = OpenProcess(PROCESS_TERMINATE, false, id).map_err(io_error)?;
        // Windows le relance seul quand il ne s'est pas fermé normalement.
        let ended = TerminateProcess(process, u32::MAX).map_err(io_error);
        _ = CloseHandle(process);
        ended
    }
}

/// Applications qui tiennent ce fichier ouvert.
pub fn lockers(path: &Path) -> Vec<String> {
    let name = wide(path);
    let mut session = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    unsafe {
        if RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).is_err() {
            return Vec::new();
        }
        let mut found = Vec::new();
        if RmRegisterResources(session, Some(&[PCWSTR(name.as_ptr())]), None, None).is_ok() {
            let mut processes = [RM_PROCESS_INFO::default(); 16];
            let (mut needed, mut count, mut reasons) = (0, processes.len() as u32, 0);
            if RmGetList(session, &mut needed, &mut count, Some(processes.as_mut_ptr()), &mut reasons).is_ok() {
                found.extend(processes[..count as usize].iter().map(|p| from_wide(&p.strAppName)));
            }
        }
        let _ = RmEndSession(session);
        found.sort();
        found.dedup();
        found
    }
}

// ---- Presse-papiers, partagé avec l'Explorateur ----

struct Clipboard;

impl Clipboard {
    fn open() -> io::Result<Clipboard> {
        // Une autre application peut le tenir un instant.
        for _ in 0..10 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Clipboard);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err(io::Error::other("Presse-papiers occupé par une autre application"))
    }

    unsafe fn put(&self, format: u32, bytes: &[u8]) -> io::Result<()> {
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(io_error)?;
            let target = GlobalLock(memory);
            if target.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err(io::ErrorKind::OutOfMemory.into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
            let _ = GlobalUnlock(memory);
            // En cas de succès, la mémoire appartient au presse-papiers.
            if let Err(error) = SetClipboardData(format, Some(HANDLE(memory.0))) {
                let _ = GlobalFree(Some(memory));
                return Err(io_error(error));
            }
            Ok(())
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn drop_effect_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

pub fn clipboard_put(paths: &[PathBuf], cut: bool) -> io::Result<()> {
    let header = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut bytes =
        unsafe { std::slice::from_raw_parts((&raw const header).cast::<u8>(), size_of::<DROPFILES>()).to_vec() };
    let names = paths.iter().flat_map(|p| p.as_os_str().encode_wide().chain([0])).chain([0]);
    bytes.extend(names.flat_map(u16::to_le_bytes));
    let effect = if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0 };
    let clipboard = Clipboard::open()?;
    unsafe {
        EmptyClipboard().map_err(io_error)?;
        clipboard.put(CF_HDROP.0 as u32, &bytes)?;
        clipboard.put(drop_effect_format(), &effect.to_le_bytes())
    }
}

/// Fichiers copiés ou coupés, ici ou dans l'Explorateur. Le booléen dit « coupés ».
pub fn clipboard_get() -> Option<(Vec<PathBuf>, bool)> {
    let _clipboard = Clipboard::open().ok()?;
    unsafe {
        let drop = HDROP(GetClipboardData(CF_HDROP.0 as u32).ok()?.0);
        let paths = (0..DragQueryFileW(drop, u32::MAX, None))
            .map(|i| {
                let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let length = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                PathBuf::from(std::ffi::OsString::from_wide(&name[..length]))
            })
            .collect();
        let cut = GetClipboardData(drop_effect_format()).is_ok_and(|data| {
            let memory = HGLOBAL(data.0);
            let effect = GlobalLock(memory).cast::<u32>();
            let cut = !effect.is_null() && GlobalSize(memory) >= 4 && effect.read_unaligned() & DROPEFFECT_MOVE.0 != 0;
            let _ = GlobalUnlock(memory);
            cut
        });
        Some((paths, cut))
    }
}

pub fn clipboard_clear() {
    if let Ok(_clipboard) = Clipboard::open() {
        let _ = unsafe { EmptyClipboard() };
    }
}

// ---- Miniatures et icônes ----

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Bleu, vert, rouge, opacité, non prémultiplié.
    pub bgra: Vec<u8>,
}

/// À appeler une fois sur chaque fil qui demande des images.
pub fn init_pictures() {
    let _ = unsafe { OleInitialize(None) };
}

/// Miniature du shell : images, vidéos, PDF, icônes d'applications. Ne télécharge jamais un fichier en ligne.
pub fn picture(path: &Path, size: i32, icon: bool) -> Option<Picture> {
    let name = wide(path);
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
        let flags = if icon { SIIGBF_ICONONLY } else { SIIGBF_THUMBNAILONLY };
        let bitmap = factory.GetImage(SIZE { cx: size, cy: size }, flags | SIIGBF_BIGGERSIZEOK).ok()?;
        let picture = read_bitmap(bitmap);
        let _ = DeleteObject(bitmap.into());
        picture
    }
}

unsafe fn read_bitmap(bitmap: HBITMAP) -> Option<Picture> {
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut info).cast())) == 0 {
            return None;
        }
        let (width, height) = (info.bmWidth, info.bmHeight.abs());
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // de haut en bas
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        let screen = GetDC(None);
        let lines =
            GetDIBits(screen, bitmap, 0, height as u32, Some(bgra.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        if lines != height {
            return None;
        }
        fix_alpha(&mut bgra);
        Some(Picture { width: width as u32, height: height as u32, bgra })
    }
}

/// Le shell rend selon les cas une opacité absente, prémultipliée ou normale.
fn fix_alpha(bgra: &mut [u8]) {
    let pixels = bgra.as_chunks_mut::<4>().0;
    if pixels.iter().all(|p| p[3] == 0) {
        pixels.iter_mut().for_each(|p| p[3] = 255);
    } else if pixels.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])) {
        for pixel in pixels.iter_mut().filter(|p| p[3] != 0) {
            let alpha = u32::from(pixel[3]);
            pixel[..3].iter_mut().for_each(|c| *c = (u32::from(*c) * 255 / alpha) as u8);
        }
    }
}

// ---- Menu du système et glisser vers une autre application ----

/// Interface du shell (menu, données à glisser) pour des éléments d'un même dossier.
unsafe fn shell_object<T: Interface>(paths: &[PathBuf], handler: &windows::core::GUID) -> windows::core::Result<T> {
    unsafe {
        let mut ids: Vec<*const ITEMIDLIST> = Vec::new();
        let mut parsed = Ok(());
        for path in paths {
            let (name, mut id) = (wide(path), std::ptr::null_mut());
            parsed = SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut id, 0, None);
            if parsed.is_err() {
                break;
            }
            ids.push(id);
        }
        let object = parsed
            .and_then(|()| SHCreateShellItemArrayFromIDLists(&ids))
            .and_then(|items| items.BindToHandler::<_, T>(None, handler));
        ids.iter().for_each(|id| ILFree(Some(*id)));
        object
    }
}

thread_local! {
    /// Menu ouvert sur ce fil : ses sous-menus se remplissent par messages.
    static OPEN_MENU: std::cell::RefCell<Option<IContextMenu2>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn menu_window(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(message, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM) {
        let menu = OPEN_MENU.with_borrow(|menu| menu.clone());
        if menu.is_some_and(|menu| unsafe { menu.HandleMenuMsg(message, w, l) }.is_ok()) {
            return LRESULT(0);
        }
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// Affiche le menu complet de Windows sous le pointeur, sur son propre fil : une extension lente
/// ne fige jamais Ariane.
pub fn system_menu(paths: Vec<PathBuf>) {
    std::thread::spawn(move || unsafe {
        if OleInitialize(None).is_err() {
            return;
        }
        let _ = show_system_menu(&paths);
        OPEN_MENU.with_borrow_mut(|menu| *menu = None);
        OleUninitialize();
    });
}

unsafe fn show_system_menu(paths: &[PathBuf]) -> windows::core::Result<()> {
    unsafe {
        let class = w!("ArianeMenu");
        let instance = GetModuleHandleW(None)?.into();
        // Échoue sans conséquence si la classe existe déjà.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(menu_window),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        let owner =
            CreateWindowExW(WS_EX_TOOLWINDOW, class, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)?;
        let handler: IContextMenu = shell_object(paths, &BHID_SFUIObject)?;
        let menu = CreatePopupMenu()?;
        handler.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE).ok()?;
        OPEN_MENU.with_borrow_mut(|open| *open = handler.cast().ok());
        let mut point = POINT::default();
        GetCursorPos(&mut point)?;
        let _ = SetForegroundWindow(owner);
        let chosen = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, point.x, point.y, owner, None).0;
        if chosen > 0 {
            let verb = (chosen - 1) as usize;
            let info = CMINVOKECOMMANDINFOEX {
                cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
                hwnd: owner,
                lpVerb: PCSTR(verb as *const u8),
                lpVerbW: PCWSTR(verb as *const u16),
                nShow: SW_SHOWNORMAL.0,
                ptInvoke: point,
                ..Default::default()
            };
            let _ = handler.InvokeCommand((&raw const info).cast());
            pump_until_quiet();
        }
        let _ = DestroyMenu(menu);
        let _ = DestroyWindow(owner);
        Ok(())
    }
}

/// Certaines commandes ouvrent leur fenêtre sur ce fil : on la laisse vivre jusqu'à sa fermeture.
unsafe fn pump_until_quiet() {
    unsafe extern "system" fn visible(window: HWND, found: LPARAM) -> windows::core::BOOL {
        unsafe {
            if IsWindowVisible(window).as_bool() {
                *(found.0 as *mut bool) = true;
            }
        }
        true.into()
    }
    let started = std::time::Instant::now();
    loop {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let mut open = false;
            let _ = EnumThreadWindows(GetCurrentThreadId(), Some(visible), LPARAM(&raw mut open as isize));
            if !open && started.elapsed().as_secs() >= 3 {
                return;
            }
            MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT);
        }
    }
}

/// Glisse des fichiers vers une autre application. À lancer bouton de souris enfoncé.
/// `ui_thread` est le fil de la fenêtre d'où part le geste ; `done` est appelé à la fin.
pub fn drag_out(paths: Vec<PathBuf>, ui_thread: u32, done: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        if OleInitialize(None).is_ok() {
            // Le geste a commencé dans la fenêtre : ce fil doit partager l'état de la souris.
            let _ = AttachThreadInput(GetCurrentThreadId(), ui_thread, true);
            if let Ok(data) = shell_object::<IDataObject>(&paths, &BHID_DataObject) {
                // D'une archive ouverte on ne sort que des copies.
                let effects = if paths.iter().any(|path| crate::archives::inside(path)) {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK
                };
                let _ = SHDoDragDrop(None, &data, None, effects);
            }
            let _ = AttachThreadInput(GetCurrentThreadId(), ui_thread, false);
            OleUninitialize();
        }
        done();
    });
}

pub fn current_thread() -> u32 {
    unsafe { GetCurrentThreadId() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releasing_win_e_keeps_the_other_shortcuts() {
        assert_eq!(released_keys("", true), "E");
        assert_eq!(released_keys("RE", true), "RE");
        assert_eq!(released_keys("ReX", false), "RX");
        assert_eq!(released_keys("E", false), "");
    }

    #[test]
    fn bin_round_trip_restores_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("été 2026.txt");
        std::fs::write(&path, "contenu").unwrap();
        let in_bin = trash(&path).unwrap();
        assert!(!path.exists() && in_bin.exists());
        let listed = binned().unwrap().into_iter().find(|one| one.in_bin == in_bin).unwrap();
        assert_eq!((listed.origin, listed.size), (path.clone(), 7));
        assert!(listed.deleted.elapsed().unwrap().as_secs() < 60);
        restore(&in_bin, &path).unwrap();
        assert!(!binned().unwrap().iter().any(|one| one.in_bin == in_bin));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "contenu");
        assert!(!in_bin.exists());
        assert!(trash(&dir.path().join("absent")).is_err());
    }

    #[test]
    fn both_kinds_of_bin_sheets_are_read() {
        let sheet = |version: u64, length: &[u8]| {
            let path: Vec<u8> = r"C:\été\a.txt".encode_utf16().chain([0, 0]).flat_map(u16::to_le_bytes).collect();
            let head = [version, 42, 116_444_736_010_000_000].map(u64::to_le_bytes).concat();
            [head.as_slice(), length, &path].concat()
        };
        let wanted = (r"C:\été\a.txt".into(), 42, std::time::UNIX_EPOCH + std::time::Duration::from_secs(1));
        assert_eq!(read_sheet(&sheet(1, &[])).unwrap(), wanted);
        assert_eq!(read_sheet(&sheet(2, &[13, 0, 0, 0])).unwrap(), wanted);
        assert!(read_sheet(b"court").is_none());
    }

    #[test]
    fn move_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        assert!(move_file(&a, &b).is_err());
        assert!(copy_file(&a, &b, &mut |_| true).is_err());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
    }

    /// Une station de fenêtres neuve a son propre presse-papiers : celui de la personne n'est pas touché.
    #[test]
    #[ignore = "change la station de fenêtres de tout le processus : à lancer seul, avec --ignored"]
    fn clipboard_keeps_files_and_says_if_they_were_cut() {
        use windows::Win32::System::StationsAndDesktops::{CreateWindowStationW, SetProcessWindowStation};
        unsafe {
            let station = CreateWindowStationW(PCWSTR::null(), 0, 0x37F, None).unwrap();
            SetProcessWindowStation(station).unwrap();
        }
        assert!(clipboard_get().is_none());
        let paths = vec![PathBuf::from("C:\\été 2026.txt"), PathBuf::from("D:\\b")];
        for cut in [false, true] {
            clipboard_put(&paths, cut).unwrap();
            assert_eq!(clipboard_get(), Some((paths.clone(), cut)));
        }
        clipboard_clear();
        assert!(clipboard_get().is_none());
    }

    #[test]
    fn long_paths_get_the_prefix() {
        let long = format!("C:\\{}", "x".repeat(300));
        assert!(from_wide(&wide(Path::new(&long))).starts_with(r"\\?\C:\x"));
        let network = format!(r"\\serveur\{}", "x".repeat(300));
        assert!(from_wide(&wide(Path::new(&network))).starts_with(r"\\?\UNC\serveur\x"));
        assert_eq!(from_wide(&wide(Path::new("C:\\a"))), "C:\\a");
    }

    #[test]
    fn system_facts() {
        assert!(drives().iter().any(|d| d.path == Path::new("C:\\") && d.total > d.free && !d.external));
        assert!(!known_folders().is_empty());
        assert!(has_bin(Path::new("C:\\Users")) && !has_bin(Path::new(r"\\serveur\partage")));
        let icon = on_shell_thread(|| picture(Path::new("C:\\Windows\\explorer.exe"), 48, true)).unwrap();
        assert!(icon.width >= 48 && icon.bgra.len() == (icon.width * icon.height * 4) as usize);
        assert!(icon.bgra.chunks(4).any(|p| p[3] == 0) && icon.bgra.chunks(4).any(|p| p[3] == 255));
    }

    #[test]
    fn windows_names_file_types() {
        // Le nom dépend de la langue et des programmes installés, mais un type inconnu porte son extension.
        assert!(type_name("dll").is_some());
        assert!(type_name("zzariane").unwrap().contains("ZZARIANE"));
    }

    #[test]
    fn names_who_holds_a_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pris");
        std::fs::write(&path, "x").unwrap();
        let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(!lockers(&path).is_empty());
    }
}
