import argparse
import hashlib
import random
import re
from itertools import islice
from pathlib import Path

from train import sentences, tokenized

PARTS = re.compile(r"[.!?;:…\n]+")


def fingerprint(line: str) -> int:
    return int.from_bytes(hashlib.blake2b(line.encode("utf-8"), digest_size=8).digest(), "little")


def load_folding(path: Path) -> dict[str, str]:
    table = {}
    with open(path, encoding="utf-8") as handle:
        for number, line in enumerate(handle, 1):
            line = line.rstrip("\n")
            if not line.strip():
                continue
            fields = line.split("\t")
            if len(fields) != 2 or not fields[0]:
                raise SystemExit(f"{path}:{number}: expected 'from<TAB>to'")
            table[fields[0]] = fields[1]
    return table


def fold(line: str, table: dict[str, str]) -> str:
    for source, target in table.items():
        line = line.replace(source, target)
    return line


def parquet_sentences(paths: list[Path], column: str, keep: float, rng: random.Random):
    import pyarrow.parquet as pq

    groups = [(path, group) for path in paths for group in range(pq.ParquetFile(path).num_row_groups)]
    rng.shuffle(groups)
    for path, group in groups:
        table = pq.ParquetFile(path).read_row_group(group, columns=[column])
        for text in table.column(column).to_pylist():
            for part in PARTS.split(text or ""):
                if rng.random() < keep:
                    yield from tokenized([part])


def write_lines(path: Path, items: list[str]):
    with open(path, "w", encoding="utf-8", newline="\n") as out:
        out.writelines(line + "\n" for line in items)


def lines(stream):
    for words in stream:
        yield " ".join(words)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out-dir", type=Path, required=True)
    parser.add_argument("--parquet", type=Path, nargs="*", default=[])
    parser.add_argument("--parquet-column", default="text")
    parser.add_argument("--parquet-sentences", type=int, default=2_500_000)
    parser.add_argument("--parquet-keep", type=float, default=0.1)
    parser.add_argument("--text", type=Path, nargs="*", default=[])
    parser.add_argument("--tsv", type=Path, nargs="*", default=[])
    parser.add_argument("--tsv-column", type=int, default=2)
    parser.add_argument("--tsv-language", default=None)
    parser.add_argument("--min-words", type=int, default=3)
    parser.add_argument("--eval-per-mille", type=int, default=5)
    parser.add_argument("--eval-sentences", type=int, default=20_000)
    parser.add_argument("--folding", type=Path, default=None)
    parser.add_argument("--fold-fraction", type=float, default=0.2)
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()

    random.seed(args.seed)
    folding = load_folding(args.folding) if args.folding else {}
    sources = []
    if args.parquet:
        stream = parquet_sentences(args.parquet, args.parquet_column, args.parquet_keep, random.Random(args.seed))
        sources.append(("parquet", lines(islice(stream, args.parquet_sentences))))
    for path in args.text:
        sources.append((path.name, lines(sentences(path, None, None))))
    for path in args.tsv:
        sources.append((path.name, lines(sentences(path, args.tsv_column, args.tsv_language))))
    if not sources:
        raise SystemExit("give at least one of --parquet, --text or --tsv")

    args.out_dir.mkdir(parents=True, exist_ok=True)
    seen = set()
    evaluation = []
    eval_seen = 0
    kept = folded = 0
    partial = args.out_dir / "train.txt.tmp"
    with open(partial, "w", encoding="utf-8", newline="\n") as train:
        for name, stream in sources:
            source_kept = source_dropped = 0
            for line in stream:
                if line.count(" ") + 1 < args.min_words:
                    source_dropped += 1
                    continue
                key = fingerprint(line)
                if key in seen:
                    source_dropped += 1
                    continue
                seen.add(key)
                if key % 1000 < args.eval_per_mille:
                    if len(evaluation) < args.eval_sentences:
                        evaluation.append((name, line))
                    else:
                        slot = random.randint(0, eval_seen)
                        if slot < args.eval_sentences:
                            evaluation[slot] = (name, line)
                    eval_seen += 1
                    continue
                train.write(line + "\n")
                source_kept += 1
                if folding and (key >> 20) % 10_000 < args.fold_fraction * 10_000:
                    plain = fold(line, folding)
                    if plain != line:
                        train.write(plain + "\n")
                        folded += 1
            kept += source_kept
            print(f"{name}: {source_kept} sentences kept, {source_dropped} short or duplicate", flush=True)
    partial.replace(args.out_dir / "train.txt")
    del seen

    write_lines(args.out_dir / "eval.txt", [line for _, line in evaluation])
    if folding:
        write_lines(args.out_dir / "eval_folded.txt", [fold(line, folding) for _, line in evaluation])
    if len(sources) > 1:
        for name, _ in sources:
            source_lines = [line for source, line in evaluation if source == name]
            write_lines(args.out_dir / f"eval_{name.split('.')[0]}.txt", source_lines)
    print(
        f"train {kept} sentences + {folded} folded copies, eval {len(evaluation)} of {eval_seen} held out",
        flush=True,
    )


if __name__ == "__main__":
    main()
