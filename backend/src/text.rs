//! Making text searchable. Thai has no spaces between words, so search is by substring, and what is indexed and what
//! is typed go through the same clean-up.

use unicode_normalization::UnicodeNormalization;

fn thai(c: char) -> bool {
    ('\u{0E00}'..='\u{0E7F}').contains(&c)
}
fn tone(c: char) -> bool {
    ('\u{0E48}'..='\u{0E4B}').contains(&c)
}
const NIKHAHIT: char = '\u{0E4D}'; // the ring in ำ once it is taken apart

/// One spelling for one word: compatibility forms (so ำ and its two halves are the same), no invisible characters, no
/// spaces between Thai letters (OCR puts them there), the ring before the tone mark, no doubled tone marks.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.nfkc() {
        if matches!(c, '\u{200B}'..='\u{200D}' | '\u{FEFF}' | '\u{00AD}' | '\0') {
            continue;
        }
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        let last = out.chars().last();
        if space && !(thai(c) && last.is_some_and(thai)) {
            out.push(' ');
        }
        space = false;
        let last = out.chars().last();
        if tone(c) && last == Some(c) {
            continue;
        }
        if c == NIKHAHIT
            && let Some(t) = last.filter(|&t| tone(t))
        {
            out.pop();
            out.push(NIKHAHIT);
            out.push(t);
            continue;
        }
        out.push(c);
    }
    out
}

/// How OCR is known to misread the syllable in น้ำ: it loses either the ring or the tone mark. Only used against text
/// that came from OCR, so that typed text is matched exactly.
pub fn ocr_readings(query: &str) -> Vec<String> {
    let chars: Vec<char> = query.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let (mut no_ring, mut no_tone) = (String::new(), String::new());
    for (i, &c) in chars.iter().enumerate() {
        let ring_then_tone_then_a = c == NIKHAHIT && at(i + 1).is_some_and(tone) && at(i + 2) == Some('\u{0E32}');
        let tone_after_ring_before_a = tone(c) && i > 0 && at(i - 1) == Some(NIKHAHIT) && at(i + 1) == Some('\u{0E32}');
        if !ring_then_tone_then_a {
            no_ring.push(c);
        }
        if !tone_after_ring_before_a {
            no_tone.push(c);
        }
    }
    let mut out = vec![query.to_string()];
    for v in [no_ring, no_tone] {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

/// A LIKE pattern that matches `s` anywhere, taken literally.
pub fn contains(s: &str) -> String {
    format!("%{}%", s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

/// A little of `body` around the first place one of `queries` appears.
pub fn snippet(body: &str, queries: &[String]) -> Option<String> {
    let fold = |s: &str| s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect::<Vec<char>>();
    let (chars, lower) = (body.chars().collect::<Vec<_>>(), fold(body));
    let at = queries.iter().filter(|q| !q.is_empty()).find_map(|q| {
        let q = fold(q);
        lower.windows(q.len()).position(|w| w == q)
    })?;
    let (from, to) = (at.saturating_sub(40), (at + 100).min(chars.len()));
    let middle: String = chars[from..to].iter().collect();
    Some(format!("{}{middle}{}", if from > 0 { "…" } else { "" }, if to < chars.len() { "…" } else { "" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thai_spellings_meet() {
        let typed = normalize("ค่าน้ำประปา");
        assert_eq!(normalize("ค ่ า น ้ ํ า ป ร ะ ป า"), typed, "spaces and mark order from OCR");
        assert_eq!(normalize("ค่านํ้้าประปา"), typed, "doubled tone");
        for read in ["ค่าน้าประปา", "ค่านําประปา"] {
            assert!(ocr_readings(&typed).iter().any(|v| normalize(read).contains(v)), "{read}");
        }
        assert_eq!(normalize("Invoice   No.\n42"), "Invoice No. 42");
        assert_eq!(normalize("บ้าน A"), "บ้าน A");
        assert_eq!(contains("50%_\\"), "%50\\%\\_\\\\%");
        assert!(snippet("The Quick brown fox", &["quick".into()]).unwrap().contains("Quick"));
    }
}
