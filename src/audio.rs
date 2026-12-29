//! Records sound and hands it to ffmpeg as raw 48 kHz floats: computer left and right, then the microphone, then Discord.

use crate::recorder::Engine;
use crate::settings::{PcSound, Settings};
use crate::system::{Process, app_name, log, processes};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::sleep;
use std::time::{Duration, Instant};
use wasapi::{
	AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode,
	WasapiError, WaveFormat,
};
use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

const RATE: i64 = 48_000;
const FRAME_BYTES: usize = 8;
/// Windows sends nothing while everything is quiet, so a gap this long is filled with silence.
const MAX_LATE: i64 = RATE * 60 / 1000;
/// The usual delay between a sound and its packet.
const USUAL_LATE: i64 = RATE * 20 / 1000;
const MAX_EARLY: i64 = RATE * 60 / 1000;

/// Programs that play every other program's sound again. Recording them too would make an echo.
// shortcut: Windows can leave out only one program, so the first one found wins, except with separate tracks.
const REPEATERS: [&str; 2] = ["FxSound.exe", "SteelSeriesSonar.exe"];
const DISCORD: [&str; 3] = ["Discord.exe", "DiscordPTB.exe", "DiscordCanary.exe"];

#[derive(Clone, Debug, PartialEq)]
enum From {
	AllBut(u32),
	App(u32),
	Mic(String),
}

struct Source {
	from: From,
	/// Where its left side goes in every frame.
	first: usize,
	volume: f32,
	stream: Option<(AudioClient, AudioCaptureClient)>,
	queue: VecDeque<u8>,
}

/// Writes sound until ffmpeg closes the pipe. Sample 0 is the moment `started`.
pub fn feed(
	engine: Arc<Engine>,
	mut out: impl Write,
	started: Instant,
	with_mic: bool,
	separate: bool,
) {
	init_com();
	let mut sources: Vec<Source> = Vec::new();
	let mut settings = engine.settings();
	let mut checked: Option<Instant> = None;
	let mut sent = 0i64;
	loop {
		let fresh = engine.settings();
		if fresh != settings || checked.is_none_or(|at| at.elapsed() > Duration::from_secs(2)) {
			checked = Some(Instant::now());
			settings = fresh;
			update(&mut sources, &settings, with_mic, separate, &engine);
		}

		let elapsed = started.elapsed();
		for source in &mut sources {
			if let Some((_, capture)) = &source.stream
				&& let Err(e) = drain(capture, &mut source.queue)
			{
				log(&format!("{:?} stopped, reopening: {e}", source.from));
				source.stream = None;
			}
			let fix = correction(sent + source.frames(), elapsed);
			if fix < 0 {
				let extra = (-fix as usize * FRAME_BYTES).min(source.queue.len());
				source.queue.drain(..extra);
			}
			for _ in 0..fix.max(0) as usize * FRAME_BYTES {
				source.queue.push_front(0);
			}
		}
		let frames = sources
			.iter()
			.map(Source::frames)
			.min()
			.unwrap_or_else(|| correction(sent, elapsed).max(0));

		let channels = 2 + 2 * with_mic as usize + 2 * separate as usize;
		let mut mix = vec![0f32; frames as usize * channels];
		for source in &mut sources {
			let is_mic = matches!(source.from, From::Mic(_));
			let bytes: Vec<u8> = source
				.queue
				.drain(..frames as usize * FRAME_BYTES)
				.collect();
			let volume = if is_mic && !may_talk(&settings) {
				0.0
			} else {
				source.volume
			};
			let first = source.first;
			let mut peak = 0f32;
			for (frame, sample) in mix.chunks_exact_mut(channels).zip(bytes.as_chunks::<8>().0) {
				let mut left = f32::from_le_bytes(sample[..4].try_into().unwrap());
				let mut right = f32::from_le_bytes(sample[4..].try_into().unwrap());
				if is_mic && settings.mic_mono {
					let both = (left + right) / 2.0;
					(left, right) = (both, both);
				}
				frame[first] += left * volume;
				frame[first + 1] += right * volume;
				peak = peak.max(left.abs().max(right.abs()) * volume);
			}
			if is_mic {
				let old = engine.mic_level.load(Ordering::Relaxed) as f32 / 255.0;
				let shown = peak.max(old * 0.9).min(1.0);
				engine
					.mic_level
					.store((shown * 255.0) as u32, Ordering::Relaxed);
			}
		}

		let bytes: Vec<u8> = mix
			.iter()
			.flat_map(|s| s.clamp(-1.0, 1.0).to_le_bytes())
			.collect();
		if out.write_all(&bytes).is_err() {
			return;
		}
		sent += frames;
		sleep(Duration::from_millis(10));
	}
}

impl Source {
	fn frames(&self) -> i64 {
		(self.queue.len() / FRAME_BYTES) as i64
	}
}

fn may_talk(settings: &Settings) -> bool {
	settings
		.talk_key
		.as_ref()
		.is_none_or(|key| unsafe { GetAsyncKeyState(key.vk as i32) } < 0)
}

/// Opens what the settings ask for, keeps what is already open and drops the rest.
fn update(
	sources: &mut Vec<Source>,
	settings: &Settings,
	with_mic: bool,
	separate: bool,
	engine: &Engine,
) {
	let mut wanted: Vec<(From, f32, usize)> = Vec::new();
	let discord = DISCORD.iter().filter(|_| separate);
	let discord = discord.filter_map(|exe| main_process(exe)).next();
	let discord_first = if with_mic { 4 } else { 2 };
	let volume = settings.pc_volume as f32 / 100.0;
	match settings.pc_sound {
		PcSound::All => match discord {
			Some(discord) => {
				wanted.push((From::App(discord), volume, discord_first));
				let others = all_but_discord().into_iter();
				wanted.extend(others.map(|pid| (From::App(pid), volume, 0)));
			}
			None => wanted.push((From::AllBut(pid_to_skip()), volume, 0)),
		},
		PcSound::Apps => {
			for app in &settings.apps {
				if let Some(pid) = main_process(&app.exe) {
					let first = if Some(pid) == discord {
						discord_first
					} else {
						0
					};
					let volume = volume * app.volume as f32 / 100.0;
					wanted.push((From::App(pid), volume, first));
				}
			}
		}
		PcSound::Off => {}
	}
	if with_mic {
		let mic = From::Mic(settings.mic_device.clone());
		wanted.push((mic, settings.mic_volume as f32 / 100.0, 2));
	}

	sources.retain(|s| wanted.iter().any(|(from, ..)| *from == s.from));
	let mut problem = None;
	for (from, volume, first) in wanted {
		let source = match sources.iter_mut().position(|s| s.from == from) {
			Some(i) => &mut sources[i],
			None => {
				sources.push(Source {
					from,
					first,
					volume,
					stream: None,
					queue: VecDeque::new(),
				});
				sources.last_mut().unwrap()
			}
		};
		source.volume = volume;
		if source.stream.is_none() {
			match open(&source.from) {
				Ok(stream) => source.stream = Some(stream),
				Err(e) => {
					log(&format!("cannot record {:?}: {e}", source.from));
					problem = Some(match source.from {
						From::Mic(_) => {
							"The microphone cannot be opened. Check that it is plugged in and allowed in Windows privacy settings."
						}
						_ => "Computer sound cannot be recorded right now.",
					});
				}
			}
		}
	}
	*engine.sound_problem.lock().unwrap() = problem.map(Into::into);
}

/// How many silent frames to add, or how many to drop when negative, to stay on the clock.
fn correction(frames: i64, elapsed: Duration) -> i64 {
	let late = elapsed.as_micros() as i64 * RATE / 1_000_000 - frames;
	if !(-MAX_EARLY..=MAX_LATE).contains(&late) {
		late - USUAL_LATE
	} else {
		0
	}
}

fn init_com() {
	unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
}

fn open(from: &From) -> Result<(AudioClient, AudioCaptureClient), WasapiError> {
	let mut client = match from {
		From::AllBut(pid) => AudioClient::new_application_loopback_client(*pid, false).join()?,
		From::App(pid) => AudioClient::new_application_loopback_client(*pid, true).join()?,
		From::Mic(id) => {
			let devices = DeviceEnumerator::new()?;
			let device = if id.is_empty() {
				devices.get_default_device(Direction::Capture)?
			} else {
				devices.get_device(id)?
			};
			device.get_iaudioclient()?
		}
	};
	let format = WaveFormat::new(32, 32, SampleType::Float, RATE as usize, 2, None);
	let mode = StreamMode::PollingShared {
		autoconvert: true,
		// One second, because ffmpeg does not read while it starts up.
		buffer_duration_hns: 10_000_000,
	};
	client.initialize_client(&format, Direction::Capture, mode, None)?;
	let capture = client.get_audiocaptureclient()?;
	client.start_stream()?;
	Ok((client, capture))
}

fn drain(capture: &AudioCaptureClient, queue: &mut VecDeque<u8>) -> Result<(), WasapiError> {
	while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
		capture.read_from_device_to_deque(queue)?;
	}
	Ok(())
}

/// The running repeater, or Klips itself, which plays nothing worth recording.
fn pid_to_skip() -> u32 {
	REPEATERS
		.iter()
		.find_map(|exe| main_process(exe))
		.unwrap_or_else(std::process::id)
}

/// Everything that makes sound except Discord, Klips and the repeaters, one by one.
fn all_but_discord() -> Vec<u32> {
	let all = processes();
	let left_out = |exe: &str| {
		let mut names = REPEATERS.iter().chain(&DISCORD);
		names.any(|name| name.eq_ignore_ascii_case(exe))
	};
	let mut blocked: Vec<u32> = all
		.iter()
		.filter(|(_, process)| left_out(&process.exe))
		.map(|(pid, _)| *pid)
		.collect();
	blocked.push(std::process::id());
	apart(&audible().unwrap_or_default(), &blocked, &all)
}

/// Capturing a program also captures everything it started. So a program that started a blocked one is left out,
/// and so is one whose parent is captured already, or it would be heard twice.
fn apart(audible: &[u32], blocked: &[u32], all: &HashMap<u32, Process>) -> Vec<u32> {
	// Windows gives old numbers to new programs, so parents can go in a circle.
	let parents = |pid: u32| {
		std::iter::successors(Some(pid), |pid| all.get(pid).map(|p| p.parent))
			.skip(1)
			.take(16)
			.collect::<Vec<_>>()
	};
	let mut kept: Vec<u32> = audible
		.iter()
		.copied()
		.filter(|pid| all.contains_key(pid) && *pid != 0)
		.filter(|pid| !blocked.contains(pid))
		.filter(|pid| !blocked.iter().any(|b| parents(*b).contains(pid)))
		.collect();
	kept.sort();
	kept.dedup();
	let every = kept.clone();
	kept.retain(|pid| !parents(*pid).iter().any(|p| p != pid && every.contains(p)));
	kept
}

/// The process of a program that started its others, so that one capture covers them all.
fn main_process(exe: &str) -> Option<u32> {
	let all = processes();
	let same = |pid: &u32| {
		all.get(pid)
			.is_some_and(|p| p.exe.eq_ignore_ascii_case(exe))
	};
	all.iter()
		.find(|(pid, process)| same(pid) && !same(&process.parent))
		.map(|(pid, _)| *pid)
}

#[derive(Serialize)]
pub struct Named {
	id: String,
	name: String,
}

pub fn microphones() -> Vec<Named> {
	init_com();
	let list = || -> Result<Vec<Named>, WasapiError> {
		let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Capture)?;
		(0..devices.get_nbr_devices()?)
			.map(|i| {
				let device = devices.get_device_at_index(i)?;
				Ok(Named {
					id: device.get_id()?,
					name: device.get_friendlyname()?,
				})
			})
			.collect()
	};
	list().unwrap_or_default()
}

/// Processes that have a sound channel open right now.
fn audible() -> Result<Vec<u32>, WasapiError> {
	let mut found = Vec::new();
	let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
	for i in 0..devices.get_nbr_devices()? {
		let manager = devices.get_device_at_index(i)?.get_iaudiosessionmanager()?;
		let sessions = manager.get_audiosessionenumerator()?;
		for j in 0..sessions.get_count()? {
			found.extend(sessions.get_session(j)?.get_process_id());
		}
	}
	Ok(found)
}

/// Programs that have a sound channel open right now.
pub fn apps_with_sound() -> Vec<Named> {
	init_com();
	let mut found = BTreeMap::new();
	let all = processes();
	for pid in audible().unwrap_or_default() {
		if let Some(process) = all.get(&pid) {
			found.insert(process.exe.clone(), pid);
		}
	}
	found
		.into_iter()
		.filter(|(exe, _)| exe.ends_with(".exe") && !REPEATERS.contains(&exe.as_str()))
		.filter(|(exe, _)| exe != "klips.exe")
		.map(|(exe, pid)| Named {
			name: app_name(pid, &exe),
			id: exe,
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn nothing_is_heard_twice_and_discord_stays_out() {
		// 1 is the desktop. It started the game launcher 10, Discord 20 and Klips 30.
		let all = [
			(1, 0),
			(10, 1),
			(11, 10),
			(20, 1),
			(21, 20),
			(30, 1),
			(40, 41),
			(41, 40),
		];
		let all = all.map(|(pid, parent)| {
			let exe = String::new();
			(pid, Process { parent, exe })
		});
		let all = HashMap::from(all);
		let blocked = [20, 21, 30];
		assert_eq!(apart(&[1, 10, 11, 21, 30], &blocked, &all), [10]);
		assert_eq!(apart(&[11, 11, 99, 0, 40], &blocked, &all), [11, 40]);
	}

	#[test]
	fn sound_stays_on_the_clock() {
		let second = Duration::from_secs(1);
		assert_eq!(correction(RATE - USUAL_LATE, second), 0);
		assert_eq!(correction(0, second), RATE - USUAL_LATE);
		assert_eq!(correction(RATE + 4800, second), -4800 - USUAL_LATE);
	}
}
