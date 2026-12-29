//! Global keys, on a thread of their own so an open menu cannot swallow them.

use crate::settings::Key;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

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
				let mods = key.mods | MOD_NOREPEAT;
				if unsafe { RegisterHotKey(std::ptr::null_mut(), i as i32, mods, key.vk) } == 0 {
					taken.push(key.label.clone());
				}
			}
			let _ = ready.send((unsafe { GetCurrentThreadId() }, taken));
			// Windows forgets the keys when this thread ends.
			while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
				if message.message == WM_HOTKEY {
					pressed(message.wParam);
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
