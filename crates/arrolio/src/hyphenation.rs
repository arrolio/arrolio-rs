//! Dictionary hyphenation using the Knuth–Liang pattern algorithm.
//!
//! Patterns are TeX-style strings: letters with odd/even digit weights
//! interleaved (`hy3ph`). A word is padded with boundary markers `.` on
//! both sides and every matching pattern contributes its weights to
//! character-boundary positions; an odd maximum weight at a boundary
//! permits a hyphen there. An exception list of hyphenated words such as
//! `hy-phen-a-tion` overrides the pattern result for that word.
//!
//! Language pattern sets are registered in a process-global registry
//! keyed by language tag ([`register_patterns`] / [`register_hyphenator`]).
//! Layout resolves a run's hyphenator from its explicit `hyphenator`
//! attachment or from the registry by its `hyphenation_lang` tag. No
//! language dictionaries are built in; callers register pattern text.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// Default minimum number of characters before a hyphenation break.
pub const DEFAULT_LEFT_MIN: usize = 2;
/// Default minimum number of characters after a hyphenation break.
pub const DEFAULT_RIGHT_MIN: usize = 2;

/// A node in the pattern trie.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct TrieNode {
    children: HashMap<char, TrieNode>,
    /// Weight vector for a pattern ending at this node: one weight per
    /// boundary position, so its length is the matched letter count + 1.
    values: Vec<u8>,
}

/// A parsed hyphenation pattern set with optional exception words.
#[derive(Debug, Clone, PartialEq)]
pub struct Hyphenator {
    root: TrieNode,
    exceptions: HashMap<String, Vec<usize>>,
    left_min: usize,
    right_min: usize,
}

impl Default for Hyphenator {
    fn default() -> Self {
        Self {
            root: TrieNode::default(),
            exceptions: HashMap::new(),
            left_min: DEFAULT_LEFT_MIN,
            right_min: DEFAULT_RIGHT_MIN,
        }
    }
}

impl Hyphenator {
    /// Builds a hyphenator from TeX-style pattern text and a list of
    /// hyphenated exception words (e.g. `hy-phen-a-tion`).
    ///
    /// Each non-blank line of `pattern_text` (after `%` comments are
    /// stripped) may contain one or more whitespace-separated patterns.
    pub fn from_patterns(pattern_text: &str, exceptions: &[&str]) -> Self {
        let mut hyphenator = Self::default();
        hyphenator.add_pattern_text(pattern_text);
        for exception in exceptions {
            hyphenator.add_exception(exception);
        }
        hyphenator
    }

    /// Builds a hyphenator from a TeX-style pattern file. Each non-blank
    /// line (after `%` comments are stripped) is split on whitespace;
    /// tokens containing a hyphen are parsed as hyphenated exception
    /// words, the rest as patterns. TeX command syntax such as
    /// `\patterns{...}` is not interpreted.
    pub fn from_tex_file(source: &str) -> Self {
        let mut hyphenator = Self::default();
        hyphenator.add_pattern_text(source);
        hyphenator
    }

    /// Sets the minimum number of characters before a hyphenation break
    /// (builder style).
    pub fn with_left_min(mut self, left_min: usize) -> Self {
        self.left_min = left_min;
        self
    }

    /// Sets the minimum number of characters after a hyphenation break
    /// (builder style).
    pub fn with_right_min(mut self, right_min: usize) -> Self {
        self.right_min = right_min;
        self
    }

    /// Sets both the left and right minimum character counts.
    pub fn with_minima(mut self, left_min: usize, right_min: usize) -> Self {
        self.left_min = left_min;
        self.right_min = right_min;
        self
    }

    /// Minimum number of characters before a break.
    pub fn left_min(&self) -> usize {
        self.left_min
    }

    /// Minimum number of characters after a break.
    pub fn right_min(&self) -> usize {
        self.right_min
    }

    /// Allowed hyphenation break boundaries in `word` as character
    /// indices: each value is the number of characters before the break
    /// (`hyphenate("hyphenation")` containing `2` means `hy-phenation`).
    ///
    /// Only alphabetic words long enough to satisfy the left/right
    /// minima are hyphenated. Exception words override the pattern
    /// result. Non-alphabetic words, unknown words and words shorter
    /// than the minima yield an empty vector.
    pub fn hyphenate(&self, word: &str) -> Vec<usize> {
        let chars: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
        if chars.is_empty()
            || chars.len() < self.left_min + self.right_min
            || !chars.iter().all(|character| character.is_alphabetic())
        {
            return Vec::new();
        }
        let key: String = chars.iter().collect();
        if let Some(boundaries) = self.exceptions.get(&key) {
            return boundaries
                .iter()
                .copied()
                .filter(|&boundary| {
                    boundary >= self.left_min && chars.len() - boundary >= self.right_min
                })
                .collect();
        }
        let mut padded: Vec<char> = Vec::with_capacity(chars.len() + 2);
        padded.push('.');
        padded.extend_from_slice(&chars);
        padded.push('.');
        let mut points = vec![0u8; padded.len() + 1];
        for start in 0..padded.len() {
            let mut node = &self.root;
            for &character in padded[start..].iter() {
                let Some(child) = node.children.get(&character) else {
                    break;
                };
                node = child;
                if node.values.is_empty() {
                    continue;
                }
                for (k, &value) in node.values.iter().enumerate() {
                    let position = start + k;
                    if position < points.len() && value > points[position] {
                        points[position] = value;
                    }
                }
            }
        }
        (1..chars.len())
            .filter(|&boundary| {
                boundary >= self.left_min && chars.len() - boundary >= self.right_min
            })
            .filter(|&boundary| points[boundary + 1] % 2 == 1)
            .collect()
    }

    /// Returns `word` with a hyphen inserted at every allowed break point
    /// (see [`Hyphenator::hyphenate`]). Words with no allowed breaks are
    /// returned unchanged.
    pub fn hyphenate_word(&self, word: &str) -> String {
        let boundaries = self.hyphenate(word);
        if boundaries.is_empty() {
            return word.to_string();
        }
        let chars: Vec<char> = word.chars().collect();
        let mut result = String::with_capacity(word.len() + boundaries.len());
        for (index, character) in chars.iter().enumerate() {
            if boundaries.contains(&index) {
                result.push('-');
            }
            result.push(*character);
        }
        result
    }

    /// Parses pattern and exception tokens from `text`.
    fn add_pattern_text(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.split('%').next().unwrap_or("");
            for token in line.split_whitespace() {
                if token.contains('-') {
                    self.add_exception(token);
                } else {
                    self.add_pattern(token);
                }
            }
        }
    }

    fn add_pattern(&mut self, token: &str) {
        let Some((letters, values)) = parse_pattern(token) else {
            return;
        };
        let mut node = &mut self.root;
        for &letter in &letters {
            node = node.children.entry(letter).or_default();
        }
        if node.values.len() < values.len() {
            node.values.resize(values.len(), 0);
        }
        for (slot, &value) in node.values.iter_mut().zip(values.iter()) {
            if value > *slot {
                *slot = value;
            }
        }
    }

    fn add_exception(&mut self, token: &str) {
        let mut word = String::new();
        let mut boundaries = Vec::new();
        let mut count = 0usize;
        for character in token.chars() {
            if character == '-' || character == '\u{00ad}' {
                if count > 0 && boundaries.last().copied() != Some(count) {
                    boundaries.push(count);
                }
            } else if character.is_alphabetic() {
                word.extend(character.to_lowercase());
                count += 1;
            }
        }
        if !word.is_empty() && !boundaries.is_empty() {
            self.exceptions.insert(word, boundaries);
        }
    }
}

/// Parses one pattern token into its letter sequence and weight vector.
/// Digits set the weight of the preceding boundary slot; `.` marks a word
/// boundary and is kept as a pattern letter. Invalid tokens are ignored.
fn parse_pattern(token: &str) -> Option<(Vec<char>, Vec<u8>)> {
    let mut letters = Vec::new();
    let mut values = vec![0u8];
    for character in token.chars() {
        if let Some(digit) = character.to_digit(10) {
            let digit = u8::try_from(digit).ok()?;
            if let Some(slot) = values.last_mut() {
                *slot = (*slot).max(digit);
            }
        } else if character.is_ascii_alphabetic() || character == '.' {
            letters.push(character.to_ascii_lowercase());
            values.push(0);
        } else {
            return None;
        }
    }
    if letters.is_empty() {
        None
    } else {
        Some((letters, values))
    }
}

fn registry() -> &'static RwLock<HashMap<String, Arc<Hyphenator>>> {
    static REGISTRY: OnceLock<RwLock<HashMap<String, Arc<Hyphenator>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(HashMap::new()))
}

fn normalize_language(lang: &str) -> String {
    lang.trim().to_ascii_lowercase().replace('_', "-")
}

/// Registers `hyphenator` for `lang` in the process-global registry,
/// replacing any previous entry for the same language tag.
pub fn register_hyphenator(lang: impl Into<String>, hyphenator: Arc<Hyphenator>) {
    let key = normalize_language(&lang.into());
    if key.is_empty() {
        return;
    }
    registry()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, hyphenator);
}

/// Parses `pattern_text` with [`Hyphenator::from_tex_file`] and registers
/// the resulting hyphenator for `lang`.
pub fn register_patterns(lang: impl Into<String>, pattern_text: &str) {
    register_hyphenator(lang, Arc::new(Hyphenator::from_tex_file(pattern_text)));
}

/// Returns the hyphenator registered for `lang`, if any. An exact tag
/// match is tried first, then the primary language subtag (`en-us` →
/// `en`).
pub fn hyphenator(lang: &str) -> Option<Arc<Hyphenator>> {
    let key = normalize_language(lang);
    if key.is_empty() {
        return None;
    }
    let guard = registry()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(hyphenator) = guard.get(&key) {
        return Some(hyphenator.clone());
    }
    let primary = key.split('-').next().unwrap_or("");
    if primary != key {
        return guard.get(primary).cloned();
    }
    None
}

/// Hyphenates `word` with the hyphenator registered for `lang`. Returns
/// an empty vector when no hyphenator is registered for the language.
pub fn hyphenate(lang: &str, word: &str) -> Vec<usize> {
    hyphenator(lang)
        .map(|hyphenator| hyphenator.hyphenate(word))
        .unwrap_or_default()
}
