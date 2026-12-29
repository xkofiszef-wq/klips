//! Records what the computer plays and hands it to ffmpeg as raw 48 kHz stereo floats.

use crate::log;
use std::collections::VecDeque;
use std::io::Write;
use std::thread::sleep;
use std::time::{Duration, Instant};
use wasapi::{
	AudioCaptureClient, AudioClient, Direction, SampleType, StreamMode, WasapiError, WaveFormat,
};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;

const RATE: i64 = 48_000;
const FRAME_BYTES: usize = 8;
/// Windows sends nothing while everything is quiet, so a gap this long is filled with silence.
const MAX_LATE: i64 = RATE * 60 / 1000;
/// The usual delay between a sound and its packet.
const USUAL_LATE: i64 = RATE * 20 / 1000;
const MAX_EARLY: i64 = RATE * 60 / 1000;

/// Programs that play every other program's sound again. Recording them too would make an echo.
// shortcut: Windows can leave out only one program, so the first one found wins; mix per-app streams if someone runs two.
const REPEATERS: [&str; 2] = ["FxSound.exe", "SteelSeriesSonar.exe"];

/// Writes sound until ffmpeg closes the pipe. Sample 0 is the moment `started`.
pub fn feed(mut out: impl Write, started: Instant) {
	unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
	let mut source: Option<(u32, AudioClient, AudioCaptureClient)> = None;
	let mut checked: Option<Instant> = None;
	let mut sent = 0i64;
	let mut queue = VecDeque::new();
	loop {
		if checked.is_none_or(|at| at.elapsed() > Duration::from_secs(2)) {
			checked = Some(Instant::now());
			let skip = pid_to_skip();
			if source.as_ref().is_none_or(|(pid, ..)| *pid != skip) {
				source = match open(skip) {
					Ok((client, capture)) => Some((skip, client, capture)),
					Err(e) => {
						log(&format!("sound capture failed, recording silence: {e}"));
						None
					}
				};
			}
		}
		if let Some((_, _, capture)) = &source
			&& let Err(e) = drain(capture, &mut queue)
		{
			log(&format!("sound capture stopped, reopening: {e}"));
			source = None;
		}

		let fix = correction(sent + (queue.len() / FRAME_BYTES) as i64, started.elapsed());
		let mut chunk = vec![0; fix.max(0) as usize * FRAME_BYTES];
		let drop = (-fix).max(0) as usize * FRAME_BYTES;
		chunk.extend(queue.drain(..).skip(drop));
		if out.write_all(&chunk).is_err() {
			return;
		}
		sent += (chunk.len() / FRAME_BYTES) as i64;
		sleep(Duration::from_millis(10));
	}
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

fn open(skip: u32) -> Result<(AudioClient, AudioCaptureClient), WasapiError> {
	let mut client = AudioClient::new_application_loopback_client(skip, false).join()?;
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
	let mut found = None;
	unsafe {
		let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
		if list != INVALID_HANDLE_VALUE {
			let mut entry: PROCESSENTRY32W = std::mem::zeroed();
			entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
			let mut more = Process32FirstW(list, &mut entry);
			while more != 0 && found.is_none() {
				let name = String::from_utf16_lossy(&entry.szExeFile);
				let name = name.split('\0').next().unwrap_or_default();
				if REPEATERS.iter().any(|r| r.eq_ignore_ascii_case(name)) {
					found = Some(entry.th32ProcessID);
				}
				more = Process32NextW(list, &mut entry);
			}
			CloseHandle(list);
		}
	}
	found.unwrap_or_else(std::process::id)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn sound_stays_on_the_clock() {
		let second = Duration::from_secs(1);
		assert_eq!(correction(RATE - USUAL_LATE, second), 0);
		assert_eq!(correction(0, second), RATE - USUAL_LATE);
		assert_eq!(correction(RATE + 4800, second), -4800 - USUAL_LATE);
	}
}
