# PySide reader

Reads the text in the window aloud. Pick a model and a voice, then press Read.

## Run

Python 3.10 or newer. vocal-mage is built from this repository, so build the library first and name it for the install.
From the repository root (`.dylib` on macOS, `vocal_mage.dll` on Windows):

```sh
cargo build --release -p vocal-mage-ffi
cd examples/pyside-reader
VOCAL_MAGE_LIB=$PWD/../../target/release/libvocal_mage.so pip install -r requirements.txt
python reader.py
```

## Settings

The constants at the top of `reader.py` set the model folder (`models` under the app's user-data folder), the proxy,
the thread count, the first model and voice, and the seed. The app passes all of them to the library, which reads no
environment variables; `VOCAL_MAGE_LIB` above is only for the install.

The first use of a model downloads it; later uses only check that the files are there. Downloading (`fetch_model`) and
loading (`load_model`) are separate calls.

Warnings and errors are listed in the window. Each session is closed when reading ends or is stopped, and the models
when the window closes.
