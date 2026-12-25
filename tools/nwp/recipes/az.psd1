@{
    Name = "Azerbaijani"
    Downloads = @(
        @{ Url = "https://huggingface.co/datasets/HuggingFaceFW/fineweb-2/resolve/main/data/azj_Latn/train/000_00000.parquet"; File = "fineweb2_azj_Latn_000.parquet" }
        @{ Url = "https://dumps.wikimedia.org/azwiki/latest/azwiki-latest-pages-articles.xml.bz2"; File = "azwiki-latest-pages-articles.xml.bz2"; WikiText = "azwiki.txt" }
        @{ Url = "https://downloads.tatoeba.org/exports/per_language/aze/aze_sentences.tsv.bz2"; File = "aze_sentences.tsv.bz2" }
    )
    Corpus = @(
        "--parquet", "{data}\fineweb2_azj_Latn_000.parquet", "--parquet-sentences", "2500000",
        "--text", "{data}\azwiki.txt",
        "--tsv", "{data}\aze_sentences.tsv.bz2", "--tsv-language", "aze",
        "--folding", "{tools}\data\az_folding.tsv", "--fold-fraction", "0.2"
    )
    Trainer = "train_subword.py"
    TrainArguments = @()
    Shipped = "crates\predictor\data\az\nwp.bin"
}
