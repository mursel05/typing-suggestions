use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;

use predictor::{Lexicon, Token, tokenize};

const MAX_SUCCESSORS: usize = 24;

fn open(path: &Path) -> std::io::Result<Box<dyn Read>> {
    let file = File::open(path)?;
    if path.extension().is_some_and(|extension| extension == "bz2") {
        Ok(Box::new(bzip2::read::MultiBzDecoder::new(file)))
    } else {
        Ok(Box::new(file))
    }
}

fn sentence(line: &str) -> &str {
    let mut fields = line.splitn(3, '\t');
    match (fields.next(), fields.next(), fields.next()) {
        (Some(_), Some(_), Some(text)) => text,
        _ => line,
    }
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(input), Some(output)) = (args.next(), args.next()) else {
        eprintln!("usage: build_bigrams <corpus.txt|corpus.tsv.bz2> <output.txt> [min_count]");
        std::process::exit(2);
    };
    let min_count: u32 = args
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(5);
    let lexicon = Lexicon::english();

    let mut pairs: HashMap<(String, String), u32> = HashMap::new();
    let mut sentences = 0u64;
    for line in BufReader::new(open(Path::new(&input))?).lines() {
        let line = line?;
        sentences += 1;
        let mut previous: Option<String> = None;
        for token in tokenize(sentence(&line)) {
            let Token::Word(word) = token else {
                previous = None;
                continue;
            };
            let key = word.to_lowercase();
            if !lexicon.contains(&key) {
                previous = None;
                continue;
            }
            if let Some(previous) = previous.replace(key.clone()) {
                *pairs.entry((previous, key)).or_default() += 1;
            }
        }
    }

    let mut grouped: HashMap<String, Vec<(String, u32)>> = HashMap::new();
    for ((previous, next), count) in pairs {
        if count >= min_count {
            grouped.entry(previous).or_default().push((next, count));
        }
    }
    let mut previous_words: Vec<&String> = grouped.keys().collect();
    previous_words.sort_unstable();

    let mut writer = BufWriter::new(File::create(&output)?);
    let mut written = 0usize;
    for previous in previous_words {
        let mut successors = grouped[previous].clone();
        successors.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (next, count) in successors.into_iter().take(MAX_SUCCESSORS) {
            writeln!(writer, "{previous} {next} {count}")?;
            written += 1;
        }
    }
    writer.flush()?;
    eprintln!("{sentences} sentences, {written} bigrams written to {output}");
    Ok(())
}
