# Next-word model training

Trains the small word-level LSTM that ships as `crates/predictor/data/en_nwp.bin`.

```powershell
pip install --user torch --index-url https://download.pytorch.org/whl/cpu
python tools/nwp/train.py <tatoeba sentences.csv or .bz2> --column 2 --language eng `
  --dictionary crates/predictor/data/en_30k.txt --out crates/predictor/data/en_nwp.bin
```

The corpus is Tatoeba's `sentences.csv` (id, language, text; CC BY 2.0 FR). The vocabulary is the most frequent corpus words that are also in `en_30k.txt`. Output format: magic `TSNWP1`, vocabulary, int8 tied embedding with per-row scales, output bias, then the LSTM weights and summed biases as f32.

Long runs: pass `--checkpoint run.pt` to save the model and optimizer every 500 steps. Running the same command again resumes from the last checkpoint, with the same batch order, so an interrupted run ends with the same model. Large corpora can be capped with `--max-sentences`, which samples while reading.

## Azerbaijani: stems and suffixes

Azerbaijani words take long chains of endings, so a 20,000-word vocabulary misses about a quarter of running text. The Azerbaijani model predicts a stem and then its ending instead:

```powershell
python tools/nwp/wiki_text.py azwiki-latest-pages-articles.xml.bz2 --out azwiki.txt
python tools/nwp/train_subword.py azwiki.txt --out az_nwp.bin --max-sentences 3000000 --checkpoint run.pt
python tools/nwp/compare.py crates/predictor/data/az/nwp.bin az_nwp.bin --text held_out.txt
```

- `segment.py` learns the stem and suffix lists from word counts. Each word is one stem plus at most one (possibly compound) suffix, so the LSTM still takes one step per word. Frequent whole words stay whole.
- `train_subword.py` trains the LSTM with two outputs: the stem, then the suffix given the stem. Output format: magic `TSNWP2`, stem and suffix lists, two int8 embeddings with scales, biases and split scores, then the LSTM and suffix-layer weights as f32.
- `compare.py` reports coverage, top-1 and top-3 next-word accuracy of exported models on the same text. `cargo run --release -p predictor --example next_words -- model.bin "some context"` prints the Rust side for checking that both agree.

## Choosing the hidden size on a GPU

`run_size_compare.ps1` trains the Azerbaijani model at hidden size 128 and 256 on an NVIDIA GPU and compares them. The shipped `az/nwp.bin` is its 256 model:

```powershell
powershell -ExecutionPolicy Bypass -File tools\nwp\run_size_compare.ps1 -CheckOnly
powershell -ExecutionPolicy Bypass -File tools\nwp\run_size_compare.ps1
```

- `-CheckOnly` checks the driver, installs Python if needed, and installs a CUDA build of PyTorch into `%USERPROFILE%\tsg-train\venv`, picking the newest CUDA version the driver supports.
- The full run downloads one FineWeb-2 `azj_Latn` shard (about 3.5 GB, ODC-By), the Azerbaijani Wikipedia dump and Tatoeba, prepares the corpus, trains both sizes, and writes `%USERPROFILE%\tsg-train\runs\results.txt`. It keeps the computer awake while it runs, and every step resumes where it stopped when the script is run again.
- `prepare_corpus.py` samples about 2.5M FineWeb-2 sentences, adds Wikipedia and Tatoeba, removes duplicates, and holds out `eval.txt` by sentence hash, so no evaluation sentence is in training. With `--folding`, a fraction of training sentences (`--fold-fraction`, default 0.2) is also added without diacritics, using the replacement table in `data/az_folding.tsv`, so the model learns how people type without Azerbaijani letters. `eval_folded.txt` is the same evaluation text without diacritics.
- `train.py` and `train_subword.py` take `--device auto|cpu|cuda` (auto uses the GPU when PyTorch sees one).
- `cargo run --release -p predictor --example nwp_latency -- a.bin b.bin --text eval.txt` measures Rust inference time per key while typing the text, with the worst case for the first key of each word, where the context changes.
