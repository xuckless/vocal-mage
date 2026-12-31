export const version: string;

export type ErrorCode =
  | 'would_block'
  | 'invalid_argument'
  | 'invalid_state'
  | 'unsupported'
  | 'model_error'
  | 'network_error'
  | 'internal';

export type WarningCode =
  | 'clipped_input'
  | 'dropped_speech'
  | 'skipped_text'
  | 'kept_original'
  | 'download_restarted';

export class VocalMageError extends Error {
  constructor(code: ErrorCode, message: string);
  readonly code: ErrorCode;
}

export interface Voice {
  id: string;
  name: string;
  language: string;
  license: string;
  credit: string;
}

export interface ModelInfo {
  id: string;
  name: string;
  job: 'listen' | 'speak' | 'detectLanguage';
  languages: string[];
  testedLanguages: string[];
  capabilities: { partials: boolean; endOfTurnProbability: boolean; context: boolean };
  voices: Voice[];
  license: string;
  credit: string;
  source: string;
  /** Bytes. */
  downloadSize: number;
}

export interface Word {
  text: string;
  /** Seconds from the start of the session. */
  start: number;
  end: number;
  /** Written without a space before it. */
  join: boolean;
}

export interface Progress {
  type: 'progress';
  done: number;
  total: number;
}

export interface Warning {
  code: WarningCode;
  message: string;
}

/** A failure is not an event: the iterator throws a VocalMageError. */
export type Event =
  | { type: 'speechStart'; time: number }
  | { type: 'partial'; words: Word[] }
  | { type: 'commit'; words: Word[] }
  | { type: 'endOfTurn'; time: number; probability: number | null }
  | { type: 'audio'; samples: Float32Array; sampleRate: number }
  | ({ type: 'warning' } & Warning)
  | { type: 'done' }
  | { type: 'cancelled' };

export interface ListenOptions {
  language: string;
  sampleRate: number;
  /** Names and terms to favour; [] for none. */
  context: string[];
}

export interface SpeakOptions {
  language: string;
  voice: string;
  /** A safe integer of 0 or more. */
  seed: number;
}

export interface Session<Input> extends AsyncIterable<Event> {
  /** Copies the input and returns at once. Throws `would_block`, taking nothing, when too much is waiting. */
  push(input: Input): void;
  finish(): void;
  /** Discards queued input and unread events; the last event is then `cancelled`. */
  cancel(): void;
  /** Required: leaving a loop over the session neither cancels nor closes it. */
  close(): void;
  [Symbol.dispose](): void;
}

export interface Model {
  readonly info: ModelInfo;
  listen(options: ListenOptions): Session<Float32Array | Int16Array>;
  speak(options: SpeakOptions): Session<string>;
  transcribe(pcm: Float32Array | Int16Array, options: ListenOptions): Promise<{ words: Word[]; warnings: Warning[] }>;
  synthesize(
    text: string,
    options: SpeakOptions,
  ): Promise<{ samples: Float32Array; sampleRate: number; warnings: Warning[] }>;
  detectLanguage(
    pcm: Float32Array | Int16Array,
    /** `allowed`: [] for any language. */
    options: { sampleRate: number; allowed: string[] },
  ): Promise<{ language: string; probability: number } | null>;
  /** Sessions already open keep working. */
  close(): void;
  [Symbol.dispose](): void;
}

/** The models that run in a browser. */
export function catalogue(): ModelInfo[];

export interface FetchedModel {
  id: string;
  cacheName: string;
}

export function fetchModel(options: {
  id: string;
  /** The Cache the checked files are put in. */
  cacheName: string;
  /** null for upstream; otherwise a mirror of the published files, `<id>/<file path>[.gz]`. */
  baseUrl: string | null;
  onProgress: ((event: Progress) => void) | null;
  signal: AbortSignal | null;
}): Promise<FetchedModel>;

/** Reads the Cache only. `threads` must be 1 in a browser. */
export function loadModel(options: FetchedModel & { threads: number }): Promise<Model>;
