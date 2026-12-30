//! Klips brings its new versions itself: takes them from GitHub, checks who signed them,
//! and changes places with the old one while nobody plays. The old one waits to see the new
//! one run and comes back when it does not.
//!
//! shortcut: only klips.exe is replaced, a new ffmpeg needs the whole installer again.

use crate::link::curl;
use crate::popup::{self, Updating};
use crate::system::{command, log, wide};
use std::fs;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::System::Threading::{
	OpenProcess, PROCESS_SYNCHRONIZE, WaitForInputIdle, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
	FindWindowExW, GetWindowThreadProcessId, IsWindowVisible,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The public half of the key that `installer/publish.js` signs with. Tests build Klips with another one.
const KEY: &str = match option_env!("KLIPS_UPDATE_KEY") {
	Some(key) => key,
	None => {
		"c8a3cf9b7585a05f2c78c8389a00169096e9784feec593e61a122be95f1e8474f6344cd79dc870fbb7215ac5f01291fe046a943174277db981d898f0d205c302"
	}
};

/// Tests build Klips with a folder of their own here.
const RELEASES: &str = match option_env!("KLIPS_RELEASES") {
	Some(address) => address,
	None => "https://github.com/xkofiszef-wq/klips/releases",
};

/// Every wait here is counted in these. Tests hurry.
const BEAT: Duration = Duration::from_secs(if option_env!("KLIPS_RELEASES").is_some() {
	1
} else {
	10
});
/// How long the old version watches the new one.
const TRIAL: Duration = BEAT.saturating_mul(2);
const FIRST_LOOK: Duration = BEAT.saturating_mul(6);
const BETWEEN_LOOKS: Duration = BEAT.saturating_mul(6 * 60 * 6);

/// A checked new version lies next to klips.exe.
static READY: AtomicBool = AtomicBool::new(false);

pub fn ready() -> bool {
	READY.load(Ordering::Relaxed)
}

/// The folder of an installed Klips. Any other copy never changes itself.
fn home() -> Option<PathBuf> {
	let exe = std::env::current_exe().ok()?;
	let folder = exe.parent()?;
	folder.join("uninstall.exe").exists().then(|| folder.into())
}

pub fn installed() -> bool {
	home().is_some()
}

/// The user asks for a new version, so one that failed before gets another chance.
/// `found` hears about it before the download.
pub fn look(found: impl FnOnce(&str)) -> io::Result<Option<String>> {
	let home = home().ok_or(io::ErrorKind::NotFound)?;
	let _ = fs::remove_file(home.join("klips.bad.txt"));
	let found = fetch(&home, [20, 120], found).inspect_err(|e| log(&format!("update: {e}")))?;
	READY.store(found.is_some(), Ordering::Relaxed);
	log(&format!("update: asked for, found {found:?}"));
	Ok(found)
}

/// Before Klips opens: takes the newest version and changes to it at once. True: close now, the new one opens.
/// Without the internet, or with a slow one, Klips opens as it is and `run` tries again later.
pub fn at_start(hidden: bool) -> bool {
	let Some(home) = home() else { return false };
	let mut shown = None;
	if let Err(e) = fetch(&home, [5, 20], |new| shown = Some(popup::updating(new))) {
		log(&format!("update: {e}"));
	}
	install(hidden)
}

/// Looks for a new version a minute after the start and then four times a day.
pub fn run(just_updated: bool) {
	let Some(home) = home() else { return };
	sleep(FIRST_LOOK);
	// The old version has stopped watching by now.
	let _ = fs::remove_file(home.join("klips.old.exe"));
	if just_updated && std::env::var_os("KLIPS_DATA").is_none() {
		const GONE: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Klips";
		let _ = command("reg")
			.args(["add", GONE, "/v", "DisplayVersion", "/d", VERSION, "/f"])
			.output();
	}
	loop {
		match fetch(&home, [60, 600], |_| {}) {
			Ok(Some(version)) => {
				log(&format!("update: {version} is ready"));
				READY.store(true, Ordering::Relaxed);
			}
			Ok(None) => {}
			Err(e) => log(&format!("update: {e}")),
		}
		sleep(BETWEEN_LOOKS);
	}
}

/// `seconds` is how long the note and the program may take.
/// One at a time, because they all write the same file.
fn fetch(home: &Path, seconds: [u32; 2], found: impl FnOnce(&str)) -> io::Result<Option<String>> {
	static ONE: Mutex<()> = Mutex::new(());
	let _one = ONE.lock().unwrap();
	let note = get("latest/download/latest.txt", None, seconds[0])?;
	let Some((version, hash)) = read_note(&note, KEY) else {
		return Err(io::Error::other("the newest release is not signed by us"));
	};
	if !wanted(home, version) {
		return Ok(None);
	}
	found(version);
	if staged(home).as_deref() == Some(version) {
		return Ok(Some(version.into()));
	}
	let new = home.join("klips.new.exe");
	get(
		&format!("download/v{version}/klips-{version}.exe"),
		Some(&new),
		seconds[1],
	)?;
	let whole = sha256(&fs::read(&new)?) == hash;
	// Asks the new one to start and say its version, so a file that cannot run here never gets in.
	if !whole || !command(&new).args(["--check", version]).status()?.success() {
		let _ = fs::remove_file(&new);
		return Err(io::Error::other("the new version is damaged"));
	}
	fs::write(home.join("klips.new.txt"), &note)?;
	Ok(Some(version.into()))
}

fn get(name: &str, to: Option<&Path>, seconds: u32) -> io::Result<String> {
	let mut curl = curl();
	let kind = RELEASES.split(':').next().unwrap_or_default();
	curl.args(["-q", "-fsSL", "--max-time", &seconds.to_string()])
		.args(["--max-filesize", "52428800", "--proto"])
		.arg(format!("={kind}"));
	if let Some(file) = to {
		curl.arg("-o").arg(file);
	}
	let output = curl.arg(format!("{RELEASES}/{name}")).output()?;
	if !output.status.success() {
		return Err(io::Error::other(format!("{name}: {}", output.status)));
	}
	Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Newer than this one, and not the one that failed here before.
fn wanted(home: &Path, version: &str) -> bool {
	let failed = fs::read_to_string(home.join("klips.bad.txt")).unwrap_or_default();
	number(version) > number(VERSION) && failed != version
}

/// The version that waits next to klips.exe. The file may be old or changed, so it is checked again.
fn staged(home: &Path) -> Option<String> {
	let note = fs::read_to_string(home.join("klips.new.txt")).ok()?;
	let (version, hash) = read_note(&note, KEY)?;
	let whole = sha256(&fs::read(home.join("klips.new.exe")).ok()?) == hash;
	(whole && wanted(home, version)).then(|| version.into())
}

/// Puts the new version in place of this one and lets this one watch it. True: close now.
pub fn install(hidden: bool) -> bool {
	READY.store(false, Ordering::Relaxed);
	let Some(home) = home() else { return false };
	let Some(version) = staged(&home) else {
		return false;
	};
	let [exe, new, old] = ["klips.exe", "klips.new.exe", "klips.old.exe"].map(|n| home.join(n));
	let swap = || {
		let _ = fs::remove_file(&old);
		fs::rename(&exe, &old)?;
		let watch = |_| {
			let mut watch = start(&old, hidden);
			watch.args(["--watch", &std::process::id().to_string()]);
			watch.spawn()
		};
		fs::rename(&new, &exe).and_then(watch).inspect_err(|_| {
			let _ = fs::rename(&exe, &new);
			let _ = fs::rename(&old, &exe);
		})
	};
	let done = swap();
	log(&match &done {
		Ok(_) => format!("update: {VERSION} makes room for {version}"),
		Err(e) => format!("update: cannot change files: {e}"),
	});
	done.is_ok()
}

/// Runs in the old version: starts the new one when `pid` has closed, and comes back if it fails.
pub fn watch(pid: u32, hidden: bool) {
	let Some(home) = home() else { return };
	let version = fs::read_to_string(home.join("klips.new.txt")).ok();
	let version = version.as_deref().and_then(|n| read_note(n, KEY));
	let shown = version.map(|(version, _)| popup::updating(version));
	unsafe {
		let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
		if !process.is_null() {
			WaitForSingleObject(process, 120_000);
			CloseHandle(process);
		}
	}
	let [exe, old, note] = ["klips.exe", "klips.old.exe", "klips.new.txt"].map(|n| home.join(n));
	if runs(start(&exe, hidden).arg("--updated"), hidden, shown) {
		let _ = fs::remove_file(note);
		return;
	}
	if let Some((version, _)) = (fs::read_to_string(&note).ok())
		.as_deref()
		.and_then(|n| read_note(n, KEY))
	{
		let _ = fs::write(home.join("klips.bad.txt"), version);
	}
	let _ = fs::remove_file(note);
	let _ = fs::remove_file(&exe);
	if fs::rename(&old, &exe).is_ok() {
		let _ = start(&exe, hidden).spawn();
	}
}

/// Still there after the trial, or closed by the user in the meantime.
fn runs(program: &mut Command, hidden: bool, mut shown: Option<Updating>) -> bool {
	let Ok(mut child) = program.spawn() else {
		return false;
	};
	let started = Instant::now();
	while started.elapsed() < TRIAL {
		match child.try_wait() {
			Ok(Some(status)) => return status.success(),
			_ => sleep(Duration::from_millis(200)),
		}
		if shown.is_some() && is_open(&child, hidden) {
			shown = None;
		}
	}
	true
}

/// Its window can be seen, or it sits next to the clock and listens.
fn is_open(program: &Child, hidden: bool) -> bool {
	if hidden {
		return unsafe { WaitForInputIdle(program.as_raw_handle(), 0) } == 0;
	}
	let (mut window, title) = (null_mut(), wide("Klips"));
	loop {
		unsafe {
			window = FindWindowExW(null_mut(), window, null(), title.as_ptr());
			if window.is_null() {
				return false;
			}
			let mut owner = 0;
			GetWindowThreadProcessId(window, &mut owner);
			if owner == program.id() && IsWindowVisible(window) != 0 {
				return true;
			}
		}
	}
}

fn start(exe: &Path, hidden: bool) -> Command {
	let mut command = Command::new(exe);
	if hidden {
		command.arg("--hidden");
	}
	command
}

fn number(version: &str) -> Option<[u32; 3]> {
	let parts: Result<Vec<u32>, _> = version.split('.').map(str::parse).collect();
	parts.ok()?.try_into().ok()
}

/// "klips <version> <sha256 of the file> <signature of the three words before>", when the signature is right.
fn read_note<'a>(note: &'a str, key: &str) -> Option<(&'a str, &'a str)> {
	let (signed, signature) = note.trim().rsplit_once(' ')?;
	let words: Vec<&str> = signed.split(' ').collect();
	let ["klips", version, hash] = words[..] else {
		return None;
	};
	number(version)?;
	is_signed(signed, &bytes(signature)?, &bytes(key)?).then_some((version, hash))
}

fn bytes(hex: &str) -> Option<Vec<u8>> {
	(hex.is_ascii() && hex.len().is_multiple_of(2)).then_some(())?;
	(0..hex.len())
		.step_by(2)
		.map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
		.collect()
}

fn digest(data: &[u8]) -> [u8; 32] {
	let mut out = [0; 32];
	let status = unsafe {
		BCryptHash(
			BCRYPT_SHA256_ALG_HANDLE,
			null(),
			0,
			data.as_ptr(),
			data.len() as u32,
			out.as_mut_ptr(),
			32,
		)
	};
	assert_eq!(status, 0, "BCryptHash");
	out
}

fn sha256(data: &[u8]) -> String {
	digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// ECDSA on P-256. The key is X and Y, the signature R and S, each 32 bytes.
fn is_signed(text: &str, signature: &[u8], key: &[u8]) -> bool {
	if signature.len() != 64 || key.len() != 64 {
		return false;
	}
	let mut blob = Vec::from(BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
	blob.extend(32u32.to_le_bytes());
	blob.extend(key);
	let hash = digest(text.as_bytes());
	unsafe {
		let mut handle = null_mut();
		let read = BCryptImportKeyPair(
			BCRYPT_ECDSA_P256_ALG_HANDLE,
			null_mut(),
			BCRYPT_ECCPUBLIC_BLOB,
			&mut handle,
			blob.as_ptr(),
			blob.len() as u32,
			0,
		);
		if read != 0 {
			return false;
		}
		let right =
			BCryptVerifySignature(handle, null(), hash.as_ptr(), 32, signature.as_ptr(), 64, 0)
				== 0;
		BCryptDestroyKey(handle);
		right
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	// A key made only for this test.
	const KEY: &str = "a52f74bb47b4ccf834e659b4f5599057774e7376528e44d280575ad286786af162e2ebbf16a91fba10e971e106c5cfcc5664ce60aeca19ad6803897f93014e89";
	const NOTE: &str = "klips 99.10.0 ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad 9668bdcf36063604803dd93ee391dd68a19c6b5634666347b451a5a24c5f8bd452f18b166713fa893c04b1450b23ccc6ee4b4c990ac58936cbd7a27502b745b9";

	#[test]
	fn only_our_own_notes_count() {
		let hash = sha256(b"abc");
		assert!(hash.starts_with("ba7816bf"));
		assert_eq!(read_note(NOTE, KEY), Some(("99.10.0", hash.as_str())));
		assert_eq!(read_note(&format!("{NOTE}\r\n"), KEY).unwrap().0, "99.10.0");
		assert_eq!(read_note(&NOTE.replace("99.10", "99.11"), KEY), None);
		assert_eq!(read_note(&NOTE.replace("ba78", "ba79"), KEY), None);
		assert_eq!(read_note(&NOTE[..NOTE.len() - 2], KEY), None);
		assert_eq!(read_note(NOTE, super::KEY), None);
		assert_eq!(read_note("<!doctype html> ąę", KEY), None);
		assert_eq!(read_note("", KEY), None);
	}

	#[test]
	fn versions_are_numbers() {
		assert!(number("0.10.0") > number("0.9.12"));
		assert_eq!(number("1.0"), None);
		assert_eq!(number("1.0.0.0"), None);
		assert_eq!(number("1.0.x"), None);
	}
}
