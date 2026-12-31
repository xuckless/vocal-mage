package vocalmage

/*
#include "vocal_mage.h"
*/
import "C"

import "unsafe"

// Job is what a model does.
type Job string

const (
	JobListen         Job = "listen"
	JobSpeak          Job = "speak"
	JobDetectLanguage Job = "detect_language"
	JobClean          Job = "clean"
)

var jobs = map[C.vm_job]Job{
	C.VM_JOB_LISTEN:          JobListen,
	C.VM_JOB_SPEAK:           JobSpeak,
	C.VM_JOB_DETECT_LANGUAGE: JobDetectLanguage,
	C.VM_JOB_CLEAN:           JobClean,
}

// Capabilities is a bit set of the Cap values.
type Capabilities uint32

const (
	CapPartials             Capabilities = C.VM_CAP_PARTIALS
	CapEndOfTurnProbability Capabilities = C.VM_CAP_END_OF_TURN_PROBABILITY
	CapContext              Capabilities = C.VM_CAP_CONTEXT
)

// Voice is one voice of a speaking model.
type Voice struct {
	ID, Name, Language, License, Credit string
}

// ModelInfo is one row of the catalogue.
type ModelInfo struct {
	ID, Name                string
	Job                     Job
	Capabilities            Capabilities
	Languages               []string
	TestedLanguages         []string
	Voices                  []Voice
	License, Credit, Source string
	DownloadSize            uint64 // bytes
}

func goStrings(p **C.char, n C.size_t) []string {
	var out []string
	for _, s := range unsafe.Slice(p, n) {
		out = append(out, C.GoString(s))
	}
	return out
}

// Catalogue lists the models the library knows.
func Catalogue() []ModelInfo {
	models := make([]ModelInfo, C.vm_catalogue_len())
	for i := range models {
		m := C.vm_catalogue_get(C.size_t(i))
		var voices []Voice
		for _, v := range unsafe.Slice(m.voices, m.voices_len) {
			voices = append(voices, Voice{
				ID:       C.GoString(v.id),
				Name:     C.GoString(v.name),
				Language: C.GoString(v.language),
				License:  C.GoString(v.license),
				Credit:   C.GoString(v.credit),
			})
		}
		models[i] = ModelInfo{
			ID:              C.GoString(m.id),
			Name:            C.GoString(m.name),
			Job:             jobs[m.job],
			Capabilities:    Capabilities(m.capabilities),
			Languages:       goStrings(m.languages, m.languages_len),
			TestedLanguages: goStrings(m.tested_languages, m.tested_languages_len),
			Voices:          voices,
			License:         C.GoString(m.license),
			Credit:          C.GoString(m.credit),
			Source:          C.GoString(m.source),
			DownloadSize:    uint64(m.download_size),
		}
	}
	return models
}
