//! Runs ffmpeg and keeps the last seconds of its output in memory.

use crate::{audio, log, log_file};
use std::collections::VecDeque;
use std::io::{self, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread::{self, sleep};
use std::time::{Duration, Instant, SystemTime};

pub const CLIP: Duration = Duration::from_secs(30);

/// Seconds the video is stamped too early in memory; saving a clip takes it back.
/// Sound always arrives a bit late, and ffmpeg skips frames while it waits for sound to catch up.
const HEAD_START: f64 = 0.2;

const PACKET: usize = 188;
const VIDEO_PID: u16 = 0x100;
const AUDIO_PID: u16 = 0x101;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// An MPEG-TS stream cut at keyframes, so a clip can start at any piece.
#[derive(Default)]
pub struct Ring {
	tables: Vec<u8>,
	pieces: VecDeque<(Instant, Vec<u8>)>,
}

impl Ring {
	fn push(&mut self, packet: &[u8; PACKET], now: Instant) {
		let pid = u16::from_be_bytes([packet[1], packet[2]]) & 0x1fff;
		let keyframe =
			pid == VIDEO_PID && packet[3] & 0x20 != 0 && packet[4] > 0 && packet[5] & 0x40 != 0;
		if keyframe {
			self.pieces.push_back((now, Vec::new()));
			while self.pieces.len() > 1 && now - self.pieces[1].0 >= CLIP {
				self.pieces.pop_front();
			}
		}
		match self.pieces.back_mut() {
			Some((_, piece)) => piece.extend_from_slice(packet),
			// The stream's own index, needed in front of every clip.
			None if pid != VIDEO_PID && pid != AUDIO_PID => self.tables.extend_from_slice(packet),
			None => {}
		}
	}

	pub fn is_empty(&self) -> bool {
		self.pieces.is_empty()
	}

	fn snapshot(&self) -> Vec<u8> {
		let mut all = self.tables.clone();
		for (_, piece) in &self.pieces {
			all.extend_from_slice(piece);
		}
		all
	}
}

pub fn ffmpeg() -> Command {
	let mut command = Command::new("ffmpeg");
	command
		.args(["-hide_banner", "-loglevel", "warning"])
		.creation_flags(CREATE_NO_WINDOW)
		.stderr(log_file());
	command
}

/// Records forever. ffmpeg quits when the resolution changes or the screen locks, so start it again.
pub fn run(ring: &Mutex<Ring>) {
	loop {
		let result = record(ring);
		log(&format!("recording stopped, starting again: {result:?}"));
		*ring.lock().unwrap() = Ring::default();
		sleep(Duration::from_secs(1));
	}
}

// shortcut: first monitor and NVIDIA cards only; pick the output and encoder at start when someone needs another.
fn record(ring: &Mutex<Ring>) -> io::Result<()> {
	let started = Instant::now();
	let epoch = SystemTime::now()
		.duration_since(SystemTime::UNIX_EPOCH)
		.unwrap()
		.as_micros();
	// Both streams count from `started`, otherwise sound is early by however long ffmpeg took to start.
	let video = format!(
		"ddagrab=framerate=60,setpts='if(eq(N,0),st(0,(RTCTIME-{epoch})/1000000));PTS-STARTPTS+(ld(0)-{HEAD_START})/TB'[v]"
	);
	let mut child = ffmpeg()
		.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "pipe:0"])
		.args(["-filter_complex", &video, "-map", "[v]", "-map", "0:a"])
		.args([
			"-enc_time_base",
			"1:90000",
			"-fps_mode",
			"passthrough",
			"-c:v",
			"h264_nvenc",
			"-preset",
			"p4",
		])
		.args([
			"-rc", "vbr", "-cq", "23", "-b:v", "0", "-maxrate", "20M", "-bufsize", "40M",
		])
		.args(["-g", "60", "-bf", "0", "-c:a", "aac", "-b:a", "160k"])
		.args(["-muxdelay", "0", "-muxpreload", "0", "-flush_packets", "1"])
		.args(["-f", "mpegts", "pipe:1"])
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.spawn()?;
	let sound = child.stdin.take().unwrap();
	thread::spawn(move || audio::feed(sound, started));

	let mut output = BufReader::with_capacity(1 << 16, child.stdout.take().unwrap());
	let mut packet = [0; PACKET];
	let result = loop {
		match output.read_exact(&mut packet) {
			Ok(()) => ring.lock().unwrap().push(&packet, Instant::now()),
			Err(e) => break Err(e),
		}
	};
	let _ = child.kill();
	child.wait()?;
	result
}

/// Writes the last seconds to `file` without encoding them again.
pub fn save(ring: &Mutex<Ring>, file: &Path) -> io::Result<()> {
	// The moment of the key press is still inside the encoder.
	sleep(Duration::from_millis(500));
	let clip = {
		let ring = ring.lock().unwrap();
		if ring.is_empty() {
			return Err(io::Error::other("nothing recorded yet"));
		}
		ring.snapshot()
	};
	let sound = format!("noise=drop='lt(pts*tb,{HEAD_START})',setts=ts=TS-{HEAD_START}/TB");
	let mut child = ffmpeg()
		.args(["-n", "-f", "mpegts", "-i", "pipe:0", "-c", "copy"])
		.args(["-bsf:a", &sound, "-movflags", "+faststart"])
		.arg(file)
		.stdin(Stdio::piped())
		.spawn()?;
	let written = child.stdin.take().unwrap().write_all(&clip);
	let status = child.wait()?;
	written?;
	if status.success() {
		Ok(())
	} else {
		Err(io::Error::other(format!("ffmpeg: {status}")))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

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
		let mut ring = Ring::default();
		ring.push(&packet(0, false), start);
		ring.push(&packet(AUDIO_PID, true), start);
		assert!(ring.is_empty());
		for second in 0..100 {
			let now = start + Duration::from_secs(second);
			ring.push(&packet(VIDEO_PID, true), now);
			ring.push(&packet(AUDIO_PID, true), now);
		}
		// Seconds 69 to 99, two packets each, and one table.
		assert_eq!(ring.pieces.len(), 31);
		assert_eq!(ring.snapshot().len(), (31 * 2 + 1) * PACKET);
		assert_eq!(ring.snapshot()[..PACKET], packet(0, false));
	}
}
