//! The few things Klips asks Windows for directly.

use crate::settings::Language;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Media::Audio::{
	PlaySoundW, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT,
};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static LOG: OnceLock<File> = OnceLock::new();
static POLISH: AtomicBool = AtomicBool::new(false);

pub fn speak(language: Language) {
	POLISH.store(language == Language::Pl, Ordering::Relaxed);
}

/// The text in the language of the user.
pub fn say(english: &'static str, polish: &'static str) -> &'static str {
	if POLISH.load(Ordering::Relaxed) {
		polish
	} else {
		english
	}
}

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
	text.as_ref().encode_wide().chain([0]).collect()
}

/// Settings, log and thumbnails. KLIPS_DATA moves them, so tests never touch the real ones.
pub fn data_folder() -> PathBuf {
	std::env::var_os("KLIPS_DATA").map_or_else(
		|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Klips"),
		PathBuf::from,
	)
}

pub fn start_log() -> std::io::Result<()> {
	fs::create_dir_all(data_folder())?;
	let _ = LOG.set(File::create(data_folder().join("klips.log"))?);
	Ok(())
}

pub fn log(text: &str) {
	if let Some(mut file) = LOG.get() {
		let _ = writeln!(file, "{} {text}", now());
	}
}

/// A command without a console window whose complaints go to the log.
pub fn command(program: impl AsRef<OsStr>) -> Command {
	let mut command = Command::new(program);
	command.creation_flags(CREATE_NO_WINDOW);
	if let Some(file) = LOG.get().and_then(|f| f.try_clone().ok()) {
		command.stderr(file);
	}
	command
}

/// Windows looks next to klips.exe first, where the installer puts ffmpeg, and then in PATH.
pub fn ffmpeg() -> Command {
	let mut command = command("ffmpeg");
	command.args(["-hide_banner", "-loglevel", "warning"]);
	command
}

/// Local time that is also safe in a file name.
pub fn now() -> String {
	let t = unsafe {
		let mut t = std::mem::zeroed();
		GetLocalTime(&mut t);
		t
	};
	format!(
		"{}-{:02}-{:02} {:02}-{:02}-{:02}.{:03}",
		t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
	)
}

pub fn videos_folder() -> PathBuf {
	unsafe {
		let mut path = null_mut();
		let found = SHGetKnownFolderPath(&FOLDERID_Videos, 0, null_mut(), &mut path) >= 0;
		let folder = found.then(|| {
			let length = (0..).take_while(|&i| *path.add(i) != 0).count();
			PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(
				path, length,
			)))
		});
		CoTaskMemFree(path as *const _);
		folder.unwrap_or_else(data_folder)
	}
}

/// Free and total bytes of the drive that holds `folder`.
pub fn disk_space(folder: &Path) -> (u64, u64) {
	let (mut free, mut total) = (0, 0);
	unsafe { GetDiskFreeSpaceExW(wide(folder).as_ptr(), &mut free, &mut total, null_mut()) };
	(free, total)
}

/// How many pictures a second a monitor like "\\\\.\\DISPLAY1" shows.
pub fn refresh_rate(monitor: &str) -> u32 {
	unsafe {
		let mut mode: DEVMODEW = std::mem::zeroed();
		mode.dmSize = size_of::<DEVMODEW>() as u16;
		let found = EnumDisplaySettingsW(wide(monitor).as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode);
		// 0 and 1 stand for "the default of the monitor".
		if found == 0 || mode.dmDisplayFrequency < 2 {
			return 60;
		}
		mode.dmDisplayFrequency
	}
}

pub struct Process {
	pub parent: u32,
	pub exe: String,
}

pub fn processes() -> HashMap<u32, Process> {
	let mut all = HashMap::new();
	unsafe {
		let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
		if list == INVALID_HANDLE_VALUE {
			return all;
		}
		let mut entry: PROCESSENTRY32W = std::mem::zeroed();
		entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
		let mut more = Process32FirstW(list, &mut entry);
		while more != 0 {
			let name = String::from_utf16_lossy(&entry.szExeFile);
			let process = Process {
				parent: entry.th32ParentProcessID,
				exe: name.split('\0').next().unwrap_or_default().to_string(),
			};
			all.insert(entry.th32ProcessID, process);
			more = Process32NextW(list, &mut entry);
		}
		CloseHandle(list);
	}
	all
}

/// The user is looking at Klips itself.
pub fn in_front() -> bool {
	let mut pid = 0;
	unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
	pid == std::process::id()
}

/// What the player is in right now, used to name the file.
pub fn foreground_app() -> String {
	let mut pid = 0;
	unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
	let exe = processes().remove(&pid).map(|p| p.exe).unwrap_or_default();
	app_name(pid, &exe)
}

/// "Counter-Strike 2" rather than "cs2", when the program says so itself.
pub fn app_name(pid: u32, exe: &str) -> String {
	let stem = exe.strip_suffix(".exe").unwrap_or(exe);
	match stem.to_lowercase().as_str() {
		"" | "explorer" | "klips" | "searchhost" | "shellexperiencehost" => "Desktop".into(),
		"java" | "javaw" => "Minecraft".into(),
		"robloxplayerbeta" => "Roblox".into(),
		"robloxstudiobeta" => "Roblox Studio".into(),
		_ => description(pid).unwrap_or_else(|| {
			let mut letters = stem.chars();
			letters
				.next()
				.map(|c| c.to_uppercase().chain(letters).collect())
				.unwrap_or_default()
		}),
	}
}

pub fn program_path(pid: u32) -> Option<PathBuf> {
	unsafe {
		let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
		if process.is_null() {
			return None;
		}
		let mut path = [0u16; 1024];
		let mut length = path.len() as u32;
		let known = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length);
		CloseHandle(process);
		(known != 0).then(|| OsString::from_wide(&path[..length as usize]).into())
	}
}

/// Puts a file on the clipboard, so it can be pasted into a chat or a folder.
pub fn copy_file(file: &Path) -> bool {
	let mut names = wide(file);
	names.push(0);
	let head = DROPFILES {
		pFiles: size_of::<DROPFILES>() as u32,
		pt: POINT { x: 0, y: 0 },
		fNC: 0,
		fWide: 1,
	};
	let head = unsafe {
		std::slice::from_raw_parts((&raw const head).cast::<u8>(), size_of::<DROPFILES>())
	};
	let names = names.iter().flat_map(|c| c.to_le_bytes());
	copy(
		CF_HDROP,
		&head.iter().copied().chain(names).collect::<Vec<u8>>(),
	)
}

pub fn copy_text(text: &str) -> bool {
	copy(
		CF_UNICODETEXT,
		&wide(text)
			.iter()
			.flat_map(|c| c.to_le_bytes())
			.collect::<Vec<u8>>(),
	)
}

fn copy(format: u16, bytes: &[u8]) -> bool {
	unsafe {
		// Another program may hold the clipboard for a moment.
		if !(0..10).any(|_| {
			OpenClipboard(null_mut()) != 0 || {
				std::thread::sleep(std::time::Duration::from_millis(20));
				false
			}
		}) {
			return false;
		}
		EmptyClipboard();
		let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
		let to = GlobalLock(memory);
		let mut done = false;
		if !to.is_null() {
			to.cast::<u8>().copy_from(bytes.as_ptr(), bytes.len());
			GlobalUnlock(memory);
			// From here on the memory belongs to Windows.
			done = !SetClipboardData(format as u32, memory).is_null();
		}
		CloseClipboard();
		done
	}
}

/// The name a program carries in its file, fit for a file name.
fn description(pid: u32) -> Option<String> {
	let path = wide(program_path(pid)?);
	unsafe {
		let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
		if size == 0 {
			return None;
		}
		let mut info = vec![0u8; size as usize];
		if GetFileVersionInfoW(path.as_ptr(), 0, size, info.as_mut_ptr().cast()) == 0 {
			return None;
		}
		// The text is kept per language; the first language will do.
		let (mut at, mut long) = (null_mut(), 0);
		let languages = wide(r"\VarFileInfo\Translation");
		if VerQueryValueW(info.as_ptr().cast(), languages.as_ptr(), &mut at, &mut long) == 0
			|| long < 4
		{
			return None;
		}
		let [language, page] = at.cast::<[u16; 2]>().read_unaligned();
		let key = wide(format!(
			r"\StringFileInfo\{language:04x}{page:04x}\FileDescription"
		));
		if VerQueryValueW(info.as_ptr().cast(), key.as_ptr(), &mut at, &mut long) == 0 {
			return None;
		}
		let text = std::slice::from_raw_parts(at.cast::<u16>(), long as usize);
		clean_name(&String::from_utf16_lossy(text))
	}
}

fn clean_name(text: &str) -> Option<String> {
	let text = text.split('\0').next().unwrap_or_default();
	let allowed = |c: &char| !c.is_control() && !r#"<>:"/\|?*®™"#.contains(*c);
	let name: String = text.chars().filter(allowed).take(50).collect();
	let name = name.trim().trim_end_matches('.');
	(!name.is_empty()).then(|| name.to_string())
}

/// Moves a file to the Recycle Bin.
pub fn recycle(file: &Path) -> bool {
	// The list of files ends with an empty name.
	let mut from = wide(file);
	from.push(0);
	unsafe {
		let mut job: SHFILEOPSTRUCTW = std::mem::zeroed();
		job.wFunc = FO_DELETE;
		job.pFrom = from.as_ptr();
		job.fFlags =
			(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING)
				as u16;
		SHFileOperationW(&mut job) == 0 && job.fAnyOperationsAborted == 0
	}
}

pub fn open(target: &Path) {
	let verb = wide("open");
	unsafe {
		ShellExecuteW(
			null_mut(),
			verb.as_ptr(),
			wide(target).as_ptr(),
			null(),
			null(),
			SW_SHOWNORMAL,
		)
	};
}

pub fn show_in_folder(file: &Path) {
	let _ = Command::new("explorer")
		.raw_arg(format!("/select,\"{}\"", file.display()))
		.spawn();
}

pub fn set_autostart(on: bool) -> bool {
	const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
	let Ok(exe) = std::env::current_exe() else {
		return false;
	};
	let mut reg = command("reg");
	if on {
		let start = format!("\"{}\" --hidden", exe.display());
		reg.args([
			"add", RUN, "/v", "Klips", "/t", "REG_SZ", "/f", "/d", &start,
		]);
	} else {
		reg.args(["delete", RUN, "/v", "Klips", "/f"]);
	}
	reg.output().is_ok_and(|o| o.status.success())
}

pub fn sound_file() -> PathBuf {
	data_folder().join("sound.wav")
}

/// Copies the first 10 seconds of any sound or video as a wav, the only thing PlaySound takes.
pub fn keep_sound(from: &Path, to: &Path) -> std::io::Result<()> {
	let new = to.with_extension("tmp");
	let status = ffmpeg()
		.arg("-y")
		.arg("-i")
		.arg(from)
		.args(["-map", "0:a:0", "-t", "10", "-c:a", "pcm_s16le"])
		.args(["-ar", "48000", "-ac", "2", "-f", "wav"])
		.arg(&new)
		.status()?;
	if !status.success() {
		let _ = fs::remove_file(&new);
		return Err(std::io::Error::other("no sound inside"));
	}
	// The old one may still be playing, and Windows keeps it open until then.
	unsafe { PlaySoundW(null(), null_mut(), 0) };
	fs::rename(new, to)
}

/// The sound after saving. Played by Klips itself, so it never gets into a recording.
pub fn chime(good: bool, own: bool) {
	let file = sound_file();
	let how = SND_ASYNC | SND_NODEFAULT;
	unsafe {
		if !good {
			MessageBeep(MB_ICONERROR);
		} else if own && file.is_file() {
			PlaySoundW(wide(&file).as_ptr(), null_mut(), SND_FILENAME | how);
		} else {
			static OURS: &[u8] = include_bytes!("clip.wav");
			PlaySoundW(OURS.as_ptr().cast(), null_mut(), SND_MEMORY | how);
		}
	}
}

pub fn error_box(text: &str) {
	let (text, title) = (wide(text), wide("Klips"));
	unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_real_sound_replaces_the_old_one() {
		let folder = std::env::temp_dir().join(format!("klips-sound-{}", std::process::id()));
		fs::create_dir_all(&folder).unwrap();
		let (from, to) = (folder.join("from.flac"), folder.join("sound.wav"));
		let made = ffmpeg()
			.args(["-f", "lavfi", "-i", "sine=duration=12", "-y"])
			.arg(&from)
			.status();
		assert!(made.unwrap().success());
		keep_sound(&from, &to).unwrap();
		let size = to.metadata().unwrap().len();
		assert!(
			(1_920_000..1_921_000).contains(&size),
			"10 s of wav: {size}"
		);
		fs::write(&from, "not a sound").unwrap();
		assert!(keep_sound(&from, &to).is_err());
		assert_eq!(to.metadata().unwrap().len(), size);
		assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
		fs::remove_dir_all(folder).unwrap();
	}

	#[test]
	fn names_fit_in_a_file_name() {
		assert_eq!(
			clean_name("Tom: Raider™ \0junk").as_deref(),
			Some("Tom Raider")
		);
		assert_eq!(clean_name(" ..\0"), None);
		assert_eq!(description(std::process::id()).as_deref(), Some("Klips"));
	}
}
