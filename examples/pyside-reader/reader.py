"""Read text aloud with vocal-mage."""

import sys
import threading
from array import array

import vocal_mage
from PySide6.QtCore import QTimer, Signal
from PySide6.QtMultimedia import QAudioFormat, QAudioSink, QtAudio
from PySide6.QtWidgets import QApplication, QComboBox, QHBoxLayout, QLabel, QPlainTextEdit, QPushButton, QVBoxLayout, QWidget

# What the button says, and whether it can be pressed, in each state.
BUTTON = {
    "idle": ("Read", True),
    "loading": ("Loading…", False),
    "synthesizing": ("Stop", True),
    "draining": ("Stop", True),  # All audio has arrived and is still playing.
}


class Reader(QWidget):
    # Emitted by worker threads. The first argument names the run, so that a stopped one is ignored.
    loaded = Signal(object, object)
    progress = Signal(object, int, int)
    audio = Signal(object, bytes, int)
    finished = Signal(object)
    failed = Signal(object, str)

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
        pickers = QHBoxLayout()
        for widget in (self.model, self.voice, self.button):
            pickers.addWidget(widget)
        layout = QVBoxLayout(self)
        layout.addLayout(pickers)
        layout.addWidget(self.text)
        layout.addWidget(self.status)

        for info in vocal_mage.catalogue():
            if info.job == "speak":
                self.model.addItem(info.name, info)
        self.model.currentIndexChanged.connect(self.show_voices)
        self.show_voices()

        self.button.clicked.connect(lambda: self.start() if self.state == "idle" else self.stop())
        self.loaded.connect(self.on_loaded)
        self.progress.connect(self.on_progress)
        self.audio.connect(self.on_audio)
        self.finished.connect(self.on_finished)
        self.failed.connect(self.on_failed)
        self.timer = QTimer(self, interval=20)
        self.timer.timeout.connect(self.feed)
        self.enter("idle")

    def enter(self, state):
        self.state = state
        label, enabled = BUTTON[state]
        self.button.setText(label)
        self.button.setEnabled(enabled)

    def show_voices(self):
        self.voice.clear()
        for voice in self.model.currentData().voices:
            self.voice.addItem(voice.name, voice.id)

    def start(self):
        self.run = run = object()
        info = self.model.currentData()
        self.status.clear()
        self.enter("loading")

        def load():
            try:
                model = self.models.get(info.id) or vocal_mage.load_model(
                    info.id, on_progress=lambda done, total: self.progress.emit(run, done, total)
                )
                self.loaded.emit(run, model)
            except Exception as error:
                self.failed.emit(run, str(error))

        threading.Thread(target=load, daemon=True).start()

    def on_loaded(self, run, model):
        if run is not self.run:
            return
        info = self.model.currentData()
        self.models[info.id] = model
        try:
            self.session = model.speak(language=info.languages[0], voice=self.voice.currentData())
            self.session.push(self.text.toPlainText())
            self.session.finish()
        except Exception as error:
            self.on_failed(run, str(error))
            return
        self.status.clear()
        self.enter("synthesizing")

        def read(session):
            for event in session:
                if event.type == "audio":
                    self.audio.emit(run, array("f", event.samples).tobytes(), event.sample_rate)
                elif event.type == "error":
                    self.failed.emit(run, str(event.error))
                    return
            self.finished.emit(run)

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
            self.status.setText(message)

    def stop(self):
        self.run = None
        if self.session:
            self.session.cancel()  # Ignored by a session that already ended.
            self.session = None
        if self.sink:
            self.timer.stop()
            self.sink.reset()
            self.sink.deleteLater()
            self.sink = self.device = None
        self.pending.clear()
        self.enter("idle")


app = QApplication(sys.argv)
reader = Reader()
reader.resize(520, 320)
reader.show()
sys.exit(app.exec())
