//! What the editor can do to a clip, as arguments for ffmpeg.

use serde::Deserialize;
use std::path::Path;

#[derive(Clone, Deserialize)]
pub struct Edit {
	/// Seconds to keep, in order.
	parts: Vec<(f64, f64)>,
	speed: f64,
	/// Percent.
	volume: u32,
	shape: Shape,
	/// Where the shape sits when it is narrower than the picture: 0 is left, 1 is right.
	place: f64,
	/// Sound tracks to leave out: 1 is the first one after the mix of everything.
	#[serde(default)]
	silent: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Shape {
	Original,
	Tall,
	Square,
}

impl Edit {
	/// Everything here comes from the page and ends up in a command line.
	pub fn is_sane(&self) -> bool {
		!self.parts.is_empty()
			&& self.parts.len() <= 50
			&& self
				.parts
				.iter()
				.all(|(a, b)| *a >= 0.0 && b > a && b.is_finite())
			&& (0.25..=4.0).contains(&self.speed)
			&& self.volume <= 200
			&& (0.0..=1.0).contains(&self.place)
	}

	/// Every part is its own input, so ffmpeg jumps over what is cut out.
	pub fn arguments(&self, file: &Path, tracks: usize) -> Vec<String> {
		let mut out = Vec::new();
		let mut graph = String::new();
		for (i, (from, to)) in self.parts.iter().enumerate() {
			out.extend([
				"-ss".into(),
				from.to_string(),
				"-t".into(),
				(to - from).to_string(),
			]);
			out.extend(["-i".into(), file.to_string_lossy().into_owned()]);
			graph += &format!("[{i}:v:0]");
			graph.extend((0..tracks).map(|t| format!("[{i}:a:{t}]")));
		}
		graph += &format!("concat=n={}:v=1:a={tracks}[pv]", self.parts.len());
		graph.extend((0..tracks).map(|t| format!("[pa{t}]")));

		graph += ";[pv]";
		let ratio = match self.shape {
			Shape::Original => None,
			Shape::Tall => Some("9/16"),
			Shape::Square => Some("1"),
		};
		if let Some(ratio) = ratio {
			// Encoders want even sizes.
			graph += &format!(
				"crop=w='trunc(min(iw,ih*{ratio})/2)*2':h=ih:x='(iw-ow)*{}':y=0,",
				self.place
			);
		}
		if self.speed != 1.0 {
			// The rate is set again, otherwise a fast clip has more pictures a second than the original.
			graph += &format!("setpts=PTS/{},fps=source_fps,", self.speed);
		}
		graph += "setsar=1[v]";
		let mut from = "pa";
		if tracks > 1 && !self.silent.is_empty() {
			// The mix is made again from what is left. A silent track stays, so the order of the tracks never changes.
			graph += ";[pa0]anullsink";
			for t in 1..tracks {
				let on = !self.silent.contains(&t) as u8;
				graph += &format!(";[pa{t}]volume={on},asplit[left{t}][mix{t}]");
			}
			graph += ";";
			graph.extend((1..tracks).map(|t| format!("[mix{t}]")));
			graph += &format!("amix=inputs={}:normalize=0[left0]", tracks - 1);
			from = "left";
		}
		for t in 0..tracks {
			graph += &format!(";[{from}{t}]volume={}", self.volume as f64 / 100.0);
			if self.speed != 1.0 {
				// atempo goes down to 0.5, so slower takes two steps.
				if self.speed < 0.5 {
					graph += ",atempo=0.5";
				}
				let rest = if self.speed < 0.5 {
					self.speed / 0.5
				} else {
					self.speed
				};
				graph += &format!(",atempo={rest}");
			}
			graph += &format!("[a{t}]");
		}
		out.extend(["-filter_complex".into(), graph, "-map".into(), "[v]".into()]);
		for t in 0..tracks {
			out.extend(["-map".into(), format!("[a{t}]")]);
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn cuts_the_middle_out() {
		let edit = Edit {
			parts: vec![(1.0, 2.0), (3.5, 5.0)],
			speed: 2.0,
			volume: 50,
			shape: Shape::Tall,
			place: 0.5,
			silent: vec![],
		};
		assert!(edit.is_sane());
		let line = edit.arguments(Path::new("a.mp4"), 1).join(" ");
		assert!(line.starts_with("-ss 1 -t 1 -i a.mp4 -ss 3.5 -t 1.5 -i a.mp4 "));
		assert!(line.contains("[0:v:0][0:a:0][1:v:0][1:a:0]concat=n=2:v=1:a=1[pv][pa0];"));
		assert!(line.contains("[pa0]volume=0.5,atempo=2[a0]"));
		let no_mic = Edit {
			silent: vec![2],
			..edit.clone()
		};
		let line = no_mic.arguments(Path::new("a.mp4"), 4).join(" ");
		assert!(
			line.contains("[pa1]volume=1,asplit[left1][mix1];[pa2]volume=0,asplit[left2][mix2];")
		);
		assert!(
			line.contains("[mix1][mix2][mix3]amix=inputs=3:normalize=0[left0];[left0]volume=0.5")
		);
		let line = no_mic.arguments(Path::new("a.mp4"), 1).join(" ");
		assert!(!line.contains("amix"));
		let slow = Edit {
			speed: 0.25,
			..edit.clone()
		};
		let line = slow.arguments(Path::new("a.mp4"), 1).join(" ");
		assert!(line.contains(",atempo=0.5,atempo=0.5[a0]"));
		for parts in [vec![], vec![(2.0, 1.0)], vec![(0.0, f64::INFINITY)]] {
			assert!(
				!Edit {
					parts,
					..edit.clone()
				}
				.is_sane()
			);
		}
		assert!(
			!Edit {
				speed: f64::NAN,
				..edit
			}
			.is_sane()
		);
	}
}
