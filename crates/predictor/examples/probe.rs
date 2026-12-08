use predictor::{Predictor, PredictorConfig};

const TEXTS: &[&str] = &[
    "Hello team, I wanted to remind everyone about tomorrow's meeting. Please bring your laptops because we will review the project schedule and discuss the budget. Thanks for your patience and understanding.",
    "Hi Michael, thank you for your email and the invitation to speak at the conference next month. I will be happy to join the panel and prepare a few slides. Please send me the list of other speakers when it is ready. Kind regards, Mursal",
    "Dear Emma, I am writing to confirm our appointment on Monday morning. If anything changes, please let me know as soon as possible. I have attached the contract and a short summary of the new project. Best wishes, Sarah",
    "Hello David, I hope your week is going well. I wanted to follow up on the proposal we talked about last Friday. Could you share your thoughts by Wednesday? I would be happy to help with any changes. Kind regards",
];

fn main() {
    let short: f64 = std::env::args()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.25);
    let verbose = std::env::args().any(|arg| arg == "-v");
    let predictor = Predictor::new(PredictorConfig {
        base_dictionary: true,
        short_prefix_confidence: short,
        ..PredictorConfig::default()
    });
    let (mut positions, mut shown, mut correct) = (0, 0, 0);
    for text in TEXTS {
        for (index, c) in text.char_indices() {
            if !c.is_alphabetic() {
                continue;
            }
            let before = &text[..index];
            if !before.ends_with(char::is_alphabetic) {
                continue;
            }
            positions += 1;
            let rest: String = text[index..]
                .chars()
                .take_while(|c| c.is_alphabetic())
                .collect();
            if let Some(suggestion) = predictor.suggest(before) {
                shown += 1;
                let first = suggestion.text.split(' ').next().unwrap_or("");
                let ok = first == rest;
                correct += usize::from(ok);
                if verbose && !ok {
                    let tail: String = before
                        .chars()
                        .rev()
                        .take(20)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    println!("{tail:>20} -> {}", suggestion.text);
                }
            }
        }
    }
    println!(
        "short {short}: positions {positions}, shown {shown} ({:.0}%), correct {correct} ({:.0}% of shown, {:.0}% of positions)",
        100.0 * shown as f64 / positions as f64,
        100.0 * correct as f64 / shown.max(1) as f64,
        100.0 * correct as f64 / positions as f64
    );
}
