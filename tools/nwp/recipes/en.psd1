@{
    Name = "English"
    Downloads = @(
        @{ Url = "https://huggingface.co/datasets/HuggingFaceFW/fineweb/resolve/main/sample/10BT/000_00000.parquet"; File = "fineweb_sample10BT_000.parquet" }
        @{ Url = "https://downloads.tatoeba.org/exports/per_language/eng/eng_sentences.tsv.bz2"; File = "eng_sentences.tsv.bz2" }
    )
    Corpus = @(
        "--parquet", "{data}\fineweb_sample10BT_000.parquet", "--parquet-sentences", "4000000",
        "--tsv", "{data}\eng_sentences.tsv.bz2", "--tsv-language", "eng"
    )
    Trainer = "train.py"
    TrainArguments = @("--dictionary", "{repo}\crates\predictor\data\en_30k.txt", "--vocab", "20000")
    Shipped = "crates\predictor\data\en_nwp.bin"
}
