import argparse
import bz2
import html
import re
import xml.etree.ElementTree as ET
from pathlib import Path

COMMENT = re.compile(r"<!--.*?-->", re.S)
REF = re.compile(r"<ref[^>/]*/>|<ref[^>]*>.*?</ref>", re.S | re.I)
BLOCK_TAG = re.compile(r"<(math|code|pre|gallery|timeline|syntaxhighlight|score|table)[^>]*>.*?</\1>", re.S | re.I)
TAG = re.compile(r"<[^>]+>")
TABLE = re.compile(r"\{\|.*?\|\}", re.S)
FILE_LINK = re.compile(r"\[\[(?:Fayl|Şəkil|File|Image|Kateqoriya|Category):[^\[\]]*(?:\[\[[^\[\]]*\]\][^\[\]]*)*\]\]", re.I)
LINK = re.compile(r"\[\[(?:[^|\[\]]*\|)?([^\[\]]*)\]\]")
EXTERNAL = re.compile(r"\[https?://[^\s\]]+\s?([^\]]*)\]")
QUOTES = re.compile(r"'{2,}")
SPACES = re.compile(r"\s+")
EMPTY_PARENS = re.compile(r"\(\s*[,;]?\s*\)")


def strip_templates(text: str) -> str:
    out = []
    depth = 0
    i = 0
    while i < len(text):
        pair = text[i : i + 2]
        if pair == "{{":
            depth += 1
            i += 2
        elif pair == "}}" and depth:
            depth -= 1
            i += 2
        else:
            if not depth:
                out.append(text[i])
            i += 1
    return "".join(out)


def plain(wikitext: str):
    text = COMMENT.sub("", wikitext)
    text = REF.sub("", text)
    text = BLOCK_TAG.sub("", text)
    text = strip_templates(text)
    text = TABLE.sub("", text)
    text = FILE_LINK.sub("", text)
    text = LINK.sub(r"\1", text)
    text = EXTERNAL.sub(r"\1", text)
    text = QUOTES.sub("", text)
    text = html.unescape(TAG.sub("", text))
    for line in text.splitlines():
        line = line.strip()
        if not line or line[0] in "=*#:;|!{}[" or line.startswith("__"):
            continue
        line = SPACES.sub(" ", EMPTY_PARENS.sub("", line)).replace(" ,", ",").replace(" .", ".")
        if len(line) >= 40:
            yield line


def pages(path: Path):
    with bz2.open(path, "rb") as handle:
        ns = text = None
        for _, element in ET.iterparse(handle, events=("end",)):
            tag = element.tag.rsplit("}", 1)[-1]
            if tag == "ns":
                ns = element.text
            elif tag == "text":
                text = element.text or ""
            elif tag == "page":
                if ns == "0" and text and not text.lstrip().lower().startswith(("#redirect", "#istiqamətləndirmə")):
                    yield text
                ns = text = None
                element.clear()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("dump", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    articles = lines = 0
    with open(args.out, "w", encoding="utf-8") as out:
        for wikitext in pages(args.dump):
            articles += 1
            for line in plain(wikitext):
                out.write(line + "\n")
                lines += 1
            if articles % 20000 == 0:
                print(f"{articles} articles, {lines} paragraphs", flush=True)
    print(f"done: {articles} articles, {lines} paragraphs -> {args.out}", flush=True)


if __name__ == "__main__":
    main()
