//! XTI trace port (0x2010_0000). Each 4 KB page is a channel; page 0xFD ends a message.
//! The firmware's own debug text comes out here.

use std::collections::BTreeMap;

#[derive(Default)]
pub struct Xti {
    open: BTreeMap<u8, Vec<u8>>,
    /// Finished messages: channel and text.
    pub messages: Vec<(u8, String)>,
    /// Copy messages to standard error as they arrive.
    pub echo: bool,
}

impl Xti {
    pub fn write(&mut self, at: u32, v: u32, size: u32) {
        let channel = (at >> 12) as u8;
        if at >= 0xf_d000 {
            let ended = v as u8;
            if let Some(bytes) = self.open.remove(&ended) {
                self.finish(ended, &bytes);
            }
            return;
        }
        let message = self.open.entry(channel).or_default();
        if message.len() < 4096 {
            message.extend_from_slice(&v.to_le_bytes()[..size as usize]);
        }
    }

    fn finish(&mut self, channel: u8, bytes: &[u8]) {
        let text = decode(bytes);
        if self.echo {
            eprintln!("[{channel:02x}] {text}");
        }
        self.messages.push((channel, text));
    }
}

fn decode(bytes: &[u8]) -> String {
    let string = |b: &[u8]| -> (String, usize) {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        (b[..end].iter().map(|&c| if (32..127).contains(&c) || c == b'\n' { c as char } else { '.' }).collect(), end + 1)
    };
    match bytes {
        [0xc7, rest @ ..] => {
            let (format, used) = string(rest);
            expand(&format, rest.get(used..).unwrap_or(&[]), string)
        }
        [0xc3, rest @ ..] => string(rest).0,
        _ => {
            let hex: String = bytes.iter().take(64).map(|b| format!("{b:02x}")).collect();
            format!("<{} bytes> {hex}", bytes.len())
        }
    }
}

/// printf with raw argument bytes, as the trace receiver would do it.
fn expand(format: &str, mut args: &[u8], string: impl Fn(&[u8]) -> (String, usize)) -> String {
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    let mut take = |n: usize| {
        let (head, tail) = args.split_at(n.min(args.len()));
        args = tail;
        let mut b = [0u8; 8];
        b[..head.len()].copy_from_slice(head);
        b
    };
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut spec = String::new();
        let kind = loop {
            match chars.next() {
                Some(c @ ('0'..='9' | '.' | '-' | '+' | ' ' | '#')) => spec.push(c),
                Some('l' | 'h') => {}
                other => break other,
            }
        };
        let width: usize = spec.trim_start_matches(['-', '+', '#', ' ']).split('.').next().unwrap_or("").parse().unwrap_or(0);
        let zero = spec.starts_with('0');
        let word = |b: [u8; 8]| u32::from_le_bytes(b[..4].try_into().unwrap());
        match kind {
            Some('%') => out.push('%'),
            Some('d' | 'i') => out += &format!("{:width$}", word(take(4)) as i32),
            Some('u') => out += &format!("{:width$}", word(take(4))),
            Some('x') if zero => out += &format!("{:0width$x}", word(take(4))),
            Some('x') => out += &format!("{:width$x}", word(take(4))),
            Some('X' | 'p') if zero => out += &format!("{:0width$X}", word(take(4))),
            Some('X' | 'p') => out += &format!("{:width$X}", word(take(4))),
            Some('c') => out.push(take(1)[0] as char),
            Some('f' | 'e' | 'g') => {
                // Doubles arrive high word first.
                let b = take(8);
                let bits = (word(b) as u64) << 32 | u32::from_le_bytes(b[4..].try_into().unwrap()) as u64;
                let digits = spec.split('.').nth(1).and_then(|p| p.parse().ok()).unwrap_or(6);
                out += &format!("{:width$.digits$}", f64::from_bits(bits));
            }
            Some('s') => {
                drop(take);
                let (s, used) = string(args);
                args = args.get(used..).unwrap_or(&[]);
                out += &format!("{s:>width$}");
                return out + &expand(&chars.collect::<String>(), args, string);
            }
            Some(other) => out.push(other),
            None => out.push('%'),
        }
    }
    out
}

crate::state::state!(Xti { open } skip { messages, echo });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_messages() {
        let mut x = Xti::default();
        x.write(0xef000, 0xc7, 1);
        for b in b"%s v%d.%02X %1.1lf\0ab\0" {
            x.write(0xef000, *b as u32, 1);
        }
        let d = 2.5f64.to_bits();
        for w in [7, 0xa, (d >> 32) as u32, d as u32] {
            x.write(0xef000, w, 4);
        }
        x.write(0xfd800, 0xef, 1);
        assert_eq!(x.messages, [(0xef, "ab v7.0A 2.5".to_string())]);
    }
}
