use std::time::Instant;

use predictor::{NextWordModel, fold_case};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .expect("usage: next_words <model.bin> <context>...");
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("cannot read {path}: {error}"));
    let model = NextWordModel::parse(&bytes).unwrap_or_else(|error| panic!("{path}: {error}"));
    for context in args {
        let words: Vec<String> = context.split_whitespace().map(fold_case).collect();
        let started = Instant::now();
        let distribution = model.distribution(&words);
        let top = model.top_word(&distribution);
        let next_word = started.elapsed();
        let started = Instant::now();
        let completions = model.completions(&distribution, "bi", 5);
        println!(
            "{context} | {top:?} in {next_word:.1?} | bi: {completions:?} in {:.1?}",
            started.elapsed()
        );
    }
}
