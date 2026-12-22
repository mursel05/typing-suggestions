use predictor::{Language, LanguagePack, Predictor, PredictorConfig};

const TEXTS: &[&str] = &[
    "Hello team, I wanted to remind everyone about tomorrow's meeting. Please bring your laptops because we will review the project schedule and discuss the budget. Thanks for your patience and understanding.",
    "Hi Michael, thank you for your email and the invitation to speak at the conference next month. I will be happy to join the panel and prepare a few slides. Please send me the list of other speakers when it is ready. Kind regards, Mursal",
    "Dear Emma, I am writing to confirm our appointment on Monday morning. If anything changes, please let me know as soon as possible. I have attached the contract and a short summary of the new project. Best wishes, Sarah",
    "Hello David, I hope your week is going well. I wanted to follow up on the proposal we talked about last Friday. Could you share your thoughts by Wednesday? I would be happy to help with any changes. Kind regards",
];

const AZ_TEXTS: &[&str] = &[
    "Salam, ümid edirəm ki, hər şey yaxşıdır. Sabah saat onda keçiriləcək görüş barədə xatırlatmaq istəyirəm. Zəhmət olmasa, layihənin son vəziyyəti haqqında qısa məlumat hazırlayın. Təşəkkür edirəm.",
    "Hörmətli müəllim, dərs cədvəlində olan dəyişiklik barədə məlumat almaq istəyirdim. Növbəti həftə imtahan olacaqmı? Əgər mümkündürsə, mənə əlavə materialları göndərin. Hörmətlə, Mursal",
    "Dostum, bu gün işdə çox məşğul idim, ona görə də zəngə cavab verə bilmədim. Axşam evdə olacağam, istəsən görüşək. Həmçinin keçən dəfə danışdığımız kitabı da gətirərəm.",
];

fn option(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let position = args.iter().position(|arg| arg == name)?;
    args.get(position + 1).cloned()
}

fn timed<T>(latencies: &mut Vec<std::time::Duration>, run: impl FnOnce() -> T) -> T {
    let started = std::time::Instant::now();
    let result = run();
    latencies.push(started.elapsed());
    result
}

fn main() {
    let mut latencies = Vec::new();
    let short: f64 = std::env::args()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.25);
    let neural = !std::env::args().any(|arg| arg == "--no-neural");
    let limit: usize = option("--limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    let file_texts: Option<Vec<String>> = option("--file").map(|path| {
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
            .lines()
            .filter(|line| !line.trim().is_empty())
            .take(limit)
            .map(str::to_owned)
            .collect()
    });
    let verbose = std::env::args().any(|arg| arg == "-v");
    let languages = if std::env::args().any(|arg| arg == "--az") {
        let pack = LanguagePack::parse(
            include_str!("../data/az/words.txt"),
            None,
            Some(include_bytes!("../data/az/nwp.bin")),
            Some(include_str!("../data/az/rules.txt")),
        );
        Language::AZERBAIJANI.install(pack.expect("the bundled pack parses"));
        vec![Language::ENGLISH, Language::AZERBAIJANI]
    } else {
        vec![Language::ENGLISH]
    };
    let phrase_min: Option<f64> = option("--phrase").and_then(|v| v.parse().ok());
    let predictor = Predictor::new(PredictorConfig {
        base_dictionary: true,
        languages,
        short_prefix_confidence: short,
        neural,
        neural_phrase_min_probability: phrase_min
            .unwrap_or(PredictorConfig::default().neural_phrase_min_probability),
        ..PredictorConfig::default()
    });
    let (mut positions, mut shown, mut correct) = (0, 0, 0);
    let (mut gaps, mut gap_shown, mut gap_correct) = (0, 0, 0);
    let (mut phrases, mut phrase_words, mut phrase_words_correct, mut phrases_exact) = (0, 0, 0, 0);
    let texts: Vec<&str> = match &file_texts {
        Some(lines) => lines.iter().map(String::as_str).collect(),
        None if std::env::args().any(|arg| arg == "--az-text") => AZ_TEXTS.to_vec(),
        None => TEXTS.to_vec(),
    };
    for text in texts {
        for (index, c) in text.char_indices() {
            if !c.is_alphabetic() {
                continue;
            }
            let before = &text[..index];
            if let Some(suggestion) = timed(&mut latencies, || predictor.suggest(before))
                && !suggestion.is_correction()
                && suggestion.text.contains(' ')
            {
                let after = &text[index..];
                let mut actual = after
                    .split(|c: char| !c.is_alphabetic() && c != '\'')
                    .filter(|word| !word.is_empty());
                let mut expected = suggestion.text.split(' ');
                let first = expected.next().unwrap_or("");
                if actual.next() == Some(first) {
                    phrases += 1;
                    let mut all = true;
                    for word in expected {
                        phrase_words += 1;
                        let ok = actual
                            .next()
                            .is_some_and(|actual| actual.eq_ignore_ascii_case(word));
                        phrase_words_correct += usize::from(ok);
                        all &= ok;
                    }
                    phrases_exact += usize::from(all);
                    if verbose {
                        let tail: String = before
                            .chars()
                            .rev()
                            .take(24)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        println!(
                            "PHRASE {} {tail:>24} | {}",
                            if all { "ok " } else { "bad" },
                            suggestion.text
                        );
                    }
                }
            }
            if before.ends_with(' ') {
                gaps += 1;
                let next: String = text[index..]
                    .chars()
                    .take_while(|c| c.is_alphabetic())
                    .collect();
                if let Some(suggestion) = timed(&mut latencies, || predictor.suggest(before)) {
                    gap_shown += 1;
                    let first = suggestion.text.split(' ').next().unwrap_or("");
                    gap_correct += usize::from(first == next);
                    if verbose && first != next {
                        let tail: String = before
                            .chars()
                            .rev()
                            .take(20)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        println!("{tail:>20} => {}", suggestion.text);
                    }
                }
                continue;
            }
            if !before.ends_with(char::is_alphabetic) {
                continue;
            }
            positions += 1;
            let rest: String = text[index..]
                .chars()
                .take_while(|c| c.is_alphabetic())
                .collect();
            if let Some(suggestion) = timed(&mut latencies, || predictor.suggest(before)) {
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
    println!(
        "phrases (first word right): {phrases}, extra words {phrase_words}, extra correct {phrase_words_correct} ({:.0}%), whole phrase right {phrases_exact} ({:.0}%)",
        100.0 * phrase_words_correct as f64 / phrase_words.max(1) as f64,
        100.0 * phrases_exact as f64 / phrases.max(1) as f64
    );
    println!(
        "next word: positions {gaps}, shown {gap_shown}, correct {gap_correct} ({:.0}% of shown)",
        100.0 * gap_correct as f64 / gap_shown.max(1) as f64
    );
    latencies.sort_unstable();
    let at = |share: f64| latencies[((latencies.len() - 1) as f64 * share) as usize];
    println!(
        "latency: median {:.2?}, p99 {:.2?}, max {:.2?}",
        at(0.5),
        at(0.99),
        at(1.0)
    );
}
