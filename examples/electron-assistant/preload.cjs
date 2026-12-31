const { contextBridge, ipcRenderer } = require("electron");

contextBridge.exposeInMainWorld("assistant", {
  start: (sampleRate) => ipcRenderer.invoke("start", sampleRate),
  push: (pcm) => ipcRenderer.send("audio", pcm),
  stop: () => ipcRenderer.send("stop"),
  onEvent: (handle) => ipcRenderer.on("assistant", (_event, message) => handle(message)),
});
