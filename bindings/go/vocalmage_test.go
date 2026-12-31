package vocalmage

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const (
	listener = "tinyasr-en-es-it-pt"
	speaker  = "phonon-31m-en"
)

func TestHeader(t *testing.T) {
	if got := LibraryABIVersion(); got != ABIVersion {
		t.Errorf("library ABI %d, header %d", got, ABIVersion)
	}
	original, err := os.ReadFile("../../crates/vocal-mage-ffi/include/vocal_mage.h")
	if errors.Is(err, os.ErrNotExist) {
		t.Skip("not in the repository")
	}
	if err != nil {
		t.Fatal(err)
	}
	copied, err := os.ReadFile("vocal_mage.h")
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(original, copied) {
		t.Error("vocal_mage.h differs from the original: copy it again")
	}
}

func TestCatalogue(t *testing.T) {
	models := Catalogue()
	if len(models) == 0 {
		t.Fatal("empty catalogue")
	}
	for _, m := range models {
		if m.ID == "" || m.Job == "" {
			t.Errorf("incomplete row %+v", m)
		}
		if m.Job == JobSpeak && len(m.Voices) == 0 {
			t.Errorf("%s has no voice", m.ID)
		}
	}
}

func wantError(t *testing.T, err error, want *Error) {
	t.Helper()
	var got *Error
	if !errors.As(err, &got) || !errors.Is(err, want) || got.Message == "" {
		t.Errorf("got %v, want %s with a message", err, want.Code)
	}
}

func TestLoadErrors(t *testing.T) {
	rows := []struct {
		name, id, dir string
		want          *Error
	}{
		{"unknown model", "no-such-model", t.TempDir(), ErrInvalidArgument},
		{"missing folder", listener, filepath.Join(t.TempDir(), "missing"), ErrModel},
	}
	for _, row := range rows {
		t.Run(row.name, func(t *testing.T) {
			_, err := LoadModel(context.Background(), row.id, LoadOptions{Dir: row.dir})
			wantError(t, err, row.want)
		})
	}
}

func TestClosed(t *testing.T) {
	model := &Model{&handle{}}
	session := &Session{&handle{}, make(chan struct{}, 1)}
	rows := []struct {
		name string
		call func() error
	}{
		{"listen", func() error { _, err := model.Listen(ListenOptions{Language: "en"}); return err }},
		{"speak", func() error { _, err := model.Speak(SpeakOptions{Language: "en"}); return err }},
		{"clean", func() error { _, err := model.Clean(CleanOptions{Language: "en"}); return err }},
		{"detect", func() error { _, _, err := model.DetectLanguage(nil, 16000); return err }},
		{"push f32", func() error { return session.PushFloat32([]float32{0}) }},
		{"push i16", func() error { return session.PushInt16([]int16{0}) }},
		{"push text", func() error { return session.PushText("a") }},
		{"finish", session.Finish},
		{"cancel", session.Cancel},
		{"next", func() error { _, err := session.Next(context.Background()); return err }},
	}
	for _, row := range rows {
		t.Run(row.name, func(t *testing.T) { wantError(t, row.call(), ErrInvalidState) })
	}
	for range 2 {
		if err := errors.Join(model.Close(), session.Close()); err != nil {
			t.Error(err)
		}
	}
}

func load(t *testing.T, id string) *Model {
	t.Helper()
	root := os.Getenv("VOCAL_MAGE_MODELS")
	if root == "" {
		t.Skip("VOCAL_MAGE_MODELS is not set")
	}
	model, err := LoadModel(context.Background(), id, LoadOptions{Dir: filepath.Join(root, id)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { model.Close() })
	return model
}

func opened(t *testing.T) func(*Session, error) *Session {
	return func(s *Session, err error) *Session {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { s.Close() })
		return s
	}
}

func deadline(t *testing.T) context.Context {
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	t.Cleanup(cancel)
	return ctx
}

func drain(t *testing.T, s *Session) []Event {
	var all []Event
	for event, err := range s.Events(deadline(t)) {
		if err != nil {
			t.Error(err)
			break
		}
		all = append(all, event)
	}
	if _, err := s.Next(deadline(t)); err != io.EOF {
		t.Errorf("after the end: %v", err)
	}
	return all
}

// clip reads the samples of a 16 kHz mono 16-bit WAV file.
func clip(t *testing.T, name string) []int16 {
	wav, err := os.ReadFile("../../crates/vocal-mage/tests/data/" + name)
	if err != nil {
		t.Skip(err)
	}
	for at := 12; at+8 <= len(wav); {
		size := int(binary.LittleEndian.Uint32(wav[at+4:]))
		if string(wav[at:at+4]) == "data" {
			data := wav[at+8 : min(at+8+size, len(wav))]
			pcm := make([]int16, len(data)/2)
			for i := range pcm {
				pcm[i] = int16(binary.LittleEndian.Uint16(data[2*i:]))
			}
			return pcm
		}
		at += 8 + size + size%2
	}
	t.Fatal("no data chunk")
	return nil
}

func TestTranscribe(t *testing.T) {
	model := load(t, listener)
	pcm := clip(t, "en.wav")
	session := opened(t)(model.Listen(ListenOptions{Language: "en", SampleRate: 16000}))

	heard := make(chan []Event)
	go func() { heard <- drain(t, session) }()

	for start := 0; start < len(pcm); {
		end := min(start+1600, len(pcm))
		err := session.PushInt16(pcm[start:end])
		if errors.Is(err, ErrWouldBlock) {
			time.Sleep(10 * time.Millisecond)
			continue
		}
		if err != nil {
			t.Error(err)
			break
		}
		start = end
	}
	if err := session.Finish(); err != nil {
		t.Error(err)
	}
	wantError(t, session.PushInt16(pcm[:1600]), ErrInvalidState)

	all := <-heard
	var said strings.Builder
	done := 0
	for _, event := range all {
		switch e := event.(type) {
		case Commit:
			for _, w := range e.Words {
				said.WriteString(" " + strings.ToLower(w.Text))
			}
		case Done:
			done++
		}
	}
	for _, word := range []string{"someone", "thousands", "miles", "satellite"} {
		if !strings.Contains(said.String(), word) {
			t.Errorf("%q is missing from %q", word, said.String())
		}
	}
	if done != 1 || len(all) == 0 || all[len(all)-1] != Event(Done{}) {
		t.Errorf("want one Done, last; got %d in %d events", done, len(all))
	}
}

func TestSpeak(t *testing.T) {
	session := opened(t)(load(t, speaker).Speak(SpeakOptions{Language: "en"}))
	if err := errors.Join(session.PushText("Hello there. How are you?"), session.Finish()); err != nil {
		t.Fatal(err)
	}
	all := drain(t, session)
	var peak float32
	for _, event := range all {
		if e, ok := event.(Audio); ok {
			if e.SampleRate != 24000 {
				t.Errorf("sample rate %d", e.SampleRate)
			}
			for _, x := range e.Samples {
				peak = max(peak, x, -x)
			}
		}
	}
	if peak < 0.01 {
		t.Errorf("silent: peak %v", peak)
	}
	if len(all) == 0 || all[len(all)-1] != Event(Done{}) {
		t.Errorf("did not end with Done")
	}
}

func TestCancel(t *testing.T) {
	session := opened(t)(load(t, speaker).Speak(SpeakOptions{Language: "en"}))
	if err := errors.Join(session.PushText("Hello there. How are you?"), session.Cancel()); err != nil {
		t.Fatal(err)
	}
	all := drain(t, session)
	if len(all) == 0 || all[len(all)-1] != Event(Cancelled{}) {
		t.Errorf("did not end with Cancelled: %d events", len(all))
	}
}

func TestListenErrors(t *testing.T) {
	model := load(t, listener)
	_, err := model.Listen(ListenOptions{Language: "xx", SampleRate: 16000})
	wantError(t, err, ErrInvalidArgument)
	session := opened(t)(model.Listen(ListenOptions{Language: "en", SampleRate: 16000}))
	wantError(t, session.PushText("hello"), ErrInvalidArgument)
}

func TestWaiting(t *testing.T) {
	model := load(t, listener)
	session := opened(t)(model.Listen(ListenOptions{Language: "en", SampleRate: 16000}))

	short, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()
	if _, err := session.Next(short); !errors.Is(err, context.DeadlineExceeded) {
		t.Errorf("got %v, want the deadline", err)
	}

	waiting := make(chan error)
	ctx := deadline(t)
	go func() {
		_, err := session.Next(ctx)
		waiting <- err
	}()
	time.Sleep(100 * time.Millisecond)
	session.Close()
	wantError(t, <-waiting, ErrInvalidState)
}
