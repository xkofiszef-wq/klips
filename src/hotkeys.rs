//! Global keys and mouse buttons, on a thread of their own so an open menu cannot swallow them.

use crate::settings::Key;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Middle, back and forward. Windows has no hotkeys for them, so they are looked at all the time.
/// A hook would do too, but it slows down every move of the mouse in a game.
const MOUSE: [u32; 3] = [VK_MBUTTON as u32, VK_XBUTTON1 as u32, VK_XBUTTON2 as u32];

fn is_down(vk: u32) -> bool {
	unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// Which of `keys` a mouse button stands for while `held` are down. Players hold Shift or Ctrl all the time,
/// so more keys than needed are fine, and the one that needs most of them wins.
fn meant(keys: &[Key], vk: u32, held: u32) -> Option<usize> {
	let fits = |k: &Key| k.vk == vk && k.mods & !held == 0;
	(0..keys.len())
		.rev()
		.filter(|&i| fits(&keys[i]))
		.max_by_key(|&i| keys[i].mods.count_ones())
}

pub struct Hotkeys {
	thread: u32,
	handle: Option<JoinHandle<()>>,
}

impl Hotkeys {
	/// Calls `pressed` with the position of the key in `keys`. Also returns the labels that are taken.
	pub fn start(keys: Vec<Key>, pressed: impl Fn(usize) + Send + 'static) -> (Self, Vec<String>) {
		let (ready, started) = mpsc::channel();
		let handle = thread::spawn(move || {
			let mut message: MSG = unsafe { std::mem::zeroed() };
			// Creates the message queue before anyone posts to it.
			unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
			let mut taken = Vec::new();
			for (i, key) in keys.iter().enumerate() {
				if MOUSE.contains(&key.vk) {
					if keys[..i]
						.iter()
						.any(|k| (k.vk, k.mods) == (key.vk, key.mods))
					{
						taken.push(key.label.clone());
					}
					continue;
				}
				let mods = key.mods | MOD_NOREPEAT;
				if unsafe { RegisterHotKey(std::ptr::null_mut(), i as i32, mods, key.vk) } == 0 {
					taken.push(key.label.clone());
				}
			}
			let _ = ready.send((unsafe { GetCurrentThreadId() }, taken));
			if keys.iter().any(|k| MOUSE.contains(&k.vk)) {
				unsafe { SetTimer(std::ptr::null_mut(), 0, 10, None) };
			}
			// The button that was just picked in the settings may still be down.
			let mut before = [true; 3];
			// Windows forgets the keys and the timer when this thread ends.
			while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
				if message.message == WM_HOTKEY {
					pressed(message.wParam);
				}
				if message.message == WM_TIMER {
					let mods = [
						(VK_MENU, MOD_ALT),
						(VK_CONTROL, MOD_CONTROL),
						(VK_SHIFT, MOD_SHIFT),
						(VK_LWIN, MOD_WIN),
						(VK_RWIN, MOD_WIN),
					];
					let held = (mods.iter().filter(|(vk, _)| is_down(*vk as u32)))
						.fold(0, |all, (_, m)| all | m);
					for (vk, before) in MOUSE.into_iter().zip(&mut before) {
						let now = is_down(vk);
						if now
							&& !*before
							&& let Some(i) = meant(&keys, vk, held)
						{
							pressed(i);
						}
						*before = now;
					}
				}
			}
		});
		let (thread, taken) = started.recv().unwrap_or_default();
		(
			Self {
				thread,
				handle: Some(handle),
			},
			taken,
		)
	}
}

impl Drop for Hotkeys {
	fn drop(&mut self) {
		unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
		if let Some(handle) = self.handle.take() {
			let _ = handle.join();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn finds_the_meant_mouse_button() {
		let key = |mods, vk| Key {
			mods,
			vk,
			label: String::new(),
		};
		let keys = [key(0, 119), key(0, 5), key(MOD_CONTROL, 5), key(MOD_ALT, 6)];
		assert_eq!(meant(&keys, 5, 0), Some(1));
		assert_eq!(meant(&keys, 5, MOD_SHIFT), Some(1));
		assert_eq!(meant(&keys, 5, MOD_CONTROL | MOD_SHIFT), Some(2));
		assert_eq!(meant(&keys, 6, 0), None);
		assert_eq!(meant(&keys, 4, 0), None);
	}
}
