//! The clips on disk: list, film strips, rename, delete and the storage limit.

use crate::link::LINK_LIFE;
use crate::settings::Settings;
use crate::system::{self, ffmpeg, log, say};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// One picture in a film strip stands for this many seconds.
const SECONDS_PER_FRAME: f64 = 15.0;
const MOST_FRAMES: f64 = 6.0;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Details {
	pub duration: f64,
	pub width: u32,
	pub height: u32,
	codec: String,
	frames: u32,
	/// Sound tracks. Not optional: notes from before it are made again.
	sounds: usize,
}

/// What the files themselves cannot tell: albums, and the game of a renamed file.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
	pub albums: Vec<Album>,
	files: BTreeMap<String, About>,
}

#[derive(Serialize, Deserialize)]
pub struct Album {
	name: String,
	files: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct About {
	game: String,
	recording: bool,
	/// Where a copy of it can be watched.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	link: Option<String>,
	/// Milliseconds since 1970.
	#[serde(default)]
	link_until: u64,
	#[serde(flatten)]
	labels: Labels,
}

/// What the user wrote about a clip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Labels {
	#[serde(skip_serializing_if = "Vec::is_empty")]
	people: Vec<String>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	tags: Vec<String>,
	/// Bookmarks, in seconds from the start.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	marks: Vec<f64>,
}

impl Labels {
	fn tidy(mut self) -> Self {
		for list in [&mut self.people, &mut self.tags] {
			let mut seen = Vec::new();
			list.retain_mut(|word| {
				*word = word
					.trim()
					.trim_start_matches('#')
					.chars()
					.take(60)
					.collect();
				let lower = word.to_lowercase();
				let new = !word.is_empty() && !seen.contains(&lower);
				seen.push(lower);
				new
			});
		}
		self.marks.retain(|m| m.is_finite() && *m >= 0.0);
		self.marks.sort_by(f64::total_cmp);
		self.marks.dedup();
		self
	}
}

impl Notes {
	fn about(&self, name: &str) -> About {
		let mut about = self.files.get(name).cloned().unwrap_or_else(|| About {
			game: game_in(name).unwrap_or_default().to_string(),
			recording: kind(name) == Some("recording"),
			link: None,
			link_until: 0,
			labels: Labels::default(),
		});
		if about.link_until < now() {
			about.link = None;
		}
		about
	}

	fn in_album(&self, name: &str) -> bool {
		self.albums
			.iter()
			.any(|a| a.files.iter().any(|f| f == name))
	}
}

fn notes_file() -> PathBuf {
	system::data_folder().join("library.json")
}

pub fn notes() -> io::Result<Notes> {
	match fs::read(notes_file()) {
		Ok(text) => Ok(serde_json::from_slice(&text)?),
		Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Notes::default()),
		Err(e) => Err(e),
	}
}

/// A damaged file is left alone instead of being written over with an empty one.
pub fn change_notes(change: impl FnOnce(&mut Notes)) -> io::Result<()> {
	static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
	let _turn = ONE_AT_A_TIME.lock();
	let mut notes = notes()?;
	change(&mut notes);
	let temporary = notes_file().with_extension("tmp");
	fs::write(&temporary, serde_json::to_string_pretty(&notes)?)?;
	fs::rename(temporary, notes_file())
}

fn log_problem(result: io::Result<()>) {
	if let Err(e) = result {
		log(&format!("library.json: {e}"));
	}
}

/// An edited copy belongs to the same game as the original. Its bookmarks would point at other moments.
pub fn edited(from: &str, new: &str) {
	log_problem(change_notes(|notes| {
		let mut about = About {
			recording: false,
			link: None,
			..notes.about(from)
		};
		about.labels.marks.clear();
		notes.files.insert(new.into(), about);
	}));
}

pub fn set_game(name: &str, game: &str) -> io::Result<()> {
	change_notes(|notes| {
		let about = About {
			game: game.trim().into(),
			..notes.about(name)
		};
		notes.files.insert(name.into(), about);
	})
}

pub fn set_labels(name: &str, labels: Labels) -> io::Result<()> {
	change_notes(|notes| {
		let about = About {
			labels: labels.tidy(),
			..notes.about(name)
		};
		notes.files.insert(name.into(), about);
	})
}

pub fn link(name: &str) -> Option<String> {
	notes().ok()?.about(name).link
}

fn now() -> u64 {
	let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
	since.map_or(0, |t| t.as_millis() as u64)
}

pub fn set_link(name: &str, link: Option<String>) {
	log_problem(change_notes(|notes| {
		let about = About {
			link,
			link_until: now() + LINK_LIFE,
			..notes.about(name)
		};
		notes.files.insert(name.into(), about);
	}));
}

pub fn forget(name: &str) {
	log_problem(change_notes(|notes| {
		notes.files.remove(name);
		for album in &mut notes.albums {
			album.files.retain(|f| f != name);
		}
	}));
}

#[derive(Serialize)]
pub struct Item {
	name: String,
	kind: &'static str,
	/// Empty when nobody knows.
	game: String,
	link: Option<String>,
	link_until: u64,
	people: Vec<String>,
	tags: Vec<String>,
	marks: Vec<f64>,
	#[serde(skip)]
	in_album: bool,
	size: u64,
	/// Milliseconds since 1970.
	modified: u64,
	#[serde(flatten)]
	details: Option<Details>,
}

/// The file in the clip folder, unless the name tries to lead somewhere else.
pub fn path(settings: &Settings, name: &str) -> Option<PathBuf> {
	let inside = !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "..";
	let file = settings.folder.join(name);
	(inside && kind(name).is_some() && file.is_file()).then_some(file)
}

fn kind(name: &str) -> Option<&'static str> {
	let lower = name.to_lowercase();
	if lower.ends_with(".png") {
		Some("screenshot")
	} else if !lower.ends_with(".mp4") {
		None
	} else if lower.contains(" recording ") {
		Some("recording")
	} else {
		Some("clip")
	}
}

/// What to tell the user about a new file.
pub fn saved_text(name: &str) -> &'static str {
	match kind(name) {
		_ if name.contains(" edited") => say("Copy saved", "Kopia zapisana"),
		Some("recording") => say("Recording saved", "Nagranie zapisane"),
		Some("screenshot") => say("Screenshot saved", "Zrzut zapisany"),
		_ => say("Clip saved", "Klip zapisany"),
	}
}

/// Newest first.
pub fn list(settings: &Settings) -> Vec<Item> {
	let Ok(files) = fs::read_dir(&settings.folder) else {
		return Vec::new();
	};
	let notes = notes().unwrap_or_default();
	let mut items: Vec<Item> = files
		.flatten()
		.filter_map(|file| {
			let name = file.file_name().into_string().ok()?;
			let meta = file.metadata().ok().filter(|m| m.is_file())?;
			let modified = modified(&meta);
			let details = fs::read(cache(&name, modified, "json")).ok();
			let about = notes.about(&name);
			Some(Item {
				kind: match kind(&name)? {
					"screenshot" => "screenshot",
					_ if about.recording => "recording",
					_ => "clip",
				},
				// A file that others can watch stays, just like one in an album.
				in_album: notes.in_album(&name) || about.link.is_some(),
				game: about.game,
				link: about.link,
				link_until: about.link_until,
				people: about.labels.people,
				tags: about.labels.tags,
				marks: about.labels.marks,
				size: meta.len(),
				details: details.and_then(|d| serde_json::from_slice(&d).ok()),
				modified,
				name,
			})
		})
		.collect();
	items.sort_by_key(|i| std::cmp::Reverse(i.modified));
	items
}

fn modified(meta: &fs::Metadata) -> u64 {
	let since = meta.modified().ok();
	let since = since.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
	since.unwrap_or_default().as_millis() as u64
}

fn cache(name: &str, modified: u64, extension: &str) -> PathBuf {
	let folder = system::data_folder().join("strips");
	folder.join(format!("{modified} {name}.{extension}"))
}

/// The film strip of a clip, once it is made.
pub fn strip(settings: &Settings, name: &str) -> Option<PathBuf> {
	let meta = path(settings, name)?.metadata().ok()?;
	Some(cache(name, modified(&meta), "jpg")).filter(|f| f.is_file())
}

/// One sound track of a clip as its own file, once `split_sounds` made it.
pub fn sound(settings: &Settings, name: &str, track: usize) -> Option<PathBuf> {
	let meta = path(settings, name)?.metadata().ok()?;
	let file = format!("{track} {} {name}", modified(&meta));
	Some(system::data_folder().join("sounds").join(file))
}

/// The player can only play the first track, so the others become files of their own. Only the last clip keeps them.
pub fn split_sounds(settings: &Settings, name: &str) -> io::Result<()> {
	static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
	let _turn = ONE_AT_A_TIME.lock();
	let gone = || io::Error::from(io::ErrorKind::NotFound);
	let file = path(settings, name).ok_or_else(gone)?;
	let many = streams(&file).iter().filter(|s| *s == "audio").count();
	let wanted: Vec<PathBuf> = (1..many).filter_map(|t| sound(settings, name, t)).collect();
	let folder = system::data_folder().join("sounds");
	fs::create_dir_all(&folder)?;
	for old in fs::read_dir(&folder)?.flatten() {
		if !wanted.contains(&old.path()) {
			let _ = fs::remove_file(old.path());
		}
	}
	if wanted.is_empty() || wanted.iter().all(|f| f.is_file()) {
		return Ok(());
	}
	let mut command = ffmpeg();
	command.arg("-y").arg("-i").arg(&file);
	for (i, sound) in wanted.iter().enumerate() {
		command.args(["-map", &format!("0:a:{}", i + 1), "-c", "copy"]);
		command.arg(sound);
	}
	if command.status()?.success() {
		return Ok(());
	}
	// Half a file would look finished the next time.
	for sound in wanted {
		let _ = fs::remove_file(sound);
	}
	Err(io::Error::other("ffmpeg failed"))
}

/// Makes what is missing, newest first. Calls `made` after each one.
pub fn make_strips(settings: &Settings, made: impl Fn()) {
	let folder = system::data_folder().join("strips");
	let _ = fs::create_dir_all(&folder);
	let items = list(settings);
	// Strips of clips that are gone go too.
	for strip in fs::read_dir(folder).into_iter().flatten().flatten() {
		let used = |i: &Item| {
			let mut own = ["json", "jpg"]
				.map(|part| cache(&i.name, i.modified, part))
				.into_iter();
			own.any(|file| file == strip.path())
		};
		if !items.iter().any(used) {
			let _ = fs::remove_file(strip.path());
		}
	}
	for item in items {
		// A file that is still being written gets its strip when it is done.
		let age = Duration::from_millis(item.modified);
		let fresh = SystemTime::UNIX_EPOCH + age + Duration::from_secs(2) > SystemTime::now();
		if item.details.is_some() || (item.kind == "recording" && fresh) {
			continue;
		}
		let file = settings.folder.join(&item.name);
		let details = make_strip(&file, item.kind, &cache(&item.name, item.modified, "jpg"));
		let details = details.unwrap_or_else(|e| {
			log(&format!("no film strip for {}: {e}", item.name));
			Details::default()
		});
		if let Ok(text) = serde_json::to_vec(&details) {
			let _ = fs::write(cache(&item.name, item.modified, "json"), text);
			made();
		}
	}
}

fn make_strip(file: &Path, kind: &str, strip: &Path) -> io::Result<Details> {
	let mut details = probe(file)?;
	details.frames = if kind == "screenshot" {
		1
	} else {
		(details.duration / SECONDS_PER_FRAME)
			.round()
			.clamp(1.0, MOST_FRAMES) as u32
	};
	let mut command = ffmpeg();
	command.arg("-y");
	let mut graph = String::new();
	for i in 0..details.frames {
		if kind != "screenshot" {
			let at = details.duration * (i as f64 + 0.5) / details.frames as f64;
			command.args(["-ss", &at.to_string()]);
		}
		command.arg("-i").arg(file);
		graph += &format!(
			"[{i}:v]scale=320:180:force_original_aspect_ratio=increase,crop=320:180,setsar=1[p{i}];"
		);
	}
	for i in 0..details.frames {
		graph += &format!("[p{i}]");
	}
	graph += &match details.frames {
		1 => "null[all]".to_string(),
		n => format!("hstack=inputs={n}[all]"),
	};
	let status = command
		.args(["-filter_complex", &graph, "-map", "[all]"])
		.args(["-frames:v", "1", "-update", "1", "-q:v", "4"])
		.arg(strip)
		.status()?;
	if status.success() {
		Ok(details)
	} else {
		Err(io::Error::other("ffmpeg failed"))
	}
}

/// What ffmpeg says about a file. Only it comes with Klips: ffprobe would be another 230 MB.
fn describe(file: &Path) -> io::Result<String> {
	let output = system::command("ffmpeg")
		.args(["-hide_banner", "-i"])
		.arg(file)
		.stderr(Stdio::piped())
		.output()?;
	Ok(String::from_utf8_lossy(&output.stderr).into_owned())
}

pub fn probe(file: &Path) -> io::Result<Details> {
	Ok(details(&describe(file)?))
}

/// The codec of the video and "audio" for every sound track.
pub fn streams(file: &Path) -> Vec<String> {
	tracks(&describe(file).unwrap_or_default())
}

/// "Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p, 1280x720 [SAR 1:1 DAR 16:9], 60 fps"
fn tracks(text: &str) -> Vec<String> {
	text.lines()
		.filter(|line| line.trim_start().starts_with("Stream #"))
		.filter_map(|line| match line.split_once(": Video: ") {
			Some((_, video)) => video.split([' ', ',']).next().map(String::from),
			None => line.contains(": Audio: ").then(|| "audio".into()),
		})
		.collect()
}

fn details(text: &str) -> Details {
	let duration = text.lines().find_map(|line| {
		let time = line.trim_start().strip_prefix("Duration: ")?;
		time.split(',')
			.next()?
			.split(':')
			.try_fold(0.0, |all, part| {
				part.parse::<f64>().ok().map(|part| all * 60.0 + part)
			})
	});
	let size = text
		.lines()
		.filter(|line| line.trim_start().starts_with("Stream #"))
		.find_map(|line| {
			let (_, video) = line.split_once(": Video: ")?;
			video.split([' ', ',']).find_map(|word| {
				let (width, height) = word.split_once('x')?;
				Some((width.parse().ok()?, height.parse().ok()?))
			})
		});
	let (width, height) = size.unwrap_or((0, 0));
	Details {
		duration: duration.unwrap_or(0.0),
		width,
		height,
		codec: tracks(text)
			.into_iter()
			.find(|t| t != "audio")
			.unwrap_or_default(),
		frames: 0,
		sounds: tracks(text).iter().filter(|t| *t == "audio").count(),
	}
}

/// Gives a file a new name and keeps its ending. Returns the name it got.
pub fn rename(settings: &Settings, name: &str, to: &str) -> Result<String, String> {
	let from = path(settings, name).ok_or(say("This file is gone.", "Tego pliku już nie ma."))?;
	let to = to.trim().trim_end_matches('.');
	if to.is_empty() || to.contains(|c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c)) {
		return Err(say(
			r#"A name cannot be empty or contain < > : " / \ | ? *"#,
			r#"Nazwa nie może być pusta ani mieć w sobie < > : " / \ | ? *"#,
		)
		.into());
	}
	let ending = from.extension().unwrap_or_default().to_string_lossy();
	let new = format!("{to}.{ending}");
	let target = from.with_file_name(&new);
	if new == name {
		return Ok(new);
	}
	if target.exists() && !new.eq_ignore_ascii_case(name) {
		return Err(say(
			"Another file already has this name.",
			"Inny plik ma już taką nazwę.",
		)
		.into());
	}
	fs::rename(&from, &target)
		.map_err(|e| format!("{} {e}", say("Not renamed.", "Nie zmieniono nazwy.")))?;
	if let Ok(meta) = target.metadata() {
		for part in ["json", "jpg"] {
			let at = modified(&meta);
			let _ = fs::rename(cache(name, at, part), cache(&new, at, part));
		}
	}
	log_problem(change_notes(|notes| {
		let about = notes.about(name);
		notes.files.remove(name);
		notes.files.insert(new.clone(), about);
		for file in notes.albums.iter_mut().flat_map(|a| &mut a.files) {
			if file == name {
				file.clone_from(&new);
			}
		}
	}));
	Ok(new)
}

/// Moves the oldest files to the Recycle Bin until the rest fits. Renamed files and those in an album stay.
pub fn enforce_limit(settings: &Settings) {
	if settings.limit_gb == 0 {
		return;
	}
	let items = list(settings);
	for name in over_limit(
		&items,
		settings.limit_gb as u64 * 1_000_000_000,
		settings.limit_recordings_only,
	) {
		let moved = system::recycle(&settings.folder.join(name));
		log(&format!(
			"over the storage limit: {name}, moved to the bin: {moved}"
		));
	}
}

fn over_limit(newest_first: &[Item], limit: u64, recordings_only: bool) -> Vec<&str> {
	let mut total: u64 = newest_first.iter().map(|i| i.size).sum();
	let mut out = Vec::new();
	// The newest file always stays, it was made a moment ago.
	for item in newest_first.iter().skip(1).rev() {
		if total <= limit {
			break;
		}
		let mine = game_in(&item.name).is_some() && !item.in_album;
		if mine && (!recordings_only || item.kind == "recording") {
			total -= item.size;
			out.push(item.name.as_str());
		}
	}
	out
}

/// "Minecraft" from "Minecraft 2026-12-29 21-05-33.120.mp4", when Klips made the name.
fn game_in(name: &str) -> Option<&str> {
	const TIME: &str = " 0000-00-00 00-00-00.000";
	let stem = &name[..name.rfind('.').unwrap_or(0)];
	let time: Vec<char> = stem.chars().rev().take(TIME.len()).collect();
	let made_here = time.len() == TIME.len()
		&& time.iter().rev().zip(TIME.chars()).all(|(c, t)| match t {
			'0' => c.is_ascii_digit(),
			_ => *c == t,
		});
	let front = made_here.then(|| &stem[..stem.len() - TIME.len()])?;
	Some(front.strip_suffix(" recording").unwrap_or(front))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_what_ffmpeg_says() {
		let text = "Input #0, mov, from 'C:\\Stream #0 Video: x.mp4':
  Duration: 01:02:15.50, start: 0.000000, bitrate: 3454 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, progressive), 1280x720 [SAR 1:1 DAR 16:9], 60 fps
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo
  Stream #0:2[0x3](und): Audio: aac (LC), 48000 Hz, mono";
		let d = details(text);
		assert_eq!((d.duration, d.width, d.height), (3735.5, 1280, 720));
		assert_eq!(tracks(text), ["h264", "audio", "audio"]);
		let picture =
			"  Duration: N/A, bitrate: N/A\n  Stream #0:0: Video: png, rgba(pc), 1920x1080, 25 fps";
		assert_eq!(
			(details(picture).duration, details(picture).width),
			(0.0, 1920)
		);
	}

	fn item(name: &str, size: u64) -> Item {
		Item {
			name: name.into(),
			kind: kind(name).unwrap(),
			game: String::new(),
			link: None,
			link_until: 0,
			people: Vec::new(),
			tags: Vec::new(),
			marks: Vec::new(),
			in_album: false,
			size,
			modified: 0,
			details: None,
		}
	}

	#[test]
	fn labels_are_tidy_and_old_notes_still_load() {
		let old = r#"{"albums":[{"name":"Best","files":["a.mp4"]}],"files":{"a.mp4":{"game":"Roblox","recording":false}}}"#;
		let mut notes: Notes = serde_json::from_str(old).unwrap();
		assert_eq!(notes.about("a.mp4").labels, Labels::default());
		assert!(notes.in_album("a.mp4"));

		let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
		let labels = Labels {
			people: words(&[" Ola ", "ola", ""]),
			tags: words(&["#pvp", "PvP", "#"]),
			marks: vec![7.5, f64::NAN, 2.0, 7.5, -1.0],
		};
		notes.files.get_mut("a.mp4").unwrap().labels = labels.tidy();
		let again: Notes = serde_json::from_str(&serde_json::to_string(&notes).unwrap()).unwrap();
		let labels = again.about("a.mp4").labels;
		assert_eq!(
			(labels.people, labels.tags),
			(words(&["Ola"]), words(&["pvp"]))
		);
		assert_eq!(labels.marks, [2.0, 7.5]);
	}

	#[test]
	fn old_links_are_forgotten() {
		let mut notes = Notes::default();
		for (name, link_until) in [("a.mp4", now() + 60_000), ("b.mp4", now() - 1)] {
			let link = Some("https://x/y".into());
			let about = About {
				link,
				link_until,
				..notes.about(name)
			};
			notes.files.insert(name.into(), about);
		}
		assert!(notes.about("a.mp4").link.is_some());
		assert!(notes.about("b.mp4").link.is_none());
	}

	#[test]
	fn the_limit_only_takes_what_klips_named() {
		let mut items = [
			item("Roblox recording 2026-12-29 21-05-37.120.mp4", 50),
			item("Roblox 2026-12-29 21-05-36.120.mp4", 50),
			item("holiday recording from my phone.mp4", 50),
			item("Roblox recording 2026-12-29 21-05-34.120.mp4", 50),
			item("Żółw 2026-12-29 21-05-33.120.mp4", 50),
		];
		assert!(over_limit(&items, 250, false).is_empty());
		assert_eq!(over_limit(&items, 210, false), [&items[4].name]);
		assert_eq!(over_limit(&items, 210, true), [&items[3].name]);
		assert_eq!(over_limit(&items, 0, false).len(), 3);
		items[4].in_album = true;
		assert_eq!(over_limit(&items, 210, false), [&items[3].name]);
	}

	#[test]
	fn finds_the_game() {
		assert_eq!(
			game_in("Żółw 2 recording 2026-12-29 21-05-33.120.mp4"),
			Some("Żółw 2")
		);
		assert_eq!(game_in("Boss fight.mp4"), None);
		assert_eq!(game_in("2026-12-29 21-05-33.120.mp4"), None);
	}

	#[test]
	fn names_stay_in_the_folder() {
		let s = Settings::default();
		for bad in ["..", "../a.mp4", r"..\a.mp4", r"C:\a.mp4", "", "a.exe"] {
			assert!(path(&s, bad).is_none());
		}
	}
}
