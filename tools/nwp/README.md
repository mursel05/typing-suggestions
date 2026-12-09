# Next-word model training

Trains the small word-level LSTM that ships as `crates/predictor/data/en_nwp.bin`.

```powershell
pip install --user torch --index-url https://download.pytorch.org/whl/cpu
python tools/nwp/train.py <tatoeba sentences.csv or .bz2> --column 2 --language eng `
  --dictionary crates/predictor/data/en_30k.txt --out crates/predictor/data/en_nwp.bin
```

The corpus is Tatoeba's `sentences.csv` (id, language, text; CC BY 2.0 FR). The vocabulary is the most frequent corpus words that are also in `en_30k.txt`. Output format: magic `TSNWP1`, vocabulary, int8 tied embedding with per-row scales, output bias, then the LSTM weights and summed biases as f32.
