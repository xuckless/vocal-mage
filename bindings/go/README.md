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
Version: 0.1.0
Libs: -L${libdir} -lvocal_mage
```

## Quickstart

```go
ctx := context.Background()

// Downloads what is missing. Set Dir to load local files without touching the network.
model, err := vocalmage.LoadModel(ctx, "phonon-31m-en", vocalmage.LoadOptions{})
if err != nil {
	return err
}
defer model.Close()

session, err := model.Speak(vocalmage.SpeakOptions{Language: "en"})
if err != nil {
	return err
}
defer session.Close()

if err := session.PushText("Hello there. How are you?"); err != nil {
	return err
}
if err := session.Finish(); err != nil {
	return err
}

for event, err := range session.Events(ctx) {
	if err != nil {
		return err
	}
	switch e := event.(type) {
	case vocalmage.Audio:
		play(e.Samples, e.SampleRate)
	case vocalmage.Failed:
		return e.Err
	}
}
```

Listening is the same shape: `model.Listen`, then `PushFloat32` or `PushInt16` as audio arrives, while another
goroutine reads `Partial` and `Commit` events.

- `PushFloat32` and friends never wait. `ErrWouldBlock` means nothing was taken: read events, then push again.
- `Next` returns `io.EOF` after `Done`, `Cancelled` or `Failed`.
- `Close` is safe to call twice, and while another goroutine is in `Next`.
- Errors are `*vocalmage.Error`; match them with `errors.Is(err, vocalmage.ErrInvalidState)`.

## Tests

```sh
go test ./...
VOCAL_MAGE_MODELS=/path/to/models go test -race ./...   # each model in <folder>/<model id>
```
