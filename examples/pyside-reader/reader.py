"""Read text aloud with vocal-mage."""

import sys
import threading
import warnings
from pathlib import Path

import vocal_mage
from PySide6.QtCore import QCoreApplication, QStandardPaths, QTimer, Signal
from PySide6.QtMultimedia import QAudioFormat, QAudioSink, QtAudio
from PySide6.QtWidgets import QApplication, QComboBox, QHBoxLayout, QLabel, QPlainTextEdit, QPushButton, QVBoxLayout, QWidget

# Everything the library is told. It has no defaults and reads no environment variables.
QCoreApplication.setApplicationName("vocal-mage-reader")  # Names the user-data folder below.
CACHE_DIR = Path(QStandardPaths.writableLocation(QStandardPaths.StandardLocation.AppDataLocation)) / "models"
PROXY = None  # "http://host:port", or None to connect directly.
THREADS = 4
MODEL = "pocket-tts-english"  # Selected at start, with VOICE.
VOICE = "alba"
SEED = 0  # The same seed, text and voice give the same speech.

# What the button says, and whether it can be pressed, in each state.
BUTTON = {
    "idle": ("Read", True),
    "loading": ("Loading…", False),
    "synthesizing": ("Stop", True),
    "draining": ("Stop", True),  # All audio has arrived and is still playing.
}


class Reader(QWidget):
    # Emitted by worker threads. An `object` first argument names the run, so that a stopped one is ignored.
    loaded = Signal(object, str, object)
    progress = Signal(object, object, object)  # Byte counts can exceed a C int.
    audio = Signal(object, bytes, int)
    finished = Signal(object)
    failed = Signal(object, str)
    warned = Signal(str)

    def __init__(self):
        super().__init__()
        self.setWindowTitle("vocal-mage reader")
        self.models = {}  # Loaded models by ID.
        self.run = None
        self.session = None
        self.sink = None
        self.device = None
        self.pending = bytearray()  # Audio not yet given to the sink.

        self.model = QComboBox()
        self.voice = QComboBox()
        self.button = QPushButton()
        self.text = QPlainTextEdit("Hello. This text is read on your own computer.")
        self.status = QLabel()
        self.notices = QLabel()  # Warnings and errors pile up, so that none hides another.
        self.notices.setWordWrap(True)
        pickers = QHBoxLayout()
        for widget in (self.model, self.voice, self.button):
            pickers.addWidget(widget)
        layout = QVBoxLayout(self)
        layout.addLayout(pickers)
        layout.addWidget(self.text)
        layout.addWidget(self.status)
        layout.addWidget(self.notices)

        for info in vocal_mage.catalogue():
            if info.job == "speak":
                self.model.addItem(info.name, info)
                if info.id == MODEL:
                    self.model.setCurrentIndex(self.model.count() - 1)
        self.model.currentIndexChanged.connect(self.show_voices)
        self.show_voices()

        self.button.clicked.connect(lambda: self.start() if self.state == "idle" else self.stop())
        self.loaded.connect(self.on_loaded)
        self.progress.connect(self.on_progress)
        self.audio.connect(self.on_audio)
        self.finished.connect(self.on_finished)
        self.failed.connect(self.on_failed)
        self.warned.connect(self.notice)
        self.timer = QTimer(self, interval=20)
        self.timer.timeout.connect(self.feed)
        self.enter("idle")

    def enter(self, state):
        self.state = state
        label, enabled = BUTTON[state]
        self.button.setText(label)
        self.button.setEnabled(enabled)

    def notice(self, message):
        self.notices.setText(f"{self.notices.text()}\n{message}".strip())

    def show_voices(self):
        self.voice.clear()
        for voice in self.model.currentData().voices:
            self.voice.addItem(voice.name, voice.id)
        self.voice.setCurrentIndex(max(self.voice.findData(VOICE), 0))

    def start(self):
        self.run = run = object()
        model_id = self.model.currentData().id
        self.status.clear()
        self.notices.clear()
        self.enter("loading")
        if model := self.models.get(model_id):
            self.on_loaded(run, model_id, model)
            return

        def load():
            try:
                folder = vocal_mage.fetch_model(
                    id=model_id,
                    cache_dir=CACHE_DIR,
                    proxy=PROXY,
                    on_progress=lambda done, total: self.progress.emit(run, done, total),
                )
                model = vocal_mage.load_model(id=model_id, dir=folder, threads=THREADS)
                self.loaded.emit(run, model_id, model)
            except Exception as error:
                self.failed.emit(run, str(error))

        threading.Thread(target=load, daemon=True).start()

    def on_loaded(self, run, model_id, model):
        self.models[model_id] = model
        if run is not self.run:
            return
        info = self.model.currentData()
        try:
            self.session = model.speak(language=info.languages[0], voice=self.voice.currentData(), seed=SEED)
            self.session.push(self.text.toPlainText())
            self.session.finish()
        except Exception as error:
            self.on_failed(run, str(error))
            return
        self.status.clear()
        self.enter("synthesizing")

        def read(session):
            try:
                for event in session:
                    match event:
                        case vocal_mage.Audio(samples, sample_rate):
                            self.audio.emit(run, samples.tobytes(), sample_rate)
                        case vocal_mage.WarningEvent(code, message):
                            self.warned.emit(f"Warning: {code}: {message}")
                self.finished.emit(run)
            except Exception as error:
                self.failed.emit(run, str(error))

        threading.Thread(target=read, args=(self.session,), daemon=True).start()

    def on_progress(self, run, done, total):
        if run is self.run:
            self.status.setText(f"Downloading {100 * done // total}%")

    def on_audio(self, run, samples, sample_rate):
        if run is not self.run:
            return
        if self.sink is None:
            audio_format = QAudioFormat()
            audio_format.setSampleRate(sample_rate)
            audio_format.setChannelCount(1)
            audio_format.setSampleFormat(QAudioFormat.SampleFormat.Float)
            self.sink = QAudioSink(audio_format, self)
            self.device = self.sink.start()
            if self.sink.error() != QtAudio.Error.NoError:
                self.on_failed(run, "cannot open the audio output")
                return
            self.timer.start()
        self.pending += samples

    def feed(self):
        written = self.device.write(bytes(self.pending[: self.sink.bytesFree()]))
        del self.pending[: max(written, 0)]
        if self.state == "draining" and not self.pending and self.sink.state() == QtAudio.State.IdleState:
            self.stop()

    def on_finished(self, run):
        if run is not self.run:
            return
        if self.sink is None:
            self.stop()  # Nothing to say.
        else:
            self.enter("draining")

    def on_failed(self, run, message):
        if run is self.run:
            self.stop()
            self.status.clear()
            self.notice(f"Error: {message}")

    def stop(self):
        self.run = None
        if self.session:
            self.session.close()  # Cancels one still running.
            self.session = None
        if self.sink:
            self.timer.stop()
            self.sink.reset()
            self.sink.deleteLater()
            self.sink = self.device = None
        self.pending.clear()
        self.enter("idle")

    def closeEvent(self, event):
        self.stop()
        for model in self.models.values():
            model.close()
        self.models.clear()
        super().closeEvent(event)


app = QApplication(sys.argv)
reader = Reader()
# The library reports fetch_model's warnings, and anything collected unclosed, through `warnings`.
warnings.filterwarnings("always", category=UserWarning)
warnings.filterwarnings("always", category=ResourceWarning)
warnings.showwarning = lambda message, *_: reader.warned.emit(f"Warning: {message}")
reader.resize(520, 320)
reader.show()
sys.exit(app.exec())
