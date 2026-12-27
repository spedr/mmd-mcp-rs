//! Checks lip-sync files. MMD writes the text of a song to a file and looks for one line
//! after the other in it. It loops forever if one is missing, and trusts what it finds.
//! So this follows the same steps.

use anyhow::{Context, Result, bail, ensure};

use crate::check::Reader;

pub(crate) fn check(bytes: &[u8]) -> Result<()> {
    let text = text(&mut Reader(bytes))?;
    let mut lines = Lines::new(&text);
    lines.find(b"[EventList]")?;
    // The first event is the singer.
    lines.next()?;
    lines.next()?;
    let mut notes = 0;
    while position(lines.current, b"=ID#").is_some() {
        notes += 1;
        lines.next()?;
    }

    // MMD would take the line that names the only lyric for the lyric itself.
    ensure!(notes != 1, "MMD crashes on songs with a single note; add another one");

    let mut lines = Lines::new(&text);
    lines.find(b"[EventList]")?;
    for _ in 0..=notes {
        lines.next()?;
    }
    let mut handles = Vec::new();
    for note in 1..=notes {
        lines.find(format!("[ID#{note:04}]").as_bytes())?;
        lines.find(b"Length=")?;
        lines.find(b"LyricHandle=")?;
        let start = position(lines.current, b"=").map_or(0, |at| at + 1);
        let handle = &lines.current[start..];
        ensure!(handle.len() < 10, "note {note} has a wrong lyric handle");
        handles.push(&handle[..handle.len().min(6)]);
    }
    for (note, handle) in (1..).zip(handles) {
        lines.find(handle)?;
        lines.next()?;
        lyric(lines.current)
            .with_context(|| format!("MMD cannot read the lyric of note {note}"))?;
    }
    Ok(())
}

/// Checks a line like `L0="a","a",0.0`, for which MMD has buffers of 8 and 6 bytes.
fn lyric(line: &[u8]) -> Result<()> {
    let end = position(line, b"\",\"").context("it is missing")?;
    let start = position(&line[..end], b"\"").context("it is missing")? + 1;
    let lyric = &line[start..end];
    ensure!(lyric.len() < 8, "it has more than 7 bytes; split the word into syllables");
    ensure!(!lyric.contains(&b'%'), "it contains a %");
    let phonemes = &line[end + 3..];
    if !matches!(phonemes.get(1), Some(b'"' | b'\\')) {
        let first = position(phonemes, b" ").unwrap_or(0);
        ensure!(first < 6, "a phoneme has more than 5 bytes");
    }
    Ok(())
}

fn position(line: &[u8], text: &[u8]) -> Option<usize> {
    line.windows(text.len()).position(|part| part == text)
}

struct Lines<'a> {
    rest: &'a [u8],
    current: &'a [u8],
}

impl<'a> Lines<'a> {
    const fn new(text: &'a [u8]) -> Self {
        Self { rest: text, current: &[] }
    }

    /// Reads a line, or as much of it as fits in MMD's buffer.
    fn next(&mut self) -> Result<()> {
        ensure!(!self.rest.is_empty(), "the song data is incomplete");
        let end = self.rest.iter().position(|&byte| byte == b'\n').map_or(usize::MAX, |at| at + 1);
        (self.current, self.rest) = self.rest.split_at(end.min(255).min(self.rest.len()));
        Ok(())
    }

    /// Goes to the next line with a text, which may be the current one.
    fn find(&mut self, text: &[u8]) -> Result<()> {
        while position(self.current, text).is_none() {
            self.next()?;
        }
        Ok(())
    }
}

/// The text events of all tracks. Knows the same events as MMD.
fn text(file: &mut Reader<'_>) -> Result<Vec<u8>> {
    let header = file.take(14)?;
    ensure!(header.starts_with(b"MThd"), "the header is wrong");
    let mut text = Vec::new();
    for _ in 0..u16::from_be_bytes([header[10], header[11]]) {
        file.take(8)?;
        loop {
            while file.u8()? > 0x7f {}
            match file.u8()? {
                0x80..=0x9f | 0xb0..=0xbf => drop(file.take(2)?),
                0xff => {
                    let kind = file.u8()?;
                    let length = file.u8()?;
                    let data = file.take(length)?;
                    match kind {
                        // Each text starts with its number, such as "DM:0000:".
                        0x01 => text.extend(data.get(8..).context("a text event is wrong")?),
                        0x2f => break,
                        0x00 | 0x02..=0x05 | 0x51 | 0x58 | 0x59 => {}
                        _ => bail!("it is not from VOCALOID 2"),
                    }
                }
                _ => bail!("it is not from VOCALOID 2, or has SysEx events, which MMD refuses"),
            }
        }
        text.push(b'\n');
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(lyrics: &[&str]) -> Vec<u8> {
        let mut text = "[EventList]\n0=ID#0000\n".to_owned();
        let numbered = || (1..).zip(lyrics);
        text.extend(numbered().map(|(note, _)| format!("{note}=ID#{note:04}\n")));
        text += "9=EOS\n[ID#0000]\nType=Singer\n";
        text.extend(
            numbered()
                .map(|(note, _)| format!("[ID#{note:04}]\nLength=480\nLyricHandle=h#{note:04}\n")),
        );
        text.extend(
            numbered()
                .map(|(note, lyric)| format!("[h#{note:04}]\nL0=\"{lyric}\",\"a\",0.0,64,0,0\n")),
        );
        let mut file = b"MThd\0\0\0\x06\0\x01\0\x01\x01\xe0MTrk\0\0\0\0".to_vec();
        for part in text.as_bytes().chunks(100) {
            file.extend([0, 0xff, 1, part.len() as u8 + 8]);
            file.extend(b"DM:0000:");
            file.extend(part);
        }
        file.extend([0, 0xff, 0x2f, 0]);
        file
    }

    #[test]
    fn songs_that_break_mmd_are_refused() {
        check(&song(&["la", "compute"])).unwrap();
        check(&song(&[])).unwrap();
        for lyrics in [&["la"][..], &["la", "computer"], &["la", "%n"]] {
            assert!(check(&song(lyrics)).is_err(), "{lyrics:?}");
        }
        let mut other = song(&["la", "la"]);
        let at = position(&other, b"Length=").unwrap();
        other[at] = b'l';
        assert!(check(&other).is_err());
    }
}
