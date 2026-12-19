//! Color value object mirroring Ruby `Arrolio::Color`: parses CSS/XSL
//! color specifications (`#RGB`, `#RRGGBB`, `rgb(r,g,b)` with integer or
//! percentage components, named colors) into normalized RGB components.

const NAMED_COLORS: [(&str, [u8; 3]); 16] = [
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("red", [255, 0, 0]),
    ("green", [0, 128, 0]),
    ("blue", [0, 0, 255]),
    ("yellow", [255, 255, 0]),
    ("cyan", [0, 255, 255]),
    ("magenta", [255, 0, 255]),
    ("gray", [128, 128, 128]),
    ("grey", [128, 128, 128]),
    ("silver", [192, 192, 192]),
    ("maroon", [128, 0, 0]),
    ("purple", [128, 0, 128]),
    ("olive", [128, 128, 0]),
    ("navy", [0, 0, 128]),
    ("teal", [0, 128, 128]),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

impl Color {
    pub fn new(red: f64, green: f64, blue: f64, alpha: f64) -> Self {
        Self {
            red: clamp01(red),
            green: clamp01(green),
            blue: clamp01(blue),
            alpha: clamp01(alpha),
        }
    }

    /// Parses any supported color specification. Returns `None` when the
    /// spec is empty or not recognized.
    pub fn parse(spec: &str) -> Option<Color> {
        if spec.is_empty() {
            return None;
        }
        let lower = spec.to_lowercase();
        if let Some(hex) = lower.strip_prefix('#') {
            if hex.len() == 3 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                let bytes = hex.as_bytes();
                let channel =
                    |byte: u8| f64::from((byte as char).to_digit(16).unwrap_or(0) * 17) / 255.0;
                return Some(Color::new(
                    channel(bytes[0]),
                    channel(bytes[1]),
                    channel(bytes[2]),
                    1.0,
                ));
            }
            if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                let channel = |index: usize| {
                    u8::from_str_radix(&hex[index..index + 2], 16).unwrap_or(0) as f64 / 255.0
                };
                return Some(Color::new(channel(0), channel(2), channel(4), 1.0));
            }
            return None;
        }
        if let Some(inner) = lower.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
            let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
            if parts.len() == 3 {
                if parts.iter().all(|part| part.ends_with('%')) {
                    let channels: Option<Vec<f64>> = parts
                        .iter()
                        .map(|part| {
                            part.strip_suffix('%')
                                .and_then(|number| number.parse::<f64>().ok())
                                .map(|value| value / 100.0)
                        })
                        .collect();
                    if let Some(channels) = channels {
                        return Some(Color::new(channels[0], channels[1], channels[2], 1.0));
                    }
                } else {
                    let channels: Option<Vec<f64>> = parts
                        .iter()
                        .map(|part| part.parse::<u32>().ok().map(|value| value as f64 / 255.0))
                        .collect();
                    if let Some(channels) = channels {
                        return Some(Color::new(channels[0], channels[1], channels[2], 1.0));
                    }
                }
            }
        }
        NAMED_COLORS
            .iter()
            .find(|(name, _)| *name == lower)
            .map(|(_, [red, green, blue])| {
                Color::new(
                    f64::from(*red) / 255.0,
                    f64::from(*green) / 255.0,
                    f64::from(*blue) / 255.0,
                    1.0,
                )
            })
    }

    pub fn grayscale(&self) -> bool {
        self.red == self.green && self.green == self.blue
    }

    pub fn to_grayscale_float(&self) -> f64 {
        0.299 * self.red + 0.587 * self.green + 0.114 * self.blue
    }
}

impl Default for Color {
    fn default() -> Self {
        Color::new(0.0, 0.0, 0.0, 1.0)
    }
}

fn clamp01(value: f64) -> f64 {
    value.clamp(0.0, 1.0)
}
