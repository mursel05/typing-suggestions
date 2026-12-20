pub const MAX_MESSAGE_BYTES: usize = 4 << 20;
pub const MAX_MESSAGE_ENTRIES: usize = 10_000;
const SEPARATOR_BYTES: usize = 1;

pub fn batches(entries: &[String], max_bytes: usize) -> Vec<Vec<String>> {
    let max_bytes = max_bytes.max(8);
    let mut batches = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut current_bytes = 0;
    for entry in entries {
        for piece in split_text(entry, max_bytes) {
            let needed = piece.len() + usize::from(!current.is_empty()) * SEPARATOR_BYTES;
            let full = current_bytes + needed > max_bytes || current.len() == MAX_MESSAGE_ENTRIES;
            if full && !current.is_empty() {
                batches.push(std::mem::take(&mut current));
                current_bytes = 0;
            }
            current_bytes += piece.len() + usize::from(!current.is_empty()) * SEPARATOR_BYTES;
            current.push(piece.to_owned());
        }
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

pub fn fits_in_one_message(payload_bytes: usize, entries: usize) -> bool {
    payload_bytes <= MAX_MESSAGE_BYTES && entries <= MAX_MESSAGE_ENTRIES
}

fn split_text(text: &str, max_bytes: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while rest.len() > max_bytes {
        let mut limit = max_bytes;
        while !rest.is_char_boundary(limit) {
            limit -= 1;
        }
        let cut = rest[..limit]
            .rfind(char::is_whitespace)
            .filter(|&index| index > 0)
            .unwrap_or(limit);
        pieces.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    if !rest.is_empty() || pieces.is_empty() {
        pieces.push(rest);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(batch: &[String]) -> usize {
        batch.join("\0").len()
    }

    #[test]
    fn small_entries_travel_in_one_message() {
        let entries = vec!["hello".to_owned(), "best regards".to_owned()];
        assert_eq!(batches(&entries, MAX_MESSAGE_BYTES), vec![entries]);
    }

    #[test]
    fn large_texts_are_split_at_whitespace_under_the_limit() {
        let text = "salam necəsən dünya ".repeat(500);
        let entries = vec![text.clone(), "tail".to_owned()];
        let sent = batches(&entries, 1000);
        assert!(sent.len() > 1);
        for batch in &sent {
            assert!(payload(batch) <= 1000, "batch of {} bytes", payload(batch));
            assert!(fits_in_one_message(payload(batch), batch.len()));
        }
        let rejoined: String = sent.iter().flatten().map(String::as_str).collect();
        assert_eq!(rejoined, format!("{text}tail"));
    }

    #[test]
    fn splits_text_without_whitespace_on_char_boundaries() {
        let text = "ə".repeat(1000);
        let sent = batches(std::slice::from_ref(&text), 101);
        for batch in &sent {
            assert!(payload(batch) <= 101);
        }
        let rejoined: String = sent.iter().flatten().map(String::as_str).collect();
        assert_eq!(rejoined, text);
    }

    #[test]
    fn caps_the_number_of_entries_per_message() {
        let entries: Vec<String> = (0..MAX_MESSAGE_ENTRIES + 5)
            .map(|_| "a".to_owned())
            .collect();
        let sent = batches(&entries, MAX_MESSAGE_BYTES);
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].len(), MAX_MESSAGE_ENTRIES);
        assert!(!fits_in_one_message(MAX_MESSAGE_BYTES + 1, 1));
        assert!(!fits_in_one_message(10, MAX_MESSAGE_ENTRIES + 1));
    }
}
