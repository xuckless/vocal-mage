# vocalmage for Go

On-device speech to text and text to speech. Needs Go 1.24, cgo, a C compiler and the `vocal_mage` library.

```sh
go get github.com/xuckless/vocal-mage/bindings/go
```

## Linking

Build the library from the repository root:

```sh
cargo build --release -p vocal-mage-ffi
```

Then point cgo at it. `-lvocal_mage` is already set.

```sh
export CGO_LDFLAGS="-L/path/to/vocal-mage/target/release"
export LD_LIBRARY_PATH=/path/to/vocal-mage/target/release   # Linux, at run time
export DYLD_LIBRARY_PATH=/path/to/vocal-mage/target/release # macOS, at run time
```

On Windows, keep `vocal_mage.dll` beside the program or on `PATH`.

The header ships with this package. To link the static library, also set `CGO_CFLAGS=-DVM_STATIC` and add the system
libraries it needs to `CGO_LDFLAGS` (`cargo rustc --release -p vocal-mage-ffi --crate-type staticlib -- --print native-static-libs` lists them).

With pkg-config instead, provide a `vocal_mage.pc` on `PKG_CONFIG_PATH` and build with `-tags vocalmage_pkgconfig`:

```
libdir=/path/to/vocal-mage/target/release
Name: vocal_mage
Description: vocal-mage C library
Version: 1.1.1
Libs: -L${libdir} -lvocal_mage
```

## Quickstart

Nothing is implicit. Every option is required, downloading and loading are separate calls, and no environment
variable is read.

```go
// The only call that uses the network.
dir, warnings, err := vocalmage.FetchModel(ctx, vocalmage.FetchOptions{
	ID:         "phonon-31m-en",
	CacheDir:   cacheDir,
	Proxy:      vocalmage.Direct, // or vocalmage.Proxy("http://host:port")
	OnProgress: nil,
})
report(warnings)
if err != nil {
	return err
}

model, err := vocalmage.LoadModel(vocalmage.LoadOptions{ID: "phonon-31m-en", Dir: dir, Threads: 4})
if err != nil {
	return err
}
defer model.Close()

options := vocalmage.SpeakOptions{Language: "en", Voice: voice, Seed: 0} // voice: a Voice.ID from Catalogue()
speech, err := model.Synthesize("Hello there. How are you?", options)
if err != nil {
	return err
}
report(speech.Warnings)
play(speech.Samples, speech.SampleRate)
```

`Transcribe` is the same for audio:

```go
transcript, err := model.Transcribe(pcm, vocalmage.ListenOptions{Language: "en", SampleRate: 16000, Context: []string{}})
```

## Live sessions

```go
session, err := model.Speak(options)
if err != nil {
	return err
}
defer session.Close()

if err := session.PushText("Hello there."); err != nil {
	return err
}
if err := session.Finish(); err != nil {
	return err
}

for event, err := range session.Events(ctx) {
	if err != nil {
		return err // a failed session ends here
	}
	switch e := event.(type) {
	case vocalmage.Audio:
		play(e.Samples, e.SampleRate)
	case vocalmage.Warning:
		report([]vocalmage.Warning{e})
	}
}
```

Listening is the same shape: `model.Listen`, then `PushFloat32` or `PushInt16` as audio arrives, while another
goroutine reads `Partial` and `Commit` events.

- A zero value that says nothing (empty string, `Threads` 0, `SampleRate` 0, nil `Context` or `allowed`, unset
  `Proxy`) is `invalid_argument`, naming the field. `Seed` 0 is a seed like any other. A nil `OnProgress` means none.
- `PushFloat32` and friends never wait. `ErrWouldBlock` means nothing was taken: read events, then push again.
- `Next` returns `io.EOF` after `Done`, `Cancelled` or the session's error.
- Leaving a `range` over `Events`, or cancelling `ctx`, neither cancels nor closes the session.
- `Close` is safe to call twice, and while another goroutine is in `Next`. A `Model` or `Session` collected without
  `Close` is released after a line on standard error.
- Errors are `*vocalmage.Error`; match them with `errors.Is(err, vocalmage.ErrInvalidState)`.

## Tests

```sh
go test ./...
VOCAL_MAGE_MODELS=/path/to/models go test -race ./...   # each model in <folder>/<model id>
```
