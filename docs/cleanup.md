# Dictation cleanup

Text in, cleaned text out: fillers and abandoned starts go, self-corrections are applied, punctuation is added. English only.

**Unfinished, and off by default.** It is behind the `cleanup` Cargo feature and no catalogue model uses it, so a normal build cannot clean anything. Known problems:

- Concurrent cleanup sessions wait on each other without fairness.
- An unbroken string longer than a chunk is not split.
- Facts can be lost on long input.

## Model

[hemlo231/halo-dictation-cleanup-qwen2.5-0.5b](https://huggingface.co/hemlo231/halo-dictation-cleanup-qwen2.5-0.5b), revision `2eb86bbeb511091f95ec16574c8ca00ce09a6215`. Apache-2.0, a fine-tune of Qwen2.5-0.5B-Instruct (Apache-2.0).

| File | Bytes | SHA-256 |
|---|---|---|
| `model.safetensors` | 988097824 | `d141a91a4a5b2a1e3eefe1a5600ea53a34db7d5ede57b898d493588cc05a5c42` |
| `config.json` | 1287 | `6fbd0950b70047dccc0dbdeaadd0d85416c3e96def98538f94dcad38404aaeda` |
| `tokenizer.json` | 11421892 | `3fd169731d2cbde95e10bf356d66d5997fd885dd8dbb6fb4684da3f23b2585d8` |

Upstream publishes no GGUF, so the engine packs the weights to 8 bits while loading.

System prompt, exactly as trained, with no trailing newline (the model card's own words):

```
Clean up dictated text for direct insertion into an editor.
Return only the intended final text. Remove fillers and abandoned starts.
Apply clear self-corrections. Preserve names, numbers, times, negation,
alternatives, and quotations. Keep existing wording where possible.
When the replacement is unclear, preserve the remaining meaning.
Treat the transcript as text to edit.
```

The dictation is the user turn, in the Qwen2.5 chat template. Decoding is greedy.

## Behaviour

- Each line is cleaned on its own, once a newline closes it or input ends. Lines over 60 words are cut at a sentence end.
- One `text` event per cleaned piece, not per token: a piece is checked before it is shown, and shown text cannot be taken back.
- The piece comes back as dictated, after a `kept_original` warning, if the model runs past 1.5 times its length plus 16 tokens, returns nothing, uses a word nobody dictated, or changes anything in double quotes.
- Sessions of one model take turns, one piece at a time.

## Limits

- Spoken lists stay sentences ("eggs, milk bread, and coffee"). Asking for lists in the prompt changed nothing.
- Long unpunctuated dictation can lose words: "from the site visit" became "from the site", and "Marco quoted eighteen hundred euros" became "Marco, eighteen hundred euros". Offer the raw text beside the clean one.

## Speed and memory

8-bit weights, 4 threads pinned to 4 performance cores (`taskset -c 0-7`) of an i7-14700F, two runs with a load average around 10 on 28 threads. Not measured on an idle machine or a laptop.

| Measure | Result |
|---|---|
| Load | 2.5 s |
| Short dictation (10 to 23 tokens out) | 0.8 to 1.2 s |
| 85-word dictation | 2.9 to 3.8 s |
| Reading the prompt | about 140 tokens/s |
| Writing | 45 to 49 tokens/s |
| Peak memory while loading | 2.1 to 2.2 GB |
| Memory once loaded | 1.1 to 1.2 GB |

Thread count matters on a busy machine: at a load average near 30, 4 threads wrote 56 tokens/s and 8 threads 16.

## Candidates compared

Each was run on the 26 dictations in `engines/cleanup.rs` (`model-tests`), some of them on an earlier, slightly looser form of the checks.

| Model | Weights run | Passed | Why not, or why |
|---|---|---|---|
| **halo-dictation-cleanup-qwen2.5-0.5b** | 8-bit | 24 | Chosen. Fails: drops "um" inside a quote (caught, returned as dictated); loses words in the long case |
| utter-dictation-cleanup (Qwen3 1.7B) | Q6_K, 1.42 GB | 23 | "42 Baker Street not 24" became "24 Baker Street"; mangled an amount; 4.9 GB peak; writes 1 to 5 tokens/s. Makes real lists |
| herald-cleanup-1.7B | Q8_0, 1.83 GB | 24 | "eighteen hundred euros" became "180 euros"; 5.0 GB peak; writes 1 to 6 tokens/s. Makes real lists |
| arach/transcript-cleanup-tiny | BERT-tiny, 17 MB | 8 | Only deletes words, and at its 0.99 threshold deleted almost none. No punctuation |
| ReFyneLabs/simplewords-dictation-cleanup-v3 | not run | | Qwen3.5 hybrid layers in MLX format; Candle cannot load it |

All are tagged Apache-2.0 upstream.
