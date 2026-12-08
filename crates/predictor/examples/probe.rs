use predictor::{Predictor, PredictorConfig};

fn main() {
    let confidence: f64 = std::env::args()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.3);
    let predictor = Predictor::new(PredictorConfig {
        base_dictionary: true,
        min_confidence: confidence,
        ..PredictorConfig::default()
    });
    let text = "Hello team, I wanted to remind everyone about tomorrow's meeting. Please bring your laptops because we will review the project schedule and discuss the budget. Thanks for your patience and understanding.";
    let mut shown = 0;
    let mut correct = 0;
    let mut chars_saved = 0;
    let mut positions = 0;
    for (index, c) in text.char_indices() {
        if !c.is_alphabetic() {
            continue;
        }
        let before = &text[..index];
        let word_rest: String = text[index..]
            .chars()
            .take_while(|c| c.is_alphabetic())
            .collect();
        if !before.ends_with(char::is_alphabetic) {
            continue;
        }
        positions += 1;
        if let Some(suggestion) = predictor.suggest(before) {
            shown += 1;
            let first = suggestion.text.split(' ').next().unwrap_or("");
            if first == word_rest {
                correct += 1;
                chars_saved += word_rest.chars().count();
            }
            println!(
                "{:>40} -> {:<15} {}",
                before
                    .chars()
                    .rev()
                    .take(25)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>(),
                suggestion.text,
                if first == word_rest { "ok" } else { "" }
            );
        }
    }
    println!(
        "confidence {confidence}: positions {positions}, shown {shown}, correct {correct}, chars saved {chars_saved}"
    );
}
