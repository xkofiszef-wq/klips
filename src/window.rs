//! The window: a web page from inside the program, plus the clips it plays.

use crate::settings::Settings;
use crate::{App, Ask, library, system};
use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use tao::dpi::{LogicalSize, PhysicalSize};
use tao::event_loop::EventLoopWindowTarget;
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Icon, WindowBuilder};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DwmSetWindowAttribute};
use wry::http::{Request, Response, header};
use wry::{WebContext, WebView, WebViewBuilder};

/// The most of a video that is read for one request; the player asks for the rest.
const CHUNK: u64 = 2 << 20;

type Answer = Response<Cow<'static, [u8]>>;

pub struct Window {
	// Dropped first, it lives inside the window.
	view: WebView,
	window: tao::window::Window,
	_context: WebContext,
}

impl Window {
	pub fn open<T>(
		target: &EventLoopWindowTarget<T>,
		app: Arc<App>,
		settings: Settings,
	) -> Result<Self, Box<dyn std::error::Error>> {
		let icon = |size| Icon::from_resource(1, Some(PhysicalSize::new(size, size)));
		let window = WindowBuilder::new()
			.with_title("Klips")
			.with_inner_size(LogicalSize::new(1180, 780))
			.with_min_inner_size(LogicalSize::new(860, 560))
			.with_theme(Some(tao::window::Theme::Dark))
			.with_window_icon(Some(icon(32)?))
			.with_taskbar_icon(Some(icon(64)?))
			.build(target)?;
		let (r, g, b) = settings.theme.deck();
		let mut context = WebContext::new(Some(system::data_folder().join("webview")));
		let files = app.clone();
		let view = WebViewBuilder::new_with_web_context(&mut context)
			.with_background_color((r, g, b, 255))
			.with_asynchronous_custom_protocol("klips".into(), move |_, request, responder| {
				let app = files.clone();
				thread::spawn(move || responder.respond(serve(&app, &request)));
			})
			.with_ipc_handler(
				move |request| match serde_json::from_str::<Ask>(request.body()) {
					Ok(ask) => app.ask(ask),
					Err(e) => system::log(&format!("the page asked for something odd: {e}")),
				},
			)
			.with_navigation_handler(|url| url.starts_with("http://klips.localhost/"))
			.with_url("klips://localhost/")
			.build(&window)?;
		let window = Self {
			view,
			window,
			_context: context,
		};
		window.dress(&settings);
		Ok(window)
	}

	pub fn front(&self) {
		self.window.set_minimized(false);
		self.window.set_focus();
	}

	pub fn run(&self, script: &str) {
		if let Err(e) = self.view.evaluate_script(script) {
			system::log(&format!("the page did not answer: {e}"));
		}
	}

	/// Colors the title bar like the bar below it and sets the size of the text.
	pub fn dress(&self, settings: &Settings) {
		if let Err(e) = self.view.zoom(settings.text_size as f64 / 100.0) {
			system::log(&format!("the text size did not change: {e}"));
		}
		let (r, g, b) = settings.theme.deck();
		let color = u32::from_le_bytes([r, g, b, 0]);
		unsafe {
			DwmSetWindowAttribute(
				self.window.hwnd() as _,
				DWMWA_CAPTION_COLOR as u32,
				&color as *const u32 as *const _,
				4,
			)
		};
	}
}

fn serve(app: &App, request: &Request<Vec<u8>>) -> Answer {
	let page = |kind: &str, body: &'static [u8]| {
		Response::builder()
			.header(header::CONTENT_TYPE, kind)
			.body(Cow::Borrowed(body))
			.unwrap()
	};
	let path = request.uri().path();
	let settings = app.engine.settings();
	match path {
		"/" => {
			app.page_ready.store(false, Ordering::Relaxed);
			page(
				"text/html; charset=utf-8",
				include_bytes!("../ui/index.html"),
			)
		}
		"/style.css" => page("text/css", include_bytes!("../ui/style.css")),
		"/polish.js" => page("text/javascript", include_bytes!("../ui/polish.js")),
		"/app.js" => page("text/javascript", include_bytes!("../ui/app.js")),
		"/latin.woff2" => page("font/woff2", include_bytes!("../ui/archivo-latin.woff2")),
		"/latin-ext.woff2" => page(
			"font/woff2",
			include_bytes!("../ui/archivo-latin-ext.woff2"),
		),
		_ => {
			let name = |prefix| path.strip_prefix(prefix).map(decode);
			let file = if let Some(name) = name("/strip/") {
				library::strip(&settings, &name)
			} else if let Some(rest) = name("/sound/") {
				rest.split_once('/').and_then(|(track, name)| {
					library::sound(&settings, name, track.parse().ok()?).filter(|f| f.is_file())
				})
			} else if let Some(name) = name("/file/") {
				library::path(&settings, &name)
			} else {
				None
			};
			let range = request.headers().get(header::RANGE);
			let range = range.and_then(|r| r.to_str().ok());
			file.and_then(|f| send(&f, range).ok())
				.unwrap_or_else(|| status(404))
		}
	}
}

fn status(code: u16) -> Answer {
	Response::builder()
		.status(code)
		.body(Cow::Borrowed(&[][..]))
		.unwrap()
}

/// A whole picture, or the part of a video the player asks for.
fn send(path: &Path, range: Option<&str>) -> std::io::Result<Answer> {
	let mut file = File::open(path)?;
	let size = file.metadata()?.len();
	let kind = match path.extension().and_then(|e| e.to_str()) {
		Some(e) if e.eq_ignore_ascii_case("mp4") => "video/mp4",
		Some(e) if e.eq_ignore_ascii_case("png") => "image/png",
		_ => "image/jpeg",
	};
	let answer = Response::builder()
		.header(header::CONTENT_TYPE, kind)
		.header(header::ACCEPT_RANGES, "bytes");
	if kind != "video/mp4" {
		let mut body = Vec::new();
		file.read_to_end(&mut body)?;
		return Ok(answer.body(Cow::Owned(body)).unwrap());
	}
	let Some((from, to)) = part(range, size) else {
		return Ok(status(416));
	};
	let mut body = vec![0; (to - from + 1) as usize];
	file.seek(SeekFrom::Start(from))?;
	file.read_exact(&mut body)?;
	Ok(answer
		.status(206)
		.header(header::CONTENT_RANGE, format!("bytes {from}-{to}/{size}"))
		.body(Cow::Owned(body))
		.unwrap())
}

/// First and last byte for a header like "bytes=100-", at most one chunk.
fn part(range: Option<&str>, size: u64) -> Option<(u64, u64)> {
	let (from, to) = range
		.unwrap_or("bytes=0-")
		.strip_prefix("bytes=")?
		.split_once('-')?;
	let last = size.checked_sub(1)?;
	let (from, to) = match (from.parse::<u64>(), to.parse::<u64>()) {
		(Ok(from), Ok(to)) => (from, to.min(last)),
		(Ok(from), Err(_)) => (from, last),
		(Err(_), Ok(count)) => (size.saturating_sub(count), last),
		_ => return None,
	};
	(from <= to).then(|| (from, to.min(from + CHUNK - 1)))
}

/// Turns %20 and friends back into letters.
fn decode(text: &str) -> String {
	let mut bytes = text.as_bytes().iter();
	let mut out = Vec::new();
	while let Some(&b) = bytes.next() {
		let rest = bytes.as_slice();
		let code = (b == b'%' && rest.len() >= 2)
			.then(|| std::str::from_utf8(&rest[..2]).ok())
			.flatten()
			.and_then(|hex| u8::from_str_radix(hex, 16).ok());
		if code.is_some() {
			bytes.nth(1);
		}
		out.push(code.unwrap_or(b));
	}
	String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parts_and_names() {
		assert_eq!(part(None, 100), Some((0, 99)));
		assert_eq!(part(Some("bytes=10-"), 100), Some((10, 99)));
		assert_eq!(part(Some("bytes=10-19"), 100), Some((10, 19)));
		assert_eq!(part(Some("bytes=-5"), 100), Some((95, 99)));
		assert_eq!(part(Some("bytes=0-"), CHUNK * 3), Some((0, CHUNK - 1)));
		assert_eq!(part(Some("bytes=100-"), 100), None);
		assert_eq!(part(None, 0), None);
		assert_eq!(decode("a%20%C5%BC%zz%2"), "a ż%zz%2");
	}
}
