# Next-word model training

Trains the small word-level LSTM that ships as `crates/predictor/data/en_nwp.bin`.

```powershell
pip install --user torch --index-url https://download.pytorch.org/whl/cpu
python tools/nwp/train.py <tatoeba sentences.csv or .bz2> --column 2 --language eng `
  --dictionary crates/predictor/data/en_30k.txt --out crates/predictor/data/en_nwp.bin
```

The corpus is Tatoeba's `sentences.csv` (id, language, text; CC BY 2.0 FR). The vocabulary is the most frequent corpus words that are also in `en_30k.txt`. Output format: magic `TSNWP1`, vocabulary, int8 tied embedding with per-row scales, output bias, then the LSTM weights and summed biases as f32.

Long runs: pass `--checkpoint run.pt` to save the model and optimizer every 500 steps. Running the same command again resumes from the last checkpoint, with the same batch order, so an interrupted run ends with the same model. Large corpora can be capped with `--max-sentences`, which samples while reading. Azerbaijani: `python tools/nwp/wiki_text.py azwiki-latest-pages-articles.xml.bz2 --out azwiki.txt`, then train on it with `--dictionary crates/predictor/data/az_30k.txt`.
