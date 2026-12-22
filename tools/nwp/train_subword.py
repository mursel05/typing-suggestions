import argparse
import math
import random
import struct
import sys
import time
from collections import Counter
from pathlib import Path

import numpy as np
import torch
from torch import nn

from segment import FIRST_STEM_ID, START_ID, Segmenter, learn
from train import pick_device, sample, save_checkpoint, sentences

MAGIC = b"TSNWP2\0\0"


class Model(nn.Module):
    def __init__(self, stems: int, suffixes: int, hidden: int):
        super().__init__()
        self.stem = nn.Embedding(stems, hidden)
        self.suffix = nn.Embedding(suffixes, hidden)
        self.lstm = nn.LSTM(hidden, hidden, batch_first=True)
        self.combine = nn.Linear(2 * hidden, hidden)
        self.stem_bias = nn.Parameter(torch.zeros(stems))
        self.suffix_bias = nn.Parameter(torch.zeros(suffixes))

    def states(self, stems, suffixes):
        output, _ = self.lstm(self.stem(stems) + self.suffix(suffixes))
        return output

    def stem_logits(self, states):
        return states @ self.stem.weight.t() + self.stem_bias

    def suffix_logits(self, states, stems):
        joined = torch.tanh(self.combine(torch.cat([states, self.stem(stems)], dim=-1)))
        return joined @ self.suffix.weight.t() + self.suffix_bias


def batches(encoded, batch_size, max_len, epoch, skip=0):
    rng = random.Random(1000 + epoch)
    ordered = list(encoded)
    rng.shuffle(ordered)
    ordered.sort(key=len)
    groups = [ordered[i : i + batch_size] for i in range(0, len(ordered), batch_size)]
    rng.shuffle(groups)
    for group in groups[skip:]:
        length = min(max(len(sentence) for sentence in group), max_len + 1)
        pieces = np.zeros((len(group), length, 2), dtype=np.int64)
        for row, sentence in enumerate(group):
            pieces[row, : min(len(sentence), length)] = sentence[:length]
        pieces = torch.from_numpy(pieces)
        yield pieces[:, :-1], pieces[:, 1:]


def losses(model, inputs, targets):
    states = model.states(inputs[..., 0], inputs[..., 1])
    known = targets[..., 0] >= FIRST_STEM_ID
    states, stems, suffixes = states[known], targets[..., 0][known], targets[..., 1][known]
    stem_logits = model.stem_logits(states)
    suffix_logits = model.suffix_logits(states, stems)
    return stem_logits, suffix_logits, stems, suffixes


def evaluate(model, encoded, batch_size, max_len, device):
    model.eval()
    loss_sum, count, correct = 0.0, 0, 0
    with torch.no_grad():
        for inputs, targets in batches(encoded, batch_size, max_len, 0):
            inputs, targets = inputs.to(device), targets.to(device)
            stem_logits, suffix_logits, stems, suffixes = losses(model, inputs, targets)
            loss_sum += nn.functional.cross_entropy(stem_logits, stems, reduction="sum").item()
            loss_sum += nn.functional.cross_entropy(suffix_logits, suffixes, reduction="sum").item()
            right = (stem_logits.argmax(-1) == stems) & (suffix_logits.argmax(-1) == suffixes)
            correct += right.sum().item()
            count += len(stems)
    model.train()
    return math.exp(loss_sum / max(count, 1)), correct / max(count, 1)


def quantize(weight):
    weight = weight.detach().float().cpu()
    scale = weight.abs().max(dim=1).values.clamp(min=1e-8) / 127.0
    return torch.round(weight / scale[:, None]).clamp(-127, 127).to(torch.int8), scale


def floats(values) -> bytes:
    if torch.is_tensor(values):
        values = values.detach().cpu()
    return np.asarray(values, dtype="<f4").tobytes()


def export(model, segmenter: Segmenter, path: Path):
    stem_rows, stem_scale = quantize(model.stem.weight)
    suffix_rows, suffix_scale = quantize(model.suffix.weight)
    with open(path, "wb") as out:
        out.write(MAGIC)
        out.write(struct.pack("<III", len(segmenter.stems), len(segmenter.suffixes), stem_rows.shape[1]))
        for piece in segmenter.stems + segmenter.suffixes:
            data = piece.encode("utf-8")
            out.write(struct.pack("<H", len(data)))
            out.write(data)
        for rows, scale, bias, scores in (
            (stem_rows, stem_scale, model.stem_bias, segmenter.stem_scores),
            (suffix_rows, suffix_scale, model.suffix_bias, segmenter.suffix_scores),
        ):
            out.write(rows.numpy().tobytes())
            out.write(floats(scale))
            out.write(floats(bias))
            out.write(floats(scores))
        lstm = model.lstm
        for tensor in (
            lstm.weight_ih_l0,
            lstm.weight_hh_l0,
            lstm.bias_ih_l0 + lstm.bias_hh_l0,
            model.combine.weight,
            model.combine.bias,
        ):
            out.write(floats(tensor))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("corpus", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--stems", type=int, default=18000)
    parser.add_argument("--suffixes", type=int, default=1200)
    parser.add_argument("--min-count", type=int, default=5)
    parser.add_argument("--hidden", type=int, default=128)
    parser.add_argument("--epochs", type=int, default=1)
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

    stream = (list(map(sys.intern, words)) for words in sentences(args.corpus, None, None))
    corpus = sample(stream, args.max_sentences)
    random.shuffle(corpus)
    counts = Counter(word for sentence in corpus for word in sentence)
    segmenter = learn(counts, args.stems, args.suffixes, args.min_count)
    pieces = {word: segmenter.encode(word) for word in counts}
    covered = sum(count for word, count in counts.items() if pieces[word][0] >= FIRST_STEM_ID)
    encoded = [
        np.array([(START_ID, 0)] + [pieces[word] for word in sentence], dtype=np.int32) for sentence in corpus
    ]
    del corpus
    held_out = max(1000, len(encoded) // 100)
    valid, train = encoded[:held_out], encoded[held_out:]
    tokens = sum(len(sentence) - 1 for sentence in train)
    print(
        f"{len(train)} sentences, {tokens} tokens, {len(segmenter.stems)} stems, "
        f"{len(segmenter.suffixes)} suffixes, coverage {covered / counts.total():.3f}",
        flush=True,
    )

    device = pick_device(args.device)
    model = Model(len(segmenter.stems), len(segmenter.suffixes), args.hidden).to(device)
    optimizer = torch.optim.Adam(model.parameters(), lr=3e-3)
    per_epoch = math.ceil(len(train) / args.batch)
    steps = args.epochs * per_epoch
    scheduler = torch.optim.lr_scheduler.OneCycleLR(optimizer, max_lr=3e-3, total_steps=steps)
    vocab = [segmenter.stems, segmenter.suffixes]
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
            stem_logits, suffix_logits, stems, suffixes = losses(model, inputs, targets)
            if len(stems):
                loss = nn.functional.cross_entropy(stem_logits, stems)
                loss = loss + nn.functional.cross_entropy(suffix_logits, suffixes)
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
        export(model, segmenter, args.out)
        print(f"exported {args.out} ({args.out.stat().st_size / 1e6:.1f} MB)", flush=True)


if __name__ == "__main__":
    main()
