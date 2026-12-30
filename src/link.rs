//! Links to clips: sends a copy to the server in `server/`, which shows it to anyone with the link.

use crate::settings::Settings;
use crate::system::{command, ffmpeg, say};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;
use std::ptr::null_mut;
use std::sync::Mutex;
use windows_sys::Win32::Security::Cryptography::{
	BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

/// shortcut: Cloudflare takes 100 MB in one request, send in parts when longer clips need links.
const BIGGEST: u64 = 95_000_000;

/// The page in `server/`. Tests build Klips with another one in KLIPS_SERVER.
const SERVER: &str = match option_env!("KLIPS_SERVER") {
	Some(address) => address,
	None => "https://klips-gg.pages.dev",
};

/// How long a link works, in milliseconds. The server decides with DAYS in `server/wrangler.jsonc`.
pub const LINK_LIFE: u64 = 3 * 24 * 60 * 60 * 1000;

pub fn create(settings: &Settings, file: &Path, title: &str, game: &str) -> Result<String, String> {
	if SERVER.is_empty() {
		return Err(say(
			"Links start working when the Klips page is online.",
			"Linki zadziałają, gdy strona Klipsa stanie w internecie.",
		)
		.into());
	}
	let size = fs::metadata(file).map_err(|e| e.to_string())?.len();
	if size > BIGGEST {
		return Err(say(
			"The clip is bigger than 95 MB. Cut it shorter first.",
			"Klip ma więcej niż 95 MB. Najpierw go skróć.",
		)
		.into());
	}
	let (width, height) = crate::library::probe(file).map_or((1280, 720), |d| (d.width, d.height));
	let more = [
		format!("X-Title: {}", escape(title)),
		format!("X-Game: {}", escape(game)),
		format!("X-Player: {}", escape(&settings.link_name)),
		format!("X-Width: {width}"),
		format!("X-Height: {height}"),
	];
	let link = ask("PUT", &format!("{}/new", SERVER), Some(file), &more)?;
	if !link.starts_with(&format!("{}/", SERVER)) {
		return Err(say(
			"The server gave a strange answer.",
			"Serwer odpowiedział coś dziwnego.",
		)
		.into());
	}
	// The link works without the picture too.
	let picture = std::env::temp_dir().join(format!("klips-{}.jpg", std::process::id()));
	let made = ffmpeg()
		.args(["-y", "-ss", "1", "-i"])
		.arg(file)
		.args(["-frames:v", "1", "-vf", "scale=1280:-2"])
		.arg(&picture)
		.status();
	if made.is_ok_and(|s| s.success())
		&& let Err(e) = ask("PUT", &format!("{link}.jpg"), Some(&picture), &[])
	{
		crate::system::log(&format!("no picture for the link: {e}"));
	}
	let _ = fs::remove_file(picture);
	Ok(link)
}

pub fn remove(link: &str) -> Result<(), String> {
	// The key goes to nobody else.
	if SERVER.is_empty() || !link.starts_with(&format!("{}/", SERVER)) {
		return Err(say(
			"This link is on another server.",
			"Ten link jest na innym serwerze.",
		)
		.into());
	}
	ask("DELETE", link, None, &[]).map(|_| ())
}

/// curl comes with Windows.
pub fn curl() -> std::process::Command {
	let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
	command(format!(r"{system}\System32\curl.exe"))
}

/// The key goes in through the input of curl, so other programs cannot see it.
fn ask(method: &str, to: &str, file: Option<&Path>, more: &[String]) -> Result<String, String> {
	let mut words = String::new();
	let mut add = |name: &str, value: &str| {
		let _ = writeln!(
			words,
			"{name} = \"{}\"",
			value.replace('\\', "\\\\").replace('"', "\\\"")
		);
	};
	add("url", to);
	add("request", method);
	add("header", &format!("Authorization: Bearer {}", key()?));
	more.iter().for_each(|h| add("header", h));
	if let Some(file) = file {
		add("upload-file", &file.to_string_lossy());
	}
	let mut curl = curl()
		.args([
			"-q",
			"-sS",
			"--connect-timeout",
			"15",
			"--speed-limit",
			"1000",
			"--speed-time",
			"30",
			"-w",
			"\n%{http_code}",
			"-K",
			"-",
		])
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.map_err(|e| e.to_string())?;
	curl.stdin
		.take()
		.unwrap()
		.write_all(words.as_bytes())
		.map_err(|e| e.to_string())?;
	let output = curl.wait_with_output().map_err(|e| e.to_string())?;
	if !output.status.success() {
		crate::system::log(&format!(
			"curl: {}",
			String::from_utf8_lossy(&output.stderr)
		));
		return Err(say("The server does not answer.", "Serwer nie odpowiada.").into());
	}
	let text = String::from_utf8_lossy(&output.stdout).into_owned();
	match text.rsplit_once('\n') {
		Some((answer, code)) if code.starts_with('2') => Ok(answer.trim().into()),
		Some((_, "507")) => Err(say(
			"The link server is full. Try again tomorrow.",
			"Serwer linków jest pełny. Spróbuj jutro.",
		)
		.into()),
		Some((_, "429")) => Err(say(
			"You have too many links. Delete one or wait until one ends.",
			"Masz za dużo linków. Usuń jeden albo poczekaj, aż któryś wygaśnie.",
		)
		.into()),
		Some((answer, _)) => Err(answer.trim().into()),
		None => Err(text),
	}
}

/// This copy of Klips proves with it that a link is its own.
fn key() -> Result<String, String> {
	static ONCE: Mutex<()> = Mutex::new(());
	let _one_at_a_time = ONCE.lock().unwrap();
	let file = crate::system::data_folder().join("link.key");
	if let Ok(key) = fs::read_to_string(&file)
		&& key.len() >= 32
	{
		return Ok(key);
	}
	let mut bytes = [0u8; 32];
	let status = unsafe {
		BCryptGenRandom(
			null_mut(),
			bytes.as_mut_ptr(),
			bytes.len() as u32,
			BCRYPT_USE_SYSTEM_PREFERRED_RNG,
		)
	};
	if status != 0 {
		return Err(format!("BCryptGenRandom {status}"));
	}
	let key = bytes.iter().fold(String::new(), |mut out, b| {
		let _ = write!(out, "{b:02x}");
		out
	});
	fs::write(file, &key).map_err(|e| e.to_string())?;
	Ok(key)
}

/// Percent signs for everything a header may not carry.
fn escape(text: &str) -> String {
	text.bytes().fold(String::new(), |mut out, b| {
		if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
			out.push(b as char);
		} else {
			let _ = write!(out, "%{b:02X}");
		}
		out
	})
}

#[cfg(test)]
mod tests {
	/// Run `wrangler pages dev --port 8799` in `server/` first, then set KLIPS_SERVER, KLIPS_DATA and KLIPS_CLIP.
	#[test]
	#[ignore = "needs the server"]
	fn a_link_comes_and_goes() {
		let settings = crate::settings::Settings {
			link_name: "gracz".into(),
			..Default::default()
		};
		let clip = std::env::var("KLIPS_CLIP").unwrap();
		let link = super::create(&settings, clip.as_ref(), "Strzał", "Minecraft").unwrap();
		println!("{link}");
		assert!(link.contains("/games/minecraft/clips/"));
		let page = crate::system::command("curl.exe")
			.args(["-s", &link])
			.output();
		let page = String::from_utf8(page.unwrap().stdout).unwrap();
		assert!(page.contains("Strzał") && page.contains("gracz · Minecraft"));
		super::remove(&link).unwrap();
	}

	#[test]
	fn titles_fit_in_a_header() {
		assert_eq!(super::escape("Żółw 1\r\n"), "%C5%BB%C3%B3%C5%82w%201%0D%0A");
	}
}
