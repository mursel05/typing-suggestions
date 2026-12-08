# Base dictionary data

`en_30k.txt` is derived from `content/2018/en/en_50k.txt` in [hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords) (word frequencies from the OpenSubtitles 2018 corpus), licensed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).

Changes: kept the 30,000 most frequent alphabetic words (single letters other than "a" and "i" removed), dropped common profanity and contraction fragments such as `don` and `didn`. This derived file is also distributed under CC BY-SA 4.0.

`en_bigrams.txt` counts adjacent word pairs from the English sentences of [Tatoeba](https://tatoeba.org) (CC BY 2.0 FR), keeping pairs seen at least 5 times whose words are in `en_30k.txt`, up to 24 followers per word.
