//! Splits a question into tokens the way the model was trained: characters are
//! joined to longer and longer pieces, the most common ones first (byte pair
//! encoding of SentencePiece).

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};

/// Spaces are a visible character of the vocabulary.
const SPACE: &str = "\u{2581}";
/// Pieces that no joining makes, such as single characters.
const NEVER: u32 = u32::MAX;

/// All pieces with their number and the order of joining.
pub struct Pieces {
    known: HashMap<Box<str>, (u32, u32)>,
    /// Characters outside of the vocabulary are written as bytes.
    bytes: [u32; 256],
}

impl Pieces {
    /// The file has an entry for each token: order (4 bytes), length (2 bytes)
    /// and the text.
    pub fn open(file: &Path) -> Result<Self> {
        let all = std::fs::read(file).with_context(|| format!("cannot read {}", file.display()))?;
        Self::parse(&all).with_context(|| format!("{} is damaged", file.display()))
    }

    fn parse(mut rest: &[u8]) -> Result<Self> {
        let mut known = HashMap::new();
        let mut number = 0;
        while !rest.is_empty() {
            let (order, more) = rest.split_first_chunk::<4>().context("an order is cut")?;
            let (length, more) = more.split_first_chunk::<2>().context("a length is cut")?;
            let length = usize::from(u16::from_le_bytes(*length));
            let (text, more) = more.split_at_checked(length).context("a text is cut")?;
            let text = std::str::from_utf8(text)?;
            known.insert(text.into(), (number, u32::from_le_bytes(*order)));
            number += 1;
            rest = more;
        }
        let mut bytes = [0; 256];
        for (byte, token) in bytes.iter_mut().enumerate() {
            let name = format!("<0x{byte:02X}>");
            // The tab has no such name, it is only a character.
            let itself = (byte as u8 as char).to_string();
            let entry = known
                .get(name.as_str())
                .or_else(|| known.get(itself.as_str()));
            *token = entry.with_context(|| format!("{name} is missing"))?.0;
        }
        Ok(Self { known, bytes })
    }

    pub fn count(&self) -> usize {
        self.known.len()
    }

    /// Meant for short texts: the time grows with the square of the length.
    pub fn split(&self, text: &str) -> Vec<u32> {
        let text = text.replace(' ', SPACE);
        // Neighbours are joined by leaving out the border between them.
        let mut starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        starts.push(text.len());
        loop {
            let joined = |w: &[usize]| self.known.get(&text[w[0]..w[2]]).map(|k| k.1);
            let orders = starts.windows(3).enumerate();
            let best = orders
                .filter_map(|(i, w)| Some((joined(w).filter(|o| *o != NEVER)?, i)))
                .min();
            let Some((_, place)) = best else { break };
            starts.remove(place + 1);
        }
        let mut tokens = Vec::new();
        for w in starts.windows(2) {
            let piece = &text[w[0]..w[1]];
            match self.known.get(piece) {
                Some((token, _)) => tokens.push(*token),
                None => tokens.extend(piece.bytes().map(|b| self.bytes[usize::from(b)])),
            }
        }
        tokens
    }
}

/// The table has a row for each token.
pub fn check(pieces: &Pieces, tokens: usize) -> Result<()> {
    ensure!(
        pieces.count() == tokens,
        "the vocabulary has {} tokens instead of {tokens}",
        pieces.count()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(pieces: &[(&str, u32)]) -> Vec<u8> {
        let name = |b| match b {
            9 => "\t".to_owned(),
            _ => format!("<0x{b:02X}>"),
        };
        let bytes: Vec<_> = (0..256).map(|b| (name(b), NEVER)).collect();
        let bytes = bytes.iter().map(|(text, order)| (text.as_str(), *order));
        let mut file = Vec::new();
        for (text, order) in bytes.chain(pieces.iter().copied()) {
            file.extend(order.to_le_bytes());
            file.extend((text.len() as u16).to_le_bytes());
            file.extend(text.as_bytes());
        }
        file
    }

    #[test]
    fn common_pieces_are_joined_first() {
        let file = file(&[
            ("a", NEVER),
            ("b", NEVER),
            ("c", NEVER),
            ("▁", NEVER),
            ("bc", 0),
            ("ab", 1),
            ("▁a", 2),
            ("abc", 3),
        ]);
        let pieces = Pieces::parse(&file).unwrap();
        assert_eq!(pieces.count(), 264);
        let split = |text| pieces.split(text);
        assert_eq!(split("ab"), [261]);
        // "bc" comes before "ab", then "a" and "bc" make "abc".
        assert_eq!(split("abc"), [263]);
        // The space takes the "a" before "bc" could.
        assert_eq!(split("a abc"), [256, 262, 260]);
        assert_eq!(split("aab"), [256, 261]);
        assert_eq!(split(""), [0; 0]);
        // An unknown character becomes its bytes.
        assert_eq!(split("é"), [0xc3, 0xa9]);
        assert_eq!(split("a\tb"), [256, 9, 257]);
        assert_eq!(split("aéb"), [256, 0xc3, 0xa9, 257]);
    }

    #[test]
    fn damaged_files_are_refused() {
        let file = file(&[("a", NEVER)]);
        assert!(Pieces::parse(&file).is_ok());
        assert!(Pieces::parse(&file[..file.len() - 1]).is_err());
        assert!(Pieces::parse(&file[..file.len() - 5]).is_err());
        assert!(Pieces::parse(&file[7..]).is_err());
        assert!(Pieces::parse(&[]).is_err());
    }
}
