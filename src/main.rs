//! Klips keeps the last 30 seconds of the screen and sound in memory. F8 saves them as an MP4.
#![windows_subsystem = "windows"]

mod audio;
mod recorder;

use recorder::Ring;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIconBuilder};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, VK_F8};
use windows_sys::Win32::UI::Shell::{FOLDERID_Videos, SHGetKnownFolderPath};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

static LOG: OnceLock<File> = OnceLock::new();

fn log_file() -> File {
	LOG.get().unwrap().try_clone().unwrap()
}

fn log(text: &str) {
	let _ = writeln!(log_file(), "{} {text}", now());
}

fn main() {
	if let Err(problem) = start() {
		let text: Vec<u16> = problem.encode_utf16().chain([0]).collect();
		let title: Vec<u16> = "Klips\0".encode_utf16().collect();
		unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
	}
}

fn start() -> Result<(), String> {
	if unsafe { RegisterHotKey(null_mut(), 1, MOD_NOREPEAT, VK_F8 as u32) } == 0 {
		return Err(
			"F8 is taken. Klips is already running, or another program uses this key.".into(),
		);
	}
	let folder = videos_folder()
		.ok_or("Windows did not say where the Videos folder is.")?
		.join("Klips");
	fs::create_dir_all(&folder).map_err(|e| format!("Cannot create {}: {e}", folder.display()))?;
	let log =
		File::create(folder.join("klips.log")).map_err(|e| format!("Cannot write the log: {e}"))?;
	LOG.set(log).unwrap();
	recorder::ffmpeg()
		.arg("-version")
		.output()
		.map_err(|_| "Klips needs ffmpeg. Install it with: winget install Gyan.FFmpeg")?;

	let ring = Arc::new(Mutex::new(Ring::default()));
	let recording = ring.clone();
	thread::spawn(move || recorder::run(&recording));

	let save = MenuItem::new("Save clip\tF8", true, None);
	let open = MenuItem::new("Open clips", true, None);
	let quit = MenuItem::new("Quit", true, None);
	let menu = Menu::with_items(&[&save, &open, &quit]).map_err(|e| e.to_string())?;
	let tray = TrayIconBuilder::new()
		.with_menu(Box::new(menu))
		.with_icon(dot(false))
		.with_tooltip("Klips: starting")
		.build()
		.map_err(|e| e.to_string())?;

	let mut was_live = false;
	unsafe { SetTimer(null_mut(), 0, 1000, None) };
	let mut message: MSG = unsafe { std::mem::zeroed() };
	while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
		match message.message {
			WM_HOTKEY => save_clip(&ring, &folder),
			WM_TIMER if message.hwnd.is_null() => {
				let live = !ring.lock().unwrap().is_empty();
				if live != was_live {
					was_live = live;
					let _ = tray.set_icon(Some(dot(live)));
					let _ = tray.set_tooltip(Some(if live {
						"Klips: recording, F8 saves the last 30 seconds"
					} else {
						"Klips: not recording, see klips.log"
					}));
				}
			}
			_ => unsafe {
				TranslateMessage(&message);
				DispatchMessageW(&message);
			},
		}
		while let Ok(event) = MenuEvent::receiver().try_recv() {
			if event.id == save.id() {
				save_clip(&ring, &folder);
			} else if event.id == open.id() {
				let _ = Command::new("explorer").arg(&folder).spawn();
			} else if event.id == quit.id() {
				// ffmpeg stops on its own when its pipes close.
				return Ok(());
			}
		}
	}
	Ok(())
}

fn save_clip(ring: &Arc<Mutex<Ring>>, folder: &Path) {
	let ring = ring.clone();
	let file = folder.join(format!("Klips {}.mp4", now()));
	thread::spawn(move || {
		let result = recorder::save(&ring, &file);
		log(&format!("{}: {result:?}", file.display()));
		unsafe { MessageBeep(if result.is_ok() { MB_OK } else { MB_ICONERROR }) };
	});
}

/// Local time that is also safe in a file name.
fn now() -> String {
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

fn videos_folder() -> Option<PathBuf> {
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
		folder
	}
}

/// A record dot: red while recording, grey while not.
fn dot(live: bool) -> Icon {
	let color = if live { [230, 57, 53] } else { [130, 130, 130] };
	let pixels = (0..32 * 32).flat_map(|i| {
		let (x, y) = ((i % 32) as f32 - 15.5, (i / 32) as f32 - 15.5);
		let alpha = (14.0 - x.hypot(y)).clamp(0.0, 1.0) * 255.0;
		[color[0], color[1], color[2], alpha as u8]
	});
	Icon::from_rgba(pixels.collect(), 32, 32).unwrap()
}
