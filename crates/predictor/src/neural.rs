use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

const WORD_MAGIC: &[u8; 8] = b"TSNWP1\0\0";
const SUBWORD_MAGIC: &[u8; 8] = b"TSNWP2\0\0";
const UNKNOWN_ID: usize = 0;
const START_ID: usize = 1;
const NUMBER_ID: usize = 2;
const FIRST_WORD_ID: usize = 2;
const FIRST_STEM_ID: usize = 3;
const NO_SUFFIX_ID: usize = 0;
const MIN_STEM_CHARS: usize = 2;
const MAX_SUFFIX_CHARS: usize = 14;
const MAX_CONTEXT_WORDS: usize = 12;
const MAX_EXPANDED_STEMS: usize = 64;
const MAX_COMPLETED_STEMS: usize = 24;
const MIN_EXPANDED_STEM_PROBABILITY: f32 = 1e-5;
const CACHED_DISTRIBUTIONS: usize = 8;
const LANES: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum NeuralError {
    #[error("next-word model file is truncated")]
    Truncated,
    #[error("next-word model file has a bad header")]
    BadHeader,
    #[error("next-word model vocabulary is not UTF-8")]
    BadVocabulary,
}

#[derive(Debug)]
pub struct NextWordModel {
    hidden: usize,
    first_id: usize,
    words: PieceTable,
    endings: Option<Endings>,
    input_weights: Vec<f32>,
    recurrent_weights: Vec<f32>,
    gate_bias: Vec<f32>,
    cache: Mutex<VecDeque<(Vec<String>, Arc<Distribution>)>>,
}

#[derive(Debug)]
struct PieceTable {
    names: Vec<String>,
    index: HashMap<String, usize>,
    rows: Vec<i8>,
    scales: Vec<f32>,
    bias: Vec<f32>,
}

#[derive(Debug)]
struct Endings {
    suffixes: PieceTable,
    stem_scores: Vec<f32>,
    suffix_scores: Vec<f32>,
    combine_weights: Vec<f32>,
    combine_bias: Vec<f32>,
    sorted_stems: Vec<usize>,
}

#[derive(Debug)]
pub struct Distribution {
    probabilities: Vec<f32>,
    state: Vec<f32>,
    endings: Mutex<HashMap<usize, Arc<[f32]>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pieces {
    stem: usize,
    suffix: usize,
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], NeuralError> {
        if self.bytes.len() < count {
            return Err(NeuralError::Truncated);
        }
        let (head, tail) = self.bytes.split_at(count);
        self.bytes = tail;
        Ok(head)
    }

    fn u16(&mut self) -> Result<u16, NeuralError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, NeuralError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn f32s(&mut self, count: usize) -> Result<Vec<f32>, NeuralError> {
        let bytes = self.take(count.checked_mul(4).ok_or(NeuralError::Truncated)?)?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect())
    }

    fn names(&mut self, count: usize) -> Result<Vec<String>, NeuralError> {
        (0..count)
            .map(|_| {
                let length = self.u16()? as usize;
                std::str::from_utf8(self.take(length)?)
                    .map(str::to_owned)
                    .map_err(|_| NeuralError::BadVocabulary)
            })
            .collect()
    }

    fn table(
        &mut self,
        names: Vec<String>,
        hidden: usize,
        first_id: usize,
    ) -> Result<PieceTable, NeuralError> {
        let size = names.len();
        let rows = self
            .take(size.checked_mul(hidden).ok_or(NeuralError::Truncated)?)?
            .iter()
            .map(|&byte| byte as i8)
            .collect();
        let index = names
            .iter()
            .enumerate()
            .skip(first_id)
            .map(|(id, name)| (name.clone(), id))
            .collect();
        Ok(PieceTable {
            names,
            index,
            rows,
            scales: self.f32s(size)?,
            bias: self.f32s(size)?,
        })
    }
}

fn sigmoid(value: f32) -> f32 {
    1.0 / (1.0 + (-value).exp())
}

fn dot_i8(row: &[i8], hidden: &[f32]) -> f32 {
    let mut lanes = [0.0f32; LANES];
    let (row_chunks, row_rest) = row.as_chunks::<LANES>();
    let (hidden_chunks, hidden_rest) = hidden.as_chunks::<LANES>();
    for (weights, values) in row_chunks.iter().zip(hidden_chunks) {
        for lane in 0..LANES {
            lanes[lane] += f32::from(weights[lane]) * values[lane];
        }
    }
    let rest: f32 = row_rest
        .iter()
        .zip(hidden_rest)
        .map(|(&w, &h)| f32::from(w) * h)
        .sum();
    lanes.iter().sum::<f32>() + rest
}

fn dot(weights: &[f32], values: &[f32]) -> f32 {
    let mut lanes = [0.0f32; LANES];
    let (weight_chunks, weight_rest) = weights.as_chunks::<LANES>();
    let (value_chunks, value_rest) = values.as_chunks::<LANES>();
    for (w, v) in weight_chunks.iter().zip(value_chunks) {
        for lane in 0..LANES {
            lanes[lane] += w[lane] * v[lane];
        }
    }
    let rest: f32 = weight_rest.iter().zip(value_rest).map(|(w, v)| w * v).sum();
    lanes.iter().sum::<f32>() + rest
}

fn softmax(logits: &mut [f32]) {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut total = 0.0;
    for logit in logits.iter_mut() {
        *logit = (*logit - max).exp();
        total += *logit;
    }
    for logit in logits {
        *logit /= total;
    }
}

fn descending<T>(a: &(T, f32), b: &(T, f32)) -> Ordering {
    b.1.total_cmp(&a.1)
}

fn splits(word: &str) -> impl Iterator<Item = (&str, &str)> {
    let chars = word.chars().count();
    let longest = chars.saturating_sub(MIN_STEM_CHARS).min(MAX_SUFFIX_CHARS);
    std::iter::once((word, "")).chain(
        word.char_indices()
            .rev()
            .take(longest)
            .map(|(at, _)| word.split_at(at)),
    )
}

impl PieceTable {
    fn add_row(&self, id: usize, out: &mut [f32]) {
        let size = out.len();
        let scale = self.scales[id];
        for (value, &weight) in out.iter_mut().zip(&self.rows[id * size..(id + 1) * size]) {
            *value += f32::from(weight) * scale;
        }
    }

    fn logits(&self, state: &[f32]) -> Vec<f32> {
        self.rows
            .chunks_exact(state.len())
            .zip(&self.scales)
            .zip(&self.bias)
            .map(|((row, scale), bias)| dot_i8(row, state) * scale + bias)
            .collect()
    }
}

impl Endings {
    fn split(&self, stems: &PieceTable, word: &str) -> Option<Pieces> {
        let mut best: Option<(f32, Pieces)> = None;
        for (stem, suffix) in splits(word) {
            let (Some(&stem), Some(&suffix)) =
                (stems.index.get(stem), self.suffixes.index.get(suffix))
            else {
                continue;
            };
            let score = self.stem_scores[stem] + self.suffix_scores[suffix];
            if best.is_none_or(|(top, _)| score > top) {
                best = Some((score, Pieces { stem, suffix }));
            }
        }
        best.map(|(_, pieces)| pieces)
    }

    fn encode(&self, stems: &PieceTable, word: &str) -> Pieces {
        let digits = word
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(word.len());
        let after_digits = &word[digits..];
        if digits > 0 && (after_digits.is_empty() || is_number_ending(after_digits)) {
            return Pieces {
                stem: NUMBER_ID,
                suffix: self.suffix_id(after_digits.trim_start_matches('-')),
            };
        }
        self.split(stems, word).unwrap_or_else(|| Pieces {
            stem: UNKNOWN_ID,
            suffix: splits(word)
                .skip(1)
                .filter_map(|(_, suffix)| self.suffixes.index.get(suffix).copied())
                .last()
                .unwrap_or(NO_SUFFIX_ID),
        })
    }

    fn suffix_id(&self, suffix: &str) -> usize {
        self.suffixes
            .index
            .get(suffix)
            .copied()
            .unwrap_or(NO_SUFFIX_ID)
    }

    fn distribution(&self, stems: &PieceTable, state: &[f32], stem: usize) -> Vec<f32> {
        let size = state.len();
        let mut row = vec![0.0; size];
        stems.add_row(stem, &mut row);
        let joined: Vec<f32> = self
            .combine_weights
            .chunks_exact(2 * size)
            .zip(&self.combine_bias)
            .map(|(weights, bias)| {
                let (state_weights, stem_weights) = weights.split_at(size);
                (dot(state_weights, state) + dot(stem_weights, &row) + bias).tanh()
            })
            .collect();
        let mut probabilities = self.suffixes.logits(&joined);
        softmax(&mut probabilities);
        probabilities
    }

    fn stems_with_prefix<'a>(
        &'a self,
        stems: &'a PieceTable,
        prefix: &'a str,
    ) -> impl Iterator<Item = usize> + 'a {
        let start = self
            .sorted_stems
            .partition_point(|&id| stems.names[id].as_str() < prefix);
        self.sorted_stems[start..]
            .iter()
            .copied()
            .take_while(move |&id| stems.names[id].starts_with(prefix))
    }
}

fn is_number_ending(text: &str) -> bool {
    text.strip_prefix('-')
        .is_some_and(|ending| !ending.is_empty())
}

impl NextWordModel {
    pub fn parse(bytes: &[u8]) -> Result<Self, NeuralError> {
        let mut reader = Reader { bytes };
        let magic = reader.take(WORD_MAGIC.len())?;
        let subword = magic == SUBWORD_MAGIC;
        if !subword && magic != WORD_MAGIC {
            return Err(NeuralError::BadHeader);
        }
        let first_id = if subword {
            FIRST_STEM_ID
        } else {
            FIRST_WORD_ID
        };
        let word_count = reader.u32()? as usize;
        let suffix_count = if subword { reader.u32()? as usize } else { 0 };
        let hidden = reader.u32()? as usize;
        if word_count <= first_id || (subword && suffix_count == 0) || hidden == 0 || hidden > 4096
        {
            return Err(NeuralError::BadHeader);
        }
        if word_count.saturating_add(suffix_count) > reader.bytes.len() / 2 {
            return Err(NeuralError::Truncated);
        }
        let names = reader.names(word_count)?;
        let suffix_names = reader.names(suffix_count)?;
        let words = reader.table(names, hidden, first_id)?;
        let subword_tables = if subword {
            let stem_scores = reader.f32s(word_count)?;
            let suffixes = reader.table(suffix_names, hidden, NO_SUFFIX_ID)?;
            Some((stem_scores, suffixes, reader.f32s(suffix_count)?))
        } else {
            None
        };
        let input_weights = reader.f32s(4 * hidden * hidden)?;
        let recurrent_weights = reader.f32s(4 * hidden * hidden)?;
        let gate_bias = reader.f32s(4 * hidden)?;
        let endings = match subword_tables {
            Some((stem_scores, suffixes, suffix_scores)) => {
                let mut sorted_stems: Vec<usize> = (first_id..word_count).collect();
                sorted_stems.sort_by(|&a, &b| words.names[a].cmp(&words.names[b]));
                Some(Endings {
                    suffixes,
                    stem_scores,
                    suffix_scores,
                    combine_weights: reader.f32s(2 * hidden * hidden)?,
                    combine_bias: reader.f32s(hidden)?,
                    sorted_stems,
                })
            }
            None => None,
        };
        Ok(Self {
            hidden,
            first_id,
            words,
            endings,
            input_weights,
            recurrent_weights,
            gate_bias,
            cache: Mutex::new(VecDeque::with_capacity(CACHED_DISTRIBUTIONS)),
        })
    }

    pub fn english() -> Option<Arc<Self>> {
        static ENGLISH: LazyLock<Option<Arc<NextWordModel>>> = LazyLock::new(|| {
            NextWordModel::parse(include_bytes!("../data/en_nwp.bin"))
                .ok()
                .map(Arc::new)
        });
        ENGLISH.clone()
    }

    fn encode(&self, word: &str) -> Pieces {
        match &self.endings {
            Some(endings) => endings.encode(&self.words, word),
            None => Pieces {
                stem: self.words.index.get(word).copied().unwrap_or(UNKNOWN_ID),
                suffix: NO_SUFFIX_ID,
            },
        }
    }

    fn split(&self, word: &str) -> Option<Pieces> {
        match &self.endings {
            Some(endings) => endings.split(&self.words, word),
            None => self.words.index.get(word).map(|&stem| Pieces {
                stem,
                suffix: NO_SUFFIX_ID,
            }),
        }
    }

    pub fn covers(&self, word: &str) -> bool {
        self.split(word).is_some()
    }

    pub fn probability(&self, distribution: &Distribution, key: &str) -> Option<f64> {
        self.word_probability(distribution, key, true)
    }

    pub fn rough_probability(&self, distribution: &Distribution, key: &str) -> Option<f64> {
        self.word_probability(distribution, key, false)
    }

    fn word_probability(
        &self,
        distribution: &Distribution,
        key: &str,
        expand_suffixes: bool,
    ) -> Option<f64> {
        let pieces = self.split(key)?;
        let stem = distribution.probabilities[pieces.stem];
        let Some(endings) = &self.endings else {
            return Some(f64::from(stem));
        };
        let suffix = if expand_suffixes && stem >= MIN_EXPANDED_STEM_PROBABILITY {
            self.suffix_probabilities(endings, distribution, pieces.stem)[pieces.suffix]
        } else {
            endings.suffix_scores[pieces.suffix].exp()
        };
        Some(f64::from(stem * suffix))
    }

    fn suffix_probabilities(
        &self,
        endings: &Endings,
        distribution: &Distribution,
        stem: usize,
    ) -> Arc<[f32]> {
        let mut known = distribution
            .endings
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::clone(known.entry(stem).or_insert_with(|| {
            endings
                .distribution(&self.words, &distribution.state, stem)
                .into()
        }))
    }

    fn most_likely(
        &self,
        distribution: &Distribution,
        ids: impl Iterator<Item = usize>,
        limit: usize,
    ) -> Vec<(usize, f32)> {
        let mut ranked: Vec<(usize, f32)> =
            ids.map(|id| (id, distribution.probabilities[id])).collect();
        if ranked.len() > limit {
            ranked.select_nth_unstable_by(limit, descending);
            ranked.truncate(limit);
        }
        ranked.sort_by(descending);
        ranked
    }

    pub fn top_word(&self, distribution: &Distribution) -> Option<(String, f32)> {
        let ids = self.first_id..self.words.names.len();
        let Some(endings) = &self.endings else {
            let (id, probability) = *self.most_likely(distribution, ids, 1).first()?;
            return Some((self.words.names[id].clone(), probability));
        };
        let mut best: Option<(Pieces, f32)> = None;
        for (stem, probability) in self.most_likely(distribution, ids, MAX_EXPANDED_STEMS) {
            if best.is_some_and(|(_, top)| top >= probability) {
                break;
            }
            let suffixes = self.suffix_probabilities(endings, distribution, stem);
            for (suffix, share) in suffixes.iter().enumerate() {
                let joint = probability * share;
                if best.is_none_or(|(_, top)| joint > top) {
                    best = Some((Pieces { stem, suffix }, joint));
                }
            }
        }
        best.map(|(pieces, probability)| (self.spell(endings, pieces), probability))
    }

    fn spell(&self, endings: &Endings, pieces: Pieces) -> String {
        format!(
            "{}{}",
            self.words.names[pieces.stem], endings.suffixes.names[pieces.suffix]
        )
    }

    pub fn completions(
        &self,
        distribution: &Distribution,
        prefix: &str,
        limit: usize,
    ) -> Vec<(String, f32)> {
        let Some(endings) = &self.endings else {
            return Vec::new();
        };
        let longer = self.most_likely(
            distribution,
            endings.stems_with_prefix(&self.words, prefix),
            MAX_COMPLETED_STEMS,
        );
        let shorter = splits(prefix).skip(1).filter_map(|(stem, rest)| {
            let &id = self.words.index.get(stem)?;
            Some((id, distribution.probabilities[id], rest))
        });
        let mut stems: Vec<(usize, f32, &str)> = longer
            .into_iter()
            .map(|(id, probability)| (id, probability, ""))
            .chain(shorter)
            .collect();
        stems.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut found: Vec<(Pieces, f32)> = Vec::new();
        for (stem, probability, rest) in stems {
            if found.len() >= limit {
                found.select_nth_unstable_by(limit - 1, descending);
                found.truncate(limit);
                if found[limit - 1].1 >= probability {
                    break;
                }
            }
            let suffixes = self.suffix_probabilities(endings, distribution, stem);
            found.extend(
                endings
                    .suffixes
                    .names
                    .iter()
                    .zip(suffixes.iter())
                    .enumerate()
                    .filter(|(_, (name, _))| name.starts_with(rest))
                    .map(|(suffix, (_, share))| (Pieces { stem, suffix }, probability * share)),
            );
        }
        found.sort_by(descending);
        found
            .into_iter()
            .map(|(pieces, probability)| (pieces, self.spell(endings, pieces), probability))
            .filter(|(pieces, word, _)| endings.split(&self.words, word) == Some(*pieces))
            .map(|(_, word, probability)| (word, probability))
            .take(limit)
            .collect()
    }

    fn embed(&self, pieces: Pieces, out: &mut [f32]) {
        out.fill(0.0);
        self.words.add_row(pieces.stem, out);
        if let Some(endings) = &self.endings {
            endings.suffixes.add_row(pieces.suffix, out);
        }
    }

    fn step(&self, input: &[f32], hidden: &mut [f32], cell: &mut [f32]) {
        let size = self.hidden;
        let mut gates = self.gate_bias.clone();
        for (gate, value) in gates.iter_mut().enumerate() {
            let row = gate * size..(gate + 1) * size;
            *value += dot(&self.input_weights[row.clone()], input)
                + dot(&self.recurrent_weights[row], hidden);
        }
        for unit in 0..size {
            let input_gate = sigmoid(gates[unit]);
            let forget_gate = sigmoid(gates[size + unit]);
            let candidate = gates[2 * size + unit].tanh();
            let output_gate = sigmoid(gates[3 * size + unit]);
            cell[unit] = forget_gate * cell[unit] + input_gate * candidate;
            hidden[unit] = output_gate * cell[unit].tanh();
        }
    }

    pub fn distribution(&self, context: &[String]) -> Arc<Distribution> {
        let start = context.len().saturating_sub(MAX_CONTEXT_WORDS);
        let context = &context[start..];
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(position) = cache
            .iter()
            .position(|(cached, _)| cached.as_slice() == context)
            && let Some(entry) = cache.remove(position)
        {
            let distribution = Arc::clone(&entry.1);
            cache.push_front(entry);
            return distribution;
        }
        let mut hidden = vec![0.0; self.hidden];
        let mut cell = vec![0.0; self.hidden];
        let mut input = vec![0.0; self.hidden];
        let sentence_start = Pieces {
            stem: START_ID,
            suffix: NO_SUFFIX_ID,
        };
        for pieces in
            std::iter::once(sentence_start).chain(context.iter().map(|word| self.encode(word)))
        {
            self.embed(pieces, &mut input);
            self.step(&input, &mut hidden, &mut cell);
        }
        let mut probabilities = self.words.logits(&hidden);
        probabilities[..self.first_id].fill(f32::NEG_INFINITY);
        softmax(&mut probabilities);
        let distribution = Arc::new(Distribution {
            probabilities,
            state: hidden,
            endings: Mutex::default(),
        });
        cache.truncate(CACHED_DISTRIBUTIONS - 1);
        cache.push_front((context.to_vec(), Arc::clone(&distribution)));
        distribution
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_model_bytes() -> Vec<u8> {
        let vocab = ["<unk>", "<s>", "hello", "world"];
        let hidden = 2usize;
        let mut bytes = WORD_MAGIC.to_vec();
        bytes.extend((vocab.len() as u32).to_le_bytes());
        bytes.extend((hidden as u32).to_le_bytes());
        for word in vocab {
            bytes.extend((word.len() as u16).to_le_bytes());
            bytes.extend(word.as_bytes());
        }
        bytes.extend([0i8, 0, 10, -10, 100, 20, -50, 90].map(|value| value as u8));
        for value in [0.01f32; 4].into_iter().chain([0.0, 0.0, 0.5, 0.1]) {
            bytes.extend(value.to_le_bytes());
        }
        for index in 0..(2 * 4 * hidden * hidden) {
            bytes.extend((((index % 5) as f32 - 2.0) * 0.3).to_le_bytes());
        }
        for _ in 0..(4 * hidden) {
            bytes.extend(0.1f32.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn parses_and_produces_a_distribution_over_real_words() {
        let model = NextWordModel::parse(&tiny_model_bytes()).unwrap();
        let distribution = model.distribution(&["hello".to_owned()]);
        let total: f32 = distribution.probabilities.iter().sum();
        assert!((total - 1.0).abs() < 1e-5);
        assert_eq!(distribution.probabilities[0], 0.0);
        assert_eq!(distribution.probabilities[START_ID], 0.0);
        let (top, _) = model.top_word(&distribution).unwrap();
        assert!(["hello", "world"].contains(&top.as_str()));
        assert!(model.completions(&distribution, "wor", 5).is_empty());
        assert!(model.probability(&distribution, "world").is_some());
        assert!(model.probability(&distribution, "<s>").is_none());
        let again = model.distribution(&["hello".to_owned()]);
        assert!(Arc::ptr_eq(&distribution, &again));
    }

    fn push_table(bytes: &mut Vec<u8>, size: usize, hidden: usize, scores: &[f32]) {
        bytes.extend((0..size * hidden).map(|i| ((i * 37 % 101) as i8 - 50) as u8));
        let scales = std::iter::repeat_n(0.02f32, size);
        let bias = (0..size).map(|i| i as f32 * 0.1);
        for value in scales.chain(bias).chain(scores.iter().copied()) {
            bytes.extend(value.to_le_bytes());
        }
    }

    fn subword_model_bytes() -> Vec<u8> {
        let stems = ["<unk>", "<s>", "<num>", "kitab", "ev", "evdə", "kitabla"];
        let suffixes = ["", "da", "də", "lar", "ci", "r"];
        let hidden = 2usize;
        let mut bytes = SUBWORD_MAGIC.to_vec();
        for value in [stems.len(), suffixes.len(), hidden] {
            bytes.extend((value as u32).to_le_bytes());
        }
        for name in stems.iter().chain(&suffixes) {
            bytes.extend((name.len() as u16).to_le_bytes());
            bytes.extend(name.as_bytes());
        }
        let stem_scores = [0.0, 0.0, 0.0, -1.0, -1.0, -2.0, -6.0];
        let suffix_scores = [-0.5, -2.0, -2.0, -2.0, -4.0, -4.0];
        push_table(&mut bytes, stems.len(), hidden, &stem_scores);
        push_table(&mut bytes, suffixes.len(), hidden, &suffix_scores);
        for index in 0..(8 * hidden * hidden + 4 * hidden + 2 * hidden * hidden + hidden) {
            bytes.extend((((index % 5) as f32 - 2.0) * 0.3).to_le_bytes());
        }
        bytes
    }

    fn subword_model() -> NextWordModel {
        NextWordModel::parse(&subword_model_bytes()).unwrap()
    }

    fn spelled(model: &NextWordModel, word: &str) -> Option<(String, String)> {
        let endings = model.endings.as_ref().unwrap();
        let pieces = model.split(word)?;
        Some((
            model.words.names[pieces.stem].clone(),
            endings.suffixes.names[pieces.suffix].clone(),
        ))
    }

    #[test]
    fn splits_words_into_the_best_scoring_stem_and_suffix() {
        let model = subword_model();
        let pair = |stem: &str, suffix: &str| Some((stem.to_owned(), suffix.to_owned()));
        assert_eq!(spelled(&model, "kitablar"), pair("kitab", "lar"));
        assert_eq!(spelled(&model, "evdə"), pair("evdə", ""));
        assert_eq!(spelled(&model, "kitabda"), pair("kitab", "da"));
        assert_eq!(spelled(&model, "masa"), None);
        assert!(model.covers("evlar") && !model.covers("<num>da"));
    }

    #[test]
    fn numbers_and_unknown_words_keep_their_endings_as_context() {
        let model = subword_model();
        let pieces = |stem, suffix| Pieces { stem, suffix };
        assert_eq!(model.encode("1918-ci"), pieces(NUMBER_ID, 4));
        assert_eq!(model.encode("2026"), pieces(NUMBER_ID, NO_SUFFIX_ID));
        assert_eq!(model.encode("3d"), pieces(UNKNOWN_ID, NO_SUFFIX_ID));
        assert_eq!(model.encode("bakıda"), pieces(UNKNOWN_ID, 1));
        assert_eq!(model.encode("masalar"), pieces(UNKNOWN_ID, 3));
    }

    #[test]
    fn subword_probabilities_cover_every_stem_and_suffix_pair() {
        let model = subword_model();
        let distribution = model.distribution(&["kitablar".to_owned(), "1918-ci".to_owned()]);
        let endings = model.endings.as_ref().unwrap();
        let total: f32 = (FIRST_STEM_ID..model.words.names.len())
            .map(|stem| {
                let suffixes = model.suffix_probabilities(endings, &distribution, stem);
                distribution.probabilities[stem] * suffixes.iter().sum::<f32>()
            })
            .sum();
        assert!((total - 1.0).abs() < 1e-5);
        let (word, probability) = model.top_word(&distribution).unwrap();
        assert!(probability > 0.0 && !word.is_empty());
    }

    #[test]
    fn completions_reach_past_the_stem_into_the_suffix() {
        let model = subword_model();
        let distribution = model.distribution(&[]);
        let words = |prefix: &str| {
            let mut words: Vec<String> = model
                .completions(&distribution, prefix, 20)
                .into_iter()
                .map(|(word, probability)| {
                    let direct = model.probability(&distribution, &word).unwrap();
                    assert!((direct - f64::from(probability)).abs() < 1e-6);
                    word
                })
                .collect();
            words.sort_unstable();
            words
        };
        assert_eq!(
            words("kitabl"),
            [
                "kitabla",
                "kitablaci",
                "kitablada",
                "kitabladə",
                "kitablalar",
                "kitablar"
            ]
        );
        assert_eq!(words("kitabd"), ["kitabda", "kitabdə"]);
        assert!(words("masa").is_empty());
    }

    #[test]
    fn rough_probabilities_skip_the_suffix_distribution() {
        let model = subword_model();
        let distribution = model.distribution(&["kitab".to_owned()]);
        let rough = model.rough_probability(&distribution, "kitablar").unwrap();
        assert!(rough > 0.0);
        assert!(distribution.endings.lock().unwrap().is_empty());
        let exact = model.probability(&distribution, "kitablar").unwrap();
        assert!(exact > 0.0);
        assert_eq!(distribution.endings.lock().unwrap().len(), 1);

        let words = NextWordModel::parse(&tiny_model_bytes()).unwrap();
        let distribution = words.distribution(&["hello".to_owned()]);
        assert_eq!(
            words.rough_probability(&distribution, "world"),
            words.probability(&distribution, "world")
        );
    }

    #[test]
    fn rejects_headers_that_claim_more_data_than_the_file_holds() {
        let mut huge_vocabulary = WORD_MAGIC.to_vec();
        huge_vocabulary.extend(u32::MAX.to_le_bytes());
        huge_vocabulary.extend(1u32.to_le_bytes());
        huge_vocabulary.extend([0u8; 64]);
        assert!(matches!(
            NextWordModel::parse(&huge_vocabulary),
            Err(NeuralError::Truncated)
        ));
        let mut huge_hidden = WORD_MAGIC.to_vec();
        huge_hidden.extend(3u32.to_le_bytes());
        huge_hidden.extend(u32::MAX.to_le_bytes());
        assert!(matches!(
            NextWordModel::parse(&huge_hidden),
            Err(NeuralError::BadHeader)
        ));
    }

    #[test]
    fn never_panics_on_truncated_or_mutated_files() {
        for bytes in [tiny_model_bytes(), subword_model_bytes()] {
            for end in 0..bytes.len() {
                assert!(NextWordModel::parse(&bytes[..end]).is_err());
            }
            let mut state = 0x9e37_79b9_7f4a_7c15u64;
            for _ in 0..2000 {
                let mut mutated = bytes.clone();
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let index = (state as usize) % mutated.len();
                mutated[index] = (state >> 32) as u8;
                if let Ok(model) = NextWordModel::parse(&mutated) {
                    let distribution = model.distribution(&["kitablar".to_owned()]);
                    let _ = model.top_word(&distribution);
                    let _ = model.completions(&distribution, "ki", 5);
                    let _ = model.probability(&distribution, "evdə");
                }
            }
        }
    }

    #[test]
    fn rejects_truncated_or_foreign_files() {
        let bytes = tiny_model_bytes();
        assert!(matches!(
            NextWordModel::parse(&bytes[..bytes.len() - 1]),
            Err(NeuralError::Truncated)
        ));
        assert!(matches!(
            NextWordModel::parse(b"NOTAMODEL..."),
            Err(NeuralError::BadHeader)
        ));
    }
}
