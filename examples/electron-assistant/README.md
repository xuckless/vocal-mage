# Electron assistant

Listens to the microphone and speaks a reply when you stop talking. Replace `answer` in `main.js` with your own logic.
Talking over a reply cuts it off.

## Run

From the repository root, build the library and the Node addon:

```sh
cargo build --release -p vocal-mage-ffi
cd bindings/node
npm install
npm run build
cd ../../examples/electron-assistant
npm install
npm start
```

## Settings

The constants at the top of `main.js` set the model folder (`models` under the app's user-data folder), the proxy,
the thread count, the language, both models, the voice and the seed. Nothing is read from the environment.

The first start downloads both models; later starts only check that the files are there. Downloading and loading are
separate calls, `fetchModel` and `loadModel`.

Warnings and errors are listed in the window. Each session is closed when it ends, and the models when the app quits.
