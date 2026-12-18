//! QR code modules for a ticket URL (drawn by the desktop app).

/// A square QR symbol: `size × size` modules, row-major, `true` = dark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }
}

/// Encodes `text` at medium error correction (it stays readable through
/// screen glare and a bit of blur).
pub fn encode(text: &str) -> Option<QrMatrix> {
    let code = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).ok()?;
    let size = code.size() as usize;
    let mut modules = Vec::with_capacity(size * size);
    for y in 0..size as i32 {
        for x in 0..size as i32 {
            modules.push(code.get_module(x, y));
        }
    }
    Some(QrMatrix { size, modules })
}

#[cfg(test)]
mod tests {
    #[test]
    fn encodes_a_ticket_sized_url() {
        let url = format!("zeren://link?t={}", "A".repeat(220));
        let qr = super::encode(&url).unwrap();
        assert!(qr.size >= 21 && qr.size <= 81, "size {}", qr.size);
        assert_eq!(qr.modules.len(), qr.size * qr.size);
        // Finder pattern corner is dark.
        assert!(qr.dark(0, 0));
    }
}
