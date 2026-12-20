import math
import re
from collections import Counter

LETTERS = "abcçdeəfgğhxıijkqlmnoöprsştuüvyz"
WORD = re.compile(f"[{LETTERS}]+(?:-[{LETTERS}]+)*$")
NUMBER_WORD = re.compile(r"[0-9]+(?:-(.+))?$")
SPECIALS = ["<unk>", "<s>", "<num>"]
UNKNOWN_ID, START_ID, NUMBER_ID = range(3)
FIRST_STEM_ID = 3
MIN_STEM_CHARS = 2
MAX_SUFFIX_CHARS = 14
MIN_SUFFIX_STEMS = 30
MIN_GRAMMAR_STEMS = 3
MAX_SUFFIX_CANDIDATES = 6000
STEM_COUNT_POWER = 0.8
UNSPLITTABLE_LOSS = 15.0
SHRINK = (8, 6, 4.5, 3.4, 2.6, 2, 1.6, 1.35, 1.15, 1.05, 1, 1, 1)


def harmonic(pattern: str) -> set[str]:
    forms = set()
    for open_vowel, close_vowels in (("a", "ıu"), ("ə", "iü")):
        for close in close_vowels:
            forms.add(pattern.replace("A", open_vowel).replace("I", close))
        if "A" in pattern and "I" in pattern:
            narrow = "ı" if open_vowel == "a" else "i"
            head, tail = pattern[: pattern.index("A")], pattern[pattern.index("A") :]
            for close in close_vowels:
                forms.add(
                    head.replace("I", close)
                    + tail.replace("A", open_vowel).replace("I", narrow)
                )
    return forms


def softened(pattern: str) -> set[str]:
    return {form.replace("əq", "ək").replace("iq", "ik").replace("üq", "ük") for form in harmonic(pattern)}


def grammar_suffixes() -> set[str]:
    forms = set()
    possessives = ["Im", "m", "In", "n", "I", "sI", "ImIz", "mIz", "InIz", "nIz"]
    cases = ["", "In", "nIn", "A", "yA", "nA", "I", "nI", "yI", "dA", "ndA", "dAn", "ndAn", "lA", "dIr", "dIrlAr"]
    for plural in ("", "lAr"):
        for possessive in ["", *possessives]:
            for case in cases:
                forms |= harmonic(plural + possessive + case)
    persons = ["", "m", "q", "Am", "sAn", "Iq", "sInIz", "lAr", "dIr", "dI", "dIm", "dIn", "dIq", "dInIz", "dIlAr", "sA", "mI"]
    tenses = ["Ir", "yIr", "mIr", "Ar", "yAr", "mAz", "AcAq", "yAcAq", "mAyAcAq", "mIş", "mAmIş", "mAlI", "mAmAlI", "AcA", "yAcA", "mAyAcA", "mAlIy"]
    for tense in tenses:
        for person in persons:
            forms |= softened(tense + person)
    for person in ("m", "n", "q", "nIz", "lAr", "", "mI"):
        for tense in ("dI", "mAdI", "sA", "mAsA", "A", "yA", "mAyA"):
            forms |= softened(tense + person)
    for ending in ("mAq", "mAmAq", "mAk", "In", "yIn", "mAyIn", "Ib", "yIb", "mAyIb", "ArAq", "yArAq", "Anda", "AndA", "yAndA", "An", "yAn", "mAyAn", "dIqdA", "mAdAn", "AcAğ", "AcAğIm", "yAcAğIm", "AcAğIq", "yAcAğIq", "AcAğAm", "yAcAğAm", "mAyAcAğAm"):
        forms |= softened(ending)
    for possessive in ("Im", "In", "I", "ImIz", "InIz", "lArI"):
        for case in ("", "A", "nA", "nI", "I", "dA", "ndA", "dAn", "ndAn"):
            for participle in ("dIğ", "mAdIğ", "AcAğ", "mAyAcAğ"):
                forms |= harmonic(participle + possessive + case)
    return {form.replace("əğ", "əy") for form in forms if form} | {form for form in forms if form}


def splits(word: str):
    longest = min(MAX_SUFFIX_CHARS, len(word) - MIN_STEM_CHARS)
    yield word, ""
    for size in range(1, longest + 1):
        yield word[:-size], word[-size:]


def log_shares(counts: dict[str, float]) -> dict[str, float]:
    total = math.log(sum(counts.values()))
    return {piece: math.log(count) - total for piece, count in counts.items()}


def learn(corpus_counts: Counter, stem_limit: int, suffix_limit: int, min_count: int):
    counts = [
        (word, count)
        for word, count in corpus_counts.most_common()
        if count >= min_count and WORD.match(word)
    ]
    words = {word for word, _ in counts}
    support = Counter(
        suffix for word in words for stem, suffix in splits(word) if suffix and stem in words
    )
    grammar = {suffix for suffix in grammar_suffixes() if support[suffix] >= MIN_GRAMMAR_STEMS}
    allowed = grammar | {
        suffix
        for suffix, stems in support.most_common(MAX_SUFFIX_CANDIDATES)
        if stems >= MIN_SUFFIX_STEMS
    }
    candidates = [
        (word, count, [(stem, suffix) for stem, suffix in splits(word) if not suffix or suffix in allowed])
        for word, count in counts
    ]
    stems, suffixes = Counter(), Counter()
    for _, count, options in candidates:
        for stem, suffix in options:
            stems[stem] += count / len(options)
            suffixes[suffix] += count / len(options)
    stem_scores, suffix_scores = log_shares(stems), log_shares(suffixes)
    for factor in SHRINK:
        stems, suffixes, stem_loss, suffix_loss = Counter(), Counter(), Counter(), Counter()
        for _, count, options in candidates:
            scored = sorted(
                (
                    (stem_scores[stem] + suffix_scores[suffix], stem, suffix)
                    for stem, suffix in options
                    if stem in stem_scores and suffix in suffix_scores
                ),
                reverse=True,
            )
            if not scored:
                continue
            best, stem, suffix = scored[0]
            stems[stem] += count
            suffixes[suffix] += count
            loss = min(best - scored[1][0], UNSPLITTABLE_LOSS) if len(scored) > 1 else UNSPLITTABLE_LOSS
            stem_loss[stem] += count**STEM_COUNT_POWER * loss
            suffix_loss[suffix] += count**STEM_COUNT_POWER * loss
        kept = {suffix for suffix, _ in suffix_loss.most_common(int(suffix_limit * factor))}
        kept |= grammar | {""}
        stem_scores = log_shares({stem: stems[stem] for stem, _ in stem_loss.most_common(int(stem_limit * factor))})
        suffix_scores = log_shares({suffix: max(suffixes[suffix], 1) for suffix in kept})
    order = sorted(stem_scores, key=lambda stem: (-stem_scores[stem], stem))
    endings = sorted(suffix_scores, key=lambda suffix: (suffix != "", -suffix_scores[suffix], suffix))
    return Segmenter(
        SPECIALS + order,
        endings,
        [0.0] * len(SPECIALS) + [stem_scores[stem] for stem in order],
        [suffix_scores[suffix] for suffix in endings],
    )


class Segmenter:
    def __init__(self, stems, suffixes, stem_scores, suffix_scores):
        self.stems, self.suffixes = stems, suffixes
        self.stem_scores, self.suffix_scores = stem_scores, suffix_scores
        self.stem_index = {stem: index for index, stem in enumerate(stems)}
        self.suffix_index = {suffix: index for index, suffix in enumerate(suffixes)}

    def split(self, word: str) -> tuple[int, int] | None:
        best = None
        for stem, suffix in splits(word):
            stem_id, suffix_id = self.stem_index.get(stem), self.suffix_index.get(suffix)
            if stem_id is None or suffix_id is None:
                continue
            score = self.stem_scores[stem_id] + self.suffix_scores[suffix_id]
            if best is None or score > best[0]:
                best = (score, stem_id, suffix_id)
        return None if best is None else best[1:]

    def encode(self, word: str) -> tuple[int, int]:
        number = NUMBER_WORD.match(word)
        if number:
            return NUMBER_ID, self.suffix_index.get(number.group(1) or "", 0)
        pieces = self.split(word)
        if pieces:
            return pieces
        for stem, suffix in reversed(list(splits(word))):
            if suffix in self.suffix_index:
                return UNKNOWN_ID, self.suffix_index[suffix]
        return UNKNOWN_ID, 0
