use gem_encoding::encode_base64;
use qrcode::{Color, QrCode};

/// Renders a UTF-8 QR code using Unicode half-blocks (`▀`, `▄`, `█`, ` `) for compact terminal display.
pub fn render_qr_lines(payload: &str) -> Result<Vec<String>, String> {
    let code = QrCode::new(payload.as_bytes()).map_err(|error| format!("QR encoding error: {error}"))?;
    let width = code.width();
    let quiet = 1usize;
    let total = width + quiet * 2;
    let is_dark = |x: usize, y: usize| -> bool {
        if x < quiet || y < quiet || x >= width + quiet || y >= width + quiet {
            return false;
        }
        code[(x - quiet, y - quiet)] == Color::Dark
    };

    let mut lines = Vec::new();
    let mut y = 0;
    while y < total {
        let mut row = String::with_capacity(total);
        for x in 0..total {
            let top = is_dark(x, y);
            let bottom = if y + 1 < total { is_dark(x, y + 1) } else { false };
            let ch = match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            };
            row.push(ch);
        }
        lines.push(row);
        y += 2;
    }
    Ok(lines)
}

/// Returns an OSC 52 escape sequence that asks compatible terminals to copy `text` to the clipboard.
pub fn osc52_sequence(text: &str) -> String {
    let encoded = encode_base64(text.as_bytes());
    format!("\x1b]52;c;{encoded}\x07")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_qr_lines_produces_non_empty_square_matrix() {
        let lines = render_qr_lines("0x0000000000000000000000000000000000000001").unwrap();
        assert!(!lines.is_empty());
        let first_len = lines[0].chars().count();
        assert!(first_len > 20);
        assert!(lines.iter().all(|line| line.chars().count() == first_len));
    }

    #[test]
    fn test_osc52_sequence_encodes_payload() {
        assert_eq!(osc52_sequence("abc"), "\x1b]52;c;YWJj\x07");
    }
}
