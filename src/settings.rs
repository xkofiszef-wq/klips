//! Everything the user can change, kept in settings.json.

use crate::system;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// A key with its modifiers, in the numbers RegisterHotKey takes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
	pub mods: u32,
	pub vk: u32,
	pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipKey {
	pub key: Option<Key>,
	pub seconds: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppSound {
	pub exe: String,
	pub volume: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
	H264,
	Hevc,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encoder {
	Gpu,
	Cpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PcSound {
	All,
	Apps,
	Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
	Gold,
	Bottle,
	Petrol,
	Pool,
	Medal,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
	En,
	Pl,
}

/// What clips show.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capture {
	/// The window of the game, nothing while no game runs.
	Game,
	Screen,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
	TopLeft,
	TopRight,
	BottomLeft,
	BottomRight,
}

impl Theme {
	/// --deck-ink in style.css.
	pub fn deck_ink(self) -> (u8, u8, u8) {
		match self {
			Self::Gold => (0xf6, 0xe7, 0xbd),
			Self::Bottle => (0xef, 0xe6, 0xd3),
			Self::Petrol => (0xf1, 0xfa, 0xfd),
			Self::Pool => (0xe8, 0xf8, 0xff),
			Self::Medal => (0xf4, 0xf5, 0xf7),
		}
	}

	/// --accent in style.css.
	pub fn accent(self) -> (u8, u8, u8) {
		match self {
			Self::Gold => (0xff, 0xc5, 0x2e),
			Self::Bottle => (0xff, 0x52, 0x32),
			Self::Petrol => (0xc9, 0xf5, 0x2c),
			Self::Pool => (0xff, 0x7f, 0xc0),
			Self::Medal => (0xff, 0xb7, 0x00),
		}
	}

	/// The same color as --deck in style.css, for the title bar.
	pub fn deck(self) -> (u8, u8, u8) {
		match self {
			Self::Gold => (0x26, 0x15, 0x0c),
			Self::Bottle => (0x08, 0x24, 0x1a),
			Self::Petrol => (0x04, 0x28, 0x33),
			Self::Pool => (0x17, 0x12, 0x3d),
			Self::Medal => (0x0c, 0x0d, 0x10),
		}
	}
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
	pub clipping: bool,
	pub clips: Vec<ClipKey>,
	pub record_key: Option<Key>,
	pub screenshot_key: Option<Key>,
	/// Picture height, 0 for the size of the monitor.
	pub height: u32,
	pub fps: u32,
	/// Megabits per second.
	pub bitrate: u32,
	pub codec: Codec,
	pub encoder: Encoder,
	pub monitor: u32,
	pub cursor: bool,
	pub pc_sound: PcSound,
	pub pc_volume: u32,
	pub apps: Vec<AppSound>,
	pub mic: bool,
	/// Device id, empty for the Windows default.
	pub mic_device: String,
	pub mic_volume: u32,
	pub mic_denoise: bool,
	pub mic_mono: bool,
	pub talk_key: Option<Key>,
	pub separate_tracks: bool,
	pub folder: PathBuf,
	/// 0 for no limit.
	pub limit_gb: u32,
	pub limit_recordings_only: bool,
	pub autostart: bool,
	pub save_sound: bool,
	pub theme: Theme,
	pub language: Language,
	pub capture: Capture,
	/// File names of programs the user counts as games.
	pub more_games: Vec<String>,
	/// File names of programs that look like games but are not.
	pub not_games: Vec<String>,
	/// Where links to clips are made, see `server/`. Empty means no links.
	pub link_server: String,
	pub link_key: String,
	/// The name people see next to a shared clip. Empty means none.
	pub link_name: String,
	/// Notes over the game.
	pub popup: bool,
	pub popup_corner: Corner,
	pub popup_seconds: u32,
	/// Percent.
	pub text_size: u32,
	/// Less motion.
	pub calm: bool,
	pub contrast: bool,
	/// The bar shows names next to its icons.
	pub names: bool,
}

impl Default for Settings {
	fn default() -> Self {
		let key = |vk, label: &str| {
			Some(Key {
				mods: 0,
				vk,
				label: label.into(),
			})
		};
		Self {
			clipping: true,
			clips: vec![ClipKey {
				key: key(0x77, "F8"),
				seconds: 30,
			}],
			record_key: key(0x78, "F9"),
			screenshot_key: None,
			height: 0,
			fps: 60,
			bitrate: 20,
			codec: Codec::H264,
			encoder: Encoder::Gpu,
			monitor: 0,
			cursor: true,
			pc_sound: PcSound::All,
			pc_volume: 100,
			apps: Vec::new(),
			mic: false,
			mic_device: String::new(),
			mic_volume: 100,
			mic_denoise: false,
			mic_mono: true,
			talk_key: None,
			separate_tracks: false,
			folder: system::videos_folder().join("Klips"),
			limit_gb: 0,
			limit_recordings_only: true,
			autostart: false,
			save_sound: true,
			theme: Theme::Gold,
			language: Language::En,
			capture: Capture::Game,
			more_games: Vec::new(),
			not_games: Vec::new(),
			link_server: String::new(),
			link_key: String::new(),
			link_name: String::new(),
			popup: true,
			popup_corner: Corner::TopRight,
			popup_seconds: 4,
			text_size: 100,
			calm: false,
			contrast: false,
			names: false,
		}
	}
}

impl Settings {
	pub fn load() -> Self {
		let text = match fs::read_to_string(file()) {
			Ok(text) => text,
			Err(_) => return Self::default(),
		};
		match serde_json::from_str::<Self>(&text) {
			Ok(settings) => settings.in_range(),
			Err(e) => {
				// Keep the broken file for a look instead of writing over it.
				let _ = fs::rename(file(), file().with_extension("broken.json"));
				system::log(&format!("settings.json is damaged, using defaults: {e}"));
				Self::default()
			}
		}
	}

	pub fn save(&self) -> std::io::Result<()> {
		let temporary = file().with_extension("tmp");
		fs::write(&temporary, serde_json::to_string_pretty(self)?)?;
		fs::rename(temporary, file())
	}

	/// Numbers that end up in ffmpeg's command line, kept to what it can take.
	pub fn in_range(mut self) -> Self {
		for clip in &mut self.clips {
			clip.seconds = clip.seconds.clamp(5, 300);
		}
		if self.height != 0 {
			self.height = self.height.clamp(240, 4320);
		}
		self.fps = self.fps.clamp(10, 240);
		self.bitrate = self.bitrate.clamp(1, 100);
		self.popup_seconds = self.popup_seconds.clamp(2, 15);
		self.text_size = self.text_size.clamp(80, 150);
		// Clips and the key only travel encrypted, unless the server is this computer.
		let server = self.link_server.trim().trim_end_matches('/');
		let fine = ["https://", "http://127.0.0.1:"]
			.iter()
			.any(|s| server.starts_with(s));
		self.link_server = if fine { server.into() } else { String::new() };
		self.link_server.retain(|c| c.is_ascii_graphic());
		self.link_key.retain(|c| c.is_ascii_graphic());
		self.link_name = self.link_name.trim().chars().take(32).collect();
		self
	}

	/// How many seconds the longest clip needs.
	pub fn longest(&self) -> u32 {
		self.clips.iter().map(|c| c.seconds).max().unwrap_or(30)
	}
}

fn file() -> PathBuf {
	system::data_folder().join("settings.json")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn old_or_odd_files_still_load() {
		let s: Settings = serde_json::from_str(r#"{"fps":9999,"codec":"hevc"}"#).unwrap();
		let s = s.in_range();
		assert_eq!((s.fps, s.codec, s.longest()), (240, Codec::Hevc, 30));
	}
}
