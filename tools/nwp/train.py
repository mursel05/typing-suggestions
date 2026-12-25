import argparse
import bz2
import math
import random
import re
import struct
import sys
import time
from collections import Counter
from pathlib import Path

import numpy as np
import torch
from torch import nn

WORD = re.compile(r"[^\W_]+(?:['’\-_][^\W_]+)*")
SENTENCE_END = re.compile(r"[.!?;:…]+")
MAGIC = b"TSNWP1\0\0"
UNK, BOS = "<unk>", "<s>"


def fold_case(word: str) -> str:
    return word.lower().replace("i\u0307", "i")


def open_text(path: Path):
    if path.suffix == ".bz2":
        return bz2.open(path, "rt", encoding="utf-8", errors="replace")
    return open(path, "r", encoding="utf-8", errors="replace")


def tokenized(lines):
    for line in lines:
        for part in SENTENCE_END.split(line):
            words = [fold_case(word) for word in WORD.findall(part)]
            if 2 <= len(words) <= 40:
                yield words


def fields(handle, column: int, language: str | None):
    for line in handle:
        parts = line.rstrip("\n").split("\t")
        if language is not None and (len(parts) < 2 or parts[1] != language):
            continue
        if len(parts) > column:
            yield parts[column]


def sentences(path: Path, column: int | None, language: str | None):
    with open_text(path) as handle:
        yield from tokenized(handle if column is None else fields(handle, column, language))


def sample(stream, limit: int):
    if not limit:
        return list(stream)
    reservoir = []
    for seen, sentence in enumerate(stream):
        if seen < limit:
            reservoir.append(sentence)
        else:
            slot = random.randint(0, seen)
            if slot < limit:
                reservoir[slot] = sentence
    return reservoir


def build_vocab(dictionary: Path, corpus_counts: Counter, size: int):
    allowed = set()
    with open(dictionary, encoding="utf-8") as handle:
        for line in handle:
            word = fold_case(line.split(" ")[0].strip())
            if word:
                allowed.add(word)
    ranked = [word for word, _ in corpus_counts.most_common() if word in allowed]
    return [UNK, BOS] + ranked[: size - 2]


class Model(nn.Module):
    def __init__(self, vocab: int, hidden: int):
        super().__init__()
        self.embedding = nn.Embedding(vocab, hidden)
        self.lstm = nn.LSTM(hidden, hidden, batch_first=True)
        self.bias = nn.Parameter(torch.zeros(vocab))

    def forward(self, tokens):
        output, _ = self.lstm(self.embedding(tokens))
        return output @ self.embedding.weight.t() + self.bias


def batches(encoded, batch_size, max_len, epoch, skip=0):
    rng = random.Random(1000 + epoch)
    ordered = list(encoded)
    rng.shuffle(ordered)
    ordered.sort(key=len)
    groups = [ordered[i : i + batch_size] for i in range(0, len(ordered), batch_size)]
    rng.shuffle(groups)
    for group in groups[skip:]:
        length = min(max(len(s) for s in group), max_len + 1)
        inputs = torch.zeros(len(group), length - 1, dtype=torch.long)
        targets = torch.full((len(group), length - 1), -100, dtype=torch.long)
        for row, sentence in enumerate(group):
            sentence = sentence[:length]
            inputs[row, : len(sentence) - 1] = torch.tensor(sentence[:-1])
            targets[row, : len(sentence) - 1] = torch.tensor(sentence[1:])
        targets[targets == 0] = -100
        yield inputs, targets


def pick_device(name: str) -> torch.device:
    if name == "auto":
        name = "cuda" if torch.cuda.is_available() else "cpu"
    device = torch.device(name)
    if device.type == "cuda":
        if not torch.cuda.is_available():
            raise SystemExit("--device cuda was given but PyTorch sees no CUDA GPU")
        print(f"training on {torch.cuda.get_device_name(device)}", flush=True)
    else:
        print("training on CPU", flush=True)
    return device


def save_checkpoint(path: Path, model, optimizer, scheduler, step, steps, vocab):
    partial = path.with_suffix(path.suffix + ".tmp")
    torch.save(
        {
            "model": model.state_dict(),
            "optimizer": optimizer.state_dict(),
            "scheduler": scheduler.state_dict(),
            "step": step,
            "steps": steps,
            "vocab": vocab,
        },
        partial,
    )
    partial.replace(path)


def evaluate(model, encoded, batch_size, max_len, device):
    model.eval()
    loss_sum, count, correct = 0.0, 0, 0
    with torch.no_grad():
        for inputs, targets in batches(encoded, batch_size, max_len, 0):
            inputs, targets = inputs.to(device), targets.to(device)
            logits = model(inputs)
            mask = targets != -100
            loss_sum += nn.functional.cross_entropy(
                logits[mask], targets[mask], reduction="sum"
            ).item()
            correct += (logits[mask].argmax(-1) == targets[mask]).sum().item()
            count += mask.sum().item()
    model.train()
    return math.exp(loss_sum / max(count, 1)), correct / max(count, 1)


def export(model, vocab, path: Path):
    embedding = model.embedding.weight.detach().float().cpu()
    scale = embedding.abs().max(dim=1).values.clamp(min=1e-8) / 127.0
    quantized = torch.round(embedding / scale[:, None]).clamp(-127, 127).to(torch.int8)
    hidden = embedding.shape[1]
    with open(path, "wb") as out:
        out.write(MAGIC)
        out.write(struct.pack("<II", len(vocab), hidden))
        for word in vocab:
            data = word.encode("utf-8")
            out.write(struct.pack("<H", len(data)))
            out.write(data)
        out.write(quantized.numpy().tobytes())
        out.write(scale.numpy().astype("<f4").tobytes())
        out.write(model.bias.detach().cpu().numpy().astype("<f4").tobytes())
        lstm = model.lstm
        for tensor in (lstm.weight_ih_l0, lstm.weight_hh_l0):
            out.write(tensor.detach().cpu().numpy().astype("<f4").tobytes())
        bias = (lstm.bias_ih_l0 + lstm.bias_hh_l0).detach().cpu()
        out.write(bias.numpy().astype("<f4").tobytes())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("corpus", type=Path)
    parser.add_argument("--dictionary", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--column", type=int, default=None)
    parser.add_argument("--language", default=None)
    parser.add_argument("--vocab", type=int, default=20000)
    parser.add_argument("--hidden", type=int, default=128)
    parser.add_argument("--epochs", type=int, default=2)
    parser.add_argument("--batch", type=int, default=128)
    parser.add_argument("--max-len", type=int, default=24)
    parser.add_argument("--max-sentences", type=int, default=0)
    parser.add_argument("--threads", type=int, default=0)
    parser.add_argument("--checkpoint", type=Path, default=None)
    parser.add_argument("--checkpoint-every", type=int, default=500)
    parser.add_argument("--device", default="auto")
    args = parser.parse_args()

    random.seed(1)
    torch.manual_seed(1)
    if args.threads:
        torch.set_num_threads(args.threads)

    stream = (list(map(sys.intern, words)) for words in sentences(args.corpus, args.column, args.language))
    corpus = sample(stream, args.max_sentences)
    random.shuffle(corpus)
    counts = Counter(word for sentence in corpus for word in sentence)
    vocab = build_vocab(args.dictionary, counts, args.vocab)
    index = {word: i for i, word in enumerate(vocab)}
    encoded = [np.array([1] + [index.get(word, 0) for word in sentence], dtype=np.int32) for sentence in corpus]
    del corpus
    held_out = max(1000, len(encoded) // 100)
    valid, train = encoded[:held_out], encoded[held_out:]
    tokens = sum(len(s) - 1 for s in train)
    coverage = 1 - sum(counts[w] for w in counts if w not in index) / max(sum(counts.values()), 1)
    print(f"{len(train)} sentences, {tokens} tokens, vocab {len(vocab)}, coverage {coverage:.3f}", flush=True)

    device = pick_device(args.device)
    model = Model(len(vocab), args.hidden).to(device)
    optimizer = torch.optim.Adam(model.parameters(), lr=3e-3)
    steps = args.epochs * math.ceil(len(train) / args.batch)
    scheduler = torch.optim.lr_scheduler.OneCycleLR(optimizer, max_lr=3e-3, total_steps=steps)
    per_epoch = math.ceil(len(train) / args.batch)
    step = 0
    if args.checkpoint and args.checkpoint.exists():
        state = torch.load(args.checkpoint, map_location=device, weights_only=False)
        if state["vocab"] != vocab or state["steps"] != steps:
            raise SystemExit(f"{args.checkpoint} was made with a different corpus or settings")
        model.load_state_dict(state["model"])
        optimizer.load_state_dict(state["optimizer"])
        scheduler.load_state_dict(state["scheduler"])
        step = state["step"]
        print(f"resumed from {args.checkpoint} at step {step}/{steps}", flush=True)
    started = time.time()
    for epoch in range(step // per_epoch, args.epochs):
        for inputs, targets in batches(train, args.batch, args.max_len, epoch, step - epoch * per_epoch):
            inputs, targets = inputs.to(device, non_blocking=True), targets.to(device, non_blocking=True)
            logits = model(inputs)
            loss = nn.functional.cross_entropy(
                logits.reshape(-1, logits.shape[-1]), targets.reshape(-1), ignore_index=-100
            )
            optimizer.zero_grad()
            loss.backward()
            nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            optimizer.step()
            scheduler.step()
            step += 1
            if step % 500 == 0:
                elapsed = time.time() - started
                print(f"epoch {epoch} step {step}/{steps} loss {loss.item():.3f} {elapsed / 60:.1f} min", flush=True)
            if args.checkpoint and step % args.checkpoint_every == 0:
                save_checkpoint(args.checkpoint, model, optimizer, scheduler, step, steps, vocab)
        perplexity, accuracy = evaluate(model, valid, args.batch, args.max_len, device)
        print(f"epoch {epoch} valid perplexity {perplexity:.1f} top1 {accuracy:.3f}", flush=True)
        export(model, vocab, args.out)
        print(f"exported {args.out} ({args.out.stat().st_size / 1e6:.1f} MB)", flush=True)


if __name__ == "__main__":
    main()
