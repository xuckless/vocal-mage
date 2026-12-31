# Echo cancellation

If the app speaks through loudspeakers while it listens, the microphone hears the app. Without echo cancellation the
app transcribes itself and interrupts its own replies.

vocal-mage does not cancel echo. It never opens a microphone or speaker, so it cannot know what is being played. Turn
on the canceller your platform already has, on the capture side, before pushing audio.

| Where the app runs | What to use |
|---|---|
| Electron, Tauri, web pages | `getUserMedia({ audio: { echoCancellation: true } })` |
| macOS native | Voice processing on the audio input (`AVAudioInputNode.setVoiceProcessingEnabled`) |
| Windows native | Capture with the communications stream category (`AudioCategory_Communications`) |
| Linux native | PipeWire `libpipewire-module-echo-cancel` or PulseAudio `module-echo-cancel` |
| Anywhere | Headphones remove the problem |

Notes:

- A canceller can only remove audio it knows about. In a web view, play replies through the same web view.
- What `echoCancellation: true` really does depends on the browser engine and the operating system. Test on the
  machines you ship to.
- Desktop toolkits that capture raw audio (Qt Multimedia, PortAudio and similar) usually give you no canceller. Ask
  users for headphones, or stop listening while you speak and give up interruption.

## Interrupting

With echo cancelled, `speech_start` means the user is talking. Cancel the speaking session and stop playback at once;
audio already handed to your app is yours to drop. See [threading](threading.md#interrupting-a-reply).
