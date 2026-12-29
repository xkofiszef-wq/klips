//! Links to clips: sends a copy to the server in `server/`, which shows it to anyone with the link.

use crate::settings::Settings;
use crate::system::{command, ffmpeg, say};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

/// shortcut: Cloudflare takes 100 MB in one request, send in parts when longer clips need links.
const BIGGEST: u64 = 95_000_000;

/// How long a link works, in milliseconds. The server decides with DAYS in `server/wrangler.jsonc`.
pub const LINK_LIFE: u64 = 3 * 24 * 60 * 60 * 1000;

pub fn create(settings: &Settings, file: &Path, title: &str, game: &str) -> Result<String, String> {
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
	let link = ask(
		settings,
		"PUT",
		&format!("{}/new", settings.link_server),
		Some(file),
		&more,
	)?;
	if !link.starts_with(&format!("{}/", settings.link_server)) {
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
		&& let Err(e) = ask(settings, "PUT", &format!("{link}.jpg"), Some(&picture), &[])
	{
		crate::system::log(&format!("no picture for the link: {e}"));
	}
	let _ = fs::remove_file(picture);
	Ok(link)
}

pub fn remove(settings: &Settings, link: &str) -> Result<(), String> {
	// The key goes to nobody else.
	if settings.link_server.is_empty() || !link.starts_with(&format!("{}/", settings.link_server)) {
		return Err(say(
			"This link is on another server.",
			"Ten link jest na innym serwerze.",
		)
		.into());
	}
	ask(settings, "DELETE", link, None, &[]).map(|_| ())
}

/// curl comes with Windows. The key goes in through its input, so other programs cannot see it.
fn ask(
	settings: &Settings,
	method: &str,
	to: &str,
	file: Option<&Path>,
	more: &[String],
) -> Result<String, String> {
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
	add(
		"header",
		&format!("Authorization: Bearer {}", settings.link_key),
	);
	more.iter().for_each(|h| add("header", h));
	if let Some(file) = file {
		add("upload-file", &file.to_string_lossy());
	}
	let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
	let mut curl = command(format!(r"{system}\System32\curl.exe"))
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
		Some((answer, _)) => Err(answer.trim().into()),
		None => Err(text),
	}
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
	#[test]
	fn titles_fit_in_a_header() {
		assert_eq!(super::escape("Żółw 1\r\n"), "%C5%BB%C3%B3%C5%82w%201%0D%0A");
	}
}
