//! Klips records the screen in the background, saves the last seconds on a key press
//! and has a window for the clips and the settings.
#![windows_subsystem = "windows"]

mod audio;
mod edit;
mod games;
mod hotkeys;
mod library;
mod link;
mod popup;
mod recorder;
mod settings;
mod system;
mod update;
mod window;

use edit::Edit;
use hotkeys::Hotkeys;
use recorder::{Engine, Event};
use serde::Deserialize;
use serde_json::{Value, json};
use settings::Settings;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use system::say;
use tao::event::{Event as Tao, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use window::Window;
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows_sys::Win32::System::Threading::{
	CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::HiDpi::{
	DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

/// Things only the main thread can do.
enum Main {
	Show,
	Script(String),
	Refresh,
	/// The theme, the language or the text size changed.
	Look,
	/// A new version waits and nobody needs Klips right now.
	Update {
		/// From the menu: also with an open window. What the user sees meanwhile.
		asked: Option<popup::Updating>,
	},
	Quit,
}

/// What the window and the tray ask for.
#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum Ask {
	Ready,
	Clip {
		seconds: u32,
	},
	Record,
	Screenshot,
	Set {
		settings: Box<Settings>,
	},
	/// While the window waits for a new key, the old ones must not fire.
	HoldKeys {
		on: bool,
	},
	Devices,
	PickFolder,
	PickSound,
	/// Plays the sound after saving.
	TrySound,
	OpenFolder,
	Reveal {
		name: String,
	},
	Play {
		name: String,
	},
	Delete {
		names: Vec<String>,
	},
	Rename {
		name: String,
		to: String,
	},
	Edit {
		name: String,
		edit: Edit,
	},
	/// All albums, the way they should be from now on.
	Albums {
		albums: Vec<library::Album>,
	},
	Game {
		name: String,
		game: String,
	},
	/// The player wants to play the sound tracks one by one.
	Sounds {
		name: String,
	},
	/// People, tags and bookmarks, the way they should be from now on.
	Labels {
		name: String,
		labels: library::Labels,
	},
	/// Puts the file on the clipboard.
	Copy {
		name: String,
	},
	/// Puts a copy of the clip on the server and the link on the clipboard.
	Link {
		name: String,
		title: String,
		/// Empty when the title already says it.
		game: String,
	},
	Unlink {
		name: String,
	},
	/// The program Klips records now is not a game.
	NotAGame,
	/// Shows an example of the note.
	TryNote,
	/// The files on disk changed.
	Files,
	#[serde(skip)]
	Note {
		title: String,
		text: String,
	},
}

struct App {
	engine: Arc<Engine>,
	main: Mutex<EventLoopProxy<Main>>,
	asks: Mutex<Sender<Ask>>,
	/// The window is open and its page has loaded.
	page_ready: AtomicBool,
	/// Links on their way to the server.
	sending: AtomicUsize,
	notes: Mutex<Sender<popup::Note>>,
}

fn main() {
	let words: Vec<String> = std::env::args().skip(1).collect();
	let has = |word: &str| words.iter().any(|w| w == word);
	let after = |word: &str| (words.iter().skip_while(|w| *w != word)).nth(1);
	if has("--check") {
		let right = after("--check").is_some_and(|v| v == env!("CARGO_PKG_VERSION"));
		std::process::exit(if right { 0 } else { 1 });
	}
	// Before the first window, so that nothing is blurry on a screen with bigger text.
	unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
	if let Some(pid) = after("--watch").and_then(|p| p.parse().ok()) {
		system::speak(Settings::load().language);
		return update::watch(pid, has("--hidden"));
	}
	let updated = has("--updated");
	if let Err(problem) = start(has("--hidden"), updated) {
		system::log(&problem);
		// The old version waits for this and comes back.
		if updated {
			std::process::exit(1);
		}
		system::error_box(&problem);
	}
}

fn start(hidden: bool, updated: bool) -> Result<(), String> {
	system::start_log().map_err(|e| format!("Cannot write the log: {e}"))?;
	let Some(second_start) = only_one() else {
		return Ok(());
	};
	// Without a name of its own the taskbar shows the icon it remembers from the shortcut, even after it changed.
	unsafe { SetCurrentProcessExplicitAppUserModelID(system::wide("Klips.Klips").as_ptr()) };
	let settings = Settings::load();
	system::speak(settings.language);
	if !updated && update::at_start(hidden) {
		return Ok(());
	}
	system::ffmpeg().arg("-version").output().map_err(|_| {
		say(
			"Klips needs ffmpeg. Install it with: winget install Gyan.FFmpeg",
			"Klips potrzebuje programu ffmpeg. Zainstaluj go tak: winget install Gyan.FFmpeg",
		)
	})?;

	let event_loop = EventLoopBuilder::<Main>::with_user_event().build();
	let monitors = event_loop.available_monitors().map(|m| {
		let name = m.name().unwrap_or_default();
		(m.size().width, m.size().height, system::refresh_rate(&name))
	});
	let monitors = monitors.collect();
	let (asks, questions) = mpsc::channel();
	let tell = {
		let (main, asks) = (
			Mutex::new(event_loop.create_proxy()),
			Mutex::new(asks.clone()),
		);
		move |event| {
			let (text, good) = match event {
				Event::Saved(name) => (library::saved_text(&name).to_string(), true),
				Event::Failed(text) => (text, false),
			};
			let note = Ask::Note {
				title: text.clone(),
				text: String::new(),
			};
			let _ = asks.lock().unwrap().send(note);
			let script = call("toast", &json!({ "text": text, "good": good }));
			let _ = main.lock().unwrap().send_event(Main::Script(script));
			let _ = asks.lock().unwrap().send(Ask::Files);
		}
	};
	let app = Arc::new(App {
		engine: Engine::new(settings, monitors, tell),
		main: Mutex::new(event_loop.create_proxy()),
		asks: Mutex::new(asks),
		page_ready: AtomicBool::new(false),
		sending: AtomicUsize::new(0),
		notes: Mutex::new(popup::start()),
	});

	let engine = app.engine.clone();
	thread::spawn(move || engine.run());
	let worker = app.clone();
	thread::spawn(move || answer(&worker, questions));
	let ticker = app.clone();
	thread::spawn(move || tick(&ticker));
	thread::spawn(move || update::run(updated));
	let opener = app.clone();
	thread::spawn(move || {
		while unsafe { WaitForSingleObject(second_start as _, INFINITE) } == 0 {
			opener.send(Main::Show);
		}
	});
	app.ask(Ask::Files);
	if !hidden {
		app.send(Main::Show);
	}
	if updated {
		app.ask(Ask::Note {
			title: say("Klips has updated itself", "Klips się zaktualizował").into(),
			text: format!("{} {}", say("Version", "Wersja"), env!("CARGO_PKG_VERSION")),
		});
	}

	let [open, clip, record, update, quit] =
		[true, true, true, update::installed(), true].map(|on| MenuItem::new("", on, None));
	let line = PredefinedMenuItem::separator();
	let menu = Menu::with_items(&[&open, &clip, &record, &line, &update, &quit])
		.map_err(|e| e.to_string())?;
	let tray = TrayIconBuilder::new()
		.with_menu(Box::new(menu))
		.with_menu_on_left_click(false)
		.with_icon(tray_icon(false))
		.with_tooltip("Klips")
		.build()
		.map_err(|e| e.to_string())?;
	let (open_id, clip_id, record_id, update_id, quit_id) = (
		open.id().clone(),
		clip.id().clone(),
		record.id().clone(),
		update.id().clone(),
		quit.id().clone(),
	);
	let menu_app = app.clone();
	MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
		if event.id == open_id {
			menu_app.send(Main::Show);
		} else if event.id == clip_id {
			let seconds = menu_app
				.engine
				.settings()
				.clips
				.first()
				.map_or(30, |c| c.seconds);
			menu_app.ask(Ask::Clip { seconds });
		} else if event.id == record_id {
			menu_app.ask(Ask::Record);
		} else if event.id == update_id {
			let app = menu_app.clone();
			thread::spawn(move || app.look_for_update());
		} else if event.id == quit_id {
			menu_app.send(Main::Quit);
		}
	})));
	let click_app = app.clone();
	TrayIconEvent::set_event_handler(Some(move |event| {
		if let TrayIconEvent::Click {
			button: MouseButton::Left,
			button_state: MouseButtonState::Up,
			..
		} = event
		{
			click_app.send(Main::Show);
		}
	}));

	let mut window: Option<Window> = None;
	let mut shown = None;
	event_loop.run(move |event, target, flow| {
		*flow = ControlFlow::Wait;
		match event {
			Tao::UserEvent(Main::Show) => match &window {
				Some(open) => open.front(),
				None => match Window::open(target, app.clone(), app.engine.settings()) {
					Ok(new) => window = Some(new),
					Err(e) => {
						let text = format!("The window cannot open: {e}");
						system::log(&text);
						thread::spawn(move || system::error_box(&text));
					}
				},
			},
			Tao::UserEvent(Main::Script(script)) => {
				if let Some(window) = &window {
					window.run(&script);
				}
			}
			Tao::UserEvent(Main::Look) => {
				shown = None;
				if let Some(window) = &window {
					window.dress(&app.engine.settings());
				}
			}
			Tao::UserEvent(Main::Refresh) => {
				let state = (app.engine.is_live(), app.engine.is_recording());
				if shown != Some(state) {
					shown = Some(state);
					open.set_text(say("Open Klips", "Otwórz Klips"));
					clip.set_text(say("Save clip", "Zapisz klip"));
					update.set_text(say("Check for updates", "Sprawdź aktualizacje"));
					quit.set_text(say("Quit", "Zakończ"));
					let _ = tray.set_icon(Some(tray_icon(state.0)));
					let _ = tray.set_tooltip(Some(match state {
						(_, true) => say("Klips: recording", "Klips: nagrywa"),
						(true, false) => say("Klips: ready to clip", "Klips: gotowy"),
						_ => say("Klips: waiting", "Klips: czeka"),
					}));
					record.set_text(if state.1 {
						say("Stop recording", "Zakończ nagrywanie")
					} else {
						say("Start recording", "Zacznij nagrywać")
					});
				}
			}
			Tao::UserEvent(Main::Update { asked }) => {
				if (asked.is_some() || window.is_none()) && update::install(window.is_none()) {
					window = None;
					app.engine.finish();
					*flow = ControlFlow::Exit;
				} else if asked.is_some() {
					app.note(
						say("The update did not work", "Aktualizacja się nie udała").into(),
						say("Try again in a while.", "Spróbuj za jakiś czas.").into(),
					);
				}
			}
			Tao::UserEvent(Main::Quit) => {
				window = None;
				app.engine.finish();
				*flow = ControlFlow::Exit;
			}
			// Closing only hides Klips in the tray and gives the memory of the page back.
			Tao::WindowEvent {
				event: WindowEvent::CloseRequested,
				..
			} => {
				app.page_ready.store(false, Ordering::Relaxed);
				window = None;
			}
			_ => {}
		}
	});
}

impl App {
	fn send(&self, message: Main) {
		let _ = self.main.lock().unwrap().send_event(message);
	}

	fn ask(&self, ask: Ask) {
		let _ = self.asks.lock().unwrap().send(ask);
	}

	fn call(&self, function: &str, value: &Value) {
		if self.page_ready.load(Ordering::Relaxed) {
			self.send(Main::Script(call(function, value)));
		}
	}

	fn toast(&self, text: &str, good: bool) {
		self.call("toast", &json!({ "text": text, "good": good }));
	}

	fn note(&self, title: String, text: String) {
		let game = self.engine.game.lock().unwrap().clone();
		let _ = self.notes.lock().unwrap().send(popup::Note {
			title,
			text: if text.is_empty() {
				game.as_ref().map_or("Klips".into(), |g| g.name.clone())
			} else {
				text
			},
			icon: game.map(|g| g.exe),
			settings: self.engine.settings(),
			busy: false,
		});
	}

	/// From the menu. A recording or a clip on its way is never cut short.
	fn look_for_update(&self) {
		let old = format!("Klips {}", env!("CARGO_PKG_VERSION"));
		self.note(
			say("Looking for a new version", "Szukam nowej wersji").into(),
			old.clone(),
		);
		let free = || !self.engine.busy() && self.sending.load(Ordering::SeqCst) == 0;
		let mut shown = None;
		let found = update::look(|new| shown = free().then(|| popup::updating(new)));
		let (title, text) = match found {
			Ok(Some(new)) => {
				if free() {
					let asked = shown.or_else(|| Some(popup::updating(&new)));
					return self.send(Main::Update { asked });
				}
				let wait = say(
					"Klips is still recording or saving. Click again when it is done.",
					"Klips jeszcze nagrywa albo zapisuje. Kliknij znowu, gdy skończy.",
				);
				let ready = say("is ready", "jest gotowy");
				(format!("Klips {new} {ready}"), wait.to_string())
			}
			Ok(None) => (
				say("You have the newest version", "Masz najnowszą wersję").into(),
				old,
			),
			Err(_) => (
				say(
					"Cannot check for updates",
					"Nie da się sprawdzić aktualizacji",
				)
				.into(),
				say(
					"Check the internet and try again.",
					"Sprawdź internet i spróbuj jeszcze raz.",
				)
				.into(),
			),
		};
		self.note(title, text);
	}

	fn noted(&self, result: std::io::Result<()>) {
		if let Err(e) = result {
			self.toast(
				&format!("{} {e}", say("Not saved.", "Nie zapisano.")),
				false,
			);
		}
		self.show_files();
	}

	/// Moves files to the Recycle Bin and says once how it went.
	fn delete(&self, names: &[String]) {
		let settings = self.engine.settings();
		let (gone, left): (Vec<_>, Vec<_>) = names
			.iter()
			.partition(|name| library::path(&settings, name).is_some_and(|f| system::recycle(&f)));
		let links: Vec<_> = gone.iter().filter_map(|n| library::link(n)).collect();
		for name in &gone {
			library::forget(name);
		}
		let number = |list: &[&String]| match names.len() {
			1 => String::new(),
			_ => format!(": {}", list.len()),
		};
		if !gone.is_empty() {
			let text = say("Moved to the Recycle Bin", "Przeniesiono do kosza");
			self.toast(&format!("{text}{}", number(&gone)), true);
		}
		if !left.is_empty() {
			let (text, why) = (
				say("Not deleted", "Nie usunięto"),
				say(
					"Another program may be using this file.",
					"Może inny program używa tego pliku.",
				),
			);
			self.toast(&format!("{text}{}. {why}", number(&left)), false);
		}
		self.show_files();
		for link in links {
			if let Err(e) = link::remove(&link) {
				let text = say("The link still works.", "Link nadal działa.");
				self.toast(&format!("{link}: {text} {e}"), false);
			}
		}
	}

	fn show_files(&self) {
		let settings = self.engine.settings();
		let (free, total) = system::disk_space(&settings.folder);
		let files = library::list(&settings);
		let albums = library::notes().unwrap_or_default().albums;
		self.call(
			"files",
			&json!({ "files": files, "albums": albums, "free": free, "total": total }),
		);
	}

	fn show_settings(&self, taken: &[String]) {
		self.call(
			"settings",
			&json!({
				"settings": self.engine.settings(),
				"taken": taken,
				"monitors": self.engine.monitors,
				"encoders": self.engine.encoders.get(),
				"version": env!("CARGO_PKG_VERSION"),
			}),
		);
	}
}

fn call(function: &str, value: &Value) -> String {
	format!("window.klips?.{function}({value})")
}

/// Does what was asked, one thing at a time, so quick changes of a slider stay in order.
fn answer(app: &Arc<App>, questions: mpsc::Receiver<Ask>) {
	let engine = &app.engine;
	let (mut _keys, mut taken) = start_keys(app);
	for ask in questions {
		let settings = engine.settings();
		let file = |name: &str| library::path(&settings, name);
		match ask {
			Ask::Ready => {
				app.page_ready.store(true, Ordering::Relaxed);
				app.show_settings(&taken);
				app.show_files();
			}
			Ask::Clip { seconds } => {
				engine.save_clip(seconds);
				app.call("clipping", &json!(seconds));
			}
			Ask::Record if engine.is_recording() => engine.stop_recording(),
			Ask::Record => engine.start_recording(),
			Ask::Screenshot => engine.screenshot(),
			Ask::Set { settings: new } => {
				let mut new = new.in_range();
				if new.autostart != settings.autostart && !system::set_autostart(new.autostart) {
					new.autostart = settings.autostart;
					app.toast(
						say(
							"Windows did not accept the startup change.",
							"Windows nie przyjął zmiany autostartu.",
						),
						false,
					);
				}
				system::speak(new.language);
				engine.set(new.clone());
				if let Err(e) = new.save() {
					app.toast(
						&format!(
							"{} {e}",
							say("Settings are not saved.", "Ustawienia nie są zapisane.")
						),
						false,
					);
				}
				let keys = |s: &Settings| {
					(
						s.clips.clone(),
						s.record_key.clone(),
						s.screenshot_key.clone(),
					)
				};
				if keys(&new) != keys(&settings) {
					// The old keys have to go before the new ones can come.
					_keys = None;
					(_keys, taken) = start_keys(app);
				}
				app.show_settings(&taken);
				let look = |s: &Settings| (s.theme, s.language, s.text_size);
				if look(&new) != look(&settings) {
					app.send(Main::Look);
				}
				if new.folder != settings.folder {
					app.ask(Ask::Files);
				}
			}
			Ask::HoldKeys { on: true } => _keys = None,
			Ask::HoldKeys { on: false } => {
				_keys = None;
				(_keys, taken) = start_keys(app);
				app.show_settings(&taken);
			}
			Ask::Devices => {
				let app = app.clone();
				thread::spawn(move || {
					let (mics, apps) = (audio::microphones(), audio::apps_with_sound());
					app.call(
						"devices",
						&json!({ "mics": mics, "apps": apps, "programs": games::open_programs() }),
					);
				});
			}
			Ask::PickFolder => {
				let app = app.clone();
				thread::spawn(move || {
					let start = app.engine.settings().folder;
					if let Some(folder) = rfd::FileDialog::new().set_directory(start).pick_folder()
					{
						let settings = Settings {
							folder,
							..app.engine.settings()
						};
						app.ask(Ask::Set {
							settings: Box::new(settings),
						});
					}
				});
			}
			Ask::PickSound => {
				let app = app.clone();
				thread::spawn(move || {
					const KINDS: [&str; 11] = [
						"mp3", "wav", "ogg", "opus", "m4a", "aac", "flac", "wma", "mp4", "webm",
						"mkv",
					];
					let Some(file) = rfd::FileDialog::new()
						.add_filter(say("Sounds and videos", "Dźwięki i filmy"), &KINDS)
						.pick_file()
					else {
						return;
					};
					if let Err(e) = system::keep_sound(&file, &system::sound_file()) {
						system::log(&format!("sound: {e}"));
						app.toast(
							say(
								"Klips cannot play this file. Try another one.",
								"Klips nie umie odtworzyć tego pliku. Spróbuj z innym.",
							),
							false,
						);
						return;
					}
					let name = file.file_stem().unwrap_or_default().to_string_lossy();
					let settings = Settings {
						sound_name: name.into_owned(),
						..app.engine.settings()
					};
					app.ask(Ask::Set {
						settings: Box::new(settings),
					});
					app.ask(Ask::TrySound);
				});
			}
			Ask::TrySound => system::chime(true, !settings.sound_name.is_empty()),
			Ask::OpenFolder => {
				let _ = std::fs::create_dir_all(&settings.folder);
				system::open(&settings.folder);
			}
			Ask::Reveal { name } => with_file(app, file(&name), system::show_in_folder),
			Ask::Play { name } => with_file(app, file(&name), system::open),
			Ask::Delete { names } => {
				let app = app.clone();
				// Many files take a while, and a clip key must not wait for them.
				thread::spawn(move || app.delete(&names));
			}
			Ask::Copy { name } => with_file(app, file(&name), |f| {
				if system::copy_file(f) {
					app.toast(
						say(
							"Copied. Paste it with Ctrl + V.",
							"Skopiowano. Wklej przez Ctrl + V.",
						),
						true,
					);
				} else {
					app.toast(
						say(
							"Not copied. Try again.",
							"Nie skopiowano. Spróbuj jeszcze raz.",
						),
						false,
					);
				}
			}),
			Ask::Link { name, title, game } => with_file(app, file(&name), |f| {
				let (app, f, settings) = (app.clone(), f.to_path_buf(), settings.clone());
				app.sending.fetch_add(1, Ordering::SeqCst);
				thread::spawn(move || {
					let made: Result<String, String> = library::link(&name).map_or_else(
						|| {
							let link = link::create(&settings, &f, &title, &game)?;
							library::set_link(&name, Some(link.clone()));
							Ok(link)
						},
						Ok,
					);
					app.sending.fetch_sub(1, Ordering::SeqCst);
					match made {
						Ok(link) => {
							let copied = system::copy_text(&link);
							let text = if copied {
								say("Link copied", "Link skopiowany")
							} else {
								&link
							};
							app.toast(text, true);
							app.show_files();
						}
						Err(e) => {
							app.toast(&format!("{} {e}", say("No link.", "Nie ma linku.")), false)
						}
					}
				});
			}),
			Ask::Unlink { name } => {
				let app = app.clone();
				thread::spawn(move || {
					let Some(link) = library::link(&name) else {
						return;
					};
					match link::remove(&link) {
						Ok(()) => {
							library::set_link(&name, None);
							app.toast(say("The link is gone", "Link usunięty"), true);
							app.show_files();
						}
						Err(e) => app.toast(
							&format!("{} {e}", say("The link still works.", "Link nadal działa.")),
							false,
						),
					}
				});
			}
			Ask::NotAGame => {
				let game = engine.game.lock().unwrap().take();
				if let Some(game) = game {
					let exe = games::file_name(&game.exe);
					let mut new = settings.clone();
					new.more_games.retain(|g| !g.eq_ignore_ascii_case(&exe));
					new.not_games.push(exe);
					app.ask(Ask::Set {
						settings: Box::new(new),
					});
				}
			}
			Ask::TryNote => app.note(
				say("Clip saved", "Klip zapisany").into(),
				say(
					"This is where notes appear",
					"Tutaj pojawiają się powiadomienia",
				)
				.into(),
			),
			Ask::Note { title, text } => {
				// The window has its own notes.
				if settings.popup && !system::in_front() {
					app.note(title, text);
				}
			}
			Ask::Rename { name, to } => {
				let result = library::rename(&settings, &name, &to);
				app.show_files();
				match result {
					Ok(new) => app.call("renamed", &json!({ "from": name, "to": new })),
					Err(e) => {
						app.toast(&e, false);
						app.call("renamed", &json!({ "from": name, "to": name }));
					}
				}
				app.ask(Ask::Files);
			}
			Ask::Edit { name, edit } => {
				if edit.is_sane() {
					with_file(app, file(&name), |f| engine.edit(f.to_path_buf(), edit));
				}
			}
			Ask::Albums { albums } => app.noted(library::change_notes(|n| n.albums = albums)),
			Ask::Game { name, game } => app.noted(library::set_game(&name, &game)),
			Ask::Sounds { name } => {
				let (app, settings) = (app.clone(), settings.clone());
				thread::spawn(move || match library::split_sounds(&settings, &name) {
					Ok(()) => app.call("sounds", &json!({ "name": name })),
					Err(e) => app.toast(
						&format!(
							"{} {e}",
							say(
								"The sound cannot be split.",
								"Nie da się rozdzielić dźwięku."
							)
						),
						false,
					),
				});
			}
			Ask::Labels { name, labels } => app.noted(library::set_labels(&name, labels)),
			Ask::Files => {
				library::enforce_limit(&settings);
				app.show_files();
				let app = app.clone();
				thread::spawn(move || {
					// One at a time; a second round finds nothing left to do.
					static BUSY: Mutex<()> = Mutex::new(());
					let _busy = BUSY.lock();
					library::make_strips(&app.engine.settings(), || app.show_files());
				});
			}
		}
	}
}

fn with_file(app: &App, file: Option<std::path::PathBuf>, action: impl FnOnce(&Path)) {
	match file {
		Some(file) => action(&file),
		None => {
			app.toast(say("This file is gone.", "Tego pliku już nie ma."), false);
			app.show_files();
		}
	}
}

fn start_keys(app: &Arc<App>) -> (Option<Hotkeys>, Vec<String>) {
	let settings = app.engine.settings();
	let mut keys = Vec::new();
	let mut actions: Vec<Box<dyn Fn() -> Ask + Send>> = Vec::new();
	for clip in settings.clips {
		if let Some(key) = clip.key {
			keys.push(key);
			actions.push(Box::new(move || Ask::Clip {
				seconds: clip.seconds,
			}));
		}
	}
	if let Some(key) = settings.record_key {
		keys.push(key);
		actions.push(Box::new(|| Ask::Record));
	}
	if let Some(key) = settings.screenshot_key {
		keys.push(key);
		actions.push(Box::new(|| Ask::Screenshot));
	}
	let app = app.clone();
	let (hotkeys, taken) = Hotkeys::start(keys, move |i| app.ask(actions[i]()));
	(Some(hotkeys), taken)
}

/// Keeps the tray and the open window up to date.
fn clip_hint(settings: &Settings) -> String {
	let Some((key, seconds)) =
		(settings.clips.iter()).find_map(|c| Some((c.key.as_ref()?, c.seconds)))
	else {
		return say(
			"Set a clip key in Settings",
			"Ustaw klawisz klipu w ustawieniach",
		)
		.into();
	};
	let saves = say("saves the last", "zapisuje ostatnie");
	format!("{} {saves} {seconds} s", key.label)
}

fn tick(app: &App) {
	let mut encoders_shown = false;
	let mut watch = games::Watch::default();
	let mut greeted = 0;
	let mut round = 0u64;
	loop {
		round += 1;
		thread::sleep(Duration::from_millis(200));
		if round.is_multiple_of(5) {
			let settings = app.engine.settings();
			let mut now_on = app.engine.game.lock().unwrap();
			let game = watch.look(&settings, now_on.as_ref());
			now_on.clone_from(&game);
			drop(now_on);
			if let Some(game) = game.filter(|g| g.pid != greeted) {
				greeted = game.pid;
				system::log(&format!("game: {game:?}"));
				if settings.popup && settings.clipping {
					app.ask(Ask::Note {
						title: format!(
							"{} {}",
							say("Klips is recording", "Klips nagrywa"),
							game.name
						),
						text: clip_hint(&settings),
					});
				}
			}
		}
		// Right after Windows starts there may be no internet for `at_start`. Then five minutes
		// without a game are a good moment too, even when the screen is captured all the time.
		let early = round < 1500 && app.engine.game.lock().unwrap().is_none();
		if round.is_multiple_of(50)
			&& update::ready()
			&& (!app.engine.is_live() || early)
			&& !app.engine.busy()
			&& app.sending.load(Ordering::SeqCst) == 0
		{
			app.send(Main::Update { asked: None });
		}
		app.send(Main::Refresh);
		if app.page_ready.load(Ordering::Relaxed) {
			app.call("state", &json!(app.engine.state()));
			if !encoders_shown && let Some(found) = app.engine.encoders.get() {
				encoders_shown = true;
				app.call("encoders", &json!(found));
			}
		}
	}
}

/// None when Klips already runs; that one opens its window instead.
fn only_one() -> Option<isize> {
	let test = std::env::var_os("KLIPS_DATA").is_some();
	let name = system::wide(if test { "KlipsShowTest" } else { "KlipsShow" });
	unsafe {
		let event = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
		if GetLastError() == ERROR_ALREADY_EXISTS {
			SetEvent(event);
			return None;
		}
		Some(event as isize)
	}
}

/// The icons are inside klips.exe, see build.rs: 1 in color, 2 in grey for when nothing is captured.
fn tray_icon(live: bool) -> Icon {
	Icon::from_resource(if live { 1 } else { 2 }, None).unwrap()
}
