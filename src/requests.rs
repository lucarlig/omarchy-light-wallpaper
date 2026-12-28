//! What the shell asks for, a line at a time.

use std::time::Duration;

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
    /// Show nothing until the next request.
    Hide,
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
