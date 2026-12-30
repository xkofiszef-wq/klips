//! Notices when a game starts and which window it plays in.

use crate::settings::Settings;
use crate::system::{app_name, log, processes, program_path, wide};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::BOOL;

/// A minimized window shows nothing new; after this long Klips stops waiting for it.
const LONGEST_MINIMIZED: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
	pub window: isize,
	pub pid: u32,
	pub name: String,
	pub exe: PathBuf,
	pub width: u32,
	pub height: u32,
}

/// Follows the game being played. Ask it about once a second.
#[derive(Default)]
pub struct Watch {
	/// Programs Windows itself knows as games, in lower case.
	known: Vec<String>,
	last_pid: u32,
	/// How many times this program was in front without being known as a game.
	looks: u32,
	/// The files next to the program are those of a game.
	built_as_game: bool,
	minimized: Option<Instant>,
	size: (u32, u32),
}

impl Watch {
	pub fn look(&mut self, settings: &Settings, now_on: Option<&Game>) -> Option<Game> {
		let front = unsafe { GetForegroundWindow() };
		let new = self.game_at(front, settings);
		let mut game = new.or_else(|| {
			let old = now_on.filter(|g| is_open(g))?;
			allowed(&old.exe, settings).then(|| old.clone())
		})?;
		let window = game.window as HWND;
		if unsafe { IsIconic(window) } != 0 {
			let since = *self.minimized.get_or_insert_with(Instant::now);
			return (since.elapsed() < LONGEST_MINIMIZED).then_some(game);
		}
		self.minimized = None;
		// A window that is being dragged bigger settles first.
		let size = inner_size(window);
		if size == self.size {
			(game.width, game.height) = size;
		} else if let Some(old) = now_on.filter(|g| g.window == game.window) {
			(game.width, game.height) = (old.width, old.height);
		}
		self.size = size;
		(game.width >= 320 && game.height >= 200).then_some(game)
	}

	fn game_at(&mut self, window: HWND, settings: &Settings) -> Option<Game> {
		let mut pid = 0;
		unsafe { GetWindowThreadProcessId(window, &mut pid) };
		if window.is_null() || pid == std::process::id() {
			return None;
		}
		// Some anti-cheats hide where their game is, but its file name can still be seen.
		let exe = program_path(pid).or_else(|| Some(processes().remove(&pid)?.exe.into()))?;
		if pid != self.last_pid {
			self.last_pid = pid;
			self.looks = 0;
			self.built_as_game = built_as_game(&exe);
		}
		// Windows adds a new game to its list only some time after the start.
		if self.looks < 60 {
			self.looks += 1;
			self.known = games_windows_knows();
		}
		let mine = settings.more_games.iter().any(|g| same_file(&exe, g));
		if !allowed(&exe, settings)
			|| !(mine || looks_like_game(&exe, &class(window), &self.known, self.built_as_game))
		{
			return None;
		}
		let name = app_name(pid, &file_name(&exe));
		let (width, height) = inner_size(window);
		Some(Game {
			window: window as isize,
			pid,
			name,
			exe,
			width,
			height,
		})
	}
}

fn allowed(exe: &Path, settings: &Settings) -> bool {
	!settings.not_games.iter().any(|g| same_file(exe, g))
}

fn same_file(exe: &Path, name: &str) -> bool {
	file_name(exe).eq_ignore_ascii_case(name)
}

pub fn file_name(exe: &Path) -> String {
	exe.file_name()
		.unwrap_or_default()
		.to_string_lossy()
		.into_owned()
}

/// Game engines, Steam and anti-cheats leave files next to the game, wherever it is installed.
fn built_as_game(exe: &Path) -> bool {
	const SIGNS: [&str; 5] = [
		"UnityPlayer.dll",
		"steam_api64.dll",
		"steam_api.dll",
		"BattlEye",
		"EasyAntiCheat",
	];
	let name = file_name(exe).to_lowercase();
	let has_sign = |f: &Path| SIGNS.iter().any(|s| f.join(s).exists());
	let Some(folder) = exe.parent().filter(|f| f.is_absolute()) else {
		return false;
	};
	// One folder up only from win64 and the like: anti-cheats also live right in Program Files, next to everything else.
	let inner = ["win64", "win32", "x64", "bin", "bin64"]
		.iter()
		.any(|n| same_file(folder, n));
	name.ends_with("-win64-shipping.exe")
		|| has_sign(folder)
		|| (inner && folder.parent().is_some_and(has_sign))
}

fn looks_like_game(exe: &Path, class: &str, known: &[String], built_as_game: bool) -> bool {
	let path = exe.to_string_lossy().to_lowercase();
	match file_name(exe).to_lowercase().as_str() {
		// Java runs everything; the game draws in a GLFW window, the old versions in LWJGL.
		"java.exe" | "javaw.exe" => return class.starts_with("GLFW") || class == "LWJGL",
		"robloxplayerbeta.exe" => return true,
		"robloxstudiobeta.exe" => return false,
		name if name.contains("launcher") || name.contains("crash") => return false,
		_ => {}
	}
	const NOT_GAMES: [&str; 5] = [
		"wallpaper_engine",
		"steamvr",
		"\\blender\\",
		"soundpad",
		"riot client",
	];
	const FOLDERS: [&str; 7] = [
		"\\steamapps\\common\\",
		"\\epic games\\",
		"\\riot games\\",
		"\\xboxgames\\",
		"\\gog galaxy\\games\\",
		"\\ubisoft game launcher\\games\\",
		"\\ea games\\",
	];
	!NOT_GAMES.iter().any(|n| path.contains(n))
		&& (built_as_game
			|| known
				.iter()
				.any(|k| *k == path || (exe.is_relative() && same_file(Path::new(k), &path)))
			|| FOLDERS.iter().any(|f| path.contains(f)))
}

/// The list the Windows Game Bar keeps.
fn games_windows_knows() -> Vec<String> {
	let mut games = Vec::new();
	unsafe {
		let mut children = null_mut();
		let path = wide(r"System\GameConfigStore\Children");
		if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut children) != 0 {
			return games;
		}
		for i in 0.. {
			let (mut name, mut length) = ([0u16; 256], 256);
			let none = null_mut();
			if RegEnumKeyExW(
				children,
				i,
				name.as_mut_ptr(),
				&mut length,
				null(),
				none,
				null_mut(),
				null_mut(),
			) != 0
			{
				break;
			}
			let (mut text, mut bytes) = ([0u16; 1024], 2048);
			let value = wide("MatchedExeFullPath");
			let found = RegGetValueW(
				children,
				name.as_ptr(),
				value.as_ptr(),
				RRF_RT_REG_SZ,
				null_mut(),
				text.as_mut_ptr().cast(),
				&mut bytes,
			);
			if found == 0 {
				let end = text.iter().position(|c| *c == 0).unwrap_or(0);
				games.push(String::from_utf16_lossy(&text[..end]).to_lowercase());
			}
		}
		RegCloseKey(children);
	}
	games
}

pub fn is_open(game: &Game) -> bool {
	let mut pid = 0;
	unsafe { GetWindowThreadProcessId(game.window as HWND, &mut pid) };
	pid == game.pid
}

fn class(window: HWND) -> String {
	let mut text = [0u16; 128];
	let length = unsafe { GetClassNameW(window, text.as_mut_ptr(), text.len() as i32) };
	String::from_utf16_lossy(&text[..length.max(0) as usize])
}

/// Without the title bar, in even numbers, because encoders want those.
fn inner_size(window: HWND) -> (u32, u32) {
	unsafe {
		let mut area: RECT = std::mem::zeroed();
		GetClientRect(window, &mut area);
		(area.right as u32 / 2 * 2, area.bottom as u32 / 2 * 2)
	}
}

/// Programs with a window right now, file name and readable name, for adding a game by hand.
pub fn open_programs() -> BTreeMap<String, String> {
	unsafe extern "system" fn each(window: HWND, list: LPARAM) -> BOOL {
		unsafe {
			let mut cloaked = 0u32;
			DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
			if IsWindowVisible(window) != 0 && GetWindowTextLengthW(window) > 0 && cloaked == 0 {
				let mut pid = 0;
				GetWindowThreadProcessId(window, &mut pid);
				(*(list as *mut Vec<u32>)).push(pid);
			}
		}
		1
	}
	let mut pids: Vec<u32> = Vec::new();
	if unsafe { EnumWindows(Some(each), &raw mut pids as LPARAM) } == 0 {
		log("the list of windows is not complete");
	}
	pids.retain(|pid| *pid != std::process::id());
	pids.into_iter()
		.filter_map(|pid| {
			let exe = file_name(&program_path(pid)?);
			let name = app_name(pid, &exe);
			(name != "Desktop").then_some((exe, name))
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tells_games_from_programs() {
		let known = [r"d:\games\tlou-i.exe".to_string()];
		let game = |path: &str, class: &str| looks_like_game(Path::new(path), class, &known, false);
		assert!(game(r"D:\Games\tlou-i.exe", ""));
		assert!(game(r"C:\Steam\steamapps\common\RDR2\RDR2.exe", ""));
		assert!(game(
			r"C:\Program Files (x86)\Steam\steamapps\common\Enlisted\win64\enlisted.exe",
			""
		));
		// Only the name is known when an anti-cheat hides the rest.
		assert!(game("tlou-i.exe", ""));
		assert!(!game("other.exe", ""));
		assert!(game(r"C:\jdk\bin\javaw.exe", "GLFW30"));
		assert!(!game(r"C:\jdk\bin\javaw.exe", "SunAwtFrame"));
		assert!(!game(
			r"C:\Program Files\Epic Games\Launcher\EpicGamesLauncher.exe",
			""
		));
		assert!(!game(r"C:\Discord\Discord.exe", "Chrome_WidgetWin_1"));
	}

	#[test]
	fn knows_a_game_by_its_files() {
		let folder = std::env::temp_dir().join(format!("klips-signs-{}", std::process::id()));
		std::fs::create_dir_all(folder.join("BattlEye")).unwrap();
		std::fs::create_dir_all(folder.join("win64")).unwrap();
		let found = built_as_game(&folder.join(r"win64\enlisted.exe"));
		let other = built_as_game(&folder.join(r"Notes\notes.exe"));
		std::fs::remove_dir_all(&folder).unwrap();
		assert!(found && !other);
		assert!(!built_as_game(&folder.join(r"win64\enlisted.exe")));
		assert!(!built_as_game(Path::new("enlisted.exe")));
	}
}
