# Third-party notices

The source code of Typing Suggestions is licensed under the MIT License (see [LICENSE](LICENSE)). The MIT License does not cover the data files below (English is built into the program; other languages are downloaded from the releases), which come from third parties and keep their own licenses. Details of how each file was made are in [crates/predictor/data/README.md](crates/predictor/data/README.md).

| File (in `crates/predictor/data/`) | Source | License |
| --- | --- | --- |
| `en_30k.txt` | [hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords), English list from the OpenSubtitles 2018 corpus (modified: top 30,000 words, filtered) | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). The derived file is also CC BY-SA 4.0. |
| `en_bigrams.txt` | Word pairs counted from the English sentences of [Tatoeba](https://tatoeba.org) | [CC BY 2.0 FR](https://creativecommons.org/licenses/by/2.0/fr/) |
| `en_nwp.bin` | Next-word model trained on [FineWeb](https://huggingface.co/datasets/HuggingFaceFW/fineweb) (`sample-10BT`) and the English sentences of Tatoeba | [ODC-By 1.0](https://opendatacommons.org/licenses/by/1-0/) (FineWeb), CC BY 2.0 FR (Tatoeba) |
| `az/words.txt` | [LocalDoc/azerbaijani_words_frequency](https://huggingface.co/datasets/LocalDoc/azerbaijani_words_frequency) (modified: top 30,000 Azerbaijani Latin words, filtered) | MIT License, copyright LocalDoc |
| `az/nwp.bin` | Next-word model trained on [FineWeb-2](https://huggingface.co/datasets/HuggingFaceFW/fineweb-2) (`azj_Latn`), [Azerbaijani Wikipedia](https://az.wikipedia.org) and the Azerbaijani sentences of Tatoeba | [ODC-By 1.0](https://opendatacommons.org/licenses/by/1-0/) (FineWeb-2), [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) (Wikipedia text), CC BY 2.0 FR (Tatoeba) |

The MIT License text for the LocalDoc dataset is reproduced in [crates/predictor/data/README.md](crates/predictor/data/README.md).

Tatoeba sentences are contributed by the Tatoeba community; Wikipedia articles by the Wikipedia contributors. These are credited collectively under the licenses above.

## Rust dependencies

The application links third-party Rust crates (for example `windows`, `serde`, `postcard`), each under its own permissive license. `Cargo.lock` lists the exact versions.
