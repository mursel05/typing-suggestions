use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::dictionary::Language;

const MAGIC: &[u8; 8] = b"TSNWP1\0\0";
const BOS_INDEX: usize = 1;
const FIRST_WORD_INDEX: usize = 2;
const MAX_CONTEXT_WORDS: usize = 12;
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
    vocab: Vec<String>,
    index: HashMap<String, usize>,
    hidden: usize,
    embedding: Vec<i8>,
    scales: Vec<f32>,
    output_bias: Vec<f32>,
    input_weights: Vec<f32>,
    recurrent_weights: Vec<f32>,
    gate_bias: Vec<f32>,
    cache: Mutex<VecDeque<(Vec<String>, Arc<Distribution>)>>,
}

#[derive(Debug)]
pub struct Distribution {
    probabilities: Vec<f32>,
}

impl Distribution {
    pub fn top(&self) -> Option<(usize, f32)> {
        self.probabilities
            .iter()
            .copied()
            .enumerate()
            .skip(FIRST_WORD_INDEX)
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }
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

fn sigmoid(value: f32) -> f32 {
    1.0 / (1.0 + (-value).exp())
}

impl NextWordModel {
    pub fn parse(bytes: &[u8]) -> Result<Self, NeuralError> {
        let mut reader = Reader { bytes };
        if reader.take(MAGIC.len())? != MAGIC {
            return Err(NeuralError::BadHeader);
        }
        let vocab_size = reader.u32()? as usize;
        let hidden = reader.u32()? as usize;
        if vocab_size <= FIRST_WORD_INDEX || hidden == 0 || hidden > 4096 {
            return Err(NeuralError::BadHeader);
        }
        if vocab_size > reader.bytes.len() / 2 {
            return Err(NeuralError::Truncated);
        }
        let mut vocab = Vec::with_capacity(vocab_size);
        for _ in 0..vocab_size {
            let length = reader.u16()? as usize;
            let word = std::str::from_utf8(reader.take(length)?)
                .map_err(|_| NeuralError::BadVocabulary)?;
            vocab.push(word.to_owned());
        }
        let embedding = reader
            .take(vocab_size * hidden)?
            .iter()
            .map(|&byte| byte as i8)
            .collect();
        let scales = reader.f32s(vocab_size)?;
        let output_bias = reader.f32s(vocab_size)?;
        let input_weights = reader.f32s(4 * hidden * hidden)?;
        let recurrent_weights = reader.f32s(4 * hidden * hidden)?;
        let gate_bias = reader.f32s(4 * hidden)?;
        let index = vocab
            .iter()
            .enumerate()
            .skip(FIRST_WORD_INDEX)
            .map(|(id, word)| (word.clone(), id))
            .collect();
        Ok(Self {
            vocab,
            index,
            hidden,
            embedding,
            scales,
            output_bias,
            input_weights,
            recurrent_weights,
            gate_bias,
            cache: Mutex::new(VecDeque::with_capacity(CACHED_DISTRIBUTIONS)),
        })
    }

    pub fn for_language(language: Language) -> Option<&'static Self> {
        match language {
            Language::English => Self::english(),
            Language::Azerbaijani => Self::azerbaijani(),
        }
    }

    pub fn english() -> Option<&'static Self> {
        static ENGLISH: OnceLock<Option<NextWordModel>> = OnceLock::new();
        ENGLISH
            .get_or_init(|| NextWordModel::parse(include_bytes!("../data/en_nwp.bin")).ok())
            .as_ref()
    }

    pub fn azerbaijani() -> Option<&'static Self> {
        static AZERBAIJANI: OnceLock<Option<NextWordModel>> = OnceLock::new();
        AZERBAIJANI
            .get_or_init(|| NextWordModel::parse(include_bytes!("../data/az_nwp.bin")).ok())
            .as_ref()
    }

    pub fn word(&self, id: usize) -> &str {
        &self.vocab[id]
    }

    pub fn top_word(&self, distribution: &Distribution) -> Option<(String, f32)> {
        let (id, probability) = distribution.top()?;
        Some((self.vocab[id].clone(), probability))
    }

    pub fn probability(&self, distribution: &Distribution, key: &str) -> Option<f64> {
        self.index
            .get(key)
            .map(|&id| f64::from(distribution.probabilities[id]))
    }

    fn embed(&self, id: usize, out: &mut [f32]) {
        let row = &self.embedding[id * self.hidden..(id + 1) * self.hidden];
        let scale = self.scales[id];
        for (value, &weight) in out.iter_mut().zip(row) {
            *value = f32::from(weight) * scale;
        }
    }

    fn step(&self, input: &[f32], hidden: &mut [f32], cell: &mut [f32]) {
        let size = self.hidden;
        let mut gates = self.gate_bias.clone();
        for (gate, value) in gates.iter_mut().enumerate() {
            let input_row = &self.input_weights[gate * size..(gate + 1) * size];
            let recurrent_row = &self.recurrent_weights[gate * size..(gate + 1) * size];
            *value += dot(input_row, input) + dot(recurrent_row, hidden);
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
        let size = self.hidden;
        let mut hidden = vec![0.0; size];
        let mut cell = vec![0.0; size];
        let mut input = vec![0.0; size];
        let ids = std::iter::once(BOS_INDEX).chain(
            context
                .iter()
                .map(|word| self.index.get(word).copied().unwrap_or(0)),
        );
        for id in ids {
            self.embed(id, &mut input);
            self.step(&input, &mut hidden, &mut cell);
        }
        let mut logits: Vec<f32> = (0..self.vocab.len())
            .map(|id| {
                let row = &self.embedding[id * size..(id + 1) * size];
                dot_i8(row, &hidden) * self.scales[id] + self.output_bias[id]
            })
            .collect();
        logits[0] = f32::NEG_INFINITY;
        logits[BOS_INDEX] = f32::NEG_INFINITY;
        let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut total = 0.0;
        for logit in &mut logits {
            *logit = (*logit - max).exp();
            total += *logit;
        }
        for logit in &mut logits {
            *logit /= total;
        }
        let distribution = Arc::new(Distribution {
            probabilities: logits,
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
        let mut bytes = MAGIC.to_vec();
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
        assert_eq!(distribution.probabilities[BOS_INDEX], 0.0);
        let (top, _) = distribution.top().unwrap();
        assert!(top >= FIRST_WORD_INDEX);
        assert!(model.probability(&distribution, "world").is_some());
        assert!(model.probability(&distribution, "<s>").is_none());
        let again = model.distribution(&["hello".to_owned()]);
        assert!(Arc::ptr_eq(&distribution, &again));
    }

    #[test]
    fn rejects_headers_that_claim_more_data_than_the_file_holds() {
        let mut huge_vocabulary = MAGIC.to_vec();
        huge_vocabulary.extend(u32::MAX.to_le_bytes());
        huge_vocabulary.extend(1u32.to_le_bytes());
        huge_vocabulary.extend([0u8; 64]);
        assert!(matches!(
            NextWordModel::parse(&huge_vocabulary),
            Err(NeuralError::Truncated)
        ));
        let mut huge_hidden = MAGIC.to_vec();
        huge_hidden.extend(3u32.to_le_bytes());
        huge_hidden.extend(u32::MAX.to_le_bytes());
        assert!(matches!(
            NextWordModel::parse(&huge_hidden),
            Err(NeuralError::BadHeader)
        ));
    }

    #[test]
    fn never_panics_on_truncated_or_mutated_files() {
        let bytes = tiny_model_bytes();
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
                let _ = model.distribution(&["hello".to_owned()]);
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
