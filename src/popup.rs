//! The small note in the corner of the screen, also over a game. It takes no clicks and no focus,
//! and it is left out of recordings.

use crate::settings::{Corner, Settings};
use crate::system::{log, say, wide};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct Note {
	pub title: String,
	pub text: String,
	/// The program whose icon is shown.
	pub icon: Option<PathBuf>,
	pub settings: Settings,
	/// In the middle of the screen with a moving bar, until `waiting` ends it.
	pub busy: bool,
}

/// Shows that Klips is updating for as long as this lives.
pub struct Updating {
	_stay: Sender<()>,
}

pub fn updating(version: &str) -> Updating {
	let (_stay, end) = channel::<()>();
	let text = say("This takes a moment.", "To potrwa chwilę.");
	let note = Note {
		title: say("Klips is updating", "Klips się aktualizuje").into(),
		text: format!("{} {version}. {text}", say("Version", "Wersja")),
		icon: std::env::current_exe().ok(),
		settings: Settings::load(),
		busy: true,
	};
	thread::spawn(move || unsafe {
		show(&note, &mut || {
			end.try_recv() == Err(TryRecvError::Disconnected)
		});
	});
	Updating { _stay }
}

const MOVE: f32 = 0.28;

/// Notes are shown one after another on their own thread. One that has been seen for a second makes room for the next.
pub fn start() -> Sender<Note> {
	let (sender, notes): (_, Receiver<Note>) = channel();
	thread::spawn(move || {
		let mut next = None;
		while let Some(note) = next.take().or_else(|| notes.recv().ok()) {
			let mut waiting = || {
				next = next.take().or_else(|| notes.try_recv().ok());
				next.is_some()
			};
			unsafe { show(&note, &mut waiting) };
		}
	});
	sender
}

unsafe fn show(note: &Note, waiting: &mut dyn FnMut() -> bool) {
	unsafe {
		let scale = GetDpiForSystem() as f32 / 96.0 * note.settings.text_size as f32 / 100.0;
		let px = |n: f32| (n * scale).round() as i32;
		let screen = GetDC(null_mut());
		let memory = CreateCompatibleDC(screen);
		let fonts = [(17.0, 600), (14.0, 400)].map(|(size, weight)| {
			let face = wide("Segoe UI");
			CreateFontW(
				-px(size),
				0,
				0,
				0,
				weight,
				0,
				0,
				0,
				0,
				0,
				0,
				ANTIALIASED_QUALITY as u32,
				0,
				face.as_ptr(),
			)
		});
		let texts = [wide(&note.title), wide(&note.text)];
		let widths = [0, 1].map(|i| {
			let mut size = SIZE { cx: 0, cy: 0 };
			SelectObject(memory, fonts[i]);
			GetTextExtentPoint32W(
				memory,
				texts[i].as_ptr(),
				texts[i].len() as i32 - 1,
				&mut size,
			);
			size.cx
		});
		let mut icon: HICON = null_mut();
		if let Some(exe) = &note.icon {
			ExtractIconExW(wide(exe).as_ptr(), 0, &mut icon, null_mut(), 1);
		}
		let left = if icon.is_null() { px(18.0) } else { px(66.0) };
		let width = (left + widths[0].max(widths[1]) + px(22.0)).min(px(460.0));
		let height = px(if note.busy { 84.0 } else { 64.0 });

		let mut info: BITMAPINFO = std::mem::zeroed();
		info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
		(info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (width, -height);
		(info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
		let mut bits = null_mut();
		let bitmap = CreateDIBSection(memory, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
		if !bits.is_null() {
			let old = SelectObject(memory, bitmap);
			let theme = note.settings.theme;
			let color = |(r, g, b): (u8, u8, u8)| u32::from_le_bytes([r, g, b, 0]);
			let brush = CreateSolidBrush(color(theme.deck()));
			FillRect(
				memory,
				&RECT {
					left: 0,
					top: 0,
					right: width,
					bottom: height,
				},
				brush,
			);
			DeleteObject(brush);
			if !icon.is_null() {
				let side = px(36.0);
				DrawIconEx(
					memory,
					px(15.0),
					px(14.0),
					icon,
					side,
					side,
					0,
					null_mut(),
					DI_NORMAL,
				);
			}
			SetBkMode(memory, TRANSPARENT as i32);
			for (i, (top, ink)) in [(10.0, theme.accent()), (34.0, theme.deck_ink())]
				.into_iter()
				.enumerate()
			{
				SelectObject(memory, fonts[i]);
				SetTextColor(memory, color(ink));
				let mut area = RECT {
					left,
					top: px(top),
					right: width - px(16.0),
					bottom: height,
				};
				DrawTextW(
					memory,
					texts[i].as_ptr(),
					-1,
					&mut area,
					DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
				);
			}
			GdiFlush();
			let pixels =
				std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), (width * height) as usize);
			round_corners(pixels, width as usize, 7.0 * scale);
			slide(note, memory, pixels, [width, height], &px, waiting);
			SelectObject(memory, old);
		}
		DeleteObject(bitmap);
		for font in fonts {
			DeleteObject(font);
		}
		DestroyIcon(icon);
		DeleteDC(memory);
		ReleaseDC(null_mut(), screen);
	}
}

/// GDI leaves the alpha empty. This fills it, smooth at the corners.
fn round_corners(pixels: &mut [[u8; 4]], width: usize, radius: f32) {
	let height = pixels.len() / width;
	for (i, pixel) in pixels.iter_mut().enumerate() {
		let past = |at: usize, long: usize| {
			let at = at as f32 + 0.5;
			(radius - at).max(at - (long as f32 - radius)).max(0.0)
		};
		let distance = past(i % width, width).hypot(past(i / width, height));
		let alpha = (radius - distance + 0.5).clamp(0.0, 1.0);
		for part in &mut pixel[..3] {
			*part = (*part as f32 * alpha) as u8;
		}
		pixel[3] = (alpha * 255.0) as u8;
	}
}

unsafe fn slide(
	note: &Note,
	picture: HDC,
	pixels: &mut [[u8; 4]],
	[width, height]: [i32; 2],
	px: &dyn Fn(f32) -> i32,
	waiting: &mut dyn FnMut() -> bool,
) {
	unsafe {
		let gap = px(18.0);
		let class = wide("KlipsNote");
		let mut kind: WNDCLASSW = std::mem::zeroed();
		kind.lpfnWndProc = Some(DefWindowProcW);
		kind.hInstance = GetModuleHandleW(null());
		kind.lpszClassName = class.as_ptr();
		RegisterClassW(&kind);
		let style =
			WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
		let window = CreateWindowExW(
			style,
			class.as_ptr(),
			null(),
			WS_POPUP,
			0,
			0,
			width,
			height,
			null_mut(),
			null_mut(),
			kind.hInstance,
			null(),
		);
		if window.is_null() {
			return log("the note could not be shown");
		}
		// Debug builds let it be captured, so its look can be checked.
		if !cfg!(debug_assertions) {
			SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
		}
		// On the monitor with the game.
		let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
		let mut about: MONITORINFO = std::mem::zeroed();
		about.cbSize = size_of::<MONITORINFO>() as u32;
		GetMonitorInfoW(monitor, &mut about);
		let area = about.rcMonitor;
		let corner = note.settings.popup_corner;
		let right = matches!(corner, Corner::TopRight | Corner::BottomRight);
		let bottom = matches!(corner, Corner::BottomLeft | Corner::BottomRight);
		let x = if right {
			area.right - width - gap
		} else {
			area.left + gap
		};
		let y = if bottom {
			area.bottom - height - gap
		} else {
			area.top + gap
		};
		let (x, y) = if note.busy {
			(
				(area.left + area.right - width) / 2,
				(area.top + area.bottom - height) / 2,
			)
		} else {
			(x, y)
		};

		let size = SIZE {
			cx: width,
			cy: height,
		};
		let place = |shown: f32| {
			let away = if note.settings.calm || note.busy {
				0.0
			} else {
				(1.0 - shown) * gap as f32 * 2.0
			};
			let at = POINT {
				x: x + if right { away as i32 } else { -away as i32 },
				y,
			};
			let blend = BLENDFUNCTION {
				BlendOp: AC_SRC_OVER as u8,
				BlendFlags: 0,
				SourceConstantAlpha: (shown * 255.0) as u8,
				AlphaFormat: AC_SRC_ALPHA as u8,
			};
			UpdateLayeredWindow(
				window,
				null_mut(),
				&at,
				&size,
				picture,
				&POINT { x: 0, y: 0 },
				0,
				&blend,
				ULW_ALPHA,
			);
		};
		place(0.0);
		ShowWindow(window, SW_SHOWNOACTIVATE);
		let started = Instant::now();
		let mut long = if note.busy {
			f32::INFINITY
		} else {
			note.settings.popup_seconds as f32
		};
		loop {
			let at = started.elapsed().as_secs_f32();
			if at > 1.0 && at + MOVE < long && waiting() {
				long = at + MOVE;
			}
			if note.busy {
				let (line, side) = ([px(66.0), width - px(22.0)], px(64.0));
				let theme = note.settings.theme;
				let [(r, g, b), (r2, g2, b2)] = [theme.accent(), theme.deck()];
				let faint = |ink: u8, ground: u8| (ink as u16 / 5 + ground as u16 * 4 / 5) as u8;
				// There and back, a third of the line long.
				let from = (0.5 - 0.5 * (at * 2.2).cos()) * 0.67;
				for i in 0..(line[1] - line[0]) * px(4.0) {
					let (along, down) = (i % (line[1] - line[0]), i / (line[1] - line[0]));
					let place = along as f32 / (line[1] - line[0]) as f32;
					pixels[((side + down) * width + line[0] + along) as usize] =
						if (from..from + 0.33).contains(&place) {
							[b, g, r, 255]
						} else {
							[faint(b, b2), faint(g, g2), faint(r, r2), 255]
						};
				}
			}
			let part = (at / MOVE).min((long - at) / MOVE).clamp(0.0, 1.0);
			let moving = note.busy || at < MOVE + 0.05 || at > long - MOVE - 0.05;
			if moving {
				// Fast at first, then it settles.
				place(1.0 - (1.0 - part).powi(3));
			}
			let mut message: MSG = std::mem::zeroed();
			while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
				DispatchMessageW(&message);
			}
			if at >= long {
				break;
			}
			sleep(Duration::from_millis(if moving { 7 } else { 40 }));
		}
		DestroyWindow(window);
	}
}
