#!/usr/bin/env python3
"""Regenerate crates/vocal-mage/src/catalogue.json and THIRD_PARTY.md from Hugging Face.

The tables below decide what ships. Checksums, sizes and language lists are read from the pinned upstream files, so to
update a model, move its revision here and run `python3 scripts/catalogue.py`. It downloads about 1.3 GB.
"""

import hashlib
import json
import struct
import urllib.request
import zlib
from concurrent.futures import ThreadPoolExecutor
from functools import cache
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HUB = "https://huggingface.co"

# repository -> pinned commit
REVISIONS = {
    "TelegramMessenger/TinyASR": "0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239",
    "kyutai/pocket-tts-without-voice-cloning": "0fc18535ef60b43603130f82832a2b6dbbe6b04b",
    "gradium/phonon-31m-en": "a924866d9e6e2ad91fc3c797d3ef28587f021026",
    "gradium/phonon-voices": "6eb682034a8b7ddf8b0cc14664975b93f1bcb403",
    "openai/whisper-base": "e37978b90ca9030d5170a5c07aadb050351a65bb",
    "openai/whisper-small": "973afd24965f72e36ca33b3055d56a652f456b4d",
    "openai/whisper-large-v3-turbo": "41f01f3fe87f28c78e2fbf8b568835947dd65ed9",
}
TINYASR = "TelegramMessenger/TinyASR"
POCKET = "kyutai/pocket-tts-without-voice-cloning"
PHONON = "gradium/phonon-31m-en"
PHONON_VOICES = "gradium/phonon-voices"

# The languages promised in ROADMAP section 3, and the TinyASR packs our tests cover.
PROMISED = ["en", "fr", "de", "es", "pt", "it", "nl"]
TESTED_PACKS = ["en-es-it-pt", "fr-de", "nl-sv-no-da-is-af"]

SILERO = "Silero VAD by Silero Team (MIT)."
TINYASR_CREDIT = f"TinyASR (Telegram, Apache-2.0), trained on YODAS v3 (CC BY 3.0). {SILERO}"
TINYLID_CREDIT = f"tinylid from TinyASR (Telegram, Apache-2.0), on the OpenAI Whisper tiny encoder (MIT). {SILERO}"
POCKET_CREDIT = "Pocket TTS by Kyutai (CC BY 4.0)."
PHONON_CREDIT = "Phonon by Gradium (Apache-2.0), built on Pocket TTS and Mimi by Kyutai."

WHISPER = {  # model id -> (name, license on the repository card)
    "whisper-base": ("Whisper base", "Apache-2.0"),
    "whisper-small": ("Whisper small", "Apache-2.0"),
    "whisper-large-v3-turbo": ("Whisper large-v3-turbo", "MIT"),
}

POCKET_LANGUAGES = {  # code -> folder under languages/ (the 6-layer model)
    "en": "english",
    "fr": "french",
    "de": "german",
    "es": "spanish",
    "pt": "portuguese",
    "it": "italian",
    "nl": "dutch",
}


# A voice ships only when its source states a license that allows commercial use: see the voice mapping in
# kyutai-labs/pocket-tts (pocket_tts/utils/utils.py) and the licenses in the kyutai/tts-voices README. Never cosette
# (Expresso) or jean (EARS), both non-commercial; giovanni, lola, juergen and rafael have no stated license.
def vctk(speaker):
    credit = f"VCTK corpus speaker {speaker}, University of Edinburgh CSTR (CC BY 4.0), via kyutai/tts-voices."
    return ("en", "CC-BY-4.0", credit)


POCKET_VOICES = {  # id -> (native language, license, credit)
    "alba": ("en", "CC-BY-4.0", "Voice acted by Alba MacKenna (CC BY 4.0), via kyutai/tts-voices."),
    "anna": vctk("p228"),
    "marius": ("en", "CC0-1.0", "Unmute Voice Donation Project (CC0), via kyutai/tts-voices."),
    "charles": vctk("p254"),
    "estelle": ("fr", "CC0-1.0", "Kyutai recording for Unmute (CC0), via kyutai/tts-voices."),
    "daan": ("nl", "CC-BY-4.0", "CML-TTS dataset, openslr.org/146 (CC BY 4.0), via kyutai/pocket-tts."),
}
# Offered in every language, after that language's native voice if there is one. More voices are cleared but each is
# 4-8 MB per language, so the set stays small.
COMMON_VOICES = ["alba", "anna", "marius", "charles"]


def fetch(url, headers={}):
    request = urllib.request.Request(url, headers={"User-Agent": "vocal-mage-catalogue", **headers})
    return urllib.request.urlopen(request, timeout=60)


def url_of(repo, path):
    return f"{HUB}/{repo}/resolve/{REVISIONS[repo]}/{path}"


@cache
def download(repo, path):
    with fetch(url_of(repo, path)) as response:
        return response.read()


@cache
def tree(repo, folder):
    """path -> (size, sha256 or None for files kept in git itself)"""
    with fetch(f"{HUB}/api/models/{repo}/tree/{REVISIONS[repo]}/{folder}?recursive=true") as response:
        assert "Link" not in response.headers, f"{repo}/{folder}: listing is paginated"
        entries = json.load(response)
    return {e["path"]: (e["size"], e.get("lfs", {}).get("oid")) for e in entries if e["type"] == "file"}


def row(repo, source, path, gzip=False):
    size, sha = tree(repo, source.rpartition("/")[0])[source]
    if sha is None:
        data = download(repo, source)
        assert len(data) == size, source
        sha = hashlib.sha256(data).hexdigest()
    entry = {"path": path, "url": url_of(repo, source), "sha256": sha, "size": size}
    return entry | ({"gzip": True} if gzip else {})


def silero():
    return row(TINYASR, "models/silero_vad.onnx.gz", "silero_vad.onnx", gzip=True)


def model(id, name, job, engine, languages, license, credit, repo, files, tested=None, voices=[], **capabilities):
    tested = languages if tested is None else tested
    return {
        "id": id,
        "name": name,
        "job": job,
        "engine": engine,
        "languages": languages,
        "tested_languages": [l for l in tested if l in PROMISED],
        "capabilities": capabilities,
        "voices": voices,
        "license": license,
        "credit": credit,
        "source": f"{HUB}/{repo}/tree/{REVISIONS[repo]}",
        "files": files,
    }


def read_pack(path):
    """A TinyASR pack's own language codes and whether it has an end-of-turn head."""
    size, sha = tree(TINYASR, "models")[path]
    unzip, digest = zlib.decompressobj(31), hashlib.sha256()
    header, tail, has_eou = b"", b"", False
    with fetch(url_of(TINYASR, path)) as response:
        while chunk := response.read(1 << 20):
            digest.update(chunk)
            raw = unzip.decompress(chunk)
            header = header or raw
            has_eou |= b"eou_head.e.0.weight" in tail + raw
            tail = raw[-64:]
    assert digest.hexdigest() == sha, path

    # TZF3+ layout: magic, u32 count of (str, i32) settings, u32 count of (str, str) texts; str is u16 length + UTF-8.
    at = 4

    def take(fmt):
        nonlocal at
        (value,) = struct.unpack_from(fmt, header, at)
        at += struct.calcsize(fmt)
        return value

    def string():
        nonlocal at
        length = take("<H")
        at += length
        return header[at - length : at].decode()

    assert header[:3] == b"TZF" and header[3:4] >= b"3", path
    settings = {string(): take("<i") for _ in range(take("<I"))}
    texts = {string(): string() for _ in range(take("<I"))}
    return [texts[f"lang.{k}"] for k in range(settings["n_langs"])], has_eou


def tinyasr_models():
    packs = [p.removeprefix("models/").removesuffix(".tzf.gz") for p in tree(TINYASR, "models") if p.endswith(".tzf.gz")]
    # The tested packs lead, so a picker's first match for a language is one we cover.
    packs.sort(key=lambda p: (p not in TESTED_PACKS, p))
    with ThreadPoolExecutor(6) as pool:
        read = list(pool.map(lambda p: read_pack(f"models/{p}.tzf.gz"), packs))
    return [
        model(
            f"tinyasr-{pack}",
            f"TinyASR {pack}",
            "listen",
            "tiny_asr",
            languages,
            "Apache-2.0",
            TINYASR_CREDIT,
            TINYASR,
            [row(TINYASR, f"models/{pack}.tzf.gz", "model.tzf", gzip=True), silero()],
            tested=languages if pack in TESTED_PACKS else [],
            partials=True,
            context_phrases=True,
            end_of_turn_probability=has_eou,
        )
        for pack, (languages, has_eou) in zip(packs, read)
    ]


def whisper_models():
    out = []
    for id, (name, license) in WHISPER.items():
        repo = f"openai/{id}"
        tokens = json.loads(download(repo, "generation_config.json"))["lang_to_id"]
        files = [row(repo, f, f) for f in ["config.json", "tokenizer.json", "model.safetensors"]] + [silero()]
        languages = sorted(t.strip("<|>") for t in tokens)
        credit = f"Whisper by OpenAI ({license}). {SILERO}"
        out.append(model(id, name, "listen", "whisper", languages, license, credit, repo, files))
    return out


def tinylid_model():
    data = zlib.decompress(download(TINYASR, "models/tinylid.bin.gz"), 31)
    assert data[:4] == b"TLID"
    n_layers, n_langs = struct.unpack_from("<II", data, 20)
    at, codes = 28 + 4 * n_layers, []
    for _ in range(n_langs):
        length = data[at]
        # A code may carry its close languages after a NUL.
        codes.append(data[at + 1 : at + 1 + length].decode().split("\0")[0])
        at += 1 + length
    # The names the runtime reports (third_party/tinyasr, lid::renamed); "other" is not a language.
    renamed = {"ckb": "ku-Sorani", "kmr": "ku-Kurmanji"}
    languages = sorted(renamed.get(c, c) for c in codes if c != "other")
    files = [row(TINYASR, "models/tinylid.bin.gz", "tinylid.bin", gzip=True), silero()]
    return model(
        "tinylid", "tinylid", "detect_language", "tiny_lid", languages, "Apache-2.0", TINYLID_CREDIT, TINYASR, files
    )


def voice(id, name, language, license, credit):
    return {"id": id, "name": name, "language": language, "license": license, "credit": credit}


def pocket_models():
    out = []
    for code, folder in POCKET_LANGUAGES.items():
        native = [v for v, (language, _, _) in POCKET_VOICES.items() if language == code and v not in COMMON_VOICES]
        ids = native + COMMON_VOICES
        source = f"languages/{folder}"
        files = [row(POCKET, f"{source}/{f}", f) for f in ["model.safetensors", "tokenizer.json"]]
        files += [row(POCKET, f"{source}/embeddings/{v}.safetensors", f"voices/{v}.safetensors") for v in ids]
        out.append(
            model(
                f"pocket-tts-{folder}",
                f"Pocket TTS {folder.title()}",
                "speak",
                "pocket_tts",
                [code],
                "CC-BY-4.0",
                POCKET_CREDIT,
                POCKET,
                files,
                voices=[voice(v, v.title(), *POCKET_VOICES[v]) for v in ids],
            )
        )
    return out


def phonon_model():
    listed = [json.loads(line) for line in download(PHONON_VOICES, "voices.jsonl").decode().splitlines()]
    english = [v for v in listed if v["language"] == "en"]
    # The checkpoint's own default voice leads.
    default = tree(PHONON, "")["default-voice.safetensors"][1]
    english.sort(key=lambda v: tree(PHONON_VOICES, "voices")[v["filename"]][1] != default)
    voices, files = [], [row(PHONON, f, f) for f in ["config.json", "tokenizer.json", "model.q8.gguf"]]
    for v in english:
        id = v["name"].lower().replace(" ", "_")
        credit = "Phonon voices by Gradium (Apache-2.0), gradium/phonon-voices."
        voices.append(voice(id, v["name"], "en", "Apache-2.0", credit))
        files.append(row(PHONON_VOICES, v["filename"], f"voices/{id}.safetensors"))
    return model(
        "phonon-31m-en",
        "Phonon 31M English",
        "speak",
        "phonon",
        ["en"],
        "Apache-2.0",
        PHONON_CREDIT,
        PHONON,
        files,
        voices=voices,
    )


def third_party(models):
    vendored = (ROOT / "third_party/tinyasr/VENDORED.md").read_text()
    commit = next(line.split("`")[1] for line in vendored.splitlines() if line.startswith("- Commit:"))
    voices = {}
    for m in models:
        for v in m["voices"]:
            voices.setdefault((v["name"], v["license"], v["credit"]), []).append(m["id"])
    out = [
        "# Third-party material",
        "",
        "Generated by `scripts/catalogue.py`; do not edit. Rust crate licenses are checked by `cargo deny` (`deny.toml`).",
        "",
        "## Vendored code",
        "",
        "| Path | Upstream | Commit | License |",
        "|---|---|---|---|",
        f"| `third_party/tinyasr` | https://github.com/dkaraush/tinyasr | `{commit}` | Apache-2.0 |",
        "",
        "## Models",
        "",
        "None are part of this repository; they are downloaded on request. Voice detector files are Silero VAD",
        "(https://github.com/snakers4/silero-vad), MIT, Copyright (c) 2020-present Silero Team.",
        "",
        "| Model | License | Source | Credit |",
        "|---|---|---|---|",
        *(f"| `{m['id']}` | {m['license']} | {m['source']} | {m['credit']} |" for m in models),
        "",
        "## Voices",
        "",
        "| Voice | License | Credit | Used by |",
        "|---|---|---|---|",
        *(
            f"| {name} | {license} | {credit} | {', '.join(f'`{i}`' for i in used) } |"
            for (name, license, credit), used in voices.items()
        ),
    ]
    return "\n".join(out) + "\n"


def main():
    models = [*tinyasr_models(), *whisper_models(), tinylid_model(), *pocket_models(), phonon_model()]
    catalogue = json.dumps(models, indent=1, ensure_ascii=False) + "\n"
    (ROOT / "crates/vocal-mage/src/catalogue.json").write_text(catalogue, encoding="utf-8")
    (ROOT / "THIRD_PARTY.md").write_text(third_party(models), encoding="utf-8")
    print(f"{len(models)} models")


if __name__ == "__main__":
    main()
