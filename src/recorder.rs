//! Runs ffmpeg, keeps the last minutes of its output in temporary files and turns them into files.

use crate::audio;
use crate::edit::Edit;
use crate::games::{Game, is_open};
use crate::library;
use crate::settings::{Capture, Codec, Encoder, Settings};
use crate::system::{self, ffmpeg, foreground_app, log, now, say};
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, sleep};
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Storage::FileSystem::{
	FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE,
};

/// Seconds the video is stamped too early; saving a clip takes it back.
/// Sound always arrives a bit late, and ffmpeg skips frames while it waits for sound to catch up.
const HEAD_START: f64 = 0.3;

const PACKET: usize = 188;
const VIDEO_PID: u16 = 0x100;
const SOUND_PID: u16 = 0x101;
/// The stream's own index: program list, program and service names.
const TABLE_PIDS: [u16; 3] = [0, 0x11, 0x1000];

/// About a second of the stream.
enum Bytes {
	Memory(Vec<u8>),
	/// Two minutes weigh 300 MB, so they wait outside the memory of Klips.
	/// Windows deletes the file when it is closed, also when Klips crashes.
	Disk(File, usize),
}
type Piece = Arc<Bytes>;

impl Bytes {
	/// Stays in memory when the disk is full.
	fn stored(bytes: Vec<u8>) -> Self {
		static NUMBER: AtomicU32 = AtomicU32::new(0);
		let number = NUMBER.fetch_add(1, Ordering::Relaxed);
		let name = format!("klips-{}-{number}.ts", std::process::id());
		let file = OpenOptions::new()
			.read(true)
			.write(true)
			.create(true)
			.truncate(true)
			.share_mode(0)
			.attributes(FILE_ATTRIBUTE_TEMPORARY)
			.custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
			.open(std::env::temp_dir().join(name));
		match file.and_then(|mut f| f.write_all(&bytes).map(|()| f)) {
			Ok(file) => Self::Disk(file, bytes.len()),
			Err(_) => Self::Memory(bytes),
		}
	}

	/// More than one clip can read the same piece at once.
	fn copy_to(&self, out: &mut impl Write) -> io::Result<()> {
		match self {
			Self::Memory(bytes) => out.write_all(bytes),
			Self::Disk(file, size) => {
				let (mut part, mut at) = (vec![0; 1 << 16], 0);
				while at < *size {
					match file.seek_read(&mut part, at as u64)? {
						0 => return Err(io::ErrorKind::UnexpectedEof.into()),
						n => {
							out.write_all(&part[..n])?;
							at += n;
						}
					}
				}
				Ok(())
			}
		}
	}
}
pub type Monitor = (u32, u32, u32);

/// An MPEG-TS stream cut at keyframes, so a clip can start at any piece.
#[derive(Default)]
struct Ring {
	tables: Vec<u8>,
	done: VecDeque<(Instant, Piece)>,
	current: Option<(Instant, Vec<u8>)>,
	hevc: bool,
	/// When ffmpeg was started.
	started: Option<Instant>,
	/// Everything up to here is in the pieces, sound included.
	complete: Option<Instant>,
}

impl Ring {
	/// Returns true when the packet starts a new piece.
	fn push(&mut self, packet: &[u8; PACKET], now: Instant, keep: Duration) -> bool {
		let pid = u16::from_be_bytes([packet[1], packet[2]]) & 0x1fff;
		let keyframe =
			pid == VIDEO_PID && packet[3] & 0x20 != 0 && packet[4] > 0 && packet[5] & 0x40 != 0;
		if pid == SOUND_PID
			&& let (Some(started), Some(ticks)) = (self.started, timestamp(packet))
		{
			self.complete = started.checked_add(since_start(ticks, now - started));
		}
		if keyframe {
			if let Some((at, piece)) = self.current.replace((now, Vec::new())) {
				self.done.push_back((at, Arc::new(Bytes::stored(piece))));
			}
			while self.done.len() > 1 && now - self.done[1].0 >= keep {
				self.done.pop_front();
			}
		}
		match &mut self.current {
			Some((_, piece)) => piece.extend_from_slice(packet),
			None if TABLE_PIDS.contains(&pid) => self.tables.extend_from_slice(packet),
			None => {}
		}
		keyframe
	}

	/// The stream from the last keyframe at or before `from` until now.
	fn since(&self, from: Instant) -> Option<Vec<Piece>> {
		let (current_at, current) = self.current.as_ref()?;
		let mut pieces = vec![Arc::new(Bytes::Memory(self.tables.clone()))];
		let starts = self.done.iter().skip(1).map(|(at, _)| *at);
		for ((_, piece), next) in self.done.iter().zip(starts.chain([*current_at])) {
			if next > from {
				pieces.push(piece.clone());
			}
		}
		pieces.push(Arc::new(Bytes::Memory(current.clone())));
		Some(pieces)
	}

	fn seconds(&self) -> f32 {
		let first = self.done.front().map(|(at, _)| *at);
		let first = first.or(self.current.as_ref().map(|(at, _)| *at));
		first.map_or(0.0, |at| at.elapsed().as_secs_f32())
	}
}

/// The time in a packet that starts a new picture or sound, in 1/90000 s.
fn timestamp(packet: &[u8; PACKET]) -> Option<u64> {
	let starts = packet[1] & 0x40 != 0;
	let skip = if packet[3] & 0x20 != 0 {
		5 + packet[4] as usize
	} else {
		4
	};
	let header = packet.get(skip..skip + 14).filter(|_| starts)?;
	let has_time = header[..3] == [0, 0, 1] && header[7] & 0x80 != 0;
	let t = |i: usize| header[9 + i] as u64;
	has_time.then(|| (t(0) >> 1 & 7) << 30 | t(1) << 22 | (t(2) >> 1) << 15 | t(3) << 7 | t(4) >> 1)
}

/// The same time counted from the start. The stream starts over after 26 hours; `about` tells which round it is.
fn since_start(ticks: u64, about: Duration) -> Duration {
	let round = (1u64 << 33) as f64 / 90_000.0;
	let time = ticks as f64 / 90_000.0;
	let rounds = ((about.as_secs_f64() - time) / round).round();
	Duration::from_secs_f64((time + rounds * round).max(0.0))
}

/// The ffmpeg encoders that work on this computer.
#[derive(Clone, Default, Serialize)]
pub struct Encoders {
	h264: Option<String>,
	hevc: Option<String>,
}

impl Encoders {
	fn find() -> Self {
		let first = |names: [&'static str; 3]| {
			let tests = names.map(|name| thread::spawn(move || works(name).then(|| name.into())));
			tests.into_iter().find_map(|t| t.join().ok().flatten())
		};
		let h264 = thread::spawn(move || first(["h264_nvenc", "h264_amf", "h264_qsv"]));
		let hevc = first(["hevc_nvenc", "hevc_amf", "hevc_qsv"]);
		Self {
			h264: h264.join().ok().flatten(),
			hevc,
		}
	}

	/// The encoder for these settings, falling back to the processor without a suitable card.
	fn pick(&self, settings: &Settings) -> &str {
		let (card, processor) = match settings.codec {
			Codec::H264 => (&self.h264, "libx264"),
			Codec::Hevc => (&self.hevc, "libx265"),
		};
		match (settings.encoder, card) {
			(Encoder::Gpu, Some(name)) => name,
			_ => processor,
		}
	}
}

fn works(encoder: &str) -> bool {
	ffmpeg()
		.args(["-loglevel", "quiet", "-f", "lavfi", "-i"])
		.args(["color=s=640x360:r=30", "-frames:v", "3"])
		.args(["-c:v", encoder, "-f", "null", "-"])
		.status()
		.is_ok_and(|s| s.success())
}

/// What ffmpeg has to be started with. A different plan means a restart.
#[derive(Clone, PartialEq)]
struct Plan {
	args: Vec<String>,
	mic: bool,
	separate: bool,
	hevc: bool,
	/// Whose window it captures, otherwise the screen.
	game: Option<Game>,
}

struct Recording {
	since: Instant,
	app: String,
	/// The recording ends with this game.
	game: Option<Game>,
	/// Pieces go here once the file is open.
	sink: Option<Sender<Piece>>,
}

pub enum Event {
	/// A file was made; the text is for the user.
	Saved(String),
	Failed(String),
}

pub struct Engine {
	settings: Mutex<Settings>,
	ring: Mutex<Ring>,
	recording: Mutex<Option<Recording>>,
	/// Recordings and clips still being written.
	jobs: AtomicUsize,
	/// The game being played, found by `games::Watch`.
	pub game: Mutex<Option<Game>>,
	/// A game whose window gives no pictures; its whole screen is recorded.
	stubborn: AtomicU32,
	pub mic_level: AtomicU32,
	pub sound_problem: Mutex<Option<String>>,
	picture_problem: Mutex<Option<String>>,
	pub encoders: OnceLock<Encoders>,
	/// Width, height and refresh rate of every monitor.
	pub monitors: Vec<Monitor>,
	tell: Box<dyn Fn(Event) + Send + Sync>,
}

/// What the window shows live.
#[derive(Serialize)]
pub struct State {
	live: bool,
	buffered: f32,
	/// The name of the game being captured.
	game: Option<String>,
	/// Clips are on, but there is no game.
	waiting: bool,
	mic_level: u32,
	recording: Option<f32>,
	problem: Option<String>,
	saving: usize,
}

impl Engine {
	pub fn new(
		settings: Settings,
		monitors: Vec<Monitor>,
		tell: impl Fn(Event) + Send + Sync + 'static,
	) -> Arc<Self> {
		Arc::new(Self {
			settings: Mutex::new(settings),
			ring: Mutex::default(),
			recording: Mutex::default(),
			jobs: AtomicUsize::new(0),
			game: Mutex::default(),
			stubborn: AtomicU32::new(0),
			mic_level: AtomicU32::new(0),
			sound_problem: Mutex::default(),
			picture_problem: Mutex::default(),
			encoders: OnceLock::new(),
			monitors,
			tell: Box::new(tell),
		})
	}

	pub fn settings(&self) -> Settings {
		self.settings.lock().unwrap().clone()
	}

	/// The recorder notices on its own and restarts when it has to.
	pub fn set(&self, settings: Settings) {
		*self.settings.lock().unwrap() = settings;
	}

	pub fn is_live(&self) -> bool {
		self.ring.lock().unwrap().current.is_some()
	}

	pub fn is_recording(&self) -> bool {
		self.recording.lock().unwrap().is_some()
	}

	pub fn state(&self) -> State {
		// One lock at a time: inside State { ... } each of them would last to the closing bracket, and `plan` needs them too.
		let waiting = self.settings().clipping && self.plan().is_none();
		let buffered = self.ring.lock().unwrap().seconds();
		let game = self.game.lock().unwrap().as_ref().map(|g| g.name.clone());
		let recording = self.recording.lock().unwrap().as_ref().map(|r| r.since);
		let picture = self.picture_problem.lock().unwrap().clone();
		let sound = self.sound_problem.lock().unwrap().clone();
		State {
			live: self.is_live(),
			buffered,
			game,
			waiting,
			mic_level: self.mic_level.load(Ordering::Relaxed),
			recording: recording.map(|since| since.elapsed().as_secs_f32()),
			problem: picture.or(sound),
			saving: self.jobs.load(Ordering::Relaxed),
		}
	}

	/// The game whose window is captured, when the settings ask for that.
	fn game(&self) -> Option<Game> {
		let wanted = self.settings().capture == Capture::Game;
		self.game.lock().unwrap().clone().filter(|_| wanted)
	}

	/// What new files are named after.
	fn subject(&self) -> String {
		self.game().map_or_else(foreground_app, |g| g.name)
	}

	/// Records forever, or waits while nothing is wanted.
	pub fn run(self: Arc<Self>) {
		self.encoders.get_or_init(Encoders::find);
		loop {
			let Some(plan) = self.plan() else {
				sleep(Duration::from_millis(100));
				continue;
			};
			let result = self.record(&plan);
			*self.ring.lock().unwrap() = Ring::default();
			self.mic_level.store(0, Ordering::Relaxed);
			// Ends the file; an unfinished recording goes on in a new one, unless its game is over.
			let mut recording = self.recording.lock().unwrap();
			let over = |r: &Recording| r.game.as_ref().is_some_and(|g| !is_open(g));
			if recording.as_ref().is_some_and(over) {
				*recording = None;
			} else if let Some(recording) = &mut *recording {
				recording.sink = None;
			}
			drop(recording);
			let Err(e) = result else { continue };
			log(&format!("recording stopped, starting again: {e}"));
			if let Some(game) = &plan.game {
				if !is_open(game) {
					// The next look finds out that the game is over.
					sleep(Duration::from_secs(1));
					continue;
				}
				if e.kind() == io::ErrorKind::TimedOut {
					log(&format!(
						"no pictures from the window of {}, taking the screen",
						game.name
					));
					self.stubborn.store(game.pid, Ordering::Relaxed);
					continue;
				}
			}
			*self.picture_problem.lock().unwrap() = Some(
				say(
					"The screen cannot be recorded right now. Klips keeps trying; if this stays, try other quality settings.",
					"Nie da się teraz nagrać ekranu. Klips próbuje dalej. Jeśli to nie mija, zmień ustawienia jakości.",
				)
				.into(),
			);
			sleep(Duration::from_secs(1));
		}
	}

	fn plan(&self) -> Option<Plan> {
		let settings = self.settings();
		let game = self.game();
		let clips = settings.clipping && (settings.capture == Capture::Screen || game.is_some());
		let window = game.filter(|g| g.pid != self.stubborn.load(Ordering::Relaxed));
		let encoders = self.encoders.get()?;
		(clips || self.is_recording()).then(|| plan(&settings, encoders, &self.monitors, window))
	}

	fn record(self: &Arc<Self>, plan: &Plan) -> io::Result<()> {
		let started = Instant::now();
		let epoch = SystemTime::now()
			.duration_since(SystemTime::UNIX_EPOCH)
			.unwrap()
			.as_micros()
			.to_string();
		let mut child = ffmpeg()
			.args(plan.args.iter().map(|a| a.replace("EPOCH", &epoch)))
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.spawn()?;
		let sound = child.stdin.take().unwrap();
		let (engine, mic, separate) = (self.clone(), plan.mic, plan.separate);
		thread::spawn(move || audio::feed(engine, sound, started, mic, separate));

		{
			let mut ring = self.ring.lock().unwrap();
			ring.hevc = plan.hevc;
			ring.started = Some(started);
		}
		let mut output = BufReader::with_capacity(1 << 16, child.stdout.take().unwrap());
		// A window that shows nothing new gives no pictures, so somebody else has to notice that it is time to stop.
		let last_piece = Arc::new(Mutex::new(None::<Instant>));
		let child = Arc::new(Mutex::new(child));
		let given_up = Arc::new(AtomicBool::new(false));
		{
			let (engine, plan) = (self.clone(), plan.clone());
			let (last_piece, child, given_up) =
				(last_piece.clone(), child.clone(), given_up.clone());
			thread::spawn(move || {
				loop {
					// The lock may not last through the loop.
					let running = matches!(child.lock().unwrap().try_wait(), Ok(None));
					if !running {
						return;
					}
					let last = *last_piece.lock().unwrap();
					let quiet = last.unwrap_or(started).elapsed();
					let changed = !engine.busy() && engine.plan().as_ref() != Some(&plan);
					let dead =
						last.is_none() && plan.game.is_some() && quiet > Duration::from_secs(6);
					let gone = plan.game.as_ref().is_some_and(|g| !is_open(g));
					if dead || ((changed || gone) && quiet > Duration::from_secs(3)) {
						given_up.store(dead && !changed && !gone, Ordering::Relaxed);
						let _ = child.lock().unwrap().kill();
						return;
					}
					sleep(Duration::from_millis(300));
				}
			});
		}
		let mut packet = [0; PACKET];
		let mut keep = Duration::ZERO;
		let result = loop {
			if let Err(e) = output.read_exact(&mut packet) {
				break if given_up.load(Ordering::Relaxed) {
					Err(io::ErrorKind::TimedOut.into())
				} else if !self.busy() && self.plan().as_ref() != Some(plan) {
					Ok(())
				} else {
					Err(e)
				};
			}
			if !(self.ring.lock().unwrap()).push(&packet, Instant::now(), keep) {
				continue;
			}
			// Once per piece, about every second.
			*last_piece.lock().unwrap() = Some(Instant::now());
			*self.picture_problem.lock().unwrap() = None;
			self.pass_to_recording();
			// A few seconds more, because a clip is cut a moment after the key press.
			keep = Duration::from_secs(self.settings().longest() as u64 + 5);
			// New settings wait for a running recording and for clips that are being cut.
			if !self.busy() && self.plan().as_ref() != Some(plan) {
				break Ok(());
			}
		};
		let mut child = child.lock().unwrap();
		let _ = child.kill();
		child.wait()?;
		result
	}

	pub fn busy(&self) -> bool {
		self.is_recording() || self.jobs.load(Ordering::SeqCst) > 0
	}

	/// Hands the piece that just ended to the running recording.
	fn pass_to_recording(self: &Arc<Self>) {
		let mut recording = self.recording.lock().unwrap();
		let Some(recording) = &mut *recording else {
			return;
		};
		let ring = self.ring.lock().unwrap();
		let Some((_, piece)) = ring.done.back() else {
			return;
		};
		let sink = recording.sink.get_or_insert_with(|| {
			let (sender, receiver) = mpsc::channel();
			let _ = sender.send(Arc::new(Bytes::Memory(ring.tables.clone())));
			let name = format!("{} recording {}.mp4", recording.app, now());
			// Written so that even a power cut leaves a file that plays.
			self.write(name, "+hybrid_fragmented", ring.hevc, receiver);
			sender
		});
		let _ = sink.send(piece.clone());
	}

	pub fn start_recording(&self) {
		let mut recording = self.recording.lock().unwrap();
		if recording.is_none() {
			*recording = Some(Recording {
				since: Instant::now(),
				app: self.subject(),
				game: self.game(),
				sink: None,
			});
		}
	}

	pub fn stop_recording(self: &Arc<Self>) {
		let pressed = Instant::now();
		let engine = self.clone();
		self.jobs.fetch_add(1, Ordering::SeqCst);
		thread::spawn(move || {
			engine.wait_for(pressed);
			if let Some(recording) = engine.recording.lock().unwrap().take() {
				let ring = engine.ring.lock().unwrap();
				if let (Some(sink), Some((_, rest))) = (recording.sink, &ring.current) {
					let _ = sink.send(Arc::new(Bytes::Memory(rest.clone())));
				} else {
					(engine.tell)(Event::Failed(
						say(
							"The recording was too short to save.",
							"Nagranie było za krótkie, żeby je zapisać.",
						)
						.into(),
					));
				}
			}
			engine.jobs.fetch_sub(1, Ordering::SeqCst);
		});
	}

	/// Waits until a moment has come out of the encoder.
	fn wait_for(&self, moment: Instant) {
		while moment.elapsed() < Duration::from_secs(4) {
			let complete = self.ring.lock().unwrap().complete;
			if complete.is_none_or(|at| at > moment) {
				return;
			}
			sleep(Duration::from_millis(20));
		}
	}

	/// Saves the last seconds, counted from this moment.
	pub fn save_clip(self: &Arc<Self>, seconds: u32) {
		let pressed = Instant::now();
		let from = pressed
			.checked_sub(Duration::from_secs(seconds as u64))
			.unwrap_or(pressed);
		let name = format!("{} {}.mp4", self.subject(), now());
		let engine = self.clone();
		self.jobs.fetch_add(1, Ordering::SeqCst);
		thread::spawn(move || {
			engine.wait_for(pressed);
			let ring = engine.ring.lock().unwrap();
			let (pieces, hevc) = (ring.since(from), ring.hevc);
			drop(ring);
			match pieces {
				Some(pieces) => {
					let (sender, receiver) = mpsc::channel();
					for piece in pieces {
						let _ = sender.send(piece);
					}
					engine.write(name, "+faststart", hevc, receiver);
				}
				None => engine.done(Err(io::Error::other(say(
					"Nothing is recorded yet.",
					"Nic się jeszcze nie nagrało.",
				)))),
			}
			engine.jobs.fetch_sub(1, Ordering::SeqCst);
		});
	}

	/// Puts pieces into an MP4 without encoding them again, until the sender is gone.
	fn write(
		self: &Arc<Self>,
		name: String,
		flags: &'static str,
		hevc: bool,
		pieces: mpsc::Receiver<Piece>,
	) {
		let engine = self.clone();
		self.jobs.fetch_add(1, Ordering::SeqCst);
		thread::spawn(move || {
			let result = (|| {
				let folder = engine.settings().folder;
				std::fs::create_dir_all(&folder)?;
				let sound =
					format!("noise=drop='lt(pts*tb,{HEAD_START})',setts=ts=TS-{HEAD_START}/TB");
				let mut child = ffmpeg()
					.args([
						"-n", "-f", "mpegts", "-i", "pipe:0", "-map", "0", "-c", "copy",
					])
					// The sound ends a little before the picture, and so should the file.
					.args(["-shortest", "-bsf:a", &sound, "-movflags", flags])
					.args(if hevc { &["-tag:v", "hvc1"][..] } else { &[] })
					.arg(folder.join(&name))
					.stdin(Stdio::piped())
					.spawn()?;
				let mut input = child.stdin.take().unwrap();
				let written = pieces.iter().try_for_each(|p| p.copy_to(&mut input));
				drop(input);
				let status = child.wait()?;
				written?;
				finished(status.success(), &name)
			})();
			engine.done(result);
			engine.jobs.fetch_sub(1, Ordering::SeqCst);
		});
	}

	pub fn screenshot(self: &Arc<Self>) {
		let engine = self.clone();
		let name = format!("{} {}.png", self.subject(), now());
		thread::spawn(move || {
			let settings = engine.settings();
			let picture = format!(
				"ddagrab=output_idx={}:draw_mouse={},hwdownload,format=bgra,format=rgb24",
				settings.monitor, settings.cursor as u8
			);
			let result = std::fs::create_dir_all(&settings.folder).and_then(|()| {
				let status = ffmpeg()
					.args([
						"-n",
						"-filter_complex",
						&picture,
						"-frames:v",
						"1",
						"-update",
						"1",
					])
					.arg(settings.folder.join(&name))
					.status()?;
				finished(status.success(), &name)
			});
			engine.done(result);
		});
	}

	/// Makes an edited copy next to `file`. Encodes again, so a cut is exact to the frame.
	pub fn edit(self: &Arc<Self>, file: PathBuf, edit: Edit) {
		let engine = self.clone();
		self.jobs.fetch_add(1, Ordering::SeqCst);
		thread::spawn(move || {
			let settings = engine.settings();
			let encoders = engine.encoders.get().cloned().unwrap_or_default();
			let streams = library::streams(&file);
			let hevc = streams.iter().any(|s| s == "hevc");
			let codec = if hevc { Codec::Hevc } else { Codec::H264 };
			let settings = Settings { codec, ..settings };
			let encoder = encoders.pick(&settings);
			let tracks = streams.iter().filter(|s| *s == "audio").count();
			// A copy cannot look better than the original, so it does not have to weigh more.
			let size = file.metadata().map_or(0, |m| m.len()) as f64;
			let length = library::probe(&file).map_or(0.0, |d| d.duration);
			let most = settings.bitrate as f64 * 1000.0;
			let bitrate = (size * 8.0 / 1000.0 / length * 1.2).max(1000.0).min(most);
			let stem = file.file_stem().unwrap_or_default().to_string_lossy();
			let name = free_name(&file, &format!("{stem} edited"));
			let result = ffmpeg()
				.arg("-n")
				.args(edit.arguments(&file, tracks))
				.args(["-c:v", encoder, "-b:v", &format!("{bitrate:.0}k")])
				.args(["-pix_fmt", "yuv420p"])
				.args(if hevc { &["-tag:v", "hvc1"][..] } else { &[] })
				.args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"])
				.arg(file.with_file_name(&name))
				.status()
				.and_then(|status| finished(status.success(), &name));
			if result.is_ok() {
				let from = file.file_name().unwrap_or_default().to_string_lossy();
				library::edited(&from, &name);
			}
			engine.done(result);
			engine.jobs.fetch_sub(1, Ordering::SeqCst);
		});
	}

	fn done(&self, result: io::Result<String>) {
		log(&format!("{result:?}"));
		let settings = self.settings();
		if settings.save_sound {
			system::chime(result.is_ok(), !settings.sound_name.is_empty());
		}
		(self.tell)(match result {
			Ok(name) => Event::Saved(name),
			Err(e) => Event::Failed(format!("{} {e}", say("Not saved.", "Nie zapisano."))),
		});
	}

	/// Ends a running recording and waits for every file, before the program closes.
	pub fn finish(self: &Arc<Self>) {
		if self.is_recording() {
			self.stop_recording();
		}
		let started = Instant::now();
		while self.jobs.load(Ordering::SeqCst) > 0 && started.elapsed() < Duration::from_secs(60) {
			sleep(Duration::from_millis(50));
		}
	}
}

fn finished(success: bool, name: &str) -> io::Result<String> {
	if success {
		Ok(name.to_string())
	} else {
		Err(io::Error::other(say(
			"ffmpeg could not write the file. Check the folder and the free space on the drive.",
			"ffmpeg nie mógł zapisać pliku. Sprawdź folder i wolne miejsce na dysku.",
		)))
	}
}

/// `stem.mp4`, or `stem 2.mp4` and so on when that exists.
fn free_name(next_to: &Path, stem: &str) -> String {
	(1..)
		.map(|i| match i {
			1 => format!("{stem}.mp4"),
			_ => format!("{stem} {i}.mp4"),
		})
		.find(|name| !next_to.with_file_name(name).exists())
		.unwrap()
}

fn plan(
	settings: &Settings,
	encoders: &Encoders,
	monitors: &[Monitor],
	game: Option<Game>,
) -> Plan {
	let encoder = encoders.pick(settings);
	let (mut width, mut height, refresh) = *monitors
		.get(settings.monitor as usize)
		.unwrap_or(&(1920, 1080, 60));
	// Both streams count from the start of the recording, otherwise sound is early by however long ffmpeg took to start.
	// Pictures from before zero are left out, because the stream cannot hold them.
	// The screen is read as often as it changes and thinned out after that: reading it 144 times a second
	// on a 180 Hz monitor misses every other picture, and even 60 comes out uneven.
	let often = refresh.max(settings.fps);
	let source = match &game {
		Some(game) => {
			(width, height) = (game.width, game.height);
			format!(
				"gfxcapture=hwnd={}:max_framerate={often}:capture_cursor={}:width={width}:height={height}:resize_mode=scale_aspect",
				game.window, settings.cursor as u8
			)
		}
		None => format!(
			"ddagrab=output_idx={}:framerate={often}:draw_mouse={}",
			settings.monitor, settings.cursor as u8
		),
	};
	let mut video = format!(
		"{source},setpts='if(eq(N,0),st(0,(RTCTIME-EPOCH)/1000000));PTS-STARTPTS+(ld(0)-{HEAD_START})/TB',fps={}:start_time=0",
		settings.fps
	);
	let smaller = settings.height != 0 && settings.height < height;
	let (width, height) = if smaller {
		(
			width * settings.height / height / 2 * 2,
			settings.height / 2 * 2,
		)
	} else {
		(width, height)
	};
	if encoder.ends_with("nvenc") {
		// NVIDIA takes the picture straight from the card. ffmpeg cannot resize it there, so that goes the long way.
		if smaller {
			video += &format!(
				",hwdownload,format=bgra,hwupload_cuda,scale_cuda={width}:{height}:format=yuv420p"
			);
		}
	} else {
		video += &format!(
			",hwdownload,format=bgra,scale={width}:{height}:flags=bilinear,format=yuv420p"
		);
	}

	let (mic, separate) = (settings.mic, settings.separate_tracks);
	let video = format!("{video}[v]");
	// Everything together first, because most players only play the first track.
	let mut maps = vec!["[v]", "[a]"];
	let mut parts = vec!["pan=stereo|c0=c0|c1=c1".to_string()];
	if mic {
		let denoise = if settings.mic_denoise {
			",afftdn=nr=20:nf=-35"
		} else {
			""
		};
		parts.push(format!("pan=stereo|c0=c2|c1=c3{denoise}"));
	}
	if separate {
		let first = 2 * parts.len();
		parts.push(format!("pan=stereo|c0=c{first}|c1=c{}", first + 1));
	}
	let n = parts.len();
	let names = |letter: &str| (0..n).map(|i| format!("[{letter}{i}]")).collect::<String>();
	let mut sound = format!("[0:a]asplit={n}{};", names("i"));
	for (i, part) in parts.iter().enumerate() {
		let split = if separate {
			format!(",asplit[m{i}][t{i}]")
		} else {
			format!("[m{i}]")
		};
		sound += &format!("[i{i}]{part}{split};");
	}
	sound += &format!("{}amix=inputs={n}:normalize=0[a]", names("m"));
	if separate {
		maps.extend(&["[t0]", "[t1]", "[t2]"][..n]);
	}

	let mut args: Vec<String> = Vec::new();
	let mut add = |more: &[&str]| args.extend(more.iter().map(|a| a.to_string()));
	let layout = ["stereo", "4.0", "5.1"][n - 1];
	add(&[
		"-f",
		"f32le",
		"-ar",
		"48000",
		"-ch_layout",
		layout,
		"-i",
		"pipe:0",
	]);
	// Two graphs, because in one the picture stands still while ffmpeg waits for sound.
	add(&["-filter_complex", &video, "-filter_complex", &sound]);
	for map in maps {
		add(&["-map", map]);
	}
	add(&[
		"-enc_time_base:v",
		"1:90000",
		"-fps_mode",
		"passthrough",
		"-c:v",
		encoder,
	]);
	match encoder {
		"libx264" => add(&["-preset", "veryfast", "-tune", "zerolatency"]),
		"libx265" => add(&[
			"-preset",
			"ultrafast",
			"-tune",
			"zerolatency",
			"-x265-params",
			"open-gop=0:scenecut=0:log-level=error",
		]),
		_ if encoder.ends_with("nvenc") => add(&["-preset", "p4", "-rc", "vbr", "-bf", "0"]),
		_ => add(&["-bf", "0"]),
	}
	let rate = |times: f32| format!("{}k", (settings.bitrate as f32 * 1000.0 * times) as u32);
	add(&[
		"-b:v",
		&rate(1.0),
		"-maxrate",
		&rate(1.5),
		"-bufsize",
		&rate(2.0),
	]);
	add(&[
		"-g",
		&settings.fps.to_string(),
		"-c:a",
		"aac",
		"-b:a",
		"192k",
	]);
	add(&["-muxdelay", "0", "-muxpreload", "0", "-flush_packets", "1"]);
	add(&["-f", "mpegts", "pipe:1"]);
	Plan {
		args,
		mic,
		separate,
		hevc: settings.codec == Codec::Hevc,
		game,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tells_its_state_with_clips_on() {
		let (done, answer) = std::sync::mpsc::channel();
		thread::spawn(move || {
			for capture in [Capture::Screen, Capture::Game] {
				let settings = Settings {
					clipping: true,
					capture,
					..Settings::default()
				};
				let engine = Engine::new(settings, vec![(1920, 1080, 60)], |_| {});
				engine.encoders.get_or_init(Encoders::default);
				let _ = done.send(engine.state().waiting);
			}
		});
		let next = || answer.recv_timeout(Duration::from_secs(5));
		assert_eq!(next(), Ok(false));
		assert_eq!(next(), Ok(true));
	}
	use crate::settings::PcSound;

	fn packet(pid: u16, keyframe: bool) -> [u8; PACKET] {
		let mut p = [0; PACKET];
		p[1..3].copy_from_slice(&pid.to_be_bytes());
		if keyframe {
			(p[3], p[4], p[5]) = (0x20, 1, 0x40);
		}
		p
	}

	#[test]
	fn keeps_tables_and_the_last_seconds() {
		let start = Instant::now();
		let at = |s| start + Duration::from_secs(s);
		let mut ring = Ring::default();
		ring.push(&packet(0, false), start, Duration::ZERO);
		// A second sound track is not part of the tables.
		ring.push(&packet(0x102, true), start, Duration::ZERO);
		assert!(ring.since(start).is_none());
		for second in 0..100 {
			ring.push(
				&packet(VIDEO_PID, true),
				at(second),
				Duration::from_secs(30),
			);
			ring.push(&packet(0x101, true), at(second), Duration::from_secs(30));
		}
		let packets = |from| {
			let mut out = Vec::new();
			for piece in ring.since(at(from)).unwrap() {
				piece.copy_to(&mut out).unwrap();
			}
			out.len() / PACKET
		};
		// Seconds 69 to 99, two packets each, and one table.
		assert_eq!(packets(0), 31 * 2 + 1);
		// Seconds 89 to 99.
		assert_eq!(packets(89), 11 * 2 + 1);
	}

	#[test]
	fn reads_times() {
		let mut p = packet(SOUND_PID, false);
		p[1] |= 0x40;
		// 2^33 - 90000: one second before the stream starts over.
		p[4..18].copy_from_slice(&[
			0, 0, 1, 0xc0, 0, 0, 0x80, 0x80, 5, 0x2f, 0xff, 0xfb, 0x40, 0xe1,
		]);
		let ticks = timestamp(&p).unwrap();
		assert_eq!(ticks, (1 << 33) - 90_000);
		let round = (1u64 << 33) as f64 / 90_000.0;
		let about = Duration::from_secs_f64(round);
		assert!((since_start(ticks, about).as_secs_f64() - (round - 1.0)).abs() < 0.001);
		// Half a second into the second round.
		assert!((since_start(45_000, about).as_secs_f64() - (round + 0.5)).abs() < 0.001);
		assert_eq!(timestamp(&packet(SOUND_PID, false)), None);
	}

	#[test]
	fn plans_follow_the_settings() {
		let cards = Encoders {
			h264: Some("h264_nvenc".into()),
			hevc: None,
		};
		let mut s = Settings::default();
		let text = |s: &Settings| plan(s, &cards, &[(2560, 1440, 180)], None).args.join(" ");
		assert!(text(&s).contains("h264_nvenc") && !text(&s).contains("hwdownload"));
		s.height = 720;
		assert!(text(&s).contains("scale_cuda=1280:720"));
		s.height = 2160;
		assert!(!text(&s).contains("scale"));
		// No card for HEVC: the processor takes over.
		s.codec = Codec::Hevc;
		assert!(text(&s).contains("libx265"));
		// Volume is applied live and must not restart the buffer.
		let before = text(&s);
		s.pc_volume = 10;
		s.pc_sound = PcSound::Off;
		assert_eq!(before, text(&s));
	}
}
