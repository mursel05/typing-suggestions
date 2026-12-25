# Base dictionary data

`en_30k.txt` is derived from `content/2018/en/en_50k.txt` in [hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords) (word frequencies from the OpenSubtitles 2018 corpus), licensed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).

Changes: kept the 30,000 most frequent alphabetic words (single letters other than "a" and "i" removed), dropped common profanity and contraction fragments such as `don` and `didn`. This derived file is also distributed under CC BY-SA 4.0.

`en_bigrams.txt` counts adjacent word pairs from the English sentences of [Tatoeba](https://tatoeba.org) (CC BY 2.0 FR), keeping pairs seen at least 5 times whose words are in `en_30k.txt`, up to 24 followers per word.

`az/words.txt` is derived from the [LocalDoc/azerbaijani_words_frequency](https://huggingface.co/datasets/LocalDoc/azerbaijani_words_frequency) dataset (80,000 word frequencies from the AzTC corpus: websites, news, books, Wikipedia, legislation and scientific articles), licensed under the MIT License, copyright LocalDoc.

Changes: kept the 30,000 most frequent words written only in Azerbaijani Latin letters (hyphenated forms allowed), dropped a few English and web tokens such as `the`, `of` and `www`.

MIT License notice for the source dataset:

> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

`en_rules.txt` and `az/rules.txt` are written for this project. They hold the letters tried when fixing a typo (`alphabet`) and letter cases that differ from the Unicode default (`uppercase`, `lowercase`).

`en_nwp.bin` is a small word-level LSTM next-word model (20,000-word vocabulary, 256 units, int8 tied embedding), trained with `tools/nwp/run_size_compare.ps1 -Language en -Hidden 256 -Epochs 4` on about 5.4M sentences: a sample of the first shard of [FineWeb](https://huggingface.co/datasets/HuggingFaceFW/fineweb) `sample-10BT` ([ODC-By 1.0](https://opendatacommons.org/licenses/by/1-0/)) and the English sentences of [Tatoeba](https://tatoeba.org) (CC BY 2.0 FR).

`az/nwp.bin` is a stem and suffix version of that model for Azerbaijani (18,000 stems and about 1,900 endings learned from the corpus, 256 units, int8 embeddings), trained with `tools/nwp/run_size_compare.ps1` for 2 epochs on about 2.5M sentences sampled from [FineWeb-2](https://huggingface.co/datasets/HuggingFaceFW/fineweb-2) (`azj_Latn`, [ODC-By 1.0](https://opendatacommons.org/licenses/by/1-0/)), the articles of [Azerbaijani Wikipedia](https://az.wikipedia.org) ([CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)) and the Azerbaijani sentences of [Tatoeba](https://tatoeba.org) (CC BY 2.0 FR). A fifth of the training sentences was also added without diacritics. The model is distributed under CC BY-SA 4.0.
