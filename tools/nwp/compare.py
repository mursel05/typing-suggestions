import argparse
import struct
from pathlib import Path

import numpy as np
import torch

from segment import FIRST_STEM_ID, START_ID, Segmenter
from train import sentences

STEMS_EXPANDED = 64


class Reader:
    def __init__(self, path: Path):
        self.data, self.position = path.read_bytes(), 0

    def take(self, size: int) -> bytes:
        self.position += size
        return self.data[self.position - size : self.position]

    def integers(self, count: int):
        return struct.unpack(f"<{count}I", self.take(4 * count))

    def strings(self, count: int) -> list[str]:
        return [self.take(struct.unpack("<H", self.take(2))[0]).decode("utf-8") for _ in range(count)]

    def rows(self, count: int, hidden: int):
        return np.frombuffer(self.take(count * hidden), dtype=np.int8).reshape(count, hidden)

    def floats(self, *shape: int):
        values = np.frombuffer(self.take(4 * int(np.prod(shape))), dtype="<f4").reshape(shape)
        return torch.from_numpy(values.copy())


def run_lstm(inputs, input_weights, recurrent_weights, bias):
    hidden = bias.shape[0] // 4
    state, cell = torch.zeros(len(inputs), hidden), torch.zeros(len(inputs), hidden)
    outputs = []
    for step in range(inputs.shape[1]):
        gates = inputs[:, step] @ input_weights.t() + state @ recurrent_weights.t() + bias
        entry, forget, candidate, output = gates.chunk(4, dim=1)
        cell = torch.sigmoid(forget) * cell + torch.sigmoid(entry) * torch.tanh(candidate)
        state = torch.sigmoid(output) * torch.tanh(cell)
        outputs.append(state)
    return torch.stack(outputs, dim=1)


class WordModel:
    def __init__(self, reader: Reader):
        size, hidden = reader.integers(2)
        self.vocab = reader.strings(size)
        rows = torch.from_numpy(reader.rows(size, hidden).copy()).float()
        self.embedding = rows * reader.floats(size)[:, None]
        self.bias = reader.floats(size)
        self.lstm = reader.floats(4 * hidden, hidden), reader.floats(4 * hidden, hidden), reader.floats(4 * hidden)
        self.index = {word: index for index, word in enumerate(self.vocab) if index > 1}

    def covers(self, word: str) -> bool:
        return word in self.index

    def states(self, batch):
        length = max(map(len, batch))
        ids = torch.zeros(len(batch), length, dtype=torch.long)
        for row, sentence in enumerate(batch):
            ids[row, : len(sentence)] = torch.tensor([1] + [self.index.get(word, 0) for word in sentence[:-1]])
        return run_lstm(self.embedding[ids], *self.lstm)

    def top(self, states, count: int):
        logits = states @ self.embedding.t() + self.bias
        logits[:, :2] = -torch.inf
        values, ids = torch.softmax(logits, -1).topk(count)
        return [[(self.vocab[i], p) for i, p in zip(*row)] for row in zip(ids.tolist(), values.tolist())]


class SubwordModel:
    def __init__(self, reader: Reader):
        stems, suffixes, hidden = reader.integers(3)
        names = reader.strings(stems), reader.strings(suffixes)
        tables = []
        for size in (stems, suffixes):
            rows = torch.from_numpy(reader.rows(size, hidden).copy()).float()
            tables.append((rows * reader.floats(size)[:, None], reader.floats(size), reader.floats(size).tolist()))
        (self.stem, self.stem_bias, stem_scores), (self.suffix, self.suffix_bias, suffix_scores) = tables
        self.lstm = reader.floats(4 * hidden, hidden), reader.floats(4 * hidden, hidden), reader.floats(4 * hidden)
        self.combine, self.combine_bias = reader.floats(hidden, 2 * hidden), reader.floats(hidden)
        self.segmenter = Segmenter(*names, stem_scores, suffix_scores)

    def covers(self, word: str) -> bool:
        return self.segmenter.encode(word)[0] >= FIRST_STEM_ID

    def states(self, batch):
        length = max(map(len, batch))
        ids = torch.zeros(len(batch), length, 2, dtype=torch.long)
        for row, sentence in enumerate(batch):
            pieces = [(START_ID, 0)] + [self.segmenter.encode(word) for word in sentence[:-1]]
            ids[row, : len(sentence)] = torch.tensor(pieces)
        return run_lstm(self.stem[ids[..., 0]] + self.suffix[ids[..., 1]], *self.lstm)

    def top(self, states, count: int):
        logits = states @ self.stem.t() + self.stem_bias
        logits[:, :FIRST_STEM_ID] = -torch.inf
        values, stems = torch.softmax(logits, -1).topk(STEMS_EXPANDED)
        paired = torch.cat([states[:, None].expand(-1, STEMS_EXPANDED, -1), self.stem[stems]], dim=-1)
        joined = torch.tanh(paired @ self.combine.t() + self.combine_bias)
        endings = torch.softmax(joined @ self.suffix.t() + self.suffix_bias, -1)
        joint = (values[..., None] * endings).flatten(1)
        probabilities, places = joint.topk(count)
        names = self.segmenter
        return [
            [
                (names.stems[row_stems[place // len(names.suffixes)]] + names.suffixes[place % len(names.suffixes)], p)
                for place, p in zip(*row)
            ]
            for row_stems, *row in zip(stems.tolist(), places.tolist(), probabilities.tolist())
        ]


def load(path: Path):
    reader = Reader(path)
    magic = reader.take(8)
    return {b"TSNWP1\0\0": WordModel, b"TSNWP2\0\0": SubwordModel}[magic](reader)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("models", type=Path, nargs="+")
    parser.add_argument("--text", type=Path)
    parser.add_argument("--column", type=int, default=None)
    parser.add_argument("--context", action="append", default=[])
    parser.add_argument("--batch", type=int, default=32)
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--threads", type=int, default=2)
    args = parser.parse_args()
    torch.set_num_threads(args.threads)
    corpus = list(sentences(args.text, args.column, None)) if args.text else []
    if args.limit:
        corpus = corpus[: args.limit]
    corpus.sort(key=len)
    for path in args.models:
        model = load(path)
        for context in args.context:
            words = context.split()
            ranked = model.top(model.states([words + ["?"]])[:, -1], 3)[0]
            print(f"{path.name} | {context} | " + " ".join(f"{word} {p:.5f}" for word, p in ranked))
        total = covered = first = third = sure = sure_right = 0
        for start in range(0, len(corpus), args.batch):
            batch = corpus[start : start + args.batch]
            states = model.states(batch)
            words = [word for sentence in batch for word in sentence]
            flat = torch.cat([states[row, : len(sentence)] for row, sentence in enumerate(batch)])
            for word, ranked in zip(words, model.top(flat, 3)):
                guesses = [guess for guess, _ in ranked]
                total += 1
                covered += model.covers(word)
                first += word == guesses[0]
                third += word in guesses
                if ranked[0][1] >= 0.5:
                    sure += 1
                    sure_right += word == guesses[0]
        if total:
            print(
                f"{path.name}: {total} words, coverage {covered / total:.1%}, top-1 {first / total:.1%}, "
                f"top-3 {third / total:.1%}, sure {sure / total:.1%} right {sure_right / max(sure, 1):.1%}",
                flush=True,
            )


if __name__ == "__main__":
    main()
