# cohere-benchmark

Measures speech models on Greek, English and a mix of both (results: `docs/plans/plan-001-cohere-transcribe.md`). macOS only (`say`, voice Melina). No audio is kept in the repository.

```sh
mkdir work && cd work
mkdir -p fl/wav fe/wav c h
F=https://huggingface.co/datasets/google/fleurs/resolve/main/data
curl -sSL -o fl/test.tsv $F/el_gr/test.tsv; curl -sSL $F/el_gr/audio/test.tar.gz | tar xz -C fl/wav --strip-components 1
curl -sSL -o fe/dev.tsv $F/en_us/dev.tsv; curl -sSL $F/en_us/audio/dev.tar.gz | tar xz -C fe/wav --strip-components 1
cp ../mixed.txt ../terms2.txt .
python3 ../make_clips.py            # c/*.wav, man.json, list.txt: the clips the values were chosen on
python3 ../make_unseen_clips.py     # h/*.wav, man2.json, list2.txt: the clips they were checked on

# transcribe.cpp's own command line, the model alone:
transcribe-cli -q -m cohere-transcribe-2.0-Q8_0.gguf -l el --timestamps none --batch list2.txt --batch-jsonl > plain.jsonl
python3 ../score.py man2.json plain.jsonl
```

The app's own path, on a folder of recordings (it writes the transcripts next to the audio, so give it a copy):

```sh
UNTYPE_COHERE_FOLDER=<folder> cargo test -p untype-studio-kit cohere_on_a_folder -- --ignored --nocapture
```

FLEURS is by Google, CC BY 4.0.
