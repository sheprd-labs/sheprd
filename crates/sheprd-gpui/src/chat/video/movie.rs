//! How long an MP4 or QuickTime file plays and whether it is stored turned,
//! read from its headers alone. The file is untrusted: every size is checked
//! against the box it is in, and the boxes read are counted.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::Duration,
};

/// Boxes looked at before giving up.
const MAX_BOXES: usize = 4096;
/// No clip in a chat is longer.
const MAX_LENGTH: f64 = 7. * 24. * 3600.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Movie {
    pub(crate) length: Option<Duration>,
    /// Its picture is stored turned or mirrored, as phones record.
    pub(crate) turned: bool,
}

/// `None` for a file that is not one of those.
pub(crate) fn read(path: &Path) -> Option<Movie> {
    let file = File::open(path).ok()?;
    let end = file.metadata().ok()?.len();
    parse(file, end)
}

fn parse(source: impl Read + Seek, end: u64) -> Option<Movie> {
    let mut boxes = Boxes {
        source,
        left: MAX_BOXES,
    };
    let (start, end) = boxes.find(0, end, b"moov")?;
    let mut movie = Movie::default();
    let mut at = start;
    while let Some(child) = boxes.next(at, end) {
        match &child.kind {
            b"mvhd" => movie.length = boxes.head::<32>(&child).and_then(|head| length(&head)),
            b"trak" => {
                if let Some((start, end)) = boxes.find(child.start, child.end, b"tkhd") {
                    let track = Child {
                        kind: *b"tkhd",
                        start,
                        end,
                    };
                    movie.turned |= boxes.head::<92>(&track).is_some_and(|head| turned(&head));
                }
            }
            _ => {}
        }
        at = child.end;
    }
    Some(movie)
}

struct Child {
    kind: [u8; 4],
    /// Its content, without the header.
    start: u64,
    end: u64,
}

struct Boxes<S> {
    source: S,
    left: usize,
}

impl<S: Read + Seek> Boxes<S> {
    fn next(&mut self, at: u64, end: u64) -> Option<Child> {
        self.left = self.left.checked_sub(1)?;
        let mut head = [0; 8];
        self.source.seek(SeekFrom::Start(at)).ok()?;
        self.source.read_exact(&mut head).ok()?;
        let [a, b, c, d, kind @ ..] = head;
        let (size, header) = match u32::from_be_bytes([a, b, c, d]) {
            0 => (end.checked_sub(at)?, 8),
            1 => {
                let mut large = [0; 8];
                self.source.read_exact(&mut large).ok()?;
                (u64::from_be_bytes(large), 16)
            }
            size => (u64::from(size), 8),
        };
        let stop = at.checked_add(size)?;
        (size >= header && stop <= end).then_some(Child {
            kind,
            start: at + header,
            end: stop,
        })
    }

    fn find(&mut self, mut at: u64, end: u64, kind: &[u8; 4]) -> Option<(u64, u64)> {
        loop {
            let child = self.next(at, end)?;
            if child.kind == *kind {
                return Some((child.start, child.end));
            }
            at = child.end;
        }
    }

    /// The first bytes of `child`, zeros past its end.
    fn head<const N: usize>(&mut self, child: &Child) -> Option<[u8; N]> {
        let mut head = [0; N];
        let held = usize::try_from(child.end - child.start).map_or(N, |size| size.min(N));
        self.source.seek(SeekFrom::Start(child.start)).ok()?;
        self.source.read_exact(head.get_mut(..held)?).ok()?;
        Some(head)
    }
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn length(mvhd: &[u8]) -> Option<Duration> {
    let (scale, units) = if *mvhd.first()? == 1 {
        let high = u64::from(word(mvhd, 24)?);
        (word(mvhd, 20)?, high << 32 | u64::from(word(mvhd, 28)?))
    } else {
        (word(mvhd, 12)?, u64::from(word(mvhd, 16)?))
    };
    // Display only, so the rounding of a huge value does not matter.
    let seconds = units as f64 / f64::from(scale);
    (seconds > 0. && seconds <= MAX_LENGTH).then(|| Duration::from_secs_f64(seconds))
}

fn turned(tkhd: &[u8]) -> bool {
    let matrix = if tkhd.first() == Some(&1) { 52 } else { 40 };
    let value = |index: usize| word(tkhd, matrix + index * 4).unwrap_or(0) as i32;
    // A track without a width, such as sound, has no picture to turn.
    let shown = value(9) != 0;
    shown && (value(1) != 0 || value(3) != 0 || value(0) < 0 || value(4) < 0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{Movie, parse};
    use std::{io::Cursor, path::Path, time::Duration};

    fn boxed(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let size = u32::try_from(content.len() + 8).unwrap();
        [&size.to_be_bytes()[..], kind, content].concat()
    }

    fn mvhd(scale: u32, units: u32) -> Vec<u8> {
        let mut head = vec![0; 100];
        head[12..16].copy_from_slice(&scale.to_be_bytes());
        head[16..20].copy_from_slice(&units.to_be_bytes());
        boxed(b"mvhd", &head)
    }

    fn track(version: u8, matrix: [i32; 4], width: u32) -> Vec<u8> {
        // Version 1 holds its three times in eight bytes each.
        let more = if version == 1 { 12 } else { 0 };
        let mut head = vec![0; 84 + more];
        head[0] = version;
        let head_from = 40 + more;
        for (index, value) in [0, 1, 3, 4].into_iter().zip(matrix) {
            head[head_from + index * 4..head_from + 4 + index * 4]
                .copy_from_slice(&(value << 16).to_be_bytes());
        }
        head[76 + more..80 + more].copy_from_slice(&(width << 16).to_be_bytes());
        boxed(b"trak", &boxed(b"tkhd", &head))
    }

    fn movie(content: &[Vec<u8>]) -> Option<Movie> {
        let file = [
            boxed(b"ftyp", b"isom"),
            boxed(b"mdat", &[7; 50]),
            boxed(b"moov", &content.concat()),
        ]
        .concat();
        let end = file.len() as u64;
        parse(Cursor::new(file), end)
    }

    #[test]
    fn the_length_and_turn_come_from_the_headers() {
        let upright = movie(&[mvhd(600, 14_100), track(0, [1, 0, 0, 1], 1920)]).unwrap();
        assert_eq!(upright.length, Some(Duration::from_millis(23_500)));
        assert!(!upright.turned);
        let sound = movie(&[mvhd(600, 600), track(0, [0, 1, -1, 0], 0)]).unwrap();
        assert!(!sound.turned);
        for matrix in [[0, 1, -1, 0], [-1, 0, 0, -1], [-1, 0, 0, 1]] {
            for version in [0, 1] {
                let turned = movie(&[track(version, matrix, 1920)]).unwrap().turned;
                assert!(turned, "{matrix:?} in version {version}");
            }
        }
        assert!(!movie(&[track(1, [1, 0, 0, 1], 1920)]).unwrap().turned);
    }

    #[test]
    fn broken_files_end_the_reading() {
        assert_eq!(movie(&[mvhd(0, 5)]).unwrap().length, None);
        assert_eq!(movie(&[boxed(b"mvhd", &[])]).unwrap().length, None);
        for bytes in [
            &b""[..],
            b"\0\0\0\x04moov",
            b"\0\0\0\x01moov\xff\xff\xff\xff\xff\xff\xff\xff",
            b"\x7f\xff\xff\xffmoov",
        ] {
            assert_eq!(parse(Cursor::new(bytes), bytes.len() as u64), None);
        }
        let empties = boxed(b"free", &[]).repeat(super::MAX_BOXES + 1);
        let end = empties.len() as u64;
        assert_eq!(parse(Cursor::new(empties), end), None);
    }

    #[test]
    fn a_recorded_clip_has_a_length() {
        let clip = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/attachments/Video walkthrough.mp4"); // i18n: data
        assert!(super::read(&clip).unwrap().length.is_some());
    }
}
