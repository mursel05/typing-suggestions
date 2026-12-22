use std::hint::black_box;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use predictor::{NextWordModel, fold_case};

const WARM_UP_SENTENCES: usize = 50;
const COMPLETIONS: usize = 5;

struct Options {
    models: Vec<PathBuf>,
    text: PathBuf,
    limit: usize,
}

fn options() -> Options {
    let mut models = Vec::new();
    let mut text = None;
    let mut limit = 2000;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--text" => text = args.next().map(PathBuf::from),
            "--limit" => {
                limit = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .expect("--limit takes a number")
            }
            _ => models.push(PathBuf::from(arg)),
        }
    }
    let usage = "usage: nwp_latency <model.bin>... --text <sentences.txt> [--limit N]";
    let text = text.expect(usage);
    assert!(!models.is_empty(), "{usage}");
    Options {
        models,
        text,
        limit,
    }
}

fn percentile(sorted: &[Duration], fraction: f64) -> Duration {
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted[index]
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn type_sentence(
    model: &NextWordModel,
    words: &[String],
    keys: &mut Vec<Duration>,
    firsts: &mut Vec<Duration>,
) {
    for (position, word) in words.iter().enumerate() {
        let context = &words[..position];
        let prefixes = word
            .char_indices()
            .map(|(at, _)| at)
            .skip(1)
            .chain([word.len()]);
        for (index, end) in std::iter::once(0).chain(prefixes).enumerate() {
            let prefix = &word[..end];
            let started = Instant::now();
            let distribution = model.distribution(context);
            if prefix.is_empty() {
                black_box(model.top_word(&distribution));
            } else {
                black_box(model.completions(&distribution, prefix, COMPLETIONS));
            }
            let elapsed = started.elapsed();
            keys.push(elapsed);
            if index == 0 {
                firsts.push(elapsed);
            }
        }
    }
}

fn report(label: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let total: Duration = times.iter().sum();
    println!(
        "  {label}: {} calls, mean {:.3} ms, p50 {:.3} ms, p99 {:.3} ms, p99.9 {:.3} ms, max {:.3} ms",
        times.len(),
        milliseconds(total) / times.len() as f64,
        milliseconds(percentile(&times, 0.5)),
        milliseconds(percentile(&times, 0.99)),
        milliseconds(percentile(&times, 0.999)),
        milliseconds(*times.last().expect("no timings")),
    );
}

fn main() {
    let options = options();
    let text = std::fs::read_to_string(&options.text)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", options.text.display()));
    let sentences: Vec<Vec<String>> = text
        .lines()
        .map(|line| line.split_whitespace().map(fold_case).collect::<Vec<_>>())
        .filter(|words| !words.is_empty())
        .take(options.limit + WARM_UP_SENTENCES)
        .collect();
    assert!(
        sentences.len() > WARM_UP_SENTENCES,
        "need more than {WARM_UP_SENTENCES} sentences"
    );
    for path in &options.models {
        let bytes = std::fs::read(path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let started = Instant::now();
        let model = NextWordModel::parse(&bytes)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        println!(
            "{}: {:.2} MB, loaded in {:.1} ms",
            path.display(),
            bytes.len() as f64 / 1e6,
            milliseconds(started.elapsed())
        );
        let (mut keys, mut firsts) = (Vec::new(), Vec::new());
        for words in &sentences[..WARM_UP_SENTENCES] {
            type_sentence(&model, words, &mut keys, &mut firsts);
        }
        keys.clear();
        firsts.clear();
        for words in &sentences[WARM_UP_SENTENCES..] {
            type_sentence(&model, words, &mut keys, &mut firsts);
        }
        report("every key", keys);
        report("first key of a word", firsts);
    }
}
