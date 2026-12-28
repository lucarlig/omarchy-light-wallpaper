//! What the shell asks for, a line at a time.

use std::time::Duration;

#[derive(Clone)]
pub struct Request {
    pub id: u64,
    pub path: String,
    /// How long the change takes; at once without it.
    pub reveal: Option<Duration>,
}

pub enum Line {
    Draw(Request),
    /// Have this picture ready, a request for it is about to come.
    Prepare(String),
    Forget,
    /// Something else draws the wallpaper until the next request.
    Hide,
    Frame(Border),
}

/// A border around the desktop, over the picture.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Border {
    /// In the units of the compositor.
    pub width: u32,
    /// Blue, green, red and alpha, with the alpha already in the other three.
    pub color: [u8; 4],
}

/// Such as `48 ff101315`: the width, then alpha, red, green and blue.
fn frame(text: &str) -> Option<Border> {
    let (width, color) = text.split_once(' ')?;
    if color.len() != 8 {
        return None;
    }
    let [blue, green, red, alpha] = u32::from_str_radix(color, 16).ok()?.to_le_bytes();
    let shown = |part: u8| ((u16::from(part) * u16::from(alpha) + 127) / 255) as u8;
    let color = [shown(blue), shown(green), shown(red), alpha];
    // A wider one would leave nothing of the desktop.
    Some(Border { width: width.parse::<u32>().ok()?.min(1000), color })
}

/// The path is the rest of the line, spaces and all.
fn parse(line: &str) -> Option<Line> {
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let whole = |path: &str| path.starts_with('/').then(|| path.to_string());
    match word {
        "show" => {
            let (id, path) = rest.split_once(' ')?;
            Some(Line::Draw(Request { id: id.parse().ok()?, path: whole(path)?, reveal: None }))
        }
        "reveal" => {
            let (id, rest) = rest.split_once(' ')?;
            let (time, path) = rest.split_once(' ')?;
            // Nobody wants to wait longer, and a wrong number must not hang.
            let time = Duration::from_millis(time.parse::<u64>().ok()?.min(10_000));
            let reveal = Some(time).filter(|time| !time.is_zero());
            Some(Line::Draw(Request { id: id.parse().ok()?, path: whole(path)?, reveal }))
        }
        "prepare" => whole(rest).map(Line::Prepare),
        "forget" => Some(Line::Forget),
        "hide" if rest.is_empty() => Some(Line::Hide),
        "frame" => frame(rest).map(Line::Frame),
        _ => None,
    }
}

/// Collects what was read until a line is whole.
#[derive(Default)]
pub struct Input(Vec<u8>);

impl Input {
    pub fn add(&mut self, bytes: &[u8]) -> Vec<Line> {
        self.0.extend_from_slice(bytes);
        let Some(end) = self.0.iter().rposition(|byte| *byte == b'\n') else {
            return Vec::new();
        };
        let lines: Vec<u8> = self.0.drain(..=end).collect();
        String::from_utf8_lossy(&lines).lines().filter_map(parse).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(line: &Line) -> String {
        match line {
            Line::Draw(Request { id, path, reveal }) => {
                format!("{id} {path} {}", reveal.map_or(0, |time| time.as_millis()))
            }
            Line::Prepare(path) => format!("prepare {path}"),
            Line::Forget => "forget".into(),
            Line::Hide => "hide".into(),
            Line::Frame(Border { width, color }) => format!("frame {width} {color:?}"),
        }
    }

    #[test]
    fn lines_are_understood() {
        for (line, meaning) in [
            ("show 7 /home/me/My pictures/a b.png", "7 /home/me/My pictures/a b.png 0"),
            ("reveal 8 840 /a b", "8 /a b 840"),
            ("reveal 8 0 /a", "8 /a 0"),
            ("reveal 8 99999999 /a", "8 /a 10000"),
            ("prepare /a b", "prepare /a b"),
            ("forget", "forget"),
            ("hide", "hide"),
            ("frame 48 ff102030", "frame 48 [48, 32, 16, 255]"),
            ("frame 0 00000000", "frame 0 [0, 0, 0, 0]"),
            ("frame 9999 80ff0000", "frame 1000 [0, 0, 128, 128]"),
        ] {
            assert_eq!(parse(line).as_ref().map(told).as_deref(), Some(meaning), "{line}");
        }
    }

    #[test]
    fn nonsense_is_left_out() {
        for line in [
            "",
            "show",
            "show 7",
            "show x /a",
            "show 7 a.png",
            "hide 7 /a",
            "show -1 /a",
            "reveal 8 /a",
            "reveal 8 x /a",
            "reveal 8 840",
            "prepare",
            "prepare a",
            "Show 7 /a",
            "frame",
            "frame 48",
            "frame 48 102030",
            "frame -1 ff102030",
            "frame 48 xx102030",
        ] {
            assert!(parse(line).is_none(), "{line}");
        }
    }

    #[test]
    fn a_half_line_waits_for_its_end() {
        let mut input = Input::default();
        let lines = input.add(b"show 1 /a\nnonsense\nforget\nshow 3 /c");
        assert_eq!(lines.iter().map(told).collect::<Vec<_>>(), ["1 /a 0", "forget"]);
        assert!(input.add(b"d").is_empty());
        assert_eq!(input.add(b"\n").iter().map(told).collect::<Vec<_>>(), ["3 /cd 0"]);
    }
}
